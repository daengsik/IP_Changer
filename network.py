import base64
import ipaddress
import json
import subprocess
import threading
from dataclasses import dataclass, field, asdict
from typing import Optional


class PowerShellSession:
    _SENTINEL = "<<<PS_SESSION_DONE_A7F2>>>"

    def __init__(self):
        self._proc = subprocess.Popen(
            ["powershell", "-NoProfile", "-NonInteractive", "-Command", "-"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
        self._lock = threading.Lock()
        # stderr 파이프 누적 블록 방지용 드레인 스레드
        threading.Thread(target=self._drain_stderr, daemon=True).start()
        # 한글 어댑터명 깨짐 방지를 위해 UTF-8 입출력 인코딩을 선행 설정
        self._send_raw(
            "[Console]::InputEncoding  = [System.Text.Encoding]::UTF8\n"
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8\n"
            "$OutputEncoding           = [System.Text.Encoding]::UTF8\n"
            "$ErrorActionPreference    = 'Continue'\n"
            f"Write-Output '{self._SENTINEL}'\n"
        )
        self._collect_until_sentinel()

    def _drain_stderr(self):
        try:
            for _ in self._proc.stderr:
                pass
        except Exception:
            pass

    def _send_raw(self, text: str):
        self._proc.stdin.write(text.encode("utf-8"))
        self._proc.stdin.flush()

    def _collect_until_sentinel(self) -> str:
        lines: list[str] = []
        while True:
            raw = self._proc.stdout.readline()
            if not raw:
                raise RuntimeError("PowerShell 세션이 예기치 않게 종료되었습니다.")
            line = raw.decode("utf-8", errors="replace").rstrip("\r\n")
            if line == self._SENTINEL:
                break
            lines.append(line)
        return "\n".join(lines)

    def run(self, command: str) -> str:
        with self._lock:
            if self._proc.poll() is not None:
                raise RuntimeError("PowerShell 세션이 종료되었습니다.")
            self._send_raw(f"{command}\nWrite-Output '{self._SENTINEL}'\n")
            return self._collect_until_sentinel()

    def close(self):
        try:
            self._proc.stdin.close()
            self._proc.wait(timeout=3)
        except Exception:
            self._proc.kill()


_session: Optional["PowerShellSession"] = None
_session_lock = threading.Lock()


def _get_session() -> PowerShellSession:
    global _session
    if _session is None:
        with _session_lock:
            if _session is None:
                _session = PowerShellSession()
    return _session


def _run_ps(command: str) -> str:
    global _session
    try:
        return _get_session().run(command)
    except RuntimeError:
        with _session_lock:
            _session = None
        return _get_session().run(command)


def warmup_session_async() -> None:
    threading.Thread(target=_get_session, daemon=True).start()


def close_session() -> None:
    global _session
    with _session_lock:
        if _session is not None:
            _session.close()
            _session = None


def _ps_str(s: str) -> str:
    return s.replace("'", "''")


def _ps_b64_str(s: str) -> str:
    # Base64 인코딩으로 한글/공백 어댑터명의 stdin 인코딩 손실 방지
    b64 = base64.b64encode(s.encode("utf-8")).decode("ascii")
    return f"([System.Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{b64}')))"


def prefix_to_subnet(prefix_length: int) -> str:
    if not (0 <= prefix_length <= 32):
        return "255.255.255.0"
    mask = (0xFFFFFFFF << (32 - prefix_length)) & 0xFFFFFFFF
    return ".".join(str((mask >> (8 * i)) & 0xFF) for i in reversed(range(4)))


def subnet_to_prefix(subnet: str) -> int:
    try:
        parts = [int(x) for x in subnet.strip().split(".")]
        if len(parts) != 4 or any(not (0 <= p <= 255) for p in parts):
            return 24
        mask_int = (parts[0] << 24) | (parts[1] << 16) | (parts[2] << 8) | parts[3]
        return bin(mask_int).count("1")
    except (ValueError, TypeError):
        return 24


def is_valid_ip(value: str) -> bool:
    try:
        ipaddress.IPv4Address(value.strip())
        return True
    except (ValueError, ipaddress.AddressValueError):
        return False


def is_valid_subnet(value: str) -> bool:
    if not is_valid_ip(value):
        return False
    parts = [int(x) for x in value.split(".")]
    mask_int = (parts[0] << 24) | (parts[1] << 16) | (parts[2] << 8) | parts[3]
    inverted = (~mask_int) & 0xFFFFFFFF
    return (inverted & (inverted + 1)) == 0


COMMON_SUBNETS: tuple[str, ...] = (
    "255.255.255.0",
    "255.255.0.0",
    "255.0.0.0",
    "255.255.255.128",
    "255.255.255.192",
)

_STATUS_LABELS: dict[str, str] = {
    "up": "연결됨",
    "disconnected": "연결 끊김",
    "disabled": "비활성",
}


def is_same_subnet(ip: str, gw: str, subnet: str) -> bool:
    try:
        prefix = subnet_to_prefix(subnet)
        net = ipaddress.IPv4Network(f"{ip}/{prefix}", strict=False)
        return ipaddress.IPv4Address(gw) in net
    except (ValueError, ipaddress.AddressValueError):
        return False


def validate_ipv4_config(
    ip: str,
    subnet: str,
    gateway: str = "",
    dns_list: Optional[list[str]] = None,
) -> tuple[Optional[str], Optional[str]]:
    ip = (ip or "").strip()
    subnet = (subnet or "").strip()
    gateway = (gateway or "").strip()

    if not ip or not subnet:
        return "IP 주소와 서브넷 마스크는 필수입니다.", None

    try:
        addr = ipaddress.IPv4Address(ip)
    except (ValueError, ipaddress.AddressValueError):
        return "IP 주소 형식이 올바르지 않습니다. (예: 192.168.1.100)", None

    if addr.is_loopback:
        return "루프백 주소(127.x.x.x)는 어댑터 IP로 설정할 수 없습니다.", None
    if addr.is_unspecified:
        return "0.0.0.0은 유효한 호스트 IP가 아닙니다.", None
    if addr.is_multicast:
        return "멀티캐스트 주소(224.0.0.0~239.255.255.255)는 설정할 수 없습니다.", None
    if addr.is_link_local:
        return "자가 할당 주소(169.254.x.x)는 정적 IP로 설정할 수 없습니다.", None

    if not is_valid_subnet(subnet):
        return "서브넷 마스크가 올바르지 않습니다. (예: 255.255.255.0)", None
    prefix = subnet_to_prefix(subnet)
    if prefix == 0 or prefix == 32:
        return "서브넷 마스크가 올바르지 않습니다. (예: 255.255.255.0)", None

    net = ipaddress.IPv4Network(f"{addr}/{prefix}", strict=False)
    if prefix < 31:
        if addr == net.network_address:
            return f"{ip}은(는) 네트워크 주소이므로 호스트 IP로 사용할 수 없습니다.", None
        if addr == net.broadcast_address:
            return f"{ip}은(는) 브로드캐스트 주소이므로 호스트 IP로 사용할 수 없습니다.", None

    gw_addr: Optional[ipaddress.IPv4Address] = None
    if gateway:
        try:
            gw_addr = ipaddress.IPv4Address(gateway)
        except (ValueError, ipaddress.AddressValueError):
            return "기본 게이트웨이 IP 형식이 올바르지 않습니다.", None
        if gw_addr == addr:
            return "기본 게이트웨이는 IP 주소와 같을 수 없습니다.", None
        if gw_addr.is_loopback or gw_addr.is_unspecified or gw_addr.is_multicast:
            return "기본 게이트웨이에 사용할 수 없는 특수 IP 주소입니다.", None

    for raw_dns in dns_list or []:
        d = (raw_dns or "").strip()
        if not d:
            continue
        try:
            dns_addr = ipaddress.IPv4Address(d)
        except (ValueError, ipaddress.AddressValueError):
            return f"DNS 주소 형식이 올바르지 않습니다: {d}", None
        if dns_addr.is_unspecified or dns_addr.is_multicast:
            return f"DNS로 사용할 수 없는 특수 IP 주소입니다: {d}", None

    if gw_addr is not None and gw_addr not in net:
        return None, "기본 게이트웨이가 IP/서브넷과 다른 네트워크 대역에 있습니다.\n그래도 적용하시겠습니까?"

    return None, None


@dataclass
class AdapterInfo:
    name: str
    description: str = ""
    status: str = "Unknown"
    mac_address: str = ""
    link_speed: str = ""
    ip: str = ""

    @property
    def display_label(self) -> str:
        if self.description and self.description != self.name:
            return f"{self.name}  —  {self.description}"
        return self.name

    @property
    def status_label(self) -> str:
        key = self.status.strip().lower()
        return _STATUS_LABELS.get(key, self.status or "알 수 없음")

    @property
    def combo_label(self) -> str:
        if self.ip:
            return f"[{self.status_label}] {self.name} ({self.ip})"
        return f"[{self.status_label}] {self.name}"


@dataclass
class IPConfig:
    ip: str = ""
    subnet: str = "255.255.255.0"
    gateway: str = ""
    dns: list[str] = field(default_factory=list)
    is_dhcp: bool = False
    is_apipa: bool = False

    @property
    def primary_dns(self) -> str:
        return self.dns[0] if self.dns else ""

    @property
    def secondary_dns(self) -> str:
        return self.dns[1] if len(self.dns) > 1 else ""


@dataclass
class AdapterDetail:
    info: AdapterInfo
    config: Optional[IPConfig] = None


def _format_link_speed(raw: object) -> str:
    if raw is None or raw == "":
        return ""
    return str(raw)


def _parse_detail(raw: dict) -> AdapterDetail:
    status = str(raw.get("Status") or "Unknown").strip()
    ip_val = "" if status.lower() == "disabled" else str(raw.get("IP") or "").strip()
    info = AdapterInfo(
        name=str(raw.get("Name") or ""),
        description=str(raw.get("Description") or ""),
        status=status,
        mac_address=str(raw.get("MacAddress") or "").upper(),
        link_speed=_format_link_speed(raw.get("LinkSpeed")),
        ip=ip_val,
    )
    if info.status.lower() == "disabled":
        return AdapterDetail(info=info, config=None)

    dns_raw = raw.get("DNS") or []
    if isinstance(dns_raw, str):
        dns_raw = [dns_raw] if dns_raw else []
    try:
        prefix = int(raw.get("PrefixLength") or 24)
    except (TypeError, ValueError):
        prefix = 24

    config = IPConfig(
        ip=ip_val,
        subnet=prefix_to_subnet(prefix),
        gateway=str(raw.get("Gateway") or ""),
        dns=[str(d) for d in dns_raw if d],
        is_dhcp=bool(raw.get("DHCP", False)),
        is_apipa=bool(raw.get("IsApipa", False)),
    )
    return AdapterDetail(info=info, config=config)


def get_adapters() -> list[AdapterInfo]:
    ps_cmd = """
$adapters = @(Get-NetAdapter -ErrorAction SilentlyContinue | Where-Object { $_ })
$activeIps = @(Get-NetIPAddress -AddressFamily IPv4 -PolicyStore ActiveStore -ErrorAction SilentlyContinue)
$persistIps = @(Get-NetIPAddress -AddressFamily IPv4 -PolicyStore PersistentStore -ErrorAction SilentlyContinue)
$res = @($adapters | ForEach-Object {
    $a = $_
    $ip = ''
    if ($a.Status -ne 'Disabled' -and $null -ne $a.ifIndex) {
        $aIps = @($activeIps | Where-Object { $_.InterfaceIndex -eq $a.ifIndex })
        $picked = $aIps | Where-Object { $_.IPAddress -notlike '169.254.*' } | Select-Object -First 1
        if (-not $picked) {
            $picked = $persistIps | Where-Object { $_.InterfaceIndex -eq $a.ifIndex -and $_.IPAddress -notlike '169.254.*' } | Select-Object -First 1
        }
        if (-not $picked) {
            $picked = $aIps | Select-Object -First 1
        }
        if ($picked) { $ip = $picked.IPAddress }
    }
    [PSCustomObject]@{
        Name                 = $a.Name
        InterfaceDescription = $a.InterfaceDescription
        Status               = $a.Status
        MacAddress           = $a.MacAddress
        LinkSpeed            = $a.LinkSpeed
        IP                   = $ip
    }
})
if ($res.Count -gt 0) { $res | ConvertTo-Json -Compress } else { '[]' }
"""
    output = _run_ps(ps_cmd)
    if not output:
        return []
    try:
        data = json.loads(output)
        if isinstance(data, list):
            items = [it for it in data if isinstance(it, dict)]
        elif isinstance(data, dict):
            items = [data]
        else:
            return []
        result: list[AdapterInfo] = []
        for it in items:
            if not it.get("Name"):
                continue
            status = str(it.get("Status") or "Unknown").strip()
            ip_val = "" if status.lower() == "disabled" else str(it.get("IP") or "").strip()
            result.append(
                AdapterInfo(
                    name=str(it.get("Name") or ""),
                    description=str(it.get("InterfaceDescription") or ""),
                    status=status,
                    mac_address=str(it.get("MacAddress") or "").upper(),
                    link_speed=_format_link_speed(it.get("LinkSpeed")),
                    ip=ip_val,
                )
            )
        return result
    except (json.JSONDecodeError, KeyError, TypeError):
        return []


def get_adapter_detail(adapter_name: str) -> AdapterDetail:
    ps_cmd = f"""
$n     = {_ps_b64_str(adapter_name)}
$adpt  = Get-NetAdapter -Name $n -ErrorAction SilentlyContinue
$addrs = @(Get-NetIPAddress -InterfaceAlias $n -AddressFamily IPv4 -ErrorAction SilentlyContinue)
$addr  = $addrs | Where-Object {{ $_.IPAddress -notlike '169.254.*' }} | Select-Object -First 1
if (-not $addr) {{
    $pAddrs = @(Get-NetIPAddress -InterfaceAlias $n -AddressFamily IPv4 -PolicyStore PersistentStore -ErrorAction SilentlyContinue)
    $addr = $pAddrs | Where-Object {{ $_.IPAddress -notlike '169.254.*' }} | Select-Object -First 1
}}
if (-not $addr) {{ $addr = $addrs | Select-Object -First 1 }}
$isApipa = if ($addr) {{ $addr.IPAddress -like '169.254.*' }} else {{ $false }}
$gwObj = (Get-NetIPConfiguration -InterfaceAlias $n -ErrorAction SilentlyContinue).IPv4DefaultGateway | Select-Object -First 1
$gw = if ($gwObj) {{ $gwObj.NextHop }} else {{ '' }}
if (-not $gw) {{
    $pGw = Get-NetRoute -InterfaceAlias $n -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' -PolicyStore PersistentStore -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($pGw) {{ $gw = $pGw.NextHop }}
}}
$dns   = (Get-DnsClientServerAddress -InterfaceAlias $n -AddressFamily IPv4 -ErrorAction SilentlyContinue).ServerAddresses
$ipIf  = Get-NetIPInterface -InterfaceAlias $n -AddressFamily IPv4 -ErrorAction SilentlyContinue | Select-Object -First 1
$isDhcp = if ($ipIf) {{ $ipIf.Dhcp -eq 'Enabled' }} elseif ($addr) {{ $addr.PrefixOrigin -eq 'Dhcp' }} else {{ $false }}
[PSCustomObject]@{{
    Name         = if ($adpt) {{ $adpt.Name }}                          else {{ $n }}
    Description  = if ($adpt) {{ $adpt.InterfaceDescription }}          else {{ '' }}
    Status       = if ($adpt) {{ $adpt.Status }}                        else {{ 'Unknown' }}
    MacAddress   = if ($adpt) {{ $adpt.MacAddress }}                    else {{ '' }}
    LinkSpeed    = if ($adpt) {{ $adpt.LinkSpeed }}                     else {{ '' }}
    IP           = if ($addr) {{ $addr.IPAddress }}                     else {{ '' }}
    PrefixLength = if ($addr) {{ [int]$addr.PrefixLength }}             else {{ 24 }}
    Gateway      = $gw
    DNS          = if ($dns)  {{ @($dns) }}                             else {{ @() }}
    DHCP         = $isDhcp
    IsApipa      = $isApipa
}} | ConvertTo-Json -Compress
"""
    output = _run_ps(ps_cmd)
    if not output:
        return AdapterDetail(info=AdapterInfo(name=adapter_name))
    try:
        return _parse_detail(json.loads(output))
    except (json.JSONDecodeError, KeyError, ValueError):
        return AdapterDetail(info=AdapterInfo(name=adapter_name))


def find_local_ip_conflicts(ip: str, exclude_adapter: str = "") -> list[str]:
    cmd = f"""
$ip = '{_ps_str(ip)}'
$ex = {_ps_b64_str(exclude_adapter)}
$exIdx = $null
if ($ex) {{
    $a = Get-NetAdapter -Name $ex -ErrorAction SilentlyContinue
    if ($a) {{ $exIdx = $a.ifIndex }}
}}
$names = @()
foreach ($store in @('ActiveStore', 'PersistentStore')) {{
    $hits = @(Get-NetIPAddress -AddressFamily IPv4 -IPAddress $ip -PolicyStore $store -ErrorAction SilentlyContinue)
    foreach ($h in $hits) {{
        if ($null -ne $exIdx -and $h.InterfaceIndex -eq $exIdx) {{ continue }}
        if ($ex -and $h.InterfaceAlias -eq $ex) {{ continue }}
        $label = if ($h.InterfaceAlias) {{ $h.InterfaceAlias }} else {{ "ifIndex:$($h.InterfaceIndex)" }}
        if ($names -notcontains $label) {{ $names += $label }}
    }}
}}
if ($names.Count -gt 0) {{ @($names) | ConvertTo-Json -Compress }} else {{ '[]' }}
"""
    output = _run_ps(cmd).strip()
    if not output:
        return []
    try:
        data = json.loads(output)
        if isinstance(data, str):
            return [data] if data else []
        return [str(x) for x in data if x]
    except (json.JSONDecodeError, TypeError):
        return []


def enable_adapter(adapter_name: str) -> tuple[bool, str]:
    cmd = f"""
$n = {_ps_b64_str(adapter_name)}
try {{
    Enable-NetAdapter -Name $n -Confirm:$false -ErrorAction Stop
    Write-Output 'OK'
}} catch {{
    $m = ($_.Exception.Message -replace '\\r?\\n', ' ').Trim()
    Write-Output ('ERR: ' + $m)
}}
"""
    out = _run_ps(cmd).strip().splitlines()
    last = out[-1] if out else ""
    return (last == "OK"), ("" if last == "OK" else last.removeprefix("ERR: "))


def disable_adapter(adapter_name: str) -> tuple[bool, str]:
    cmd = f"""
$n = {_ps_b64_str(adapter_name)}
try {{
    Disable-NetAdapter -Name $n -Confirm:$false -ErrorAction Stop
    Write-Output 'OK'
}} catch {{
    $m = ($_.Exception.Message -replace '\\r?\\n', ' ').Trim()
    Write-Output ('ERR: ' + $m)
}}
"""
    out = _run_ps(cmd).strip().splitlines()
    last = out[-1] if out else ""
    return (last == "OK"), ("" if last == "OK" else last.removeprefix("ERR: "))


def apply_static_ipv4(
    adapter_name: str,
    ip: str,
    subnet: str,
    gateway: str,
    dns_list: list[str],
) -> tuple[bool, str]:
    prefix = subnet_to_prefix(subnet)
    dns_ps = ",".join(f"'{_ps_str(d)}'" for d in dns_list if d.strip())
    set_dns_block = (
        f"Set-DnsClientServerAddress -InterfaceIndex $ifIdx -ServerAddresses @({dns_ps}) -ErrorAction Stop"
        if dns_ps else ""
    )
    gw_block = (
        f"-DefaultGateway '{_ps_str(gateway)}' "
        if gateway.strip() else ""
    )
    # 다른 인터페이스의 ActiveStore/PersistentStore/레지스트리에 남은 중복 IP를 선제 제거해 Instance already exists 방지
    cmd = f"""
$n = {_ps_b64_str(adapter_name)}
$ip = '{_ps_str(ip)}'
try {{
    $adpt = Get-NetAdapter -Name $n -ErrorAction Stop
    if ($adpt.Status -eq 'Disabled') {{
        Enable-NetAdapter -Name $n -Confirm:$false -ErrorAction Stop
        Start-Sleep -Milliseconds 250
        $adpt = Get-NetAdapter -Name $n -ErrorAction Stop
    }}
    $ifIdx = $adpt.ifIndex
    $targetGuid = $adpt.InterfaceGuid
    $moved = @()
    foreach ($store in @('ActiveStore', 'PersistentStore')) {{
        $dups = @(Get-NetIPAddress -AddressFamily IPv4 -IPAddress $ip -PolicyStore $store -ErrorAction SilentlyContinue | Where-Object {{ $_.InterfaceIndex -ne $ifIdx }})
        foreach ($d in $dups) {{
            if ($d.InterfaceAlias -and ($moved -notcontains $d.InterfaceAlias)) {{
                $moved += $d.InterfaceAlias
            }}
            Remove-NetIPAddress -InterfaceIndex $d.InterfaceIndex -IPAddress $ip -AddressFamily IPv4 -PolicyStore $store -Confirm:$false -ErrorAction SilentlyContinue
        }}
    }}
    $regBase = 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces'
    if (Test-Path $regBase) {{
        Get-ChildItem $regBase -ErrorAction SilentlyContinue | ForEach-Object {{
            if ($_.PSChildName -ine $targetGuid) {{
                $p = Get-ItemProperty -Path $_.PSPath -ErrorAction SilentlyContinue
                if ($p -and $p.EnableDHCP -eq 0 -and $p.IPAddress) {{
                    $ips = @($p.IPAddress)
                    if ($ips -contains $ip) {{
                        $masks = @($p.SubnetMask)
                        $restIps = @()
                        $restMasks = @()
                        for ($i = 0; $i -lt $ips.Count; $i++) {{
                            if ($ips[$i] -ne $ip) {{
                                $restIps += $ips[$i]
                                if ($i -lt $masks.Count) {{ $restMasks += $masks[$i] }}
                            }}
                        }}
                        if ($restIps.Count -eq 0) {{
                            Set-ItemProperty -Path $_.PSPath -Name EnableDHCP -Value 1 -ErrorAction SilentlyContinue
                            Set-ItemProperty -Path $_.PSPath -Name IPAddress -Value ([string[]]@()) -ErrorAction SilentlyContinue
                            Set-ItemProperty -Path $_.PSPath -Name SubnetMask -Value ([string[]]@()) -ErrorAction SilentlyContinue
                            Set-ItemProperty -Path $_.PSPath -Name DefaultGateway -Value ([string[]]@()) -ErrorAction SilentlyContinue
                        }} else {{
                            Set-ItemProperty -Path $_.PSPath -Name IPAddress -Value ([string[]]$restIps) -ErrorAction SilentlyContinue
                            if ($restMasks.Count -eq $restIps.Count) {{
                                Set-ItemProperty -Path $_.PSPath -Name SubnetMask -Value ([string[]]$restMasks) -ErrorAction SilentlyContinue
                            }}
                        }}
                        if ($moved.Count -eq 0) {{ $moved += '미연결 어댑터' }}
                    }}
                }}
            }}
        }}
    }}
    Set-NetIPInterface -InterfaceIndex $ifIdx -AddressFamily IPv4 -Dhcp Disabled -ErrorAction SilentlyContinue
    Set-NetIPInterface -InterfaceIndex $ifIdx -AddressFamily IPv4 -Dhcp Disabled -PolicyStore PersistentStore -ErrorAction SilentlyContinue
    if ($adpt.Status -ne 'Up' -and $targetGuid -and (Test-Path "$regBase\\$targetGuid")) {{
        Set-ItemProperty -Path "$regBase\\$targetGuid" -Name EnableDHCP -Value 0 -ErrorAction SilentlyContinue
    }}
    foreach ($store in @('ActiveStore', 'PersistentStore')) {{
        Remove-NetIPAddress -InterfaceIndex $ifIdx -AddressFamily IPv4 -PolicyStore $store -Confirm:$false -ErrorAction SilentlyContinue
        Remove-NetRoute -InterfaceIndex $ifIdx -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' -PolicyStore $store -Confirm:$false -ErrorAction SilentlyContinue
    }}
    if ($moved.Count -gt 0) {{ Start-Sleep -Milliseconds 150 }}
    New-NetIPAddress -InterfaceIndex $ifIdx -AddressFamily IPv4 -IPAddress $ip -PrefixLength {prefix} {gw_block}-ErrorAction Stop | Out-Null
    {set_dns_block}
    if ($moved.Count -gt 0) {{
        Write-Output ('OK_MOVED: ' + ($moved -join ', '))
    }} else {{
        Write-Output 'OK'
    }}
}} catch {{
    $m = ($_.Exception.Message -replace '\\r?\\n', ' ').Trim()
    Write-Output ('ERR: ' + $m)
}}
"""
    out = _run_ps(cmd).strip().splitlines()
    last = out[-1] if out else ""
    if last == "OK":
        return True, ""
    if last.startswith("OK_MOVED: "):
        return True, f"중복 IP 해제됨 ({last.removeprefix('OK_MOVED: ')})"
    return False, last.removeprefix("ERR: ") or "알 수 없는 오류"


def apply_dhcp(adapter_name: str) -> tuple[bool, str]:
    # 정적 IP/라우트를 ActiveStore/PersistentStore에서 먼저 제거해야 Set-NetIPInterface -Dhcp Enabled가 충돌하지 않음
    cmd = f"""
$n = {_ps_b64_str(adapter_name)}
try {{
    Enable-NetAdapter -Name $n -Confirm:$false -ErrorAction SilentlyContinue
    $adpt = Get-NetAdapter -Name $n -ErrorAction Stop
    $ifIdx = $adpt.ifIndex
    foreach ($store in @('ActiveStore', 'PersistentStore')) {{
        Remove-NetIPAddress -InterfaceIndex $ifIdx -AddressFamily IPv4 -PolicyStore $store -Confirm:$false -ErrorAction SilentlyContinue
        Remove-NetRoute -InterfaceIndex $ifIdx -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' -PolicyStore $store -Confirm:$false -ErrorAction SilentlyContinue
    }}
    Set-NetIPInterface -InterfaceIndex $ifIdx -AddressFamily IPv4 -Dhcp Enabled -ErrorAction Stop
    Set-DnsClientServerAddress -InterfaceIndex $ifIdx -ResetServerAddresses -ErrorAction SilentlyContinue
    Restart-NetAdapter -Name $n -Confirm:$false -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 800
    Write-Output 'OK'
}} catch {{
    $m = ($_.Exception.Message -replace '\\r?\\n', ' ').Trim()
    Write-Output ('ERR: ' + $m)
}}
"""
    out = _run_ps(cmd).strip().splitlines()
    last = out[-1] if out else ""
    if last == "OK":
        return True, ""
    return False, last.removeprefix("ERR: ") or "알 수 없는 오류"


def is_ip_in_use(ip: str, timeout_ms: int = 500) -> bool:
    # PowerShell 5.1의 Test-Connection은 -TimeoutSeconds 미지원이므로 .NET Ping 사용
    ms = max(100, int(timeout_ms))
    cmd = f"""
$p = New-Object System.Net.NetworkInformation.Ping
try {{
    $r = $p.Send('{_ps_str(ip)}', {ms})
    if ($r.Status -eq 'Success') {{ 'YES' }} else {{ 'NO' }}
}} catch {{
    'NO'
}} finally {{
    $p.Dispose()
}}
"""
    out = _run_ps(cmd).strip().splitlines()
    return any(line.strip() == "YES" for line in out)


def ipconfig_to_dict(cfg: Optional[IPConfig]) -> Optional[dict]:
    return asdict(cfg) if cfg else None


def ipconfig_from_dict(data: Optional[dict]) -> Optional[IPConfig]:
    if not data:
        return None
    return IPConfig(
        ip=data.get("ip", ""),
        subnet=data.get("subnet", "255.255.255.0"),
        gateway=data.get("gateway", ""),
        dns=list(data.get("dns") or []),
        is_dhcp=bool(data.get("is_dhcp", False)),
    )
