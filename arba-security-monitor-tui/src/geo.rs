//! IP → 위치. 이미 받아 둔 DB-IP Lite 파일만 보며 외부 서비스에 묻지 않는다.

use crate::win::region;
use maxminddb::{Mmap, Reader, geoip2};
use std::{
    collections::HashMap,
    fs,
    net::IpAddr,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub country: String,
    pub city: Option<String>,
    pub org: Option<String>,
    pub lat: f32,
    pub lon: f32,
}

pub struct Geo {
    city: Reader<Mmap>,
    asn: Option<Reader<Mmap>>,
    places: HashMap<IpAddr, Option<Place>>,
}

impl Geo {
    /// 실행 파일에서 위로 올라가며 `data/geo` 를 찾는다. 이 폴더에 없으면
    /// 옆에 있는 arba-network-monitor 가 받아 둔 것을 읽기만 한다.
    pub fn find() -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        exe.ancestors()
            .skip(1)
            .flat_map(|d| [d.join("data/geo"), d.join("arba-network-monitor/data/geo")])
            .find_map(|d| Self::open(&d))
    }

    fn open(dir: &Path) -> Option<Self> {
        Some(Self {
            city: open_latest(dir, "city")?,
            asn: open_latest(dir, "asn"),
            places: HashMap::new(),
        })
    }

    pub fn lookup(&mut self, ip: IpAddr) -> Option<Place> {
        if let Some(p) = self.places.get(&ip) {
            return p.clone();
        }
        if self.places.len() > 20_000 {
            self.places.clear();
        }
        let place = self.read(ip);
        self.places.insert(ip, place.clone());
        place
    }

    fn read(&self, ip: IpAddr) -> Option<Place> {
        let city = self.city.lookup(ip).ok()?.decode::<geoip2::City>().ok()??;
        let code = city.country.iso_code.unwrap_or_default();
        let org = self.asn.as_ref().and_then(|r| {
            let asn = r.lookup(ip).ok()?.decode::<geoip2::Asn>().ok()??;
            asn.autonomous_system_organization.map(str::to_owned)
        });
        Some(Place {
            country: region::country_name(code).unwrap_or_else(|| code.to_owned()),
            // DB-IP 는 "Seoul (Gangnam-gu)" 처럼 동네를 괄호로 붙인다. 도시까지만 쓴다.
            city: city.city.names.english.map(|n| n.split(" (").next().unwrap_or(n).to_owned()),
            org,
            lat: city.location.latitude? as f32,
            lon: city.location.longitude? as f32,
        })
    }
}

fn open_latest(dir: &Path, kind: &str) -> Option<Reader<Mmap>> {
    let prefix = format!("dbip-{kind}-lite-");
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with(&prefix) && name.ends_with(".mmdb")
        })
        .collect();
    files.sort();
    // SAFETY: 열린 DB 파일을 고치는 프로그램이 없다. 새 달치는 다른 이름으로 받는다.
    files.iter().rev().find_map(|p| unsafe { Reader::open_mmap(p) }.ok())
}
