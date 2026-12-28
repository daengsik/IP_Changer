use std::net::Ipv4Addr;

pub const COMMON_SUBNETS: [&str; 5] =
    ["255.255.255.0", "255.255.0.0", "255.0.0.0", "255.255.255.128", "255.255.255.192"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkState {
    Up,
    Down,
    Disabled,
}

impl LinkState {
    pub fn label(self) -> &'static str {
        match self {
            LinkState::Up => "연결됨",
            LinkState::Down => "연결 끊김",
            LinkState::Disabled => "사용 안 함",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ipv4Config {
    pub ip: Option<Ipv4Addr>,
    pub prefix: u8,
    pub gateway: Option<Ipv4Addr>,
    pub dns: Vec<Ipv4Addr>,
    pub dhcp: bool,
}

impl Ipv4Config {
    /// DHCP 서버가 응답하지 않아 Windows가 스스로 붙인 169.254.x.x 주소인지 여부.
    pub fn is_self_assigned(&self) -> bool {
        self.ip.is_some_and(|ip| ip.is_link_local())
    }

    pub fn usable_ip(&self) -> Option<Ipv4Addr> {
        self.ip.filter(|ip| !ip.is_link_local())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    /// `{XXXXXXXX-...}` 형식의 대문자 GUID. 이름이 바뀌어도 유지되는 유일한 식별자.
    pub guid: String,
    pub if_index: Option<u32>,
    pub name: String,
    pub description: String,
    pub link: LinkState,
    pub speed_bps: u64,
    pub config: Option<Ipv4Config>,
}

impl Adapter {
    pub fn speed_label(&self) -> Option<String> {
        if self.link != LinkState::Up || self.speed_bps == 0 || self.speed_bps == u64::MAX {
            return None;
        }
        let mbps = self.speed_bps as f64 / 1e6;
        Some(if mbps >= 1000.0 {
            format!("{} Gbps", trim_float(mbps / 1000.0))
        } else {
            format!("{} Mbps", trim_float(mbps))
        })
    }
}

fn trim_float(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map(str::to_owned).unwrap_or(text)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DnsPlan {
    /// 프리셋에 DNS가 비어 있으면 어댑터의 기존 DNS를 건드리지 않는다.
    Keep,
    Replace(Vec<Ipv4Addr>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticPlan {
    pub ip: Ipv4Addr,
    pub prefix: u8,
    pub gateway: Option<Ipv4Addr>,
    pub dns: DnsPlan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Ip,
    Subnet,
    Gateway,
    Dns1,
    Dns2,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldError {
    pub field: Field,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedForm {
    pub ip: Ipv4Addr,
    pub prefix: u8,
    pub gateway: Option<Ipv4Addr>,
    pub dns: Vec<Ipv4Addr>,
    pub gateway_outside_subnet: bool,
}

impl ParsedForm {
    pub fn plan(self, dns: DnsPlan) -> StaticPlan {
        StaticPlan { ip: self.ip, prefix: self.prefix, gateway: self.gateway, dns }
    }
}

pub fn mask_of(prefix: u8) -> Ipv4Addr {
    Ipv4Addr::from(u32::MAX.checked_shl(32 - u32::from(prefix.min(32))).unwrap_or(0))
}

/// `255.255.255.0`, `/24`, `24`를 모두 받아 프리픽스 길이로 바꾼다.
pub fn parse_subnet(text: &str) -> Option<u8> {
    let text = text.trim();
    let digits = text.strip_prefix('/').unwrap_or(text);
    if let Ok(prefix) = digits.parse::<u8>() {
        return (prefix <= 32).then_some(prefix);
    }
    let mask = u32::from(text.parse::<Ipv4Addr>().ok()?);
    (mask.leading_ones() + mask.trailing_zeros() == 32 || mask == u32::MAX)
        .then_some(mask.leading_ones() as u8)
}

pub fn same_subnet(a: Ipv4Addr, b: Ipv4Addr, prefix: u8) -> bool {
    let mask = u32::from(mask_of(prefix));
    u32::from(a) & mask == u32::from(b) & mask
}

pub fn parse_form(
    ip: &str,
    subnet: &str,
    gateway: &str,
    dns: [&str; 2],
) -> Result<ParsedForm, FieldError> {
    let fail = |field, message: String| Err(FieldError { field, message });
    let (ip_text, subnet) = (ip.trim(), subnet.trim());

    if ip_text.is_empty() {
        return fail(Field::Ip, "IP 주소를 입력하세요.".into());
    }
    let Ok(ip) = ip_text.parse::<Ipv4Addr>() else {
        return fail(Field::Ip, "IP 주소는 192.168.0.10 같은 형식으로 입력하세요.".into());
    };
    if ip.is_loopback() {
        return fail(Field::Ip, "127.x.x.x는 이 PC 자신을 가리키는 주소라 쓸 수 없습니다.".into());
    }
    if ip.octets()[0] == 0 {
        return fail(Field::Ip, "0으로 시작하는 주소는 쓸 수 없습니다.".into());
    }
    if ip.octets()[0] >= 224 {
        return fail(Field::Ip, "224.0.0.0 이상은 장비에 지정할 수 없는 주소입니다.".into());
    }
    if ip.is_link_local() {
        return fail(
            Field::Ip,
            "169.254.x.x는 자동 할당 전용이라 고정 IP로 쓸 수 없습니다.".into(),
        );
    }

    if subnet.is_empty() {
        return fail(Field::Subnet, "서브넷 마스크를 입력하세요.".into());
    }
    let prefix = match parse_subnet(subnet) {
        Some(prefix @ 1..=31) => prefix,
        _ => {
            return fail(
                Field::Subnet,
                "서브넷 마스크는 255.255.255.0 또는 /24처럼 입력하세요.".into(),
            )
        }
    };
    if prefix < 31 {
        let host = u32::from(ip) & !u32::from(mask_of(prefix));
        if host == 0 {
            return fail(Field::Ip, format!("네트워크 주소({ip})는 장비에 지정할 수 없습니다."));
        }
        if host == !u32::from(mask_of(prefix)) {
            return fail(
                Field::Ip,
                format!("브로드캐스트 주소({ip})는 장비에 지정할 수 없습니다."),
            );
        }
    }

    let gateway = match gateway.trim() {
        "" => None,
        text => match text.parse::<Ipv4Addr>() {
            Ok(gw) if gw == ip => {
                return fail(Field::Gateway, "게이트웨이가 IP 주소와 같습니다.".into())
            }
            Ok(gw) if gw.is_loopback() || gw.octets()[0] == 0 || gw.octets()[0] >= 224 => {
                return fail(Field::Gateway, "게이트웨이로 쓸 수 없는 주소입니다.".into())
            }
            Ok(gw) => Some(gw),
            Err(_) => {
                return fail(Field::Gateway, "게이트웨이 주소 형식이 올바르지 않습니다.".into())
            }
        },
    };

    let mut dns_list = Vec::new();
    for (field, text) in [(Field::Dns1, dns[0].trim()), (Field::Dns2, dns[1].trim())] {
        if text.is_empty() {
            continue;
        }
        match text.parse::<Ipv4Addr>() {
            Ok(addr) if addr.octets()[0] == 0 || addr.octets()[0] >= 224 => {
                return fail(field, "DNS로 쓸 수 없는 주소입니다.".into())
            }
            Ok(addr) if dns_list.contains(&addr) => {}
            Ok(addr) => dns_list.push(addr),
            Err(_) => return fail(field, "DNS 주소 형식이 올바르지 않습니다.".into()),
        }
    }

    Ok(ParsedForm {
        ip,
        prefix,
        gateway,
        dns: dns_list,
        gateway_outside_subnet: gateway.is_some_and(|gw| !same_subnet(ip, gw, prefix)),
    })
}

/// 주소 칸에 쓸 수 없는 글자를 걷어낸다. 쉼표는 한글 자판에서 흔한 오타라 마침표로 바꾼다.
pub fn clean_address_input(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '0'..='9' | '.' | '/' => Some(c),
            ',' | '。' => Some('.'),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(ip: &str, mask: &str, gw: &str) -> Result<ParsedForm, FieldError> {
        parse_form(ip, mask, gw, ["", ""])
    }

    #[test]
    fn subnet_accepts_mask_and_prefix_forms() {
        assert_eq!(parse_subnet("255.255.255.0"), Some(24));
        assert_eq!(parse_subnet("/24"), Some(24));
        assert_eq!(parse_subnet("16"), Some(16));
        assert_eq!(parse_subnet("255.255.255.255"), Some(32));
        assert_eq!(parse_subnet("0.0.0.0"), Some(0));
        for bad in ["255.0.255.0", "0.0.0.255", "33", "/", "", "255.255.255"] {
            assert_eq!(parse_subnet(bad), None, "{bad}");
        }
    }

    #[test]
    fn mask_round_trips_for_every_prefix() {
        for prefix in 0..=32 {
            assert_eq!(parse_subnet(&mask_of(prefix).to_string()), Some(prefix));
        }
    }

    #[test]
    fn unusable_host_addresses_are_rejected_on_the_ip_field() {
        for bad in [
            "",
            "abc",
            "1.2.3",
            "256.1.1.1",
            "127.0.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "169.254.1.1",
            "192.168.0.0",
            "192.168.0.255",
        ] {
            assert_eq!(form(bad, "255.255.255.0", "").unwrap_err().field, Field::Ip, "{bad}");
        }
    }

    #[test]
    fn network_and_broadcast_follow_the_actual_mask() {
        assert!(form("192.168.0.255", "/16", "").is_ok());
        assert!(form("10.0.0.0", "/31", "").is_ok());
        assert!(form("192.168.0.127", "/25", "").is_err());
    }

    #[test]
    fn bad_subnet_is_reported_on_the_subnet_field() {
        for bad in ["", "0.0.0.0", "/32", "255.0.255.0"] {
            assert_eq!(form("10.0.0.5", bad, "").unwrap_err().field, Field::Subnet, "{bad}");
        }
    }

    #[test]
    fn gateway_rules() {
        assert_eq!(form("10.0.0.5", "/24", "10.0.0.5").unwrap_err().field, Field::Gateway);
        assert_eq!(form("10.0.0.5", "/24", "x").unwrap_err().field, Field::Gateway);
        assert!(form("10.0.0.5", "/24", "10.0.1.1").unwrap().gateway_outside_subnet);
        assert!(!form("10.0.0.5", "/24", "10.0.0.1").unwrap().gateway_outside_subnet);
        assert!(!form("10.0.0.5", "/24", "").unwrap().gateway_outside_subnet);
    }

    #[test]
    fn dns_keeps_order_and_drops_duplicates() {
        let parsed = parse_form("10.0.0.5", "/24", "", ["1.1.1.1", "8.8.8.8"]).unwrap();
        assert_eq!(parsed.dns, [Ipv4Addr::new(1, 1, 1, 1), Ipv4Addr::new(8, 8, 8, 8)]);
        let parsed = parse_form("10.0.0.5", "/24", "", ["1.1.1.1", "1.1.1.1"]).unwrap();
        assert_eq!(parsed.dns.len(), 1);
        let err = parse_form("10.0.0.5", "/24", "", ["", "nope"]).unwrap_err();
        assert_eq!(err.field, Field::Dns2);
    }

    #[test]
    fn address_input_is_cleaned() {
        assert_eq!(clean_address_input(" 192,168.0.1ㅁ\n"), "192.168.0.1");
    }

    #[test]
    fn speed_is_readable() {
        let mut a = Adapter {
            guid: String::new(),
            if_index: None,
            name: String::new(),
            description: String::new(),
            link: LinkState::Up,
            speed_bps: 1_000_000_000,
            config: None,
        };
        assert_eq!(a.speed_label().as_deref(), Some("1 Gbps"));
        a.speed_bps = 2_500_000_000;
        assert_eq!(a.speed_label().as_deref(), Some("2.5 Gbps"));
        a.speed_bps = 100_000_000;
        assert_eq!(a.speed_label().as_deref(), Some("100 Mbps"));
        a.link = LinkState::Down;
        assert_eq!(a.speed_label(), None);
    }
}
