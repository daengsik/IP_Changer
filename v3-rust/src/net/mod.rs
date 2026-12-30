use std::net::Ipv4Addr;
use std::time::Duration;

use crate::diagnose::Result;
use crate::model::{Adapter, StaticPlan};

pub mod netsh;
#[cfg(any(not(windows), test))]
pub mod sim;
#[cfg(windows)]
mod windows;

/// 설정을 실제로 바꾼 도구. 폴백이 얼마나 자주 도는지 timing.log에서 확인하는 데 쓴다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Native,
    PowerShell,
}

impl Engine {
    pub fn label(self) -> &'static str {
        match self {
            Engine::Native => "native",
            Engine::PowerShell => "powershell",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Applied {
    pub engine: Engine,
    /// 같은 IP를 쥐고 있어서 해제한 다른 어댑터 이름.
    pub released: Vec<String>,
    /// 폴백했다면 그 이유.
    pub note: String,
}

pub trait Net: Send {
    fn snapshot(&self) -> Result<Vec<Adapter>>;
    fn apply_static(&self, target: &Adapter, plan: &StaticPlan) -> Result<Applied>;
    fn apply_dhcp(&self, target: &Adapter) -> Result<Applied>;
    fn set_enabled(&self, target: &Adapter, enabled: bool) -> Result<Applied>;
    /// 시간이 오래 걸릴 수 있어 바로 반환하고 뒤에서 진행한다.
    fn renew_lease(&self, target: &Adapter);
    fn answers_ping(&self, source: Ipv4Addr, ip: Ipv4Addr, timeout: Duration) -> bool;
    /// 어댑터나 주소가 바뀔 때마다 `notify`를 부른다.
    fn watch(&mut self, notify: Box<dyn Fn() + Send + Sync>);
}

pub fn system() -> Box<dyn Net> {
    #[cfg(windows)]
    return Box::new(windows::WindowsNet::new());
    #[cfg(not(windows))]
    return Box::new(sim::SimNet::demo());
}
