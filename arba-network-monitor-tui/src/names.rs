//! 주소에 이름 붙이기. 앱들이 방금 물어본 DNS 결과를 Windows 캐시에서 읽을 뿐,
//! 새 DNS 질의는 내보내지 않는다. 최근 Windows 11 은 캐시 목록을 보여주지 않아서
//! 목록이 비어 있으면 널리 쓰이는 이름이 캐시에 있는지 하나씩 확인한다.

use crate::win::dns;
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

const COMMON: &str = include_str!("common_hosts.txt");

pub type Names = Arc<Mutex<HashMap<IpAddr, String>>>;

pub fn spawn() -> std::io::Result<Names> {
    let names = Names::default();
    let shared = names.clone();
    std::thread::Builder::new().name("names".into()).spawn(move || {
        loop {
            let found = scan();
            {
                let mut map = shared.lock().unwrap();
                if map.len() > 20_000 {
                    map.clear();
                }
                map.extend(found);
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    })?;
    Ok(names)
}

fn scan() -> Vec<(IpAddr, String)> {
    // 종류 1: A, 5: CNAME, 28: AAAA. 0 은 종류가 정해지지 않은 항목이다.
    let mut listed: Vec<String> = dns::cached_names()
        .into_iter()
        .filter(|(n, k)| matches!(k, 0 | 1 | 5 | 28) && !n.ends_with(".arpa"))
        .map(|(n, _)| n.trim_end_matches('.').to_lowercase())
        .collect();
    if listed.is_empty() {
        listed = COMMON.split_whitespace().map(str::to_owned).collect();
    }
    listed.sort();
    listed.dedup();
    listed
        .into_iter()
        .flat_map(|name| dns::lookup_cached(&name).into_iter().map(move |ip| (ip, name.clone())))
        .collect()
}
