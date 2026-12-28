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

/// 이 PC 의 위치를 시간대로 짐작한다. (이름, 위도, 경도)
pub fn home() -> (&'static str, f32, f32) {
    let key = region::time_zone_key();
    let zone = ZONES.iter().find(|z| z.0 == key).unwrap_or(&ZONES[0]);
    (zone.1, zone.2, zone.3)
}

/// Windows 시간대 → 대표 도시. 한 나라에만 쓰이는 시간대 위주로 담았다.
const ZONES: &[(&str, &str, f32, f32)] = &[
    ("Korea Standard Time", "서울", 37.57, 126.98),
    ("North Korea Standard Time", "평양", 39.03, 125.75),
    ("Tokyo Standard Time", "도쿄", 35.68, 139.69),
    ("China Standard Time", "베이징", 39.90, 116.40),
    ("Taipei Standard Time", "타이베이", 25.03, 121.56),
    ("Singapore Standard Time", "싱가포르", 1.35, 103.82),
    ("SE Asia Standard Time", "방콕", 13.76, 100.50),
    ("India Standard Time", "뉴델리", 28.61, 77.21),
    ("Arabian Standard Time", "두바이", 25.20, 55.27),
    ("Israel Standard Time", "예루살렘", 31.77, 35.21),
    ("Turkey Standard Time", "이스탄불", 41.01, 28.98),
    ("Russian Standard Time", "모스크바", 55.76, 37.62),
    ("FLE Standard Time", "헬싱키", 60.17, 24.94),
    ("GTB Standard Time", "아테네", 37.98, 23.73),
    ("W. Europe Standard Time", "베를린", 52.52, 13.40),
    ("Romance Standard Time", "파리", 48.86, 2.35),
    ("Central European Standard Time", "바르샤바", 52.23, 21.01),
    ("Central Europe Standard Time", "프라하", 50.08, 14.44),
    ("GMT Standard Time", "런던", 51.51, -0.13),
    ("South Africa Standard Time", "요하네스버그", -26.20, 28.05),
    ("E. South America Standard Time", "상파울루", -23.55, -46.63),
    ("Argentina Standard Time", "부에노스아이레스", -34.60, -58.38),
    ("Eastern Standard Time", "뉴욕", 40.71, -74.01),
    ("Central Standard Time", "시카고", 41.88, -87.63),
    ("Mountain Standard Time", "덴버", 39.74, -104.99),
    ("Pacific Standard Time", "로스앤젤레스", 34.05, -118.24),
    ("Hawaiian Standard Time", "호놀룰루", 21.31, -157.86),
    ("AUS Eastern Standard Time", "시드니", -33.87, 151.21),
    ("New Zealand Standard Time", "오클랜드", -36.85, 174.76),
];
