//! Windows 구현. 조회는 IP Helper API와 레지스트리로, 변경은 netsh 한 번으로 처리한다.
//! 바꾼 뒤에는 실제 설정을 다시 읽어 확인하고, 다르면 v2에서 검증된 PowerShell 절차로 넘어간다.

use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::Write;
use std::mem::{size_of, zeroed};
use std::net::Ipv4Addr;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows_registry::{Key, LOCAL_MACHINE};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Foundation::{GetLastError, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_OEMCP};
use windows_sys::Win32::NetworkManagement::IpHelper::*;
use windows_sys::Win32::NetworkManagement::Ndis::{IfOperStatusUp, NET_LUID_LH};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_UNSPEC, SOCKADDR_IN, SOCKET_ADDRESS};
use windows_sys::Win32::System::Registry::KEY_READ;
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::netsh::{dhcp_script, plan_releases, static_script, Release, SavedAddress};
use super::{Applied, Engine, Net};
use crate::diagnose::{AppError, ErrorKind, Result};
use crate::model::{parse_subnet, Adapter, DnsPlan, Ipv4Config, LinkState, StaticPlan};

const TCPIP_INTERFACES: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces";
const CONNECTIONS: &str =
    r"SYSTEM\CurrentControlSet\Control\Network\{4D36E972-E325-11CE-BFC1-08002BE10318}";
const NCF_HIDDEN: u32 = 0x8;
const DN_HAS_PROBLEM: u32 = 0x400;
const PROBLEM_DISABLED: u32 = 22;
const IF_TYPE_LOOPBACK: u32 = 24;
const IF_TYPE_TUNNEL: u32 = 131;

pub struct WindowsNet {
    system_dir: PathBuf,
}

impl WindowsNet {
    pub fn new() -> Self {
        let mut buf = [0u16; 260];
        let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        let system_dir = match len {
            1..=259 => PathBuf::from(String::from_utf16_lossy(&buf[..len])),
            _ => PathBuf::from(r"C:\Windows\System32"),
        };
        Self { system_dir }
    }

    fn netsh(&self, script: &str) -> Result<String> {
        let file = ScriptFile::create(&self.system_dir, script)?;
        let output = Command::new(self.system_dir.join("netsh.exe"))
            .arg("-f")
            .arg(&file.0)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| AppError::new(ErrorKind::Other, format!("netsh 실행 실패: {e}")))?;
        let out = decode_oem(&output.stdout);
        let err = decode_oem(&output.stderr);
        let parts: Vec<&str> =
            [out.trim(), err.trim()].into_iter().filter(|s| !s.is_empty()).collect();
        Ok(parts.join("\n"))
    }

    fn powershell(&self, body: &str) -> Result<Vec<String>> {
        let script = format!(
            "[Console]::OutputEncoding = [Text.Encoding]::UTF8\n\
             $ProgressPreference = 'SilentlyContinue'\n\
             try {{\n{body}\n    Write-Output 'OK'\n}} catch {{\n    \
             Write-Output ('ERR: ' + ($_.Exception.Message -replace '\\r?\\n', ' ').Trim())\n}}\n"
        );
        let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let output = Command::new(self.system_dir.join(r"WindowsPowerShell\v1.0\powershell.exe"))
            .args(["-NoProfile", "-NonInteractive", "-EncodedCommand"])
            .arg(base64(&utf16))
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| AppError::new(ErrorKind::Other, format!("PowerShell 실행 실패: {e}")))?;
        let text = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        let mut lines: Vec<String> =
            text.lines().map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).collect();
        match lines.pop() {
            Some(last) if last == "OK" => Ok(lines),
            Some(last) => {
                let mut detail = last.trim_start_matches("ERR: ").to_owned();
                if !stderr.is_empty() {
                    detail = format!("{detail} (stderr: {stderr})");
                }
                Err(AppError::from_tool_output(&detail))
            }
            None if !stderr.is_empty() => Err(AppError::from_tool_output(stderr)),
            None => Err(AppError::new(ErrorKind::Other, "PowerShell이 아무 결과도 남기지 않음")),
        }
    }

    /// 꺼져 있는 어댑터는 켠 다음, 번호를 받을 때까지 기다린다.
    fn ensure_index(&self, target: &Adapter) -> Result<u32> {
        if target.link == LinkState::Disabled {
            self.set_enabled(target, true)?;
        } else if let Some(index) = target.if_index {
            return Ok(index);
        } else {
            let live = live_interfaces()?;
            if let Some(entry) = live.get(&target.guid) {
                return entry.if_index.ok_or_else(|| {
                    AppError::new(ErrorKind::Other, "이 어댑터에 IPv4 프로토콜이 꺼져 있습니다.")
                });
            }
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(entry) = live_interfaces()?.get(&target.guid) {
                if let Some(index) = entry.if_index {
                    return Ok(index);
                }
                return Err(AppError::new(
                    ErrorKind::Other,
                    "이 어댑터에 IPv4 프로토콜이 꺼져 있습니다.",
                ));
            }
            if Instant::now() > deadline {
                return Err(AppError::new(
                    ErrorKind::Timeout,
                    "어댑터가 켜진 뒤 5초 안에 준비되지 않음",
                ));
            }
            sleep(Duration::from_millis(80));
        }
    }

    fn static_native(
        &self,
        target: &Adapter,
        index: u32,
        plan: &StaticPlan,
        released: &mut Vec<String>,
    ) -> Result<()> {
        let live = live_interfaces()?;
        for (guid, other) in live.iter().filter(|(guid, _)| **guid != target.guid) {
            if other.addresses.iter().any(|a| a.ip == plan.ip) {
                delete_live_address(other.luid, plan.ip);
                released.push(connection_name(guid).unwrap_or_else(|| other.name.clone()));
            }
        }
        let mut releases = vec![];
        for (guid, release) in plan_releases(plan.ip, &target.guid, &saved_addresses(&live)) {
            if let Release::GhostRewrite { guid, addresses, masks } = &release {
                rewrite_ghost(guid, addresses, masks)?;
            }
            let name = connection_name(&guid).unwrap_or_else(|| "분리된 어댑터".into());
            if !released.contains(&name) {
                released.push(name);
            }
            releases.push(release);
        }
        let output = self.netsh(&static_script(index, plan, &releases))?;
        confirm(&output, || static_mismatch(&target.guid, plan))
    }

    fn static_powershell(&self, target: &Adapter, plan: &StaticPlan) -> Result<Vec<String>> {
        let guid = target.guid.replace('\'', "''");
        let gateway = plan.gateway.map(|gw| format!("-DefaultGateway '{gw}'")).unwrap_or_default();
        let dns = match &plan.dns {
            DnsPlan::Keep => String::new(),
            DnsPlan::Replace(list) if list.is_empty() => {
                "Set-DnsClientServerAddress -InterfaceIndex $ifIdx -ResetServerAddresses -ErrorAction Stop".into()
            }
            DnsPlan::Replace(list) => format!(
                "Set-DnsClientServerAddress -InterfaceIndex $ifIdx -ServerAddresses @({}) -ErrorAction Stop",
                list.iter().map(|d| format!("'{d}'")).collect::<Vec<_>>().join(",")
            ),
        };
        let script = include_str!("static_fallback.ps1")
            .replace("__GUID__", &guid)
            .replace("__IP__", &plan.ip.to_string())
            .replace("__PREFIX__", &plan.prefix.to_string())
            .replace("__GATEWAY__", &gateway)
            .replace("__DNS__", &dns);
        let lines = self.powershell(&script)?;
        Ok(lines.iter().filter_map(|l| l.strip_prefix("MOVED: ")).map(str::to_owned).collect())
    }

    fn with_fallback(
        &self,
        native: impl FnOnce() -> Result<Vec<String>>,
        fallback: impl FnOnce() -> Result<Vec<String>>,
    ) -> Result<Applied> {
        match native() {
            Ok(released) => Ok(Applied { engine: Engine::Native, released, note: String::new() }),
            Err(error) if error.kind == ErrorKind::AccessDenied => Err(error),
            Err(first) => match fallback() {
                Ok(released) => {
                    Ok(Applied { engine: Engine::PowerShell, released, note: first.detail })
                }
                Err(second) => Err(AppError::new(
                    second.kind,
                    format!("{} / 1차 시도: {}", second.detail, first.detail),
                )),
            },
        }
    }
}

impl Net for WindowsNet {
    fn snapshot(&self) -> Result<Vec<Adapter>> {
        let live = live_interfaces()?;
        let mut adapters: Vec<Adapter> = present_devices()
            .into_iter()
            .filter(|device| {
                if let Some(entry) = live.get(&device.guid) {
                    if entry.if_type == IF_TYPE_LOOPBACK || entry.if_type == IF_TYPE_TUNNEL {
                        return false;
                    }
                } else if device.has_other_problem {
                    return false;
                }
                true
            })
            .map(|device| {
                build_adapter(device.guid, Some((device.description, device.disabled)), &live)
            })
            .collect();
        if adapters.is_empty() {
            adapters = live
                .iter()
                .filter(|(_, l)| l.if_type != IF_TYPE_LOOPBACK && l.if_type != IF_TYPE_TUNNEL)
                .map(|(guid, _)| build_adapter(guid.clone(), None, &live))
                .collect();
        }
        adapters.sort_by(|a, b| {
            (
                a.link == LinkState::Disabled,
                a.link != LinkState::Up,
                is_virtual_description(&a.description),
                &a.name,
            )
                .cmp(&(
                    b.link == LinkState::Disabled,
                    b.link != LinkState::Up,
                    is_virtual_description(&b.description),
                    &b.name,
                ))
        });
        Ok(adapters)
    }

    fn apply_static(&self, target: &Adapter, plan: &StaticPlan) -> Result<Applied> {
        let index = self.ensure_index(target)?;
        let mut pre_released = Vec::new();
        match self.static_native(target, index, plan, &mut pre_released) {
            Ok(()) => {
                Ok(Applied { engine: Engine::Native, released: pre_released, note: String::new() })
            }
            Err(error) if error.kind == ErrorKind::AccessDenied => Err(error),
            Err(first) => match self.static_powershell(target, plan) {
                Ok(mut released) => {
                    for name in pre_released {
                        if !released.contains(&name) {
                            released.push(name);
                        }
                    }
                    Ok(Applied { engine: Engine::PowerShell, released, note: first.detail })
                }
                Err(second) => Err(AppError::new(
                    second.kind,
                    format!("{} / 1차 시도: {}", second.detail, first.detail),
                )),
            },
        }
    }

    fn apply_dhcp(&self, target: &Adapter) -> Result<Applied> {
        let index = self.ensure_index(target)?;
        let guid = target.guid.replace('\'', "''");
        self.with_fallback(
            || {
                let output = self.netsh(&dhcp_script(index))?;
                confirm(&output, || dhcp_mismatch(&target.guid))?;
                Ok(vec![])
            },
            || {
                self.powershell(&include_str!("dhcp_fallback.ps1").replace("__GUID__", &guid))
                    .map(|_| vec![])
            },
        )
    }

    fn set_enabled(&self, target: &Adapter, enabled: bool) -> Result<Applied> {
        let guid = target.guid.replace('\'', "''");
        self.with_fallback(
            || change_device_state(&target.guid, enabled).map(|()| vec![]),
            || {
                let verb = if enabled { "Enable" } else { "Disable" };
                self.powershell(&format!(
                    "$a = Get-NetAdapter -ErrorAction Stop | Where-Object {{ $_.InterfaceGuid -eq '{guid}' }}\n\
                     if (-not $a) {{ throw 'No MSFT_NetAdapter objects found' }}\n\
                     $a | {verb}-NetAdapter -Confirm:$false -ErrorAction Stop",
                ))
                .map(|_| vec![])
            },
        )
    }

    fn renew_lease(&self, target: &Adapter) {
        let Some(index) = target.if_index else { return };
        // IpRenewAddress는 서버가 응답할 때까지 수십 초를 붙잡을 수 있다.
        std::thread::spawn(move || unsafe {
            let mut size = 0;
            GetInterfaceInfo(null_mut(), &mut size);
            if size == 0 {
                return;
            }
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let info = buf.as_mut_ptr().cast::<IP_INTERFACE_INFO>();
            if GetInterfaceInfo(info, &mut size) != 0 {
                return;
            }
            let first = (&raw const (*info).Adapter).cast::<IP_ADAPTER_INDEX_MAP>();
            for i in 0..(*info).NumAdapters.max(0) as usize {
                let map = first.add(i);
                if (*map).Index == index {
                    IpRenewAddress(map);
                }
            }
        });
    }

    fn answers_ping(&self, source: Ipv4Addr, ip: Ipv4Addr, timeout: Duration) -> bool {
        unsafe {
            let handle = IcmpCreateFile();
            if handle == INVALID_HANDLE_VALUE {
                return false;
            }
            let payload = [0u8; 8];
            let mut reply = [0u64; 32];
            let count = IcmpSendEcho2Ex(
                handle,
                null_mut(),
                None,
                null(),
                u32::from_ne_bytes(source.octets()),
                u32::from_ne_bytes(ip.octets()),
                payload.as_ptr().cast(),
                payload.len() as u16,
                null(),
                reply.as_mut_ptr().cast(),
                size_of::<[u64; 32]>() as u32,
                timeout.as_millis() as u32,
            );
            IcmpCloseHandle(handle);
            // 응답이 왔더라도 '도달할 수 없음'일 수 있으므로 상태와 보낸 주소까지 확인한다.
            let echo = &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>();
            count > 0 && echo.Status == 0 && echo.Address == u32::from_ne_bytes(ip.octets())
        }
    }

    fn watch(&mut self, notify: Box<dyn Fn() + Send + Sync>) {
        type Notify = Box<dyn Fn() + Send + Sync>;
        // 알림은 프로세스가 끝날 때까지 필요하므로 해제하지 않는다.
        let context = Box::into_raw(Box::new(notify)) as *const c_void;

        unsafe extern "system" fn on_interface(
            context: *const c_void,
            _row: *const MIB_IPINTERFACE_ROW,
            _kind: MIB_NOTIFICATION_TYPE,
        ) {
            (*context.cast::<Notify>())();
        }
        unsafe extern "system" fn on_address(
            context: *const c_void,
            _row: *const MIB_UNICASTIPADDRESS_ROW,
            _kind: MIB_NOTIFICATION_TYPE,
        ) {
            (*context.cast::<Notify>())();
        }
        let mut handle: HANDLE = null_mut();
        unsafe {
            NotifyIpInterfaceChange(AF_INET, Some(on_interface), context, false, &mut handle);
            NotifyUnicastIpAddressChange(AF_INET, Some(on_address), context, false, &mut handle);
        }
    }
}

/// 관리자 권한으로 실행할 명령이 담기므로 일반 사용자가 고칠 수 없는 Windows\Temp에 새로 만든다.
struct ScriptFile(PathBuf);

impl ScriptFile {
    fn create(system_dir: &Path, script: &str) -> Result<Self> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = system_dir.parent().unwrap_or(system_dir).join("Temp");
        let path = dir.join(format!("ipchanger-{}-{stamp}.txt", std::process::id()));
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut file| file.write_all(script.replace('\n', "\r\n").as_bytes()))
            .map_err(|e| {
                AppError::new(ErrorKind::Other, format!("임시 명령 파일 생성 실패: {e}"))
            })?;
        Ok(Self(path))
    }
}

impl Drop for ScriptFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// netsh는 실패해도 종료 코드로 알려 주지 않을 때가 있어 결과 설정을 직접 읽어 판정한다.
fn confirm(output: &str, mismatch: impl Fn() -> Option<String>) -> Result<()> {
    let deadline = Instant::now() + Duration::from_millis(900);
    while let Some(reason) = mismatch() {
        if Instant::now() > deadline {
            let mut error = AppError::from_tool_output(output);
            error.detail =
                format!("{reason} / netsh: {}", output.replace(['\r', '\n'], " ").trim());
            return Err(error);
        }
        sleep(Duration::from_millis(30));
    }
    Ok(())
}

fn static_mismatch(guid: &str, plan: &StaticPlan) -> Option<String> {
    let Some(saved) = SavedConfig::read(guid) else {
        return Some("레지스트리에 어댑터 설정이 없음".into());
    };
    if saved.dhcp {
        return Some("DHCP가 아직 켜져 있음".into());
    }
    if saved.ip != Some(plan.ip) || saved.prefix != plan.prefix {
        return Some(format!("저장된 IP가 다름 ({:?}/{})", saved.ip, saved.prefix));
    }
    let live = match live_interfaces() {
        Ok(map) => map,
        Err(error) => return Some(format!("어댑터 상태 재조회 실패 ({})", error.detail)),
    };
    let live = live.get(guid);
    if let Some(live) = live.filter(|l| l.up) {
        if !live.addresses.iter().any(|a| a.ip == plan.ip) {
            return Some("어댑터에 IP가 아직 올라오지 않음".into());
        }
    }
    let live_gw = live.and_then(|l| l.gateway);
    let gateway = live_gw.or(saved.gateway);
    match plan.gateway {
        Some(wanted) => {
            if gateway != Some(wanted) && saved.gateway != Some(wanted) {
                return Some(format!("게이트웨이가 다름 ({gateway:?})"));
            }
        }
        None => {
            if saved.gateway.is_some() || live.is_some_and(|l| l.up && l.gateway.is_some()) {
                return Some(format!("기존 게이트웨이가 남아 있음 ({gateway:?})"));
            }
        }
    }
    match &plan.dns {
        DnsPlan::Replace(wanted) if *wanted != saved.static_dns => {
            Some(format!("DNS가 다름 ({:?})", saved.static_dns))
        }
        _ => None,
    }
}

fn dhcp_mismatch(guid: &str) -> Option<String> {
    match SavedConfig::read(guid) {
        Some(saved) if !saved.dhcp => Some("DHCP가 켜지지 않음".into()),
        Some(saved) if !saved.static_dns.is_empty() => {
            Some(format!("정적 DNS가 남아 있음 ({:?})", saved.static_dns))
        }
        Some(_) => None,
        None => Some("레지스트리에 어댑터 설정이 없음".into()),
    }
}

struct LiveAddress {
    ip: Ipv4Addr,
    prefix: u8,
}

struct Live {
    luid: NET_LUID_LH,
    if_index: Option<u32>,
    if_type: u32,
    name: String,
    description: String,
    up: bool,
    speed_bps: u64,
    dhcp: bool,
    addresses: Vec<LiveAddress>,
    gateway: Option<Ipv4Addr>,
    dns: Vec<Ipv4Addr>,
}

/// 실패해도 뒤이은 netsh가 같은 주소를 다시 해제하고, 그래도 남으면 결과 확인에서 걸린다.
fn delete_live_address(luid: NET_LUID_LH, ip: Ipv4Addr) {
    unsafe {
        let mut row: MIB_UNICASTIPADDRESS_ROW = zeroed();
        InitializeUnicastIpAddressEntry(&mut row);
        row.InterfaceLuid = luid;
        row.Address.Ipv4.sin_family = AF_INET;
        row.Address.Ipv4.sin_addr.S_un.S_addr = u32::from_ne_bytes(ip.octets());
        DeleteUnicastIpAddressEntry(&row);
    }
}

fn live_interfaces() -> Result<HashMap<String, Live>> {
    const FLAGS: u32 = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
    let mut size: u32 = 32 * 1024;
    let mut buf: Vec<u64>;
    let mut attempts = 0;
    loop {
        buf = vec![0; (size as usize).div_ceil(8)];
        let code = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC as u32,
                FLAGS,
                null(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        attempts += 1;
        match code {
            0 => break,
            // 크기를 물어본 사이에 어댑터가 늘어날 수 있어 몇 번 다시 묻는다.
            111 if attempts < 5 => size += 4096,
            232 => return Ok(HashMap::new()),
            code => return Err(AppError::from_win32("GetAdaptersAddresses", code)),
        }
    }

    let mut map = HashMap::new();
    let mut next = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    unsafe {
        while let Some(a) = next.as_ref() {
            next = a.Next;
            let mut live = Live {
                luid: a.Luid,
                if_index: (a.Anonymous1.Anonymous.IfIndex != 0)
                    .then_some(a.Anonymous1.Anonymous.IfIndex),
                if_type: a.IfType,
                name: wide(a.FriendlyName),
                description: wide(a.Description),
                up: a.OperStatus == IfOperStatusUp,
                speed_bps: a.TransmitLinkSpeed,
                dhcp: a.Anonymous2.Flags & IP_ADAPTER_DHCP_ENABLED != 0,
                addresses: vec![],
                gateway: None,
                dns: vec![],
            };
            let mut unicast = a.FirstUnicastAddress;
            while let Some(u) = unicast.as_ref() {
                unicast = u.Next;
                if let Some(ip) = ipv4(&u.Address) {
                    live.addresses.push(LiveAddress { ip, prefix: u.OnLinkPrefixLength });
                }
            }
            let mut gateway = a.FirstGatewayAddress;
            while let Some(g) = gateway.as_ref() {
                gateway = g.Next;
                live.gateway = live.gateway.or(ipv4(&g.Address));
            }
            let mut dns = a.FirstDnsServerAddress;
            while let Some(d) = dns.as_ref() {
                dns = d.Next;
                live.dns.extend(ipv4(&d.Address));
            }
            let guid =
                std::ffi::CStr::from_ptr(a.AdapterName.cast()).to_string_lossy().to_uppercase();
            map.insert(guid, live);
        }
    }
    Ok(map)
}

struct Device {
    guid: String,
    description: String,
    disabled: bool,
    has_other_problem: bool,
}

fn is_virtual_description(desc: &str) -> bool {
    let lower = desc.to_lowercase();
    [
        "hyper-v",
        "virtual",
        "vmware",
        "vbox",
        "wsl",
        "bluetooth",
        "tap-windows",
        "wireguard",
        "tailscale",
        "zerotier",
        "wintun",
        "nordlynx",
        "km-test",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// 네트워크 장치 목록을 훑는 핸들. 꺼진 어댑터는 IP Helper API에 나오지 않아 장치 관리자 쪽에서 찾는다.
struct DeviceList(HDEVINFO);

impl DeviceList {
    fn present() -> Option<Self> {
        let set =
            unsafe { SetupDiGetClassDevsW(&GUID_DEVCLASS_NET, null(), null_mut(), DIGCF_PRESENT) };
        (set != INVALID_HANDLE_VALUE as HDEVINFO).then_some(Self(set))
    }

    fn items(&self) -> impl Iterator<Item = (SP_DEVINFO_DATA, Key)> + '_ {
        (0..)
            .map_while(|i| unsafe {
                let mut data: SP_DEVINFO_DATA = zeroed();
                data.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
                (SetupDiEnumDeviceInfo(self.0, i, &mut data) != 0).then_some(data)
            })
            .filter_map(|data| unsafe {
                let key =
                    SetupDiOpenDevRegKey(self.0, &data, DICS_FLAG_GLOBAL, 0, DIREG_DRV, KEY_READ);
                (key != INVALID_HANDLE_VALUE).then(|| (data, Key::from_raw(key)))
            })
    }

    fn property(
        &self,
        data: &SP_DEVINFO_DATA,
        property: SETUP_DI_REGISTRY_PROPERTY,
    ) -> Option<String> {
        let mut buf = [0u16; 512];
        let ok = unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                self.0,
                data,
                property,
                null_mut(),
                buf.as_mut_ptr().cast(),
                (buf.len() * 2 - 2) as u32,
                null_mut(),
            )
        };
        let text = unsafe { wide(buf.as_ptr()) };
        (ok != 0 && !text.is_empty()).then_some(text)
    }
}

impl Drop for DeviceList {
    fn drop(&mut self) {
        unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

fn present_devices() -> Vec<Device> {
    let Some(list) = DeviceList::present() else { return vec![] };
    list.items()
        .filter(|(_, key)| key.get_u32("Characteristics").unwrap_or(0) & NCF_HIDDEN == 0)
        .filter_map(|(data, key)| {
            let (mut status, mut problem) = (0, 0);
            unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, data.DevInst, 0) };
            Some(Device {
                guid: key.get_string("NetCfgInstanceId").ok()?.to_uppercase(),
                description: list
                    .property(&data, SPDRP_FRIENDLYNAME)
                    .or_else(|| list.property(&data, SPDRP_DEVICEDESC))
                    .unwrap_or_default(),
                disabled: status & DN_HAS_PROBLEM != 0 && problem == PROBLEM_DISABLED,
                has_other_problem: status & DN_HAS_PROBLEM != 0 && problem != PROBLEM_DISABLED,
            })
        })
        .collect()
}

fn change_device_state(guid: &str, enable: bool) -> Result<()> {
    let list = DeviceList::present()
        .ok_or_else(|| AppError::from_win32("SetupDiGetClassDevs", unsafe { GetLastError() }))?;
    let data = list
        .items()
        .find(|(_, key)| {
            key.get_string("NetCfgInstanceId").is_ok_and(|id| id.eq_ignore_ascii_case(guid))
        })
        .map(|(data, _)| data)
        .ok_or_else(|| AppError::new(ErrorKind::AdapterMissing, format!("장치 없음: {guid}")))?;

    // 켤 때는 전역과 현재 프로필을 모두 켜야 한다. Microsoft devcon 예제와 같은 순서다.
    let (state, scopes): (_, &[_]) = if enable {
        (DICS_ENABLE, &[DICS_FLAG_GLOBAL, DICS_FLAG_CONFIGSPECIFIC])
    } else {
        (DICS_DISABLE, &[DICS_FLAG_CONFIGSPECIFIC])
    };
    let mut last_error = 0;
    let mut changed = false;
    for &scope in scopes {
        let params = SP_PROPCHANGE_PARAMS {
            ClassInstallHeader: SP_CLASSINSTALL_HEADER {
                cbSize: size_of::<SP_CLASSINSTALL_HEADER>() as u32,
                InstallFunction: DIF_PROPERTYCHANGE,
            },
            StateChange: state,
            Scope: scope,
            HwProfile: 0,
        };
        let ok = unsafe {
            SetupDiSetClassInstallParamsW(
                list.0,
                &data,
                &params.ClassInstallHeader,
                size_of::<SP_PROPCHANGE_PARAMS>() as u32,
            ) != 0
                && SetupDiCallClassInstaller(DIF_PROPERTYCHANGE, list.0, &data) != 0
        };
        if ok {
            changed = true;
        } else {
            last_error = unsafe { GetLastError() };
        }
    }
    if !changed {
        return Err(AppError::from_win32("DIF_PROPERTYCHANGE", last_error));
    }
    let (mut status, mut problem) = (0, 0);
    unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, data.DevInst, 0) };
    let disabled = status & DN_HAS_PROBLEM != 0 && problem == PROBLEM_DISABLED;
    if disabled == enable {
        return Err(AppError::new(ErrorKind::Other, "장치 상태가 바뀌지 않음"));
    }
    Ok(())
}

fn build_adapter(
    guid: String,
    device: Option<(String, bool)>,
    live: &HashMap<String, Live>,
) -> Adapter {
    let live = live.get(&guid);
    let (description, disabled) =
        device.unwrap_or_else(|| (live.map(|l| l.description.clone()).unwrap_or_default(), false));
    let link = match live {
        _ if disabled => LinkState::Disabled,
        Some(l) if l.up => LinkState::Up,
        _ => LinkState::Down,
    };
    let name = live
        .map(|l| l.name.clone())
        .filter(|n| !n.is_empty())
        .or_else(|| connection_name(&guid))
        .unwrap_or_else(|| description.clone());
    Adapter {
        if_index: live.and_then(|l| l.if_index),
        speed_bps: live.map_or(0, |l| l.speed_bps),
        config: (!disabled).then(|| merge_config(live, SavedConfig::read(&guid))),
        name,
        description,
        link,
        guid,
    }
}

/// 케이블이 빠지면 고정 IP가 어댑터에서 사라지므로, 레지스트리에 저장된 값으로 채운다.
fn merge_config(live: Option<&Live>, saved: Option<SavedConfig>) -> Ipv4Config {
    let dhcp = saved.as_ref().map(|s| s.dhcp).or(live.map(|l| l.dhcp)).unwrap_or(true);
    let addresses = live.map_or(&[][..], |l| &l.addresses);
    let saved = saved.filter(|s| !s.dhcp);
    let (ip, prefix) = addresses
        .iter()
        .find(|a| !a.ip.is_link_local())
        .map(|a| (Some(a.ip), a.prefix))
        .or_else(|| saved.as_ref().filter(|s| s.ip.is_some()).map(|s| (s.ip, s.prefix)))
        .or_else(|| addresses.first().map(|a| (Some(a.ip), a.prefix)))
        .unwrap_or((None, 24));
    let live_dns = live.map(|l| l.dns.clone()).unwrap_or_default();
    Ipv4Config {
        ip,
        prefix,
        gateway: live.and_then(|l| l.gateway).or(saved.as_ref().and_then(|s| s.gateway)),
        dns: if live_dns.is_empty() {
            saved.map(|s| s.static_dns).unwrap_or_default()
        } else {
            live_dns
        },
        dhcp,
    }
}

struct SavedConfig {
    dhcp: bool,
    ip: Option<Ipv4Addr>,
    prefix: u8,
    gateway: Option<Ipv4Addr>,
    static_dns: Vec<Ipv4Addr>,
}

impl SavedConfig {
    fn read(guid: &str) -> Option<Self> {
        let key = LOCAL_MACHINE.open(format!(r"{TCPIP_INTERFACES}\{guid}")).ok()?;
        let first = |name| {
            key.get_multi_string(name).ok().and_then(|v| v.into_iter().find(|s| !s.is_empty()))
        };
        Some(Self {
            dhcp: key.get_u32("EnableDHCP").unwrap_or(1) != 0,
            ip: first("IPAddress")
                .and_then(|s| s.parse().ok())
                .filter(|ip: &Ipv4Addr| !ip.is_unspecified()),
            prefix: first("SubnetMask").and_then(|s| parse_subnet(&s)).unwrap_or(24),
            gateway: first("DefaultGateway")
                .and_then(|s| s.parse().ok())
                .filter(|ip: &Ipv4Addr| !ip.is_unspecified()),
            static_dns: key
                .get_string("NameServer")
                .unwrap_or_default()
                .split([',', ' '])
                .filter_map(|s| s.parse().ok())
                .collect(),
        })
    }
}

fn saved_addresses(live: &HashMap<String, Live>) -> Vec<SavedAddress> {
    let Ok(root) = LOCAL_MACHINE.open(TCPIP_INTERFACES) else { return vec![] };
    let Ok(guids) = root.keys() else { return vec![] };
    guids
        .filter_map(|guid| {
            let key = root.open(&guid).ok()?;
            if key.get_u32("EnableDHCP").unwrap_or(1) != 0 {
                return None;
            }
            let list = |name| key.get_multi_string(name).unwrap_or_default();
            Some(SavedAddress {
                if_index: live.get(&guid.to_uppercase()).and_then(|l| l.if_index),
                addresses: list("IPAddress"),
                masks: list("SubnetMask"),
                guid: guid.to_uppercase(),
            })
        })
        .collect()
}

fn rewrite_ghost(guid: &str, addresses: &[String], masks: &[String]) -> Result<()> {
    fn refs(list: &[String]) -> Vec<&str> {
        list.iter().map(String::as_str).collect()
    }
    let write = || -> windows_registry::Result<()> {
        let key =
            LOCAL_MACHINE.options().read().write().open(format!(r"{TCPIP_INTERFACES}\{guid}"))?;
        if addresses.is_empty() {
            key.set_u32("EnableDHCP", 1)?;
            key.set_multi_string("DefaultGateway", &[])?;
        }
        key.set_multi_string("IPAddress", &refs(addresses))?;
        key.set_multi_string("SubnetMask", &refs(masks))
    };
    write().map_err(|e| AppError::from_win32("분리된 어댑터의 IP 정리", e.code().0 as u32 & 0xFFFF))
}

fn connection_name(guid: &str) -> Option<String> {
    LOCAL_MACHINE
        .open(format!(r"{CONNECTIONS}\{guid}\Connection"))
        .and_then(|key| key.get_string("Name"))
        .ok()
        .filter(|name| !name.is_empty())
}

unsafe fn ipv4(address: &SOCKET_ADDRESS) -> Option<Ipv4Addr> {
    let sockaddr = address.lpSockaddr.as_ref()?;
    (sockaddr.sa_family == AF_INET).then(|| {
        let v4 = &*address.lpSockaddr.cast::<SOCKADDR_IN>();
        Ipv4Addr::from(v4.sin_addr.S_un.S_addr.to_ne_bytes())
    })
}

unsafe fn wide(text: *const u16) -> String {
    if text.is_null() {
        return String::new();
    }
    let len = (0..).take_while(|&i| *text.add(i) != 0).count();
    String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
}

fn decode_oem(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let mut buf = vec![0u16; bytes.len()];
    let len = unsafe {
        MultiByteToWideChar(
            CP_OEMCP,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            buf.as_mut_ptr(),
            buf.len() as i32,
        )
    };
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                TABLE[(n >> (18 - 6 * i)) as usize & 63] as char
            } else {
                '='
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_padding() {
        assert_eq!(base64(b"a"), "YQ==");
        assert_eq!(base64(b"ab"), "YWI=");
        assert_eq!(base64(b"abc"), "YWJj");
    }

    /// 실제 어댑터의 설정을 바꾼다. 버려도 되는 가상 어댑터의 이름을 환경 변수로 줄 때만 실행한다.
    #[test]
    #[ignore = "IPCHANGER_TEST_ADAPTER에 지정한 어댑터의 설정을 바꾼다"]
    fn real_adapter_round_trip() {
        let name = std::env::var("IPCHANGER_TEST_ADAPTER").expect("시험할 어댑터 이름");
        let net = WindowsNet::new();
        let find = || {
            let all = net.snapshot().unwrap();
            all.iter()
                .find(|a| a.name == name)
                .unwrap_or_else(|| panic!("{name} 없음: {all:#?}"))
                .clone()
        };
        let native = |label: &str, run: &dyn Fn() -> Result<Applied>| {
            let started = Instant::now();
            let applied = run().unwrap_or_else(|e| panic!("{label}: {e:?}"));
            println!("{label}: {} ms {applied:?}", started.elapsed().as_millis());
            assert_eq!(applied.engine, Engine::Native, "{label}: {}", applied.note);
        };
        println!("시작: {:#?}", net.snapshot().unwrap());

        let plan = |last, dns| StaticPlan {
            ip: Ipv4Addr::new(10, 99, 88, last),
            prefix: 24,
            gateway: Some(Ipv4Addr::new(10, 99, 88, 1)),
            dns,
        };
        let dns = vec![Ipv4Addr::new(10, 99, 88, 1), Ipv4Addr::new(8, 8, 8, 8)];
        native("고정 IP", &|| {
            net.apply_static(&find(), &plan(10, DnsPlan::Replace(dns.clone())))
        });
        native("DNS 유지", &|| net.apply_static(&find(), &plan(11, DnsPlan::Keep)));
        let config = find().config.unwrap();
        assert_eq!(config.ip, Some(Ipv4Addr::new(10, 99, 88, 11)));
        assert_eq!((config.prefix, config.dhcp), (24, false));
        assert_eq!(config.gateway, Some(Ipv4Addr::new(10, 99, 88, 1)));
        assert_eq!(config.dns, dns);

        native("끄기", &|| net.set_enabled(&find(), false));
        assert_eq!(find().link, LinkState::Disabled);
        native("켜기", &|| net.set_enabled(&find(), true));
        assert_ne!(find().link, LinkState::Disabled);
        native("꺼진 뒤 고정 IP", &|| {
            net.set_enabled(&find(), false)?;
            net.apply_static(&find(), &plan(12, DnsPlan::Replace(dns.clone())))
        });

        native("DHCP", &|| net.apply_dhcp(&find()));
        assert!(find().config.unwrap().dhcp);
        assert!(SavedConfig::read(&find().guid).unwrap().static_dns.is_empty());

        let no_gw_plan = StaticPlan {
            ip: Ipv4Addr::new(10, 99, 88, 14),
            prefix: 24,
            gateway: None,
            dns: DnsPlan::Replace(vec![]),
        };
        native("게이트웨이 설정", &|| net.apply_static(&find(), &plan(14, DnsPlan::Keep)));
        assert_eq!(find().config.unwrap().gateway, Some(Ipv4Addr::new(10, 99, 88, 1)));
        native("게이트웨이 제거", &|| net.apply_static(&find(), &no_gw_plan));
        assert_eq!(find().config.unwrap().gateway, None);
        let _ = net.answers_ping(
            Ipv4Addr::new(10, 99, 88, 14),
            Ipv4Addr::new(10, 99, 88, 250),
            Duration::from_millis(150),
        );
        native("DHCP 복귀", &|| net.apply_dhcp(&find()));
        assert!(find().config.unwrap().dhcp);
        let other = std::env::var("IPCHANGER_TEST_OTHER").expect("같은 IP를 줄 다른 어댑터 이름");
        let other = || net.snapshot().unwrap().into_iter().find(|a| a.name == other).unwrap();
        for disabled in [false, true] {
            native("다른 어댑터에 고정 IP", &|| {
                net.apply_static(&other(), &plan(20, DnsPlan::Keep))
            });
            if disabled {
                native("다른 어댑터 끄기", &|| net.set_enabled(&other(), false));
            }
            native("겹치는 IP", &|| {
                let applied = net.apply_static(&find(), &plan(20, DnsPlan::Keep))?;
                assert_eq!(applied.released, [other().name]);
                Ok(applied)
            });
            native("겹침 정리 뒤 이동", &|| {
                net.apply_static(&find(), &plan(12, DnsPlan::Keep))
            });
            if disabled {
                native("다른 어댑터 켜기", &|| net.set_enabled(&other(), true));
            }
            sleep(Duration::from_secs(1));
            let ip = other().config.and_then(|c| c.ip);
            assert_ne!(ip, Some(plan(20, DnsPlan::Keep).ip), "꺼짐={disabled}");
        }

        net.static_powershell(&find(), &plan(13, DnsPlan::Keep)).expect("PowerShell 고정 IP");
        assert_eq!(static_mismatch(&find().guid, &plan(13, DnsPlan::Keep)), None);
    }
}
