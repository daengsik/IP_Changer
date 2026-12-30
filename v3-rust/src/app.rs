//! 화면과 작업 스레드를 잇는다. 이 파일의 상태는 모두 UI 스레드에서만 읽고 쓴다.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use slint::{
    CloseRequestResponse, ComponentHandle, ModelRc, PhysicalPosition, PhysicalSize, PlatformError,
    SharedString, VecModel,
};

use crate::diagnose::AppError;
use crate::model::{
    clean_address_input, mask_of, parse_form, Adapter, DnsPlan, Field, FieldError, LinkState,
    ParsedForm, COMMON_SUBNETS,
};
use crate::net::Net;
use crate::shell::{self, InstanceGuard};
use crate::store::{CloseAction, Preset, Store, ThemeMode, WindowRect};
use crate::worker::{ApplyRequest, Command, Event, LeaseEvent, Operation, Worker};
use crate::{
    AdapterItem, App, Current, Dialog, MainWindow, PresetItem, Tone, Tray, TrayPresetItem,
};

const DEFAULT_SIZE: (f32, f32) = (400.0, 558.0);

thread_local! {
    static CONTROLLER: RefCell<Option<Rc<Controller>>> = const { RefCell::new(None) };
}

fn on_ui(f: impl FnOnce(&Rc<Controller>) + Send + 'static) {
    // 이벤트 루프가 이미 끝났다면 보여 줄 화면도 없다.
    let _ = slint::invoke_from_event_loop(move || {
        let controller = CONTROLLER.with(|c| c.borrow().clone());
        if let Some(controller) = controller {
            f(&controller);
        }
    });
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Form {
    ip: String,
    subnet: String,
    gateway: String,
    dns1: String,
    dns2: String,
}

impl Form {
    fn of(adapter: Option<&Adapter>) -> Self {
        let Some(config) = adapter.and_then(|a| a.config.as_ref()) else { return Self::default() };
        let text = |ip: Option<&std::net::Ipv4Addr>| ip.map(|v| v.to_string()).unwrap_or_default();
        Self {
            ip: text(config.usable_ip().as_ref()),
            subnet: mask_of(config.prefix).to_string(),
            gateway: text(config.gateway.as_ref()),
            dns1: text(config.dns.first()),
            dns2: text(config.dns.get(1)),
        }
    }
}

#[derive(Default)]
struct State {
    adapters: Vec<Adapter>,
    loaded: bool,
    selected: Option<String>,
    presets: Vec<Preset>,
    /// 마지막으로 화면에 채운 값. 현재 칸이 이 값과 다르면 사용자가 입력 중이다.
    filled: Form,
    /// 확인 창에서 '계속'을 누르면 보낼 요청.
    pending: Option<ApplyRequest>,
    waiting_lease: Option<String>,
}

impl State {
    fn current(&self) -> Option<&Adapter> {
        let guid = self.selected.as_ref()?;
        self.adapters.iter().find(|a| a.guid == *guid)
    }
}

struct Controller {
    events: Receiver<Event>,
    ui: MainWindow,
    tray: Option<Tray>,
    commands: Sender<Command>,
    store: Store,
    state: RefCell<State>,
    started: Instant,
}

pub fn run(
    net: Box<dyn Net>,
    store: Store,
    instance: InstanceGuard,
    started: Instant,
) -> Result<(), PlatformError> {
    let (commands, command_queue) = channel();
    let (event_sender, events) = channel();
    let (worker_store, notify) = (store.clone(), commands.clone());
    // 창을 만드는 동안 어댑터 조회를 먼저 시작해 첫 화면에 바로 값이 보이게 한다.
    let worker = thread::spawn(move || {
        let emit = move |event| {
            let _ = event_sender.send(event);
            on_ui(|c| c.drain_events());
        };
        Worker::new(net, worker_store, emit).run(command_queue, notify);
    });

    let presets = store.load_presets();
    let controller = Rc::new(Controller {
        ui: MainWindow::new()?,
        // 트레이를 쓸 수 없는 환경이어도 창은 떠야 한다.
        tray: Tray::new().ok(),
        commands: commands.clone(),
        events,
        state: RefCell::new(State { presets, ..Default::default() }),
        store,
        started,
    });
    CONTROLLER.with(|c| *c.borrow_mut() = Some(controller.clone()));
    controller.connect();
    controller.render_all();
    controller.restore_window();
    controller.drain_events();
    if let Some(tray) = &controller.tray {
        let _ = tray.show();
    }
    controller.show_window();
    instance.on_second_launch(|| on_ui(|c| c.show_window()));

    let result = slint::run_event_loop_until_quit();
    controller.remember_window();
    if let Some(tray) = &controller.tray {
        let _ = tray.hide();
    }
    CONTROLLER.with(|c| *c.borrow_mut() = None);
    let _ = commands.send(Command::Quit);
    // 설정을 쓰는 도중이면 끝날 때까지 기다린다. 중간에 끊으면 IP가 반쯤 바뀐 채 남는다.
    let _ = worker.join();
    result
}

impl Controller {
    fn app(&self) -> App<'_> {
        self.ui.global::<App>()
    }

    fn connect(self: &Rc<Self>) {
        macro_rules! wire {
            ($target:expr, $on:ident, |$c:ident $(, $arg:ident)*| $body:expr) => {{
                let weak = Rc::downgrade(self);
                $target.$on(move |$($arg),*| {
                    if let Some($c) = weak.upgrade() { $body; }
                });
            }};
        }
        let app = self.app();
        wire!(app, on_select_adapter, |c, guid| c.select(&guid));
        wire!(app, on_toggle_adapter, |c, guid| c.toggle_adapter(&guid));
        wire!(app, on_refresh, |c| c.refresh());
        wire!(app, on_apply, |c| c.apply_form());
        wire!(app, on_dhcp, |c| c.start(|guid| Command::Dhcp { guid }, "DHCP로 전환하는 중"));
        wire!(app, on_undo, |c| c
            .start(|guid| Command::Undo { guid }, "이전 설정으로 되돌리는 중"));
        wire!(app, on_form_edited, |c| c.form_edited());
        wire!(app, on_reset_form, |c| c.sync_form(true));
        wire!(app, on_subnet_left, |c| c.complete_subnet());
        app.on_clean(|text| clean_address_input(&text).into());
        wire!(app, on_apply_preset, |c, slot| c.apply_preset(slot as usize));
        wire!(app, on_edit_preset, |c, slot| c.open_editor(slot as usize, None));
        wire!(app, on_fill_preset, |c, slot| c.fill_preset(slot as usize));
        wire!(app, on_clear_preset, |c, slot| c.store_preset(
            slot as usize,
            Preset::default(),
            format!("프리셋 {} 비움", slot + 1)
        ));
        wire!(app, on_save_edit, |c| c.save_editor());
        wire!(app, on_edit_from_current, |c| c.fill_editor());
        wire!(app, on_confirm_accepted, |c| c.confirm());
        wire!(app, on_confirm_cancelled, |c| c.state.borrow_mut().pending = None);
        wire!(app, on_close_chosen, |c, choice, remember| c.close_chosen(choice, remember));
        wire!(app, on_set_theme, |c, mode| c.set_theme(mode));
        wire!(app, on_set_close_mode, |c, mode| c.set_close_mode(mode));
        wire!(app, on_open_data_folder, |c| shell::open_folder(c.store.dir()));
        wire!(app, on_dark_changed, |c, dark| shell::style_title_bar(c.ui.window(), dark));

        if let Some(tray) = &self.tray {
            wire!(tray, on_open, |c| c.show_window());
            wire!(tray, on_quit, |c| c.quit());
            wire!(tray, on_select_adapter, |c, guid| c.select(&guid));
            wire!(tray, on_apply_preset, |c, slot| c.apply_preset(slot as usize));
            wire!(tray, on_dhcp, |c| c.start(|guid| Command::Dhcp { guid }, "DHCP로 전환하는 중"));
            wire!(tray, on_set_close_mode, |c, mode| c.set_close_mode(mode));
        }

        let weak = Rc::downgrade(self);
        self.ui.window().on_close_requested(move || {
            if let Some(c) = weak.upgrade() {
                c.close_requested();
            }
            CloseRequestResponse::KeepWindowShown
        });
    }

    fn render_all(&self) {
        let app = self.app();
        app.set_subnets(ModelRc::new(VecModel::from_iter(COMMON_SUBNETS.map(SharedString::from))));
        app.set_status("어댑터를 불러오는 중".into());
        let mode = match self.store.theme() {
            ThemeMode::System => 0,
            ThemeMode::Light => 1,
            ThemeMode::Dark => 2,
        };
        app.set_theme_mode(mode);
        self.ui.invoke_apply_theme(mode);
        self.render_close_mode(self.store.close_action());
        self.render();
    }

    // ---- 화면에 상태 그리기 ----

    fn render(&self) {
        let app = self.app();
        let state = self.state.borrow();
        let current = state.current();
        let waiting = |a: &Adapter| state.waiting_lease.as_deref() == Some(a.guid.as_str());

        let rows: Vec<AdapterItem> = state
            .adapters
            .iter()
            .map(|a| AdapterItem {
                id: a.guid.as_str().into(),
                name: a.name.as_str().into(),
                caption: format!("{}  ·  {}", row_caption(a), a.description).into(),
                state: led(a, waiting(a)),
                enabled: a.link != LinkState::Disabled,
            })
            .collect();
        let adapter_rows = ModelRc::new(VecModel::from_iter(rows));
        app.set_adapters(adapter_rows.clone());
        let index = state.adapters.iter().position(|a| Some(&a.guid) == state.selected.as_ref());
        let adapter_index = index.map_or(-1, |i| i as i32);
        app.set_adapter_index(adapter_index);
        app.set_loaded(state.loaded);
        app.set_has_adapter(current.is_some());
        app.set_current(current.map_or_else(Current::default, |a| {
            let config = a.config.as_ref();
            let ip = config.and_then(|c| c.usable_ip());
            Current {
                name: a.name.as_str().into(),
                description: a.description.as_str().into(),
                state: led(a, waiting(a)),
                enabled: a.link != LinkState::Disabled,
                ip: ip.map(|v| v.to_string()).unwrap_or_default().into(),
                dhcp: config.is_some_and(|c| c.dhcp),
                caption: current_caption(a, waiting(a)).into(),
            }
        }));

        let undo = current.and_then(|a| self.store.undo_target(&a.name)).and_then(|before| {
            if before.dhcp {
                Some("되돌리기  DHCP".to_owned())
            } else {
                before.usable_ip().map(|ip| format!("되돌리기  {ip}"))
            }
        });
        app.set_undo_hint(undo.unwrap_or_default().into());

        let active_config =
            current.filter(|a| a.link != LinkState::Disabled).and_then(|a| a.config.as_ref());
        let mut tray_presets = Vec::new();
        let presets: Vec<PresetItem> = state
            .presets
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let active = active_config.is_some_and(|cfg| preset_matches(p, cfg));
                let name = preset_name(p, i);
                if !p.is_empty() {
                    tray_presets.push(TrayPresetItem {
                        slot: i as i32,
                        name: name.as_str().into(),
                        ip: p.ip_addr.as_str().into(),
                        active,
                    });
                }
                PresetItem {
                    name: name.into(),
                    ip: p.ip_addr.as_str().into(),
                    filled: !p.is_empty(),
                    active,
                }
            })
            .collect();
        app.set_presets(ModelRc::new(VecModel::from_iter(presets)));

        if let Some(tray) = &self.tray {
            tray.set_adapters(adapter_rows);
            tray.set_adapter_index(adapter_index);
            tray.set_has_adapter(current.is_some());
            tray.set_adapter_label(
                match current {
                    Some(a) => format!("어댑터: {} ({})", a.name, row_caption(a)),
                    None => "선택된 어댑터 없음".into(),
                }
                .into(),
            );
            tray.set_presets(ModelRc::new(VecModel::from_iter(tray_presets)));
            tray.set_linked(current.is_some_and(|a| a.link == LinkState::Up));
            tray.set_summary(
                match current {
                    Some(a) => format!("{}\n{}", a.name, row_caption(a)),
                    None => "IP Changer".into(),
                }
                .into(),
            );
        }
    }

    fn fill_form(&self, form: &Form) {
        let app = self.app();
        app.set_ip(form.ip.as_str().into());
        app.set_subnet(form.subnet.as_str().into());
        app.set_gateway(form.gateway.as_str().into());
        app.set_dns1(form.dns1.as_str().into());
        app.set_dns2(form.dns2.as_str().into());
        self.app().set_dirty(false);
        self.app().set_fixing(false);
        self.clear_form_error();
    }

    fn form_edited(&self) {
        self.app().set_dirty(self.read_form() != self.state.borrow().filled);
        self.clear_form_error();
    }

    fn read_form(&self) -> Form {
        let app = self.app();
        Form {
            ip: app.get_ip().into(),
            subnet: app.get_subnet().into(),
            gateway: app.get_gateway().into(),
            dns1: app.get_dns1().into(),
            dns2: app.get_dns2().into(),
        }
    }

    /// 어댑터의 실제 값을 입력칸에 채운다. 사용자가 입력 중이면 `force`일 때만 덮어쓴다.
    fn sync_form(&self, force: bool) {
        let fresh = Form::of(self.state.borrow().current());
        let mut state = self.state.borrow_mut();
        if force || self.read_form() == state.filled {
            state.filled = fresh.clone();
            drop(state);
            self.fill_form(&fresh);
        }
    }

    fn clear_form_error(&self) {
        self.app().set_bad_field(0);
        self.app().set_form_message(SharedString::default());
    }

    fn status(&self, tone: Tone, text: impl Into<SharedString>, elapsed: Option<Duration>) {
        let app = self.app();
        app.set_tone(tone);
        app.set_status(text.into());
        app.set_status_time(elapsed.map(elapsed_label).unwrap_or_default().into());
    }

    fn set_busy(&self, busy: bool) {
        self.app().set_busy(busy);
        if !busy {
            self.app().set_pending_slot(-1);
        }
        if let Some(tray) = &self.tray {
            tray.set_busy(busy);
        }
    }

    // ---- 작업 스레드에서 온 이벤트 ----

    fn drain_events(self: &Rc<Self>) {
        while let Ok(event) = self.events.try_recv() {
            self.on_event(event);
        }
    }

    fn on_event(&self, event: Event) {
        match event {
            Event::Snapshot { adapters, manual } => self.on_snapshot(adapters, manual),
            Event::SnapshotFailed { error, detail } => {
                self.status(Tone::Bad, "어댑터를 불러오지 못했습니다", None);
                self.show_error("어댑터를 불러오지 못했습니다", &error, &detail);
            }
            Event::Finished { guid, operation, adapter, released, elapsed } => {
                self.set_busy(false);
                self.finish(&guid, operation, &adapter, &released, elapsed);
                self.render();
                self.sync_form(true);
            }
            Event::Failed { guid, operation, error, detail } => {
                self.set_busy(false);
                {
                    let mut state = self.state.borrow_mut();
                    if guid.is_none() || state.waiting_lease.as_deref() == guid.as_deref() {
                        state.waiting_lease = None;
                    }
                }
                self.render();
                let title = format!("{} 실패", operation.label());
                self.status(Tone::Bad, title.as_str(), None);
                self.show_error(&title, &error, &detail);
            }
            Event::AddressInUse(request) => {
                self.set_busy(false);
                self.status(Tone::Warn, "적용하지 않았습니다. 확인이 필요합니다", None);
                let ip = request.plan.ip;
                self.ask(
                    &format!("이미 다른 장비가 쓰는 IP입니다: {ip}"),
                    "같은 네트워크에 IP가 겹치면 두 장비 모두 통신이 끊길 수 있습니다.",
                    "그래도 적용",
                    ApplyRequest { ignore_conflict: true, ..request },
                );
            }
            Event::Lease { guid, adapter, event } => {
                let is_current = {
                    let mut state = self.state.borrow_mut();
                    if state.waiting_lease.as_deref() == Some(guid.as_str()) {
                        state.waiting_lease = None;
                    }
                    state.selected.as_deref() == Some(guid.as_str())
                };
                self.render();
                if is_current {
                    self.sync_form(false);
                }
                let prefix = if is_current { String::new() } else { format!("{adapter}: ") };
                match event {
                    LeaseEvent::Acquired { ip, elapsed } => {
                        self.status(
                            Tone::Good,
                            format!("{prefix}DHCP로 받은 IP: {ip}"),
                            Some(elapsed),
                        );
                    }
                    LeaseEvent::NoCable => self.status(
                        Tone::Warn,
                        format!("{prefix}DHCP로 바꿨습니다. 케이블을 연결하면 IP를 받습니다"),
                        None,
                    ),
                    LeaseEvent::NoServer => self.status(
                        Tone::Warn,
                        format!(
                            "{prefix}DHCP 서버가 응답하지 않습니다. 케이블과 공유기를 확인하세요"
                        ),
                        None,
                    ),
                }
            }
            Event::LeaseCancelled { guid } => {
                let mut state = self.state.borrow_mut();
                if state.waiting_lease.as_deref() == Some(guid.as_str()) {
                    state.waiting_lease = None;
                    drop(state);
                    self.render();
                }
            }
        }
    }

    fn on_snapshot(&self, adapters: Vec<Adapter>, manual: bool) {
        let (first, was_present) = {
            let state = self.state.borrow();
            (!state.loaded, state.current().is_some())
        };
        {
            let mut state = self.state.borrow_mut();
            state.adapters = adapters;
            state.loaded = true;
            if first {
                let last = self.store.last_adapter();
                let list = &state.adapters;
                let pick = list
                    .iter()
                    .find(|a| Some(&a.guid) == last.as_ref())
                    .or_else(|| list.iter().find(|a| a.link == LinkState::Up))
                    .or_else(|| list.first())
                    .map(|a| a.guid.clone());
                state.selected = pick;
            }
        }
        let is_present = self.state.borrow().current().is_some();
        self.render();
        self.sync_form(first || manual || was_present != is_present);
        if first {
            self.status(Tone::Info, "", None);
            let millis = self.started.elapsed().as_millis();
            self.store.log_timing("시작", "-", millis, "실행부터 어댑터 조회까지");
        } else if was_present && !is_present {
            // 다른 어댑터를 대신 골라 주면 엉뚱한 어댑터의 IP를 바꾸게 된다.
            self.status(
                Tone::Warn,
                "선택한 어댑터가 분리되었습니다. 다시 꽂으면 자동으로 선택됩니다",
                None,
            );
        } else if !was_present && is_present {
            self.status(Tone::Info, "어댑터가 다시 연결되었습니다", None);
        } else if manual {
            self.status(Tone::Info, "새로고침했습니다", None);
        }
    }

    fn finish(
        &self,
        guid: &str,
        operation: Operation,
        adapter: &str,
        released: &[String],
        elapsed: Duration,
    ) {
        let mut text = match &operation {
            Operation::Static { ip, preset_name: Some(name) } => format!("{name} 적용됨, {ip}"),
            Operation::Static { ip, preset_name: None } => format!("{ip} 적용됨"),
            Operation::Dhcp => "DHCP로 바꿨습니다. IP를 받는 중".into(),
            Operation::Undo => "이전 설정으로 되돌렸습니다".into(),
            Operation::Enable => format!("{adapter} 켜짐"),
            Operation::Disable => format!("{adapter} 꺼짐"),
        };
        if !released.is_empty() {
            text += &format!(". 같은 IP를 쓰던 {}에서 해제했습니다", released.join(", "));
        }
        let waiting = {
            let mut state = self.state.borrow_mut();
            let starts_lease = match operation {
                Operation::Dhcp => true,
                Operation::Undo => state
                    .adapters
                    .iter()
                    .find(|a| a.guid == guid)
                    .and_then(|a| a.config.as_ref())
                    .is_some_and(|c| c.dhcp && c.usable_ip().is_none()),
                _ => false,
            };
            if starts_lease {
                state.waiting_lease = Some(guid.to_owned());
            } else if state.waiting_lease.as_deref() == Some(guid) {
                state.waiting_lease = None;
            }
            starts_lease
        };
        self.status(if waiting { Tone::Busy } else { Tone::Good }, text, Some(elapsed));
    }

    // ---- 어댑터 ----

    fn is_busy(&self) -> bool {
        self.app().get_busy()
    }

    fn select(&self, guid: &str) {
        if self.is_busy() {
            return;
        }
        self.state.borrow_mut().selected = Some(guid.to_owned());
        self.render();
        self.sync_form(true);
        self.status(Tone::Info, "", None);
        self.keep(self.store.set_last_adapter(guid));
    }

    fn refresh(&self) {
        if self.is_busy() {
            return;
        }
        self.status(Tone::Busy, "새로고침하는 중", None);
        let _ = self.commands.send(Command::Refresh { manual: true });
    }

    fn toggle_adapter(&self, guid: &str) {
        if self.is_busy() {
            return;
        }
        let enabled = {
            let state = self.state.borrow();
            let Some(adapter) = state.adapters.iter().find(|a| a.guid == guid) else {
                return;
            };
            adapter.link == LinkState::Disabled
        };
        let label = if enabled { "어댑터를 켜는 중" } else { "어댑터를 끄는 중" };
        self.start_for(guid, move |guid| Command::SetEnabled { guid, enabled }, label);
    }

    fn start_for(&self, guid: &str, command: impl FnOnce(String) -> Command, label: &str) {
        if self.is_busy() {
            return;
        }
        {
            let mut state = self.state.borrow_mut();
            if state.waiting_lease.as_deref() == Some(guid) {
                state.waiting_lease = None;
            }
        }
        self.app().set_pending_slot(-1);
        self.set_busy(true);
        self.status(Tone::Busy, label, None);
        let _ = self.commands.send(command(guid.to_owned()));
    }

    fn start(&self, command: impl FnOnce(String) -> Command, label: &str) {
        if self.is_busy() {
            return;
        }
        let Some(guid) = self.state.borrow().current().map(|a| a.guid.clone()) else {
            if !self.ui.window().is_visible() {
                self.show_window();
            }
            return self.status(Tone::Warn, "먼저 어댑터를 선택하세요", None);
        };
        self.start_for(&guid, command, label);
    }

    // ---- IP 적용 ----

    fn complete_subnet(&self) {
        let app = self.app();
        let before = app.get_subnet();
        if before.is_empty() {
            if app.get_ip().parse::<std::net::Ipv4Addr>().is_ok() {
                app.set_subnet("255.255.255.0".into());
            }
        } else if let Some(prefix @ 1..=31) = crate::model::parse_subnet(&before) {
            app.set_subnet(mask_of(prefix).to_string().into());
        }
        if app.get_subnet() != before {
            self.form_edited();
        }
    }

    fn apply_form(&self) {
        if self.is_busy() {
            return;
        }
        self.complete_subnet();
        let form = self.read_form();
        match parse_form(&form.ip, &form.subnet, &form.gateway, [&form.dns1, &form.dns2]) {
            Ok(parsed) => {
                self.clear_form_error();
                let dns = DnsPlan::Replace(parsed.dns.clone());
                self.submit(parsed, dns, None, None);
            }
            Err(error) => {
                self.app().set_bad_field(field_number(error.field));
                self.app().set_form_message(error.message.into());
            }
        }
    }

    fn apply_preset(&self, slot: usize) {
        if self.is_busy() {
            return;
        }
        let Some(preset) = self.state.borrow().presets.get(slot).cloned() else { return };
        match parse_form(
            &preset.ip_addr,
            &preset.subnet,
            &preset.gateway,
            [&preset.dns, &preset.dns2],
        ) {
            Ok(parsed) => {
                let dns = match parsed.dns.is_empty() {
                    true => DnsPlan::Keep,
                    false => DnsPlan::Replace(parsed.dns.clone()),
                };
                self.submit(parsed, dns, Some(preset_name(&preset, slot)), Some(slot));
            }
            Err(error) => {
                self.show_window();
                self.open_editor(slot, Some(error));
            }
        }
    }

    fn submit(
        &self,
        parsed: ParsedForm,
        dns: DnsPlan,
        preset_name: Option<String>,
        preset_slot: Option<usize>,
    ) {
        let outside = parsed.gateway_outside_subnet;
        let Some(guid) = self.state.borrow().current().map(|a| a.guid.clone()) else {
            if !self.ui.window().is_visible() {
                self.show_window();
            }
            return self.status(Tone::Warn, "먼저 어댑터를 선택하세요", None);
        };
        let request = ApplyRequest {
            guid,
            plan: parsed.plan(dns),
            preset_name,
            preset_slot,
            ignore_conflict: false,
        };
        if outside {
            self.ask(
                "게이트웨이가 다른 대역에 있습니다",
                "이대로 적용하면 인터넷이나 다른 네트워크에 연결되지 않을 수 있습니다.",
                "그래도 적용",
                request,
            );
        } else {
            self.send_request(request);
        }
    }

    fn send_request(&self, request: ApplyRequest) {
        let label = format!("{} 적용하는 중", request.plan.ip);
        let slot = request.preset_slot.map_or(-1, |s| s as i32);
        let guid = request.guid.clone();
        self.start_for(&guid, move |_| Command::Apply(request), &label);
        if self.is_busy() {
            self.app().set_pending_slot(slot);
        }
    }

    fn ask(&self, title: &str, body: &str, accept: &str, request: ApplyRequest) {
        self.state.borrow_mut().pending = Some(request);
        let app = self.app();
        app.set_dialog_title(title.into());
        app.set_dialog_body(body.into());
        app.set_dialog_accept(accept.into());
        app.set_dialog(Dialog::Confirm);
        self.show_window();
    }

    fn confirm(&self) {
        let request = self.state.borrow_mut().pending.take();
        if let Some(request) = request {
            self.send_request(request);
        }
    }

    // ---- 프리셋 ----

    fn open_editor(&self, slot: usize, error: Option<FieldError>) {
        if self.is_busy() {
            return;
        }
        let Some(preset) = self.state.borrow().presets.get(slot).cloned() else { return };
        let app = self.app();
        app.set_edit_slot(slot as i32);
        app.set_edit_name(preset.name.into());
        app.set_edit_ip(preset.ip_addr.into());
        app.set_edit_subnet(match preset.subnet.is_empty() {
            true => "255.255.255.0".into(),
            false => preset.subnet.into(),
        });
        app.set_edit_gateway(preset.gateway.into());
        app.set_edit_dns(preset.dns.into());
        app.set_edit_dns2(preset.dns2.into());
        self.show_editor_error(error);
        app.set_dialog(Dialog::Preset);
    }

    fn show_editor_error(&self, error: Option<FieldError>) {
        let app = self.app();
        app.set_edit_bad_field(error.as_ref().map_or(0, |e| field_number(e.field)));
        app.set_edit_message(error.map(|e| e.message).unwrap_or_default().into());
    }

    fn fill_editor(&self) {
        let form = Form::of(self.state.borrow().current());
        let app = self.app();
        app.set_edit_ip(form.ip.into());
        app.set_edit_subnet(form.subnet.into());
        app.set_edit_gateway(form.gateway.into());
        app.set_edit_dns(form.dns1.into());
        app.set_edit_dns2(form.dns2.into());
        self.show_editor_error(None);
    }

    fn save_editor(&self) {
        if self.is_busy() {
            return;
        }
        let app = self.app();
        let slot = app.get_edit_slot() as usize;
        let (ip, subnet) = (app.get_edit_ip(), app.get_edit_subnet());
        let (gateway, dns, dns2) =
            (app.get_edit_gateway(), app.get_edit_dns(), app.get_edit_dns2());
        let name = app.get_edit_name().trim().to_owned();
        let blank = [&ip, &gateway, &dns, &dns2].iter().all(|t| t.trim().is_empty());
        let preset = if blank {
            Preset { name, ..Default::default() }
        } else {
            match parse_form(&ip, &subnet, &gateway, [&dns, &dns2]) {
                Ok(parsed) => preset_from(name, &parsed),
                Err(error) => return self.show_editor_error(Some(error)),
            }
        };
        app.set_dialog(Dialog::None);
        self.store_preset(slot, preset, format!("프리셋 {} 저장됨", slot + 1));
    }

    fn fill_preset(&self, slot: usize) {
        if self.is_busy() {
            return;
        }
        let form = Form::of(self.state.borrow().current());
        let name =
            self.state.borrow().presets.get(slot).map(|p| p.name.clone()).unwrap_or_default();
        match parse_form(&form.ip, &form.subnet, &form.gateway, [&form.dns1, &form.dns2]) {
            Ok(parsed) => self.store_preset(
                slot,
                preset_from(name, &parsed),
                format!("프리셋 {}에 저장됨, {}", slot + 1, parsed.ip),
            ),
            Err(error) => self.status(Tone::Warn, error.message, None),
        }
    }

    fn store_preset(&self, slot: usize, preset: Preset, done: String) {
        if self.is_busy() {
            return;
        }
        let mut presets = self.state.borrow().presets.clone();
        let Some(target) = presets.get_mut(slot) else { return };
        *target = preset;
        match self.store.save_presets(&presets) {
            Ok(()) => {
                self.state.borrow_mut().presets = presets;
                self.render();
                self.status(Tone::Good, done, None);
            }
            Err(error) => self.keep(Err(error)),
        }
    }

    // ---- 창과 설정 ----

    fn show_error(&self, title: &str, error: &AppError, detail: &str) {
        let app = self.app();
        app.set_dialog_title(title.into());
        app.set_dialog_body(error.summary().into());
        app.set_dialog_hint(error.recovery().into());
        app.set_dialog_detail(detail.into());
        app.set_dialog(Dialog::Error);
        self.show_window();
    }

    /// 설정 파일 저장 결과를 확인한다. 실패하면 사용자에게 알린다.
    fn keep(&self, result: Result<(), AppError>) {
        if let Err(error) = result {
            let detail = self.store.log_error("설정 저장", &error, &[]);
            self.status(Tone::Bad, "설정을 저장하지 못했습니다", None);
            self.show_error("설정을 저장하지 못했습니다", &error, &detail);
        }
    }

    fn restore_window(&self) {
        let window = self.ui.window();
        let rect = self
            .store
            .window()
            .filter(shell::is_on_screen)
            .or_else(|| shell::centered(DEFAULT_SIZE.0, DEFAULT_SIZE.1));
        if let Some(r) = rect {
            window.set_size(PhysicalSize::new(r.width, r.height));
            window.set_position(PhysicalPosition::new(r.x, r.y));
        }
    }

    fn remember_window(&self) {
        let window = self.ui.window();
        if window.is_visible() && !window.is_minimized() && !window.is_maximized() {
            let (position, size) = (window.position(), window.size());
            let rect =
                WindowRect { x: position.x, y: position.y, width: size.width, height: size.height };
            // 창 위치를 못 외워도 쓰는 데 지장이 없으므로 종료를 막지 않는다.
            let _ = self.store.set_window(rect);
        }
    }

    fn show_window(&self) {
        if self.ui.show().is_ok() {
            shell::style_title_bar(self.ui.window(), self.ui.global::<crate::Theme>().get_dark());
            shell::bring_to_front(self.ui.window());
        }
    }

    fn close_requested(&self) {
        match self.store.close_action() {
            CloseAction::Ask => self.app().set_dialog(Dialog::Close),
            CloseAction::Minimize => self.hide_to_tray(),
            CloseAction::Exit => self.quit(),
        }
    }

    fn close_chosen(&self, choice: i32, remember: bool) {
        if remember {
            self.set_close_mode(choice);
        }
        if choice == 1 {
            self.hide_to_tray();
        } else {
            self.quit();
        }
    }

    fn hide_to_tray(&self) {
        // 트레이 아이콘이 없으면 창을 다시 열 방법이 없다.
        if self.tray.is_none() {
            return self.quit();
        }
        self.remember_window();
        let _ = self.ui.hide();
    }

    fn quit(&self) {
        let _ = slint::quit_event_loop();
    }

    fn set_theme(&self, mode: i32) {
        self.app().set_theme_mode(mode);
        self.ui.invoke_apply_theme(mode);
        self.keep(self.store.set_theme(match mode {
            1 => ThemeMode::Light,
            2 => ThemeMode::Dark,
            _ => ThemeMode::System,
        }));
    }

    fn set_close_mode(&self, mode: i32) {
        let action = match mode {
            1 => CloseAction::Minimize,
            2 => CloseAction::Exit,
            _ => CloseAction::Ask,
        };
        self.render_close_mode(action);
        self.keep(self.store.set_close_action(action));
    }

    fn render_close_mode(&self, action: CloseAction) {
        let mode = match action {
            CloseAction::Ask => 0,
            CloseAction::Minimize => 1,
            CloseAction::Exit => 2,
        };
        self.app().set_close_mode(mode);
        if let Some(tray) = &self.tray {
            tray.set_close_mode(mode);
        }
    }
}

fn led(adapter: &Adapter, waiting: bool) -> i32 {
    match adapter.link {
        _ if waiting => 3,
        LinkState::Up => 0,
        LinkState::Down => 1,
        LinkState::Disabled => 2,
    }
}

fn row_caption(adapter: &Adapter) -> String {
    let ip = adapter.config.as_ref().and_then(|c| c.usable_ip());
    match (adapter.link, ip) {
        (LinkState::Up, Some(ip)) => ip.to_string(),
        (LinkState::Up, None) => "연결됨, IP 없음".into(),
        (LinkState::Down, Some(ip)) => format!("{ip}, 연결 끊김"),
        (link, _) => link.label().into(),
    }
}

fn current_caption(adapter: &Adapter, waiting: bool) -> String {
    let mut parts = vec![adapter.link.label().to_owned()];
    parts.extend(adapter.speed_label());
    if let Some(config) = &adapter.config {
        if waiting {
            parts.push("IP 받는 중".into());
        } else if config.is_self_assigned() {
            parts.push("DHCP 응답 없음".into());
        }
    }
    parts.push(adapter.description.clone());
    parts.join("  ·  ")
}

fn preset_name(preset: &Preset, slot: usize) -> String {
    match preset.name.is_empty() {
        true => format!("프리셋 {}", slot + 1),
        false => preset.name.clone(),
    }
}

fn preset_matches(preset: &Preset, config: &crate::model::Ipv4Config) -> bool {
    if preset.is_empty() || config.dhcp {
        return false;
    }
    let Ok(parsed) =
        parse_form(&preset.ip_addr, &preset.subnet, &preset.gateway, [&preset.dns, &preset.dns2])
    else {
        return false;
    };
    if config.usable_ip() != Some(parsed.ip)
        || config.prefix != parsed.prefix
        || config.gateway != parsed.gateway
    {
        return false;
    }
    parsed.dns.is_empty() || config.dns == parsed.dns
}

fn preset_from(name: String, parsed: &ParsedForm) -> Preset {
    Preset {
        name,
        ip_addr: parsed.ip.to_string(),
        subnet: mask_of(parsed.prefix).to_string(),
        gateway: parsed.gateway.map(|g| g.to_string()).unwrap_or_default(),
        dns: parsed.dns.first().map(|d| d.to_string()).unwrap_or_default(),
        dns2: parsed.dns.get(1).map(|d| d.to_string()).unwrap_or_default(),
    }
}

fn field_number(field: Field) -> i32 {
    match field {
        Field::Ip => 1,
        Field::Subnet => 2,
        Field::Gateway => 3,
        Field::Dns1 => 4,
        Field::Dns2 => 5,
    }
}

fn elapsed_label(elapsed: Duration) -> String {
    match elapsed.as_millis() {
        ms @ 0..=999 => format!("{ms} ms"),
        _ => format!("{:.1}초", elapsed.as_secs_f64()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Ipv4Config;

    #[test]
    fn preset_matches_checks_ip_mask_gateway_and_optional_dns() {
        let cfg = Ipv4Config {
            ip: "192.168.0.10".parse().ok(),
            prefix: 24,
            gateway: "192.168.0.1".parse().ok(),
            dns: vec!["1.1.1.1".parse().unwrap(), "8.8.8.8".parse().unwrap()],
            dhcp: false,
        };
        let base = Preset {
            name: "A".into(),
            ip_addr: "192.168.0.10".into(),
            subnet: "255.255.255.0".into(),
            gateway: "192.168.0.1".into(),
            dns: String::new(),
            dns2: String::new(),
        };
        assert!(preset_matches(&base, &cfg));

        let mut other_gw = base.clone();
        other_gw.gateway = "192.168.0.254".into();
        assert!(!preset_matches(&other_gw, &cfg));

        let mut other_mask = base.clone();
        other_mask.subnet = "255.255.0.0".into();
        assert!(!preset_matches(&other_mask, &cfg));

        let mut one_dns = base.clone();
        one_dns.dns = "1.1.1.1".into();
        assert!(!preset_matches(&one_dns, &cfg));

        let mut two_dns = one_dns;
        two_dns.dns2 = "8.8.8.8".into();
        assert!(preset_matches(&two_dns, &cfg));

        let mut dhcp_cfg = cfg;
        dhcp_cfg.dhcp = true;
        assert!(!preset_matches(&base, &dhcp_cfg));
    }
}
