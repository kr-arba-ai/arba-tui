//! 공개 데이터 받기. 주소에는 고정된 도시와 격자 좌표만 들어가고 이 PC의 정보는 넣지 않는다.
//!
//! Open-Meteo 무료 한도(하루 1만 건, 여러 지점은 지점마다 1건으로 가정)를 지키는 간격:
//! 격자 약 410지점 x 하루 12번 + 도시 40곳 x 하루 48번 = 하루 약 6,900건.
//! 껐다 켜도 다시 받지 않게 실행 파일 옆 `cache` 폴더에 마지막 응답을 둔다.

use std::{
    fs,
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::Value;
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig, TlsProvider},
};

use crate::{
    places::{self, CITIES},
    sky::{self, Air, Grid},
};

const QUAKES: &str = "https://earthquake.usgs.gov/earthquakes/feed/v1.0/summary/2.5_day.geojson";
const STORMS: &str = "https://eonet.gsfc.nasa.gov/api/v3/events?status=open&category=severeStorms";
const WEATHER: &str = "https://api.open-meteo.com/v1/forecast?wind_speed_unit=ms&timezone=GMT";
const MINUTE: u64 = 60;
const LIMITED: &str = "요청 한도 초과";

#[derive(Clone, Debug, PartialEq)]
pub struct Quake {
    pub id: String,
    pub mag: f32,
    pub place: String,
    /// 유닉스 초
    pub time: f64,
    pub lat: f32,
    pub lon: f32,
    pub depth: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct CityAir {
    pub temp: f32,
    pub humidity: f32,
    pub rain: f32,
    pub code: u8,
    pub wind: f32,
    pub from: f32,
    pub day: bool,
}

#[derive(Clone, Debug)]
pub struct Storm {
    pub name: String,
    /// m/s. 자료에 없으면 None
    pub wind: Option<f32>,
    /// 지나온 길(위도, 경도). 마지막이 최근 위치
    pub track: Vec<(f32, f32)>,
    pub time: f64,
}

pub enum Data {
    Quakes(Vec<Quake>),
    Cities(Vec<CityAir>),
    Grid(Grid),
    Storms(Vec<Storm>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Quakes,
    Cities,
    Grid,
    Storms,
}

pub struct Update {
    pub source: Source,
    /// 받은 시각(유닉스 초)과 내용
    pub result: Result<(f64, Data), String>,
}

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

pub fn spawn() -> Receiver<Update> {
    let (tx, rx) = channel();
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let agent: Agent = Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(30)))
        .user_agent("earth-monitor-tui/0.1")
        .build()
        .into();
    for (source, every, cached) in [
        (Source::Quakes, MINUTE, false),
        (Source::Cities, 30 * MINUTE, true),
        (Source::Grid, 120 * MINUTE, true),
        (Source::Storms, 60 * MINUTE, false),
    ] {
        let (tx, agent) = (tx.clone(), agent.clone());
        thread::spawn(move || feed(&agent, source, every, cached, &tx));
    }
    rx
}

fn feed(agent: &Agent, source: Source, every: u64, cached: bool, tx: &Sender<Update>) {
    let mut wait = 0;
    if cached
        && let Some((at, body)) = load(source)
        && let Ok(data) = parse(source, &body)
    {
        // 오래된 것도 새 응답이 올 때까지 보여준다. 화면에 받은 시각이 나온다.
        let age = (now() - at).max(0.0) as u64;
        wait = every.saturating_sub(age);
        if tx.send(Update { source, result: Ok((at, data)) }).is_err() {
            return;
        }
    }
    let mut failures = 0;
    loop {
        thread::sleep(Duration::from_secs(wait));
        let result = fetch(agent, source).and_then(|body| {
            let data = parse(source, &body)?;
            if cached {
                save(source, &body);
            }
            Ok((now(), data))
        });
        wait = match &result {
            Ok(_) => {
                failures = 0;
                every
            }
            // 실패가 이어지면 1, 2, 4, ... 분으로 간격을 늘린다. 최대 30분
            Err(_) => {
                failures += 1;
                (MINUTE << (failures - 1).min(5)).min(30 * MINUTE)
            }
        };
        if tx.send(Update { source, result }).is_err() {
            return;
        }
    }
}

fn get(agent: &Agent, url: &str) -> Result<Value, String> {
    let text = agent
        .get(url)
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| match e {
            ureq::Error::StatusCode(429) => LIMITED.to_owned(),
            ureq::Error::StatusCode(code) => format!("서버 응답 {code}"),
            ureq::Error::Timeout(_) => "응답 시간 초과".to_owned(),
            _ => "연결 실패".to_owned(),
        })?;
    serde_json::from_str(&text).map_err(|_| "응답을 읽지 못함".to_owned())
}

fn fetch(agent: &Agent, source: Source) -> Result<Value, String> {
    match source {
        Source::Quakes => get(agent, QUAKES),
        Source::Storms => get(agent, STORMS),
        Source::Cities => {
            let at: Vec<_> = CITIES.iter().map(|c| (c.lat, c.lon)).collect();
            weather(
                agent,
                &at,
                "temperature_2m,relative_humidity_2m,precipitation,weather_code,wind_speed_10m,wind_direction_10m,is_day",
            )
        }
        Source::Grid => weather(
            agent,
            &sky::points(),
            "temperature_2m,precipitation,weather_code,cloud_cover,wind_speed_10m,wind_direction_10m",
        ),
    }
}

/// 여러 지점의 현재 날씨를 100곳씩 나눠 받아 한 배열로 합친다.
fn weather(agent: &Agent, at: &[(f32, f32)], fields: &str) -> Result<Value, String> {
    let mut all = Vec::with_capacity(at.len());
    for part in at.chunks(100) {
        let join = |f: fn(&(f32, f32)) -> f32| {
            part.iter().map(|p| format!("{:.2}", f(p))).collect::<Vec<_>>().join(",")
        };
        let url = format!("{WEATHER}&current={fields}&latitude={}&longitude={}", join(|p| p.0), join(|p| p.1));
        // 분당 한도에 걸리면 이미 받은 묶음을 버리지 않고 1분 쉬었다가 이어 받는다.
        let mut reply = get(agent, &url);
        if reply.as_ref().is_err_and(|e| e == LIMITED) {
            thread::sleep(Duration::from_secs(MINUTE + 1));
            reply = get(agent, &url);
        }
        match reply? {
            Value::Array(v) if v.len() == part.len() => all.extend(v),
            _ => return Err("지점 수가 맞지 않음".to_owned()),
        }
    }
    Ok(Value::Array(all))
}

fn parse(source: Source, body: &Value) -> Result<Data, String> {
    let data = match source {
        Source::Quakes => body["features"].as_array().map(|v| Data::Quakes(quakes(v))),
        Source::Storms => body["events"].as_array().map(|v| Data::Storms(storms(v, now()))),
        Source::Cities => body
            .as_array()
            .filter(|v| v.len() == CITIES.len())
            .and_then(|v| v.iter().map(|p| city_air(&p["current"])).collect::<Option<_>>())
            .map(Data::Cities),
        Source::Grid => body
            .as_array()
            .and_then(|v| v.iter().map(|p| grid_air(&p["current"])).collect::<Option<_>>())
            .and_then(Grid::new)
            .map(Data::Grid),
    };
    data.ok_or_else(|| "응답 형식이 다름".to_owned())
}

fn num(v: &Value) -> Option<f32> {
    v.as_f64().map(|v| v as f32)
}

fn quakes(features: &[Value]) -> Vec<Quake> {
    let mut out: Vec<Quake> = features
        .iter()
        // 발파 같은 인공 진동은 뺀다.
        .filter(|f| f["properties"]["type"] == "earthquake")
        .filter_map(|f| {
            let (p, c) = (&f["properties"], &f["geometry"]["coordinates"]);
            Some(Quake {
                id: f["id"].as_str()?.to_owned(),
                mag: num(&p["mag"])?,
                place: places::korean(p["place"].as_str().unwrap_or("위치 이름 없음")),
                time: p["time"].as_f64()? / 1000.0,
                lon: num(&c[0])?,
                lat: num(&c[1])?,
                depth: num(&c[2]).unwrap_or(0.0),
            })
        })
        .collect();
    out.sort_by(|a, b| b.time.total_cmp(&a.time));
    out
}

fn city_air(c: &Value) -> Option<CityAir> {
    Some(CityAir {
        temp: num(&c["temperature_2m"])?,
        humidity: num(&c["relative_humidity_2m"])?,
        rain: num(&c["precipitation"]).unwrap_or(0.0),
        code: c["weather_code"].as_u64()? as u8,
        wind: num(&c["wind_speed_10m"])?,
        from: num(&c["wind_direction_10m"])?,
        day: c["is_day"] == 1,
    })
}

fn grid_air(c: &Value) -> Option<(Air, u8)> {
    let air = Air::new(
        num(&c["temperature_2m"])?,
        num(&c["precipitation"]).unwrap_or(0.0),
        num(&c["cloud_cover"]).unwrap_or(0.0) / 100.0,
        num(&c["wind_speed_10m"])?,
        num(&c["wind_direction_10m"])?,
    );
    Some((air, c["weather_code"].as_u64().unwrap_or(0) as u8))
}

/// 최근 사흘 안에 위치가 갱신된 폭풍만 남긴다.
fn storms(events: &[Value], now: f64) -> Vec<Storm> {
    let mut out: Vec<Storm> = events
        .iter()
        .filter_map(|e| {
            let geo: Vec<&Value> = e["geometry"].as_array()?.iter().filter(|g| g["type"] == "Point").collect();
            let last = geo.last()?;
            let track = geo
                .iter()
                .filter_map(|g| Some((num(&g["coordinates"][1])?, num(&g["coordinates"][0])?)))
                .collect::<Vec<_>>();
            Some(Storm {
                name: places::storm_name(e["title"].as_str()?),
                wind: num(&last["magnitudeValue"])
                    .filter(|_| last["magnitudeUnit"] == "kts")
                    .map(|kts| kts * 0.514444),
                time: utc(last["date"].as_str()?)?,
                track,
            })
        })
        .filter(|s| !s.track.is_empty() && now - s.time < 3.0 * 86400.0)
        .collect();
    out.sort_by(|a, b| b.wind.unwrap_or(0.0).total_cmp(&a.wind.unwrap_or(0.0)));
    out
}

/// "2026-12-22T06:00:00Z" 를 유닉스 초로 바꾼다.
fn utc(s: &str) -> Option<f64> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    // 3월을 해의 시작으로 보면 윤일이 끝에 와서 계산이 단순해진다.
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1 - 719_468;
    Some((days * 86400 + n(11..13)? * 3600 + n(14..16)? * 60) as f64)
}

fn cache_file(source: Source) -> Option<PathBuf> {
    let name = match source {
        Source::Cities => "cities.json",
        _ => "grid.json",
    };
    Some(std::env::current_exe().ok()?.parent()?.join("cache").join(name))
}

fn load(source: Source) -> Option<(f64, Value)> {
    let path = cache_file(source)?;
    let at = fs::metadata(&path).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    let body = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    Some((at.as_secs_f64(), body))
}

/// 저장하지 못해도 화면에는 문제가 없으므로 오류를 무시한다.
fn save(source: Source, body: &Value) {
    if let Some(path) = cache_file(source) {
        let _ = path.parent().map(fs::create_dir_all);
        let _ = fs::write(path, body.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_quakes_newest_first() {
        let f = |id: &str, kind: &str, time: i64| {
            json!({"id": id, "properties": {"mag": 5.1, "type": kind, "time": time, "place": "1 km N of A, Japan"},
                   "geometry": {"coordinates": [140.5, 35.5, 42.0]}})
        };
        let body = json!({"features": [f("old", "earthquake", 1000), f("blast", "explosion", 3000), f("new", "earthquake", 2000)]});
        let Ok(Data::Quakes(q)) = parse(Source::Quakes, &body) else { panic!() };
        assert_eq!(q.iter().map(|q| q.id.as_str()).collect::<Vec<_>>(), ["new", "old"]);
        assert_eq!((q[0].lat, q[0].lon, q[0].time), (35.5, 140.5, 2.0));
        assert!(parse(Source::Quakes, &json!({})).is_err());
        assert!(parse(Source::Cities, &json!([])).is_err());
    }

    #[test]
    fn reads_time() {
        assert_eq!(utc("1970-01-01T00:00:00Z"), Some(0.0));
        assert_eq!(utc("2026-12-24T19:00:00Z"), Some(1_798_138_800.0));
        assert_eq!(utc("2024-02-29T12:30:00Z"), Some(1_709_209_800.0));
        assert_eq!(utc("bad"), None);
    }

    #[test]
    fn drops_old_storms() {
        let e = |date: &str| {
            json!({"title": "Typhoon X", "geometry": [
                {"type": "Point", "date": date, "magnitudeValue": 100.0, "magnitudeUnit": "kts", "coordinates": [130.0, 20.0]}]})
        };
        let list = [e("2026-12-24T00:00:00Z"), e("2026-11-01T00:00:00Z")];
        let s = storms(&list, 1_798_138_800.0);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].track, [(20.0, 130.0)]);
        assert_eq!(s[0].wind.unwrap().round(), 51.0);
    }

    /// 실제 서버에 묻는 시험. `cargo test -- --ignored`
    #[test]
    #[ignore = "인터넷 필요"]
    fn live() {
        let rx = spawn();
        for _ in 0..4 {
            let u = rx.recv_timeout(Duration::from_secs(90)).unwrap();
            assert!(u.result.is_ok(), "{:?}: {:?}", u.source, u.result.err());
        }
    }
}
