//! `netsh -f`에 넘길 스크립트를 만든다. 어댑터는 번호로 지정해 한글 이름 문제를 피한다.

use std::fmt::Write;
use std::net::Ipv4Addr;

use crate::model::{mask_of, DnsPlan, StaticPlan};

/// 레지스트리에 고정 IP가 남아 있는 어댑터 하나. 뽑아 둔 USB 어댑터도 여기에 포함된다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedAddress {
    pub guid: String,
    /// 지금 꽂혀 있을 때만 값이 있다.
    pub if_index: Option<u32>,
    pub addresses: Vec<String>,
    pub masks: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Release {
    /// 꽂혀 있는 어댑터의 유일한 IP라서 DHCP로 돌린다.
    LiveToDhcp {
        if_index: u32,
    },
    LiveDelete {
        if_index: u32,
    },
    /// 뽑혀 있는 어댑터는 netsh로 접근할 수 없어 레지스트리를 직접 고친다.
    GhostRewrite {
        guid: String,
        addresses: Vec<String>,
        masks: Vec<String>,
    },
}

pub fn plan_releases(
    ip: Ipv4Addr,
    target_guid: &str,
    saved: &[SavedAddress],
) -> Vec<(String, Release)> {
    let ip = ip.to_string();
    saved
        .iter()
        .filter(|s| !s.guid.eq_ignore_ascii_case(target_guid) && s.addresses.contains(&ip))
        .map(|s| {
            let release = match s.if_index {
                Some(if_index) if s.addresses.len() == 1 => Release::LiveToDhcp { if_index },
                Some(if_index) => Release::LiveDelete { if_index },
                None => {
                    let keep = |i: usize| s.addresses.get(i).is_some_and(|a| *a != ip);
                    let pick = |list: &[String]| {
                        (0..list.len()).filter(|&i| keep(i)).map(|i| list[i].clone()).collect()
                    };
                    Release::GhostRewrite {
                        guid: s.guid.clone(),
                        addresses: pick(&s.addresses),
                        masks: pick(&s.masks),
                    }
                }
            };
            (s.guid.clone(), release)
        })
        .collect()
}

pub fn static_script(if_index: u32, plan: &StaticPlan, releases: &[Release]) -> String {
    let mut out = String::new();
    for release in releases {
        match release {
            Release::LiveToDhcp { if_index } => {
                let _ = writeln!(out, "interface ipv4 set address name={if_index} source=dhcp");
            }
            Release::LiveDelete { if_index } => {
                let _ = writeln!(
                    out,
                    "interface ipv4 delete address name={if_index} address={}",
                    plan.ip
                );
            }
            Release::GhostRewrite { .. } => {}
        }
    }
    let gateway = plan.gateway.map_or("none".to_owned(), |gw| gw.to_string());
    let _ = writeln!(
        out,
        "interface ipv4 set address name={if_index} source=static address={} mask={} gateway={gateway}",
        plan.ip,
        mask_of(plan.prefix),
    );
    if let DnsPlan::Replace(servers) = &plan.dns {
        let first = servers.first().map_or("none".to_owned(), |d| d.to_string());
        let _ = writeln!(
            out,
            "interface ipv4 set dnsservers name={if_index} source=static address={first} register=primary validate=no"
        );
        for (i, server) in servers.iter().enumerate().skip(1) {
            let _ = writeln!(
                out,
                "interface ipv4 add dnsservers name={if_index} address={server} index={} validate=no",
                i + 1
            );
        }
    }
    out
}

pub fn dhcp_script(if_index: u32) -> String {
    format!(
        "interface ipv4 set address name={if_index} source=dhcp\n\
         interface ipv4 set dnsservers name={if_index} source=dhcp\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(dns: DnsPlan, gateway: Option<&str>) -> StaticPlan {
        StaticPlan {
            ip: "192.168.0.10".parse().unwrap(),
            prefix: 24,
            gateway: gateway.map(|g| g.parse().unwrap()),
            dns,
        }
    }

    fn saved(guid: &str, if_index: Option<u32>, addresses: &[&str]) -> SavedAddress {
        SavedAddress {
            guid: guid.into(),
            if_index,
            addresses: addresses.iter().map(|s| s.to_string()).collect(),
            masks: addresses.iter().map(|_| "255.255.255.0".to_string()).collect(),
        }
    }

    #[test]
    fn full_static_script() {
        let dns = DnsPlan::Replace(vec!["1.1.1.1".parse().unwrap(), "8.8.8.8".parse().unwrap()]);
        assert_eq!(
            static_script(12, &plan(dns, Some("192.168.0.1")), &[]),
            "interface ipv4 set address name=12 source=static address=192.168.0.10 mask=255.255.255.0 gateway=192.168.0.1\n\
             interface ipv4 set dnsservers name=12 source=static address=1.1.1.1 register=primary validate=no\n\
             interface ipv4 add dnsservers name=12 address=8.8.8.8 index=2 validate=no\n"
        );
    }

    #[test]
    fn preset_without_dns_leaves_dns_alone_but_cleared_form_removes_it() {
        assert!(!static_script(3, &plan(DnsPlan::Keep, None), &[]).contains("dns"));
        let cleared = static_script(3, &plan(DnsPlan::Replace(vec![]), None), &[]);
        assert!(cleared.contains("address=none"));
        assert!(cleared.contains("gateway=none"));
    }

    #[test]
    fn duplicates_are_released_before_the_address_is_set() {
        let found = plan_releases(
            "192.168.0.10".parse().unwrap(),
            "{ME}",
            &[
                saved("{me}", Some(12), &["192.168.0.10"]),
                saved("{ONLY}", Some(7), &["192.168.0.10"]),
                saved("{MANY}", Some(8), &["10.0.0.1", "192.168.0.10"]),
                saved("{GHOST}", None, &["10.0.0.1", "192.168.0.10", "10.0.0.2"]),
                saved("{OTHER}", Some(9), &["192.168.0.100"]),
            ],
        );
        let releases: Vec<Release> = found.into_iter().map(|(_, r)| r).collect();
        assert_eq!(
            releases,
            [
                Release::LiveToDhcp { if_index: 7 },
                Release::LiveDelete { if_index: 8 },
                Release::GhostRewrite {
                    guid: "{GHOST}".into(),
                    addresses: vec!["10.0.0.1".into(), "10.0.0.2".into()],
                    masks: vec!["255.255.255.0".into(); 2],
                },
            ]
        );
        let script = static_script(12, &plan(DnsPlan::Keep, None), &releases);
        let lines: Vec<&str> = script.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "interface ipv4 set address name=7 source=dhcp");
        assert_eq!(lines[1], "interface ipv4 delete address name=8 address=192.168.0.10");
        assert!(lines[2].contains("name=12 source=static"));
    }
}
