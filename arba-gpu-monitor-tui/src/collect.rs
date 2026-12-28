//! GPU 정보를 1초마다 모아 화면 쪽으로 보내는 수집 스레드. 설정은 바꾸지 않는다.

use std::{
    collections::HashMap,
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    thread,
    time::{Duration, Instant},
};

use nvml_wrapper::{
    Device, Nvml,
    bitmasks::device::ThrottleReasons,
    enum_wrappers::device::{Clock, TemperatureSensor, TemperatureThreshold},
};

use crate::win::{self, Adapter, Counters, Sample};

const INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone, Default)]
pub struct Snapshot {
    pub usage: f32,
    pub engines: Engines,
    pub mem_used: u64,
    pub mem_total: u64,
    pub mem_shared: u64,
    pub celsius: Option<u32>,
    /// 성능을 강제로 낮추기 시작하는 온도
    pub celsius_limit: Option<u32>,
    pub watts: Option<f32>,
    pub watts_limit: Option<f32>,
    pub fan: Option<u32>,
    /// 지금과 최대(MHz)
    pub clock_core: Option<(u32, u32)>,
    pub clock_mem: Option<(u32, u32)>,
    /// 세대와 레인 수
    pub pcie: Option<(u32, u32)>,
    pub limit: Option<Limit>,
    pub apps: Vec<App>,
}

/// 엔진 종류별 사용률(%).
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Engines {
    pub graphics: f32,
    pub compute: f32,
    pub copy: f32,
    pub decode: f32,
    pub encode: f32,
}

/// 클럭을 더 올리지 못하는 까닭.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    None,
    Idle,
    Power,
    Heat,
    Other,
}

/// 이름이 같은 프로세스를 하나로 합친 것.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct App {
    pub name: String,
    pub count: usize,
    pub usage: f32,
    pub mem: u64,
}

pub struct Host {
    pub gpu: String,
    pub driver: Option<String>,
}

pub fn spawn() -> Result<(Host, Receiver<Snapshot>), String> {
    let adapter = win::main_adapter().ok_or("그래픽 카드를 찾지 못했습니다")?;
    // 온도, 전력, 클럭은 NVIDIA 드라이버에서만 읽는다. 없으면 나머지만 보여준다.
    let nvml = Nvml::init().ok();
    let host = Host {
        gpu: adapter.name.clone(),
        driver: nvml
            .as_ref()
            .filter(|n| find_device(n, &adapter).is_some())
            .and_then(|n| n.sys_driver_version().ok()),
    };
    let (tx, rx) = sync_channel(2);
    let (ready_tx, ready_rx) = sync_channel(1);
    thread::spawn(move || {
        // 조회 핸들은 만든 스레드에서만 쓴다.
        match Counters::open() {
            Ok(counters) => {
                let _ = ready_tx.send(Ok(()));
                run(&adapter, nvml.as_ref(), counters, &tx);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        }
    });
    ready_rx.recv().map_err(|e| e.to_string())??;
    Ok((host, rx))
}

fn run(adapter: &Adapter, nvml: Option<&Nvml>, mut counters: Counters, tx: &SyncSender<Snapshot>) {
    let device = nvml.and_then(|n| find_device(n, adapter));
    thread::sleep(Duration::from_millis(300));
    loop {
        let started = Instant::now();
        let snapshot = build(adapter, device.as_ref(), &counters.sample(), &win::process_names());
        if tx.send(snapshot).is_err() {
            return;
        }
        thread::sleep(INTERVAL.saturating_sub(started.elapsed()));
    }
}

/// 이름이 같은 NVIDIA 장치. 같은 카드가 여러 장이면 첫 번째다.
fn find_device<'a>(nvml: &'a Nvml, adapter: &Adapter) -> Option<Device<'a>> {
    (0..nvml.device_count().ok()?)
        .filter_map(|i| nvml.device_by_index(i).ok())
        .find(|d| d.name().is_ok_and(|n| n == adapter.name))
}

fn build(
    adapter: &Adapter,
    device: Option<&Device>,
    sample: &Sample,
    names: &HashMap<u32, String>,
) -> Snapshot {
    let (engines, busiest) = engines(sample, &adapter.luid);
    let total = |values: &win::Values| -> u64 {
        values.iter().filter(|(n, _)| n.contains(&adapter.luid)).map(|(_, v)| *v as u64).sum()
    };
    let mut s = Snapshot {
        usage: busiest,
        engines,
        mem_used: total(&sample.adapter_dedicated),
        mem_total: adapter.memory,
        mem_shared: total(&sample.adapter_shared),
        apps: apps(sample, &adapter.luid, names),
        ..Snapshot::default()
    };
    let Some(d) = device else { return s };
    if let Ok(u) = d.utilization_rates() {
        s.usage = u.gpu as f32;
    }
    if let Ok(m) = d.memory_info() {
        (s.mem_used, s.mem_total) = (m.used, m.total);
    }
    let clock = |kind: fn() -> Clock| {
        Some((d.clock_info(kind()).ok()?, d.max_clock_info(kind()).ok()?))
    };
    s.celsius = d.temperature(TemperatureSensor::Gpu).ok();
    s.celsius_limit = d.temperature_threshold(TemperatureThreshold::Slowdown).ok();
    s.watts = d.power_usage().ok().map(|mw| mw as f32 / 1000.0);
    s.watts_limit = d.enforced_power_limit().ok().map(|mw| mw as f32 / 1000.0);
    s.fan = d.fan_speed(0).ok();
    s.clock_core = clock(|| Clock::Graphics);
    s.clock_mem = clock(|| Clock::Memory);
    s.pcie = d.current_pcie_link_gen().ok().zip(d.current_pcie_link_width().ok());
    s.limit = d.current_throttle_reasons().ok().map(limit);
    s
}

fn limit(r: ThrottleReasons) -> Limit {
    type R = ThrottleReasons;
    if r.intersects(R::SW_THERMAL_SLOWDOWN | R::HW_THERMAL_SLOWDOWN) {
        Limit::Heat
    } else if r.intersects(R::SW_POWER_CAP | R::HW_POWER_BRAKE_SLOWDOWN) {
        Limit::Power
    } else if r.contains(R::GPU_IDLE) {
        Limit::Idle
    } else if r.is_empty() {
        Limit::None
    } else {
        Limit::Other
    }
}

/// 카운터 이름에서 프로세스 번호를 꺼낸다. 예: pid_123_luid_...
fn pid(name: &str) -> Option<u32> {
    name.strip_prefix("pid_")?.split('_').next()?.parse().ok()
}

/// (엔진 번호, 종류). 예: ..._eng_4_engtype_copy
fn engine(name: &str) -> Option<(&str, &str)> {
    name.split_once("_eng_")?.1.split_once("_engtype_")
}

/// 엔진마다 모든 프로세스의 사용률을 더하고, 종류별로 가장 바쁜 엔진을 고른다.
/// 두 번째 값은 전체에서 가장 바쁜 엔진으로, 작업 관리자의 GPU 사용률과 같은 기준이다.
fn engines(sample: &Sample, luid: &str) -> (Engines, f32) {
    let mut sums: HashMap<(&str, &str), f64> = HashMap::new();
    for (name, value) in sample.engine.iter().filter(|(n, _)| n.contains(luid)) {
        if let Some(key) = engine(name) {
            *sums.entry(key).or_default() += value;
        }
    }
    let mut out = Engines::default();
    let mut busiest = 0.0f32;
    for ((_, kind), value) in sums {
        let value = value.clamp(0.0, 100.0) as f32;
        busiest = busiest.max(value);
        let slot = if kind.starts_with("3d") {
            &mut out.graphics
        } else if kind.contains("compute") || kind.contains("cuda") {
            &mut out.compute
        } else if kind.starts_with("copy") {
            &mut out.copy
        } else if kind.contains("decode") {
            &mut out.decode
        } else if kind.contains("encode") {
            &mut out.encode
        } else {
            continue;
        };
        *slot = slot.max(value);
    }
    (out, busiest)
}

fn apps(sample: &Sample, luid: &str, names: &HashMap<u32, String>) -> Vec<App> {
    #[derive(Default)]
    struct Sum<'a> {
        pids: Vec<u32>,
        mem: u64,
        engines: HashMap<&'a str, f64>,
    }
    let mut by_name: HashMap<String, Sum> = HashMap::new();
    let app_name = |pid: u32| {
        names.get(&pid).map_or_else(
            || format!("PID {pid}"),
            |n| n.strip_suffix(".exe").unwrap_or(n).to_owned(),
        )
    };
    for (name, value) in sample.dedicated.iter().filter(|(n, _)| n.contains(luid)) {
        let Some(pid) = pid(name) else { continue };
        let sum = by_name.entry(app_name(pid)).or_default();
        sum.pids.push(pid);
        sum.mem += *value as u64;
    }
    for (name, value) in sample.engine.iter().filter(|(n, v)| *v > 0.0 && n.contains(luid)) {
        let (Some(pid), Some((number, _))) = (pid(name), engine(name)) else { continue };
        let sum = by_name.entry(app_name(pid)).or_default();
        sum.pids.push(pid);
        *sum.engines.entry(number).or_default() += value;
    }
    by_name
        .into_iter()
        .map(|(name, mut sum)| {
            sum.pids.sort_unstable();
            sum.pids.dedup();
            App {
                name,
                count: sum.pids.len(),
                usage: sum.engines.values().fold(0.0, |a: f64, &b| a.max(b)).min(100.0) as f32,
                mem: sum.mem,
            }
        })
        .filter(|a| a.mem > 0 || a.usage > 0.0)
        .collect()
}

/// 실제 값 대신 1분에 한 번씩 달아올랐다 식는 가짜 값. 화면을 구경할 때 쓴다.
pub fn spawn_demo() -> (Host, Receiver<Snapshot>) {
    let (tx, rx) = sync_channel(2);
    thread::spawn(move || {
        for second in 0.. {
            if tx.send(demo(second as f32)).is_err() {
                return;
            }
            thread::sleep(INTERVAL);
        }
    });
    (Host { gpu: "데모(가짜 값)".into(), driver: None }, rx)
}

pub fn demo(second: f32) -> Snapshot {
    const GB: f32 = (1u64 << 30) as f32;
    // 0에서 시작해 30초에 1이 되고 다시 0으로 돌아온다.
    let load = (1.0 - (second / 60.0 * std::f32::consts::TAU).cos()) / 2.0;
    let app = |name: &str, count, usage, gb: f32| App {
        name: name.into(),
        count,
        usage,
        mem: (gb * GB) as u64,
    };
    let apps = vec![
        app("python", 1, 90.0 * load, 0.8 + 6.0 * load),
        app("game", 1, 6.0 * load, 1.1),
        app("chrome", 12, 3.0, 0.6),
        app("dwm", 1, 2.0, 0.4),
        app("Discord", 3, 0.4, 0.2),
    ];
    let mem_used = apps.iter().map(|a| a.mem).sum();
    Snapshot {
        usage: 3.0 + 95.0 * load,
        engines: Engines {
            graphics: 3.0 + 20.0 * load,
            compute: 98.0 * load,
            copy: 14.0 * load,
            decode: 5.0,
            encode: 0.0,
        },
        mem_used,
        mem_total: 10 << 30,
        mem_shared: 300 << 20,
        celsius: Some((28.0 + 62.0 * load) as u32),
        celsius_limit: Some(95),
        watts: Some(30.0 + 288.0 * load),
        watts_limit: Some(320.0),
        fan: Some((85.0 * load) as u32),
        clock_core: Some((210 + (1700.0 * load) as u32, 2100)),
        clock_mem: Some((810 + (8691.0 * load) as u32, 9501)),
        pcie: Some((4, 16)),
        limit: Some(match load {
            l if l > 0.9 => Limit::Power,
            l if l < 0.1 => Limit::Idle,
            _ => Limit::None,
        }),
        apps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LUID: &str = "luid_0x00000000_0x0001021c";

    fn sample() -> Sample {
        let engine = |pid: u32, number: u32, kind: &str, value: f64| {
            (format!("pid_{pid}_{LUID}_phys_0_eng_{number}_engtype_{kind}"), value)
        };
        let memory = |pid: u32, luid: &str, value: f64| (format!("pid_{pid}_{luid}_phys_0"), value);
        Sample {
            engine: vec![
                engine(1, 0, "3d", 10.0),
                engine(2, 0, "3d", 20.0),
                engine(2, 4, "copy", 5.0),
                engine(3, 5, "compute_0", 80.0),
                engine(3, 7, "videodecode", 7.0),
                ("pid_1_luid_0x00000000_0x00099999_phys_0_eng_0_engtype_3d".into(), 99.0),
            ],
            dedicated: vec![
                memory(1, LUID, 100.0),
                memory(2, LUID, 50.0),
                memory(3, LUID, 700.0),
                memory(4, LUID, 0.0),
                memory(1, "luid_0x00000000_0x00099999", 5000.0),
            ],
            ..Sample::default()
        }
    }

    #[test]
    fn engines_are_summed_per_engine_on_the_chosen_adapter() {
        let (e, busiest) = engines(&sample(), LUID);
        assert_eq!(
            e,
            Engines { graphics: 30.0, compute: 80.0, copy: 5.0, decode: 7.0, encode: 0.0 }
        );
        assert_eq!(busiest, 80.0);
    }

    #[test]
    fn same_name_processes_are_merged() {
        let names = [(1, "a.exe"), (2, "a.exe"), (4, "idle.exe")]
            .map(|(p, n)| (p, n.to_owned()))
            .into();
        let mut out = apps(&sample(), LUID, &names);
        out.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(
            out,
            [
                App { name: "PID 3".into(), count: 1, usage: 80.0, mem: 700 },
                App { name: "a".into(), count: 2, usage: 30.0, mem: 150 },
            ]
        );
    }

    #[test]
    fn limit_reasons() {
        type R = ThrottleReasons;
        assert_eq!(limit(R::empty()), Limit::None);
        assert_eq!(limit(R::GPU_IDLE), Limit::Idle);
        assert_eq!(limit(R::SW_POWER_CAP), Limit::Power);
        assert_eq!(limit(R::SW_POWER_CAP | R::HW_THERMAL_SLOWDOWN), Limit::Heat);
        assert_eq!(limit(R::SYNC_BOOST), Limit::Other);
    }

    /// 이 PC의 실제 값이 말이 되는 범위인지 본다.
    #[test]
    fn live_snapshot_is_sane() {
        let (host, rx) = spawn().expect("수집 시작");
        assert!(!host.gpu.is_empty());
        rx.recv_timeout(Duration::from_secs(20)).expect("첫 수집");
        let s = rx.recv_timeout(Duration::from_secs(20)).expect("두 번째 수집");
        assert!((0.0..=100.0).contains(&s.usage));
        assert!(s.mem_used > 0 && s.mem_used <= s.mem_total);
        assert!(s.apps.iter().any(|a| a.mem > 0), "앱별 메모리가 있어야 한다");
        if host.driver.is_some() {
            assert!(s.celsius.is_some_and(|c| (1..120).contains(&c)));
            assert!(s.watts.is_some_and(|w| w > 0.0));
        }
    }

    /// NVIDIA 드라이버 값 없이 Windows 카운터만으로도 메모리가 나오는지 본다.
    #[test]
    fn live_counters_alone_are_enough() {
        let adapter = win::main_adapter().expect("그래픽 카드");
        let mut counters = Counters::open().expect("카운터");
        thread::sleep(Duration::from_millis(500));
        let s = build(&adapter, None, &counters.sample(), &win::process_names());
        assert!(s.mem_used > 0 && s.mem_used <= s.mem_total);
        assert!(!s.apps.is_empty());
        assert!(s.celsius.is_none());
    }
}
