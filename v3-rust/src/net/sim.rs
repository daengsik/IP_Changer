//! Windows가 아닌 곳에서 화면과 작업 흐름을 돌려 보기 위한 가짜 네트워크.

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{Applied, Engine, Net};
use crate::diagnose::{AppError, ErrorKind, Result};
use crate::model::{Adapter, DnsPlan, Ipv4Config, LinkState, StaticPlan};

#[derive(Clone)]
pub struct SimNet {
    pub adapters: Arc<Mutex<Vec<Adapter>>>,
    pub calls: Arc<Mutex<Vec<String>>>,
    pub lease: Arc<Mutex<Option<Ipv4Addr>>>,
    pub fail_next: Arc<Mutex<Option<AppError>>>,
    pub occupied: Arc<Mutex<Vec<Ipv4Addr>>>,
}

pub fn adapter(n: u32, name: &str, link: LinkState, ip: &str, dhcp: bool) -> Adapter {
    let ip: Option<Ipv4Addr> = ip.parse().ok();
    Adapter {
        guid: format!("{{SIM-{n}}}"),
        if_index: Some(n),
        name: name.into(),
        description: match n {
            1 => "Intel(R) Ethernet Controller I225-V",
            2 => "Realtek USB GbE Family Controller",
            3 => "Intel(R) Wi-Fi 6E AX211 160MHz",
            _ => "ASIX USB to Gigabit Ethernet Family Adapter",
        }
        .into(),
        link,
        speed_bps: if n == 1 { 2_500_000_000 } else { 1_000_000_000 },
        config: (link != LinkState::Disabled).then(|| Ipv4Config {
            ip,
            prefix: 24,
            gateway: ip.map(|ip| {
                let [a, b, c, _] = ip.octets();
                Ipv4Addr::new(a, b, c, 1)
            }),
            dns: vec![Ipv4Addr::new(168, 126, 63, 1), Ipv4Addr::new(8, 8, 8, 8)],
            dhcp,
        }),
    }
}

impl SimNet {
    pub fn with(adapters: Vec<Adapter>) -> Self {
        Self {
            adapters: Arc::new(Mutex::new(adapters)),
            calls: Arc::default(),
            lease: Arc::new(Mutex::new(Some(Ipv4Addr::new(192, 168, 0, 57)))),
            fail_next: Arc::default(),
            occupied: Arc::default(),
        }
    }

    pub fn demo() -> Self {
        Self::with(vec![
            adapter(1, "이더넷", LinkState::Up, "192.168.0.24", true),
            adapter(2, "이더넷 3", LinkState::Up, "192.168.1.100", false),
            adapter(3, "Wi-Fi", LinkState::Down, "", true),
            adapter(4, "이더넷 5", LinkState::Disabled, "", false),
        ])
    }

    fn edit(
        &self,
        target: &Adapter,
        call: String,
        f: impl FnOnce(&mut Adapter),
    ) -> Result<Applied> {
        self.calls.lock().unwrap().push(call);
        if let Some(error) = self.fail_next.lock().unwrap().take() {
            return Err(error);
        }
        let mut list = self.adapters.lock().unwrap();
        let found = list
            .iter_mut()
            .find(|a| a.guid == target.guid)
            .ok_or_else(|| AppError::new(ErrorKind::AdapterMissing, target.guid.clone()))?;
        f(found);
        Ok(Applied { engine: Engine::Native, released: vec![], note: String::new() })
    }
}

impl Net for SimNet {
    fn snapshot(&self) -> Result<Vec<Adapter>> {
        Ok(self.adapters.lock().unwrap().clone())
    }

    fn apply_static(&self, target: &Adapter, plan: &StaticPlan) -> Result<Applied> {
        self.edit(target, format!("static {}", plan.ip), |a| {
            let old = a.config.take();
            a.config = Some(Ipv4Config {
                ip: Some(plan.ip),
                prefix: plan.prefix,
                gateway: plan.gateway,
                dns: match &plan.dns {
                    DnsPlan::Keep => old.map(|c| c.dns).unwrap_or_default(),
                    DnsPlan::Replace(list) => list.clone(),
                },
                dhcp: false,
            });
        })
    }

    fn apply_dhcp(&self, target: &Adapter) -> Result<Applied> {
        let ip = *self.lease.lock().unwrap();
        self.edit(target, "dhcp".into(), |a| {
            a.config = Some(Ipv4Config { ip, prefix: 24, gateway: None, dns: vec![], dhcp: true });
        })
    }

    fn set_enabled(&self, target: &Adapter, enabled: bool) -> Result<Applied> {
        self.edit(target, format!("enabled {enabled}"), |a| {
            a.link = if enabled { LinkState::Up } else { LinkState::Disabled };
            a.config = enabled.then(|| Ipv4Config {
                ip: None,
                prefix: 24,
                gateway: None,
                dns: vec![],
                dhcp: true,
            });
        })
    }

    fn renew_lease(&self, _target: &Adapter) {
        self.calls.lock().unwrap().push("renew".into());
    }

    fn answers_ping(&self, _source: Ipv4Addr, ip: Ipv4Addr, _timeout: Duration) -> bool {
        self.calls.lock().unwrap().push(format!("ping {ip}"));
        self.occupied.lock().unwrap().contains(&ip)
    }

    fn watch(&mut self, _notify: Box<dyn Fn() + Send + Sync>) {}
}
