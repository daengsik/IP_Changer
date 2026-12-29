//! 네트워크 작업은 전부 이 스레드 하나에서 순서대로 처리한다. 화면은 명령을 보내고 이벤트만 받는다.

use std::net::Ipv4Addr;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use crate::diagnose::{AppError, ErrorKind, Result};
use crate::model::{same_subnet, Adapter, DnsPlan, Ipv4Config, LinkState, StaticPlan};
use crate::net::{Applied, Net};
use crate::store::{HistoryEntry, Store};

const PING_TIMEOUT: Duration = Duration::from_millis(250);
const LEASE_POLL: Duration = Duration::from_millis(400);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplyRequest {
    pub guid: String,
    pub plan: StaticPlan,
    pub preset_name: Option<String>,
    /// 사용자가 IP 충돌 경고를 보고도 계속하기로 했는지 여부.
    pub ignore_conflict: bool,
}

#[derive(Clone, Debug)]
pub enum Command {
    Refresh,
    Apply(ApplyRequest),
    Dhcp { guid: String },
    Undo { guid: String },
    SetEnabled { guid: String, enabled: bool },
    Quit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation {
    Static { ip: String, preset_name: Option<String> },
    Dhcp,
    Undo,
    Enable,
    Disable,
}

impl Operation {
    pub fn label(&self) -> &'static str {
        match self {
            Operation::Static { preset_name: Some(_), .. } => "프리셋 적용",
            Operation::Static { .. } => "IP 적용",
            Operation::Dhcp => "DHCP 전환",
            Operation::Undo => "되돌리기",
            Operation::Enable => "어댑터 켜기",
            Operation::Disable => "어댑터 끄기",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    Snapshot(Vec<Adapter>),
    SnapshotFailed {
        error: AppError,
        detail: String,
    },
    Finished {
        operation: Operation,
        adapter: String,
        released: Vec<String>,
        elapsed: Duration,
    },
    Failed {
        operation: Operation,
        error: AppError,
        detail: String,
    },
    /// 바꾸려는 IP에 다른 장비가 응답했다. 계속하려면 `ignore_conflict`를 켜서 다시 보낸다.
    AddressInUse(ApplyRequest),
    Lease(LeaseEvent),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LeaseEvent {
    Acquired { ip: String, elapsed: Duration },
    NoCable,
    NoServer,
}

/// DHCP 전환 뒤 주소를 받을 때까지의 진행 상태.
struct LeaseWait {
    guid: String,
    /// 바꾸기 전의 고정 IP. 전환 직후 잠깐 남아 있을 수 있어 새로 받은 주소로 착각하면 안 된다.
    old_static: Option<Ipv4Addr>,
    started: Instant,
    stage: LeaseStage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeaseStage {
    Listening,
    Renewed,
    Restarted,
}

#[derive(Debug, PartialEq, Eq)]
enum LeaseStep {
    Wait,
    Renew,
    Restart,
    Done(LeaseEvent),
}

impl LeaseWait {
    const RENEW_AFTER: Duration = Duration::from_secs(4);
    const RESTART_AFTER: Duration = Duration::from_secs(9);
    const GIVE_UP_AFTER: Duration = Duration::from_secs(20);
    const OLD_ADDRESS_GRACE: Duration = Duration::from_secs(2);

    fn step(&mut self, now: Instant, adapter: Option<&Adapter>) -> LeaseStep {
        let elapsed = now.duration_since(self.started);
        let ip =
            adapter.and_then(|a| a.config.as_ref()).filter(|c| c.dhcp).and_then(|c| c.usable_ip());
        let leftover = ip == self.old_static && elapsed < Self::OLD_ADDRESS_GRACE;
        if let Some(ip) = ip.filter(|_| !leftover) {
            return LeaseStep::Done(LeaseEvent::Acquired { ip: ip.to_string(), elapsed });
        }
        // 재시작 직후에는 링크가 잠깐 끊겨 보이므로 케이블 없음으로 판단하지 않는다.
        let unplugged = adapter.is_some_and(|a| a.link == LinkState::Down);
        if unplugged
            && self.stage == LeaseStage::Listening
            && elapsed >= Duration::from_millis(1500)
        {
            return LeaseStep::Done(LeaseEvent::NoCable);
        }
        match self.stage {
            LeaseStage::Listening if elapsed >= Self::RENEW_AFTER => {
                self.stage = LeaseStage::Renewed;
                LeaseStep::Renew
            }
            LeaseStage::Renewed if elapsed >= Self::RESTART_AFTER => {
                self.stage = LeaseStage::Restarted;
                LeaseStep::Restart
            }
            LeaseStage::Restarted if elapsed >= Self::GIVE_UP_AFTER => {
                LeaseStep::Done(LeaseEvent::NoServer)
            }
            _ => LeaseStep::Wait,
        }
    }
}

pub struct Worker<F: Fn(Event)> {
    net: Box<dyn Net>,
    store: Store,
    emit: F,
    last: Vec<Adapter>,
    lease: Option<LeaseWait>,
}

impl<F: Fn(Event)> Worker<F> {
    pub fn new(net: Box<dyn Net>, store: Store, emit: F) -> Self {
        Self { net, store, emit, last: Vec::new(), lease: None }
    }

    pub fn run(mut self, commands: Receiver<Command>, notify: Sender<Command>) {
        self.refresh(true);
        self.net.watch(Box::new(move || {
            let _ = notify.send(Command::Refresh);
        }));
        loop {
            let next = match self.lease {
                Some(_) => commands.recv_timeout(LEASE_POLL),
                None => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            let mut queue = match next {
                Ok(command) => vec![command],
                Err(RecvTimeoutError::Timeout) => vec![],
                Err(RecvTimeoutError::Disconnected) => return,
            };
            queue.extend(commands.try_iter());

            // Windows는 변경 한 번에 알림을 여러 개 보낸다. 밀린 새로고침은 한 번으로 합친다.
            for command in queue {
                match command {
                    Command::Quit => return,
                    Command::Refresh => {}
                    other => self.handle(other),
                }
            }
            self.refresh(false);
            self.advance_lease();
        }
    }

    fn refresh(&mut self, always_emit: bool) {
        match self.net.snapshot() {
            Ok(list) => {
                if always_emit || list != self.last {
                    self.last = list.clone();
                    (self.emit)(Event::Snapshot(list));
                }
            }
            Err(error) if always_emit => {
                let detail = self.store.log_error("어댑터 조회", &error, &[]);
                (self.emit)(Event::SnapshotFailed { error, detail });
            }
            Err(_) => {}
        }
    }

    fn advance_lease(&mut self) {
        let Some(wait) = &mut self.lease else { return };
        let adapter = self.last.iter().find(|a| a.guid == wait.guid).cloned();
        match (wait.step(Instant::now(), adapter.as_ref()), adapter) {
            (LeaseStep::Renew, Some(adapter)) => self.net.renew_lease(&adapter),
            (LeaseStep::Restart, Some(adapter)) => {
                // 여기서 실패해도 GIVE_UP_AFTER에 '서버 응답 없음'으로 사용자에게 알린다.
                let _ = self.net.set_enabled(&adapter, false);
                let _ = self.net.set_enabled(&adapter, true);
            }
            (LeaseStep::Done(event), adapter) => {
                if let LeaseEvent::Acquired { elapsed, ip } = &event {
                    let name = adapter.map(|a| a.name).unwrap_or_default();
                    self.store.log_timing(
                        "DHCP 응답",
                        "-",
                        elapsed.as_millis(),
                        &format!("{name} {ip}"),
                    );
                }
                self.lease = None;
                (self.emit)(Event::Lease(event));
            }
            _ => {}
        }
    }

    fn handle(&mut self, command: Command) {
        let started = Instant::now();
        let (guid, operation) = match &command {
            Command::Apply(request) => (
                request.guid.clone(),
                Operation::Static {
                    ip: request.plan.ip.to_string(),
                    preset_name: request.preset_name.clone(),
                },
            ),
            Command::Dhcp { guid } => (guid.clone(), Operation::Dhcp),
            Command::Undo { guid } => (guid.clone(), Operation::Undo),
            Command::SetEnabled { guid, enabled: true } => (guid.clone(), Operation::Enable),
            Command::SetEnabled { guid, enabled: false } => (guid.clone(), Operation::Disable),
            Command::Refresh | Command::Quit => return,
        };
        self.lease = None;

        let Some(adapter) = self.last.iter().find(|a| a.guid == guid).cloned() else {
            let error = AppError::new(ErrorKind::AdapterMissing, guid);
            return self.fail(operation, error, "");
        };
        if let Command::Apply(request) = &command {
            if !request.ignore_conflict && self.address_in_use(&adapter, &request.plan) {
                return (self.emit)(Event::AddressInUse(request.clone()));
            }
        }

        let outcome = match &command {
            Command::Apply(request) => {
                let action = if request.preset_name.is_some() { "preset" } else { "static" };
                self.apply_static(
                    &adapter,
                    &request.plan,
                    Some((action, request.preset_name.clone())),
                )
            }
            Command::Dhcp { .. } => self.apply_dhcp(&adapter, true),
            Command::Undo { .. } => self.undo(&adapter),
            Command::SetEnabled { enabled, .. } => self.net.set_enabled(&adapter, *enabled),
            Command::Refresh | Command::Quit => return,
        };
        let elapsed = started.elapsed();
        match outcome {
            Ok(applied) => {
                self.store.log_timing(
                    operation.label(),
                    applied.engine.label(),
                    elapsed.as_millis(),
                    &format!("{} {}", adapter.name, applied.note),
                );
                self.refresh(false);
                (self.emit)(Event::Finished {
                    operation,
                    adapter: adapter.name,
                    released: applied.released,
                    elapsed,
                });
            }
            Err(error) => self.fail(operation, error, &adapter.name),
        }
    }

    fn fail(&mut self, operation: Operation, error: AppError, adapter: &str) {
        let mut context = vec![("어댑터", adapter.to_owned())];
        if let Operation::Static { ip, .. } = &operation {
            context.push(("IP", ip.clone()));
        }
        let detail = self.store.log_error(operation.label(), &error, &context);
        (self.emit)(Event::Failed { operation, error, detail });
    }

    /// 같은 대역의 IP로 바꿀 때만 확인한다. 다른 대역은 지금 설정으로는 닿지 않아 물어볼 수 없다.
    fn address_in_use(&self, adapter: &Adapter, plan: &StaticPlan) -> bool {
        let Some(config) = &adapter.config else { return false };
        let Some(current) = config.usable_ip() else { return false };
        if adapter.link != LinkState::Up
            || current == plan.ip
            || !same_subnet(current, plan.ip, config.prefix)
        {
            return false;
        }
        // 이 PC의 다른 어댑터가 쥔 IP는 자기 자신이 응답하므로 충돌이 아니다. 적용할 때 해제한다.
        let held_here =
            self.last.iter().any(|a| a.config.as_ref().is_some_and(|c| c.ip == Some(plan.ip)));
        !held_here && self.net.answers_ping(plan.ip, PING_TIMEOUT)
    }

    fn apply_static(
        &mut self,
        adapter: &Adapter,
        plan: &StaticPlan,
        record: Option<(&'static str, Option<String>)>,
    ) -> Result<Applied> {
        let applied = self.net.apply_static(adapter, plan)?;
        if let Some((action, preset_name)) = record {
            let dns = match &plan.dns {
                DnsPlan::Replace(list) => list.clone(),
                DnsPlan::Keep => adapter.config.as_ref().map(|c| c.dns.clone()).unwrap_or_default(),
            };
            self.record(
                action,
                preset_name,
                adapter,
                Ipv4Config {
                    ip: Some(plan.ip),
                    prefix: plan.prefix,
                    gateway: plan.gateway,
                    dns,
                    dhcp: false,
                },
            );
        }
        Ok(applied)
    }

    fn apply_dhcp(&mut self, adapter: &Adapter, record: bool) -> Result<Applied> {
        let applied = self.net.apply_dhcp(adapter)?;
        if record {
            let after = Ipv4Config { ip: None, prefix: 24, gateway: None, dns: vec![], dhcp: true };
            self.record("dhcp", None, adapter, after);
        }
        self.lease = Some(LeaseWait {
            guid: adapter.guid.clone(),
            old_static: adapter.config.as_ref().filter(|c| !c.dhcp).and_then(|c| c.ip),
            started: Instant::now(),
            stage: LeaseStage::Listening,
        });
        Ok(applied)
    }

    fn undo(&mut self, adapter: &Adapter) -> Result<Applied> {
        let before = self
            .store
            .undo_target(&adapter.name)
            .ok_or_else(|| AppError::new(ErrorKind::NothingToRestore, "변경 이력 없음"))?;
        let applied = if before.dhcp {
            self.apply_dhcp(adapter, false)?
        } else {
            let ip = before.usable_ip().ok_or_else(|| {
                AppError::new(ErrorKind::NothingToRestore, "이전 고정 IP가 비어 있음")
            })?;
            let plan = StaticPlan {
                ip,
                prefix: before.prefix,
                gateway: before.gateway,
                dns: DnsPlan::Replace(before.dns),
            };
            self.apply_static(adapter, &plan, None)?
        };
        // 설정은 이미 바뀌었다. 이력 파일을 못 고쳐도 되돌리기 자체를 실패로 알리지 않는다.
        let _ = self.store.drop_undo_target(&adapter.name);
        Ok(applied)
    }

    fn record(
        &self,
        action: &'static str,
        preset_name: Option<String>,
        adapter: &Adapter,
        after: Ipv4Config,
    ) {
        let saved = self.store.push_history(HistoryEntry {
            action,
            adapter: adapter.name.clone(),
            preset_name,
            before: adapter.config.clone(),
            after,
        });
        if let Err(error) = saved {
            self.store.log_error("변경 이력 저장", &error, &[]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::sim::{adapter, SimNet};
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Bench {
        worker: Worker<Box<dyn Fn(Event)>>,
        events: Rc<RefCell<Vec<Event>>>,
        net: SimNet,
    }

    impl Bench {
        fn new(adapters: Vec<Adapter>) -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("ipc-worker-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let net = SimNet::with(adapters);
            let events = Rc::new(RefCell::new(vec![]));
            let sink = events.clone();
            let emit: Box<dyn Fn(Event)> = Box::new(move |e| sink.borrow_mut().push(e));
            let mut worker = Worker::new(Box::new(net.clone()), Store::at(dir), emit);
            worker.refresh(true);
            events.borrow_mut().clear();
            Self { worker, events, net }
        }

        fn send(&mut self, command: Command) -> Vec<Event> {
            self.worker.handle(command);
            self.events.borrow_mut().drain(..).collect()
        }

        fn current(&self, guid: &str) -> Ipv4Config {
            let list = self.net.adapters.lock().unwrap();
            list.iter().find(|a| a.guid == guid).unwrap().config.clone().unwrap()
        }

        fn calls(&self) -> Vec<String> {
            self.net.calls.lock().unwrap().drain(..).collect()
        }
    }

    fn request(ip: &str) -> ApplyRequest {
        ApplyRequest {
            guid: "{SIM-1}".into(),
            plan: StaticPlan {
                ip: ip.parse().unwrap(),
                prefix: 24,
                gateway: None,
                dns: DnsPlan::Replace(vec![]),
            },
            preset_name: None,
            ignore_conflict: false,
        }
    }

    fn one(link: LinkState) -> Vec<Adapter> {
        vec![adapter(1, "이더넷", link, "192.168.0.24", true)]
    }

    #[test]
    fn apply_then_undo_restores_the_original_config() {
        let mut b = Bench::new(one(LinkState::Up));
        let mut original = b.current("{SIM-1}");
        b.worker
            .net
            .apply_static(
                &b.worker.last[0].clone(),
                &StaticPlan {
                    ip: "192.168.0.24".parse().unwrap(),
                    prefix: 24,
                    gateway: original.gateway,
                    dns: DnsPlan::Replace(original.dns.clone()),
                },
            )
            .unwrap();
        original.dhcp = false;
        b.worker.refresh(false);
        b.send(Command::Apply(request("10.0.0.9")));
        assert_eq!(b.current("{SIM-1}").ip, "10.0.0.9".parse().ok());
        let events = b.send(Command::Undo { guid: "{SIM-1}".into() });
        assert!(matches!(events.last(), Some(Event::Finished { operation: Operation::Undo, .. })));
        assert_eq!(b.current("{SIM-1}"), original);
        let events = b.send(Command::Undo { guid: "{SIM-1}".into() });
        assert!(
            matches!(&events[..], [Event::Failed { error, .. }] if error.kind == ErrorKind::NothingToRestore)
        );
    }

    #[test]
    fn failed_undo_can_be_retried() {
        let mut b = Bench::new(one(LinkState::Up));
        b.send(Command::Apply(request("10.0.0.9")));
        *b.net.fail_next.lock().unwrap() = Some(AppError::new(ErrorKind::Other, "x"));
        assert!(matches!(
            b.send(Command::Undo { guid: "{SIM-1}".into() })[..],
            [Event::Failed { .. }]
        ));
        let events = b.send(Command::Undo { guid: "{SIM-1}".into() });
        assert!(matches!(events.last(), Some(Event::Finished { .. })));
        assert!(b.current("{SIM-1}").dhcp);
    }

    #[test]
    fn occupied_address_asks_first_and_continues_on_confirmation() {
        let mut b = Bench::new(one(LinkState::Up));
        b.net.occupied.lock().unwrap().push("192.168.0.50".parse().unwrap());
        let events = b.send(Command::Apply(request("192.168.0.50")));
        let [Event::AddressInUse(again)] = &events[..] else { panic!("{events:?}") };
        assert_eq!(b.current("{SIM-1}").ip, "192.168.0.24".parse().ok());
        let again = ApplyRequest { ignore_conflict: true, ..again.clone() };
        b.send(Command::Apply(again));
        assert_eq!(b.current("{SIM-1}").ip, "192.168.0.50".parse().ok());
    }

    #[test]
    fn ping_is_skipped_when_it_cannot_help() {
        let mut b = Bench::new(one(LinkState::Up));
        b.send(Command::Apply(request("10.0.0.9")));
        assert_eq!(b.calls(), ["static 10.0.0.9"], "다른 대역");
        let mut b = Bench::new(one(LinkState::Down));
        b.send(Command::Apply(request("192.168.0.50")));
        assert_eq!(b.calls(), ["static 192.168.0.50"], "케이블 없음");
        let mut list = one(LinkState::Up);
        list.push(adapter(2, "이더넷 2", LinkState::Up, "192.168.0.50", false));
        let mut b = Bench::new(list);
        b.send(Command::Apply(request("192.168.0.50")));
        assert_eq!(b.calls(), ["static 192.168.0.50"], "이 PC가 가진 IP");
    }

    #[test]
    fn missing_adapter_is_reported() {
        let mut b = Bench::new(vec![]);
        let events = b.send(Command::Dhcp { guid: "{SIM-1}".into() });
        assert!(
            matches!(&events[..], [Event::Failed { error, .. }] if error.kind == ErrorKind::AdapterMissing)
        );
    }

    #[test]
    fn lease_is_announced_once_the_address_arrives() {
        let mut b = Bench::new(one(LinkState::Up));
        *b.net.lease.lock().unwrap() = None;
        b.send(Command::Dhcp { guid: "{SIM-1}".into() });
        b.worker.advance_lease();
        assert!(b.events.borrow().is_empty());
        b.net.adapters.lock().unwrap()[0].config.as_mut().unwrap().ip = "10.5.5.5".parse().ok();
        b.worker.refresh(false);
        b.worker.advance_lease();
        assert!(matches!(
            b.events.borrow().last(),
            Some(Event::Lease(LeaseEvent::Acquired { ip, .. })) if ip == "10.5.5.5"
        ));
        assert!(b.worker.lease.is_none());
    }

    fn lease_wait(started: Instant, old_static: Option<Ipv4Addr>) -> LeaseWait {
        LeaseWait { guid: String::new(), old_static, started, stage: LeaseStage::Listening }
    }

    #[test]
    fn leftover_static_address_is_not_a_new_lease() {
        let start = Instant::now();
        let old = adapter(1, "a", LinkState::Up, "10.0.0.7", true);
        let mut wait = lease_wait(start, "10.0.0.7".parse().ok());
        assert_eq!(wait.step(start, Some(&old)), LeaseStep::Wait);
        let new = adapter(1, "a", LinkState::Up, "10.0.0.8", true);
        assert!(matches!(wait.step(start, Some(&new)), LeaseStep::Done(_)));
        let mut wait = lease_wait(start, "10.0.0.7".parse().ok());
        let same = wait.step(start + Duration::from_secs(2), Some(&old));
        assert!(
            matches!(same, LeaseStep::Done(LeaseEvent::Acquired { .. })),
            "서버가 같은 IP를 줄 수도 있다"
        );
    }

    #[test]
    fn lease_wait_escalates_then_gives_up() {
        let start = Instant::now();
        let mut wait = lease_wait(start, None);
        let self_assigned = adapter(1, "a", LinkState::Up, "169.254.7.7", true);
        let mut at = |secs| wait.step(start + Duration::from_secs(secs), Some(&self_assigned));
        assert_eq!(at(1), LeaseStep::Wait);
        assert_eq!(at(4), LeaseStep::Renew);
        assert_eq!(at(5), LeaseStep::Wait);
        assert_eq!(at(9), LeaseStep::Restart);
        assert_eq!(at(10), LeaseStep::Wait);
        assert_eq!(at(20), LeaseStep::Done(LeaseEvent::NoServer));
    }

    #[test]
    fn lease_wait_ends_early_without_a_cable() {
        let start = Instant::now();
        let mut wait = lease_wait(start, None);
        let unplugged = adapter(1, "a", LinkState::Down, "", true);
        assert_eq!(wait.step(start, Some(&unplugged)), LeaseStep::Wait);
        let step = wait.step(start + Duration::from_secs(2), Some(&unplugged));
        assert_eq!(step, LeaseStep::Done(LeaseEvent::NoCable));
    }
}
