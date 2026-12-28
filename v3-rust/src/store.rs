use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::diagnose::{AppError, ErrorKind, Result};
use crate::model::{mask_of, parse_subnet, Ipv4Config};

pub const PRESET_COUNT: usize = 12;
const HISTORY_MAX: usize = 50;
const ERROR_LOG_LINES: usize = 200;
const TIMING_LOG_LINES: usize = 500;

/// 필드 이름은 v2의 preset.json과 같다. 두 버전이 같은 파일을 읽고 쓴다.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub ip_addr: String,
    pub subnet: String,
    pub gateway: String,
    pub dns: String,
}

impl Preset {
    pub fn is_empty(&self) -> bool {
        self.ip_addr.is_empty()
    }

    fn trimmed(mut self) -> Self {
        for text in
            [&mut self.name, &mut self.ip_addr, &mut self.subnet, &mut self.gateway, &mut self.dns]
        {
            *text = text.trim().to_owned();
        }
        self
    }
}

pub fn default_presets() -> Vec<Preset> {
    (1..=PRESET_COUNT)
        .map(|n| Preset {
            name: format!("프리셋 {n}"),
            ip_addr: format!("192.168.{n}.100"),
            subnet: "255.255.255.0".into(),
            gateway: format!("192.168.{n}.1"),
            dns: String::new(),
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseAction {
    Ask,
    Minimize,
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

/// 창 위치와 크기. 물리 픽셀 기준.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn open() -> Self {
        let base = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        Self::at(base.join("IPChanger"))
    }

    pub fn at(dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&dir);
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn read_presets(path: &Path) -> Option<Vec<Preset>> {
        let mut list: Vec<Preset> = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        if list.len() < PRESET_COUNT {
            return None;
        }
        list.truncate(PRESET_COUNT);
        Some(list.into_iter().map(Preset::trimmed).collect())
    }

    pub fn load_presets(&self) -> Vec<Preset> {
        let main = self.path("preset.json");
        if let Some(list) = Self::read_presets(&main) {
            return list;
        }
        let list =
            Self::read_presets(&self.path("preset.json.bak")).unwrap_or_else(default_presets);
        // 손상된 원본은 지우지 않고 옆에 남겨 손으로 복구할 수 있게 한다.
        if main.exists() {
            let _ = fs::rename(&main, self.path("preset.json.broken"));
        }
        let _ = self.write_json("preset.json", &list);
        list
    }

    pub fn save_presets(&self, presets: &[Preset]) -> Result<()> {
        let main = self.path("preset.json");
        if main.exists() {
            let _ = fs::copy(&main, self.path("preset.json.bak"));
        }
        self.write_json("preset.json", &presets)
    }

    fn config(&self) -> Map<String, Value> {
        fs::read(self.path("config.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// v2가 쓰는 다른 키를 보존하려고 파일을 다시 읽어 해당 키만 바꾼다.
    fn set_config(&self, key: &str, value: Option<Value>) -> Result<()> {
        let mut map = self.config();
        match value {
            Some(value) => {
                map.insert(key.into(), value);
            }
            None => {
                map.shift_remove(key);
            }
        }
        self.write_json("config.json", &map)
    }

    fn config_str(&self, key: &str) -> Option<String> {
        self.config().get(key)?.as_str().map(str::to_owned)
    }

    pub fn close_action(&self) -> CloseAction {
        match self.config_str("close_action").as_deref() {
            Some("minimize") => CloseAction::Minimize,
            Some("exit") => CloseAction::Exit,
            _ => CloseAction::Ask,
        }
    }

    pub fn set_close_action(&self, action: CloseAction) -> Result<()> {
        let value = match action {
            CloseAction::Ask => None,
            CloseAction::Minimize => Some("minimize".into()),
            CloseAction::Exit => Some("exit".into()),
        };
        self.set_config("close_action", value)
    }

    pub fn theme(&self) -> ThemeMode {
        match self.config_str("v3_theme").as_deref() {
            Some("light") => ThemeMode::Light,
            Some("dark") => ThemeMode::Dark,
            _ => ThemeMode::System,
        }
    }

    pub fn set_theme(&self, mode: ThemeMode) -> Result<()> {
        let value = match mode {
            ThemeMode::System => None,
            ThemeMode::Light => Some("light".into()),
            ThemeMode::Dark => Some("dark".into()),
        };
        self.set_config("v3_theme", value)
    }

    pub fn last_adapter(&self) -> Option<String> {
        self.config_str("v3_adapter")
    }

    pub fn set_last_adapter(&self, guid: &str) -> Result<()> {
        self.set_config("v3_adapter", Some(guid.into()))
    }

    pub fn window(&self) -> Option<WindowRect> {
        let config = self.config();
        let values: Vec<i64> =
            config.get("v3_bounds")?.as_array()?.iter().filter_map(Value::as_i64).collect();
        let [x, y, width, height] = values[..] else { return None };
        Some(WindowRect {
            x: x.try_into().ok()?,
            y: y.try_into().ok()?,
            width: width.try_into().ok()?,
            height: height.try_into().ok()?,
        })
    }

    pub fn set_window(&self, r: WindowRect) -> Result<()> {
        self.set_config("v3_bounds", Some(serde_json::json!([r.x, r.y, r.width, r.height])))
    }

    fn history(&self) -> Vec<Value> {
        fs::read(self.path("history.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn push_history(&self, entry: HistoryEntry) -> Result<()> {
        let mut items = self.history();
        items.insert(0, entry.to_json());
        items.truncate(HISTORY_MAX);
        self.write_json("history.json", &items)
    }

    /// 이 어댑터에서 가장 최근에 바꾸기 직전의 설정.
    pub fn undo_target(&self, adapter: &str) -> Option<Ipv4Config> {
        let items = self.history();
        items.iter().find(|e| is_undoable(e, adapter)).and_then(|e| config_from_json(&e["before"]))
    }

    /// 되돌리기가 성공한 뒤에만 부른다. 실패하면 기록이 남아 다시 시도할 수 있다.
    pub fn drop_undo_target(&self, adapter: &str) -> Result<()> {
        let mut items = self.history();
        if let Some(index) = items.iter().position(|e| is_undoable(e, adapter)) {
            items.remove(index);
            self.write_json("history.json", &items)?;
        }
        Ok(())
    }

    pub fn log_error(
        &self,
        operation: &str,
        error: &AppError,
        context: &[(&str, String)],
    ) -> String {
        let mut lines = vec![format!("시각: {}", timestamp()), format!("작업: {operation}")];
        lines.extend(
            context.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k}: {v}")),
        );
        lines.push(format!("원본 오류: {}", error.detail));
        let detail = lines.join("\n");
        self.append_log(
            "error.log",
            &format!("---\n[{operation} 실패] {}\n{detail}", error.summary()),
            ERROR_LOG_LINES,
        );
        detail
    }

    pub fn log_timing(&self, operation: &str, engine: &str, millis: u128, note: &str) {
        let line =
            format!("{}  {operation:<10}  {engine:<10}  {millis:>6} ms  {note}", timestamp());
        self.append_log("timing.log", line.trim_end(), TIMING_LOG_LINES);
    }

    fn append_log(&self, name: &str, block: &str, keep: usize) {
        let path = self.path(name);
        let old = fs::read(&path).unwrap_or_default();
        let old = String::from_utf8_lossy(&old);
        let mut lines: Vec<&str> = old.lines().chain(block.lines()).collect();
        if lines.len() > keep {
            lines.drain(..lines.len() - keep);
        }
        let _ = write_atomic(&path, (lines.join("\n") + "\n").as_bytes());
    }

    fn write_json<T: Serialize + ?Sized>(&self, name: &str, value: &T) -> Result<()> {
        let mut out = Vec::new();
        let format = serde_json::ser::PrettyFormatter::with_indent(b"    ");
        value
            .serialize(&mut serde_json::Serializer::with_formatter(&mut out, format))
            .map_err(io::Error::from)
            .and_then(|()| write_atomic(&self.path(name), &out))
            .map_err(|e| AppError::new(ErrorKind::Storage, format!("{name}: {e}")))
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".v3tmp");
    let tmp = PathBuf::from(tmp);
    let mut file = fs::File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_data()?;
    drop(file);
    fs::rename(&tmp, path)
}

pub struct HistoryEntry {
    pub action: &'static str,
    pub adapter: String,
    pub preset_name: Option<String>,
    pub before: Option<Ipv4Config>,
    pub after: Ipv4Config,
}

impl HistoryEntry {
    fn to_json(&self) -> Value {
        let mut map = Map::new();
        map.insert("action".into(), self.action.into());
        map.insert("adapter".into(), self.adapter.clone().into());
        if let Some(name) = &self.preset_name {
            map.insert("preset_name".into(), name.clone().into());
        }
        map.insert("before".into(), self.before.as_ref().map_or(Value::Null, config_to_json));
        map.insert("after".into(), config_to_json(&self.after));
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        map.insert("ts".into(), now.as_secs_f64().into());
        Value::Object(map)
    }
}

fn is_undoable(entry: &Value, adapter: &str) -> bool {
    entry["adapter"].as_str() == Some(adapter) && entry["before"].is_object()
}

fn config_to_json(config: &Ipv4Config) -> Value {
    let text = |ip: Option<std::net::Ipv4Addr>| ip.map(|v| v.to_string()).unwrap_or_default();
    serde_json::json!({
        "ip": text(config.ip),
        "subnet": mask_of(config.prefix).to_string(),
        "gateway": text(config.gateway),
        "dns": config.dns.iter().map(|d| d.to_string()).collect::<Vec<_>>(),
        "is_dhcp": config.dhcp,
        "is_apipa": config.is_self_assigned(),
    })
}

fn config_from_json(value: &Value) -> Option<Ipv4Config> {
    let ip = |key: &str| value[key].as_str().and_then(|s| s.trim().parse().ok());
    value.is_object().then(|| Ipv4Config {
        ip: ip("ip"),
        prefix: value["subnet"].as_str().and_then(parse_subnet).unwrap_or(24),
        gateway: ip("gateway"),
        dns: value["dns"]
            .as_array()
            .map(|list| list.iter().filter_map(|d| d.as_str()?.parse().ok()).collect())
            .unwrap_or_default(),
        dhcp: value["is_dhcp"].as_bool().unwrap_or(false),
    })
}

#[cfg(windows)]
fn timestamp() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

#[cfg(not(windows))]
fn timestamp() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    format!("@{}", now.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn store() -> Store {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ipc-store-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Store::at(dir)
    }

    fn config(ip: &str, dhcp: bool) -> Ipv4Config {
        Ipv4Config {
            ip: ip.parse().ok(),
            prefix: 24,
            gateway: "10.0.0.1".parse().ok(),
            dns: vec!["1.1.1.1".parse().unwrap()],
            dhcp,
        }
    }

    fn entry(adapter: &str, before: Option<Ipv4Config>) -> HistoryEntry {
        HistoryEntry {
            action: "static",
            adapter: adapter.into(),
            preset_name: None,
            before,
            after: config("10.0.0.9", false),
        }
    }

    #[test]
    fn first_run_creates_twelve_presets() {
        let s = store();
        assert_eq!(s.load_presets(), default_presets());
        assert!(s.path("preset.json").exists());
    }

    #[test]
    fn reads_presets_written_by_v2() {
        let s = store();
        let item = r#"{"name": " 현장 A ", "ip_addr": "10.1.1.5", "subnet": "255.0.0.0", "gateway": "", "dns": ""}"#;
        fs::write(s.path("preset.json"), format!("[{}]", [item; 12].join(","))).unwrap();
        let list = s.load_presets();
        assert_eq!((list.len(), list[0].name.as_str()), (12, "현장 A"));
    }

    #[test]
    fn broken_presets_fall_back_to_backup_and_keep_the_original() {
        let s = store();
        let mut list = default_presets();
        list[0].name = "백업본".into();
        s.save_presets(&list).unwrap();
        s.save_presets(&list).unwrap();
        fs::write(s.path("preset.json"), "{ broken").unwrap();
        assert_eq!(s.load_presets()[0].name, "백업본");
        assert_eq!(fs::read_to_string(s.path("preset.json.broken")).unwrap(), "{ broken");
        assert_eq!(s.load_presets()[0].name, "백업본");
    }

    #[test]
    fn config_changes_preserve_keys_owned_by_v2() {
        let s = store();
        fs::write(
            s.path("config.json"),
            r#"{"theme": "darkly", "window_geometry": "480x600+1+2"}"#,
        )
        .unwrap();
        s.set_theme(ThemeMode::Dark).unwrap();
        s.set_close_action(CloseAction::Minimize).unwrap();
        s.set_close_action(CloseAction::Ask).unwrap();
        let rect = WindowRect { x: -5, y: 7, width: 800, height: 600 };
        s.set_window(rect).unwrap();
        assert_eq!(s.config()["theme"], "darkly");
        assert_eq!(s.config()["window_geometry"], "480x600+1+2");
        assert!(!s.config().contains_key("close_action"));
        assert_eq!((s.theme(), s.window()), (ThemeMode::Dark, Some(rect)));
    }

    #[test]
    fn undo_walks_back_per_adapter() {
        let s = store();
        s.push_history(entry("A", Some(config("10.0.0.1", true)))).unwrap();
        s.push_history(entry("B", Some(config("10.0.0.2", false)))).unwrap();
        s.push_history(entry("A", Some(config("10.0.0.3", false)))).unwrap();
        s.push_history(entry("A", None)).unwrap();
        assert_eq!(s.undo_target("A"), Some(config("10.0.0.3", false)));
        assert_eq!(s.undo_target("A"), Some(config("10.0.0.3", false)));
        s.drop_undo_target("A").unwrap();
        assert_eq!(s.undo_target("A"), Some(config("10.0.0.1", true)));
        s.drop_undo_target("A").unwrap();
        assert_eq!(s.undo_target("A"), None);
        assert_eq!(s.undo_target("B"), Some(config("10.0.0.2", false)));
    }

    #[test]
    fn history_and_logs_are_bounded() {
        let s = store();
        for _ in 0..60 {
            s.push_history(entry("A", None)).unwrap();
            s.log_error("적용", &AppError::new(ErrorKind::Other, "x"), &[("IP", "1".into())]);
        }
        assert_eq!(s.history().len(), HISTORY_MAX);
        assert_eq!(
            fs::read_to_string(s.path("error.log")).unwrap().lines().count(),
            ERROR_LOG_LINES
        );
    }
}
