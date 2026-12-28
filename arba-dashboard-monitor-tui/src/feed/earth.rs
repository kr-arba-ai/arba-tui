//! 서울 날씨(Open-Meteo)와 최근 하루의 지진(USGS). 주소에는 이 PC의 정보가 들어가지 않는다.

use std::{sync::mpsc::Sender, thread, time::Duration};

use serde_json::Value;
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig, TlsProvider},
};

use super::{Msg, places};

const QUAKES: &str = "https://earthquake.usgs.gov/earthquakes/feed/v1.0/summary/2.5_day.geojson";
const WEATHER: &str = "https://api.open-meteo.com/v1/forecast?wind_speed_unit=ms&timezone=GMT&latitude=37.57&longitude=126.98&current=temperature_2m,relative_humidity_2m,weather_code,wind_speed_10m,wind_direction_10m";
pub const SEOUL: (f32, f32) = (37.57, 126.98);
const MINUTE: u64 = 60;

#[derive(Clone, Debug, PartialEq)]
pub struct Quake {
    pub mag: f32,
    pub place: String,
    /// 유닉스 초
    pub time: i64,
    pub lat: f32,
    pub lon: f32,
}

impl Quake {
    /// 서울에서의 거리(km)
    pub fn distance(&self) -> f32 {
        let (a, b) = (SEOUL.0.to_radians(), self.lat.to_radians());
        let lon = (self.lon - SEOUL.1).to_radians();
        let h = ((b - a) / 2.0).sin().powi(2) + a.cos() * b.cos() * (lon / 2.0).sin().powi(2);
        2.0 * 6371.0 * h.sqrt().min(1.0).asin()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Air {
    pub temp: f32,
    pub humidity: f32,
    pub code: u8,
    pub wind: f32,
    pub from: f32,
}

pub fn spawn(tx: &Sender<Msg>) {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let agent: Agent = Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(30)))
        .user_agent("arba-dashboard/0.1")
        .build()
        .into();
    let (other, quakes) = (agent.clone(), tx.clone());
    thread::spawn(move || {
        feed(3 * MINUTE, || {
            let result = get(&other, QUAKES).and_then(|v| parse_quakes(&v));
            let good = result.is_ok();
            quakes.send(Msg::Quakes(result)).ok().map(|()| good)
        })
    });
    let air = tx.clone();
    thread::spawn(move || {
        feed(30 * MINUTE, || {
            let result = get(&agent, WEATHER).and_then(|v| parse_air(&v));
            let good = result.is_ok();
            air.send(Msg::Air(result)).ok().map(|()| good)
        })
    });
}

/// `step`은 받았는지를 돌려주고, 화면이 끝났으면 None이다.
/// 실패하면 1, 2, 4분처럼 간격을 늘리며 다시 받되 평소 간격은 넘지 않는다.
fn feed(every: u64, mut step: impl FnMut() -> Option<bool>) {
    let mut retry = MINUTE;
    while let Some(good) = step() {
        let wait = if good { every } else { retry.min(every) };
        retry = if good { MINUTE } else { (retry * 2).min(every) };
        thread::sleep(Duration::from_secs(wait));
    }
}

fn get(agent: &Agent, url: &str) -> Result<Value, String> {
    let text = agent
        .get(url)
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| match e {
            ureq::Error::StatusCode(code) => format!("서버 응답 {code}"),
            _ => "연결 실패".to_owned(),
        })?;
    serde_json::from_str(&text).map_err(|_| "응답을 읽지 못함".to_owned())
}

fn num(v: &Value) -> Option<f32> {
    v.as_f64().map(|v| v as f32)
}

fn parse_quakes(v: &Value) -> Result<Vec<Quake>, String> {
    let list = v["features"].as_array().ok_or("응답 형식이 다름")?;
    let mut out: Vec<Quake> = list
        .iter()
        // 발파 같은 인공 진동은 뺀다.
        .filter(|f| f["properties"]["type"] == "earthquake")
        .filter_map(|f| {
            let (p, c) = (&f["properties"], &f["geometry"]["coordinates"]);
            Some(Quake {
                mag: num(&p["mag"])?,
                place: super::event::clean(&places::korean(p["place"].as_str().unwrap_or("위치 모름"))),
                time: p["time"].as_i64()? / 1000,
                lon: num(&c[0])?,
                lat: num(&c[1])?,
            })
        })
        .collect();
    out.sort_by_key(|q| std::cmp::Reverse(q.time));
    Ok(out)
}

fn parse_air(v: &Value) -> Result<Air, String> {
    let c = &v["current"];
    let read = || {
        Some(Air {
            temp: num(&c["temperature_2m"])?,
            humidity: num(&c["relative_humidity_2m"])?,
            code: c["weather_code"].as_u64()? as u8,
            wind: num(&c["wind_speed_10m"])?,
            from: num(&c["wind_direction_10m"])?,
        })
    };
    read().ok_or_else(|| "응답 형식이 다름".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_quakes_newest_first() {
        let q = |kind: &str, time: i64| {
            json!({"properties": {"type": kind, "mag": 5.1, "place": "10 km S of A, Japan", "time": time},
                   "geometry": {"coordinates": [139.69, 35.68, 10.0]}})
        };
        let v = json!({"features": [q("earthquake", 1000), q("explosion", 9000), q("earthquake", 5000)]});
        let out = parse_quakes(&v).unwrap();
        assert_eq!(out.iter().map(|q| q.time).collect::<Vec<_>>(), [5, 1]);
        assert_eq!(out[0].place, "일본 A 남쪽 10km");
        // 서울과 도쿄 사이는 약 1,150km
        assert!((1100.0..1200.0).contains(&out[0].distance()), "{}", out[0].distance());
        assert!(parse_quakes(&json!({})).is_err() && parse_air(&json!({})).is_err());
    }

    /// 인터넷이 필요해서 평소에는 건너뛴다. `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn live() {
        let (tx, rx) = std::sync::mpsc::channel();
        spawn(&tx);
        for _ in 0..2 {
            match rx.recv_timeout(Duration::from_secs(40)).unwrap() {
                Msg::Quakes(q) => assert!(!q.unwrap().is_empty()),
                Msg::Air(a) => assert!((-60.0..60.0).contains(&a.unwrap().temp)),
                _ => unreachable!(),
            }
        }
    }
}
