//! 시스템 정보를 1초마다 모아 화면 쪽으로 보내는 수집 스레드.

use std::{
    collections::HashMap,
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    thread,
    time::{Duration, Instant},
};

use nvml_wrapper::{Nvml, enum_wrappers::device::TemperatureSensor};
use sysinfo::{
    Disks, Gpus, Networks, ProcessRefreshKind, ProcessesToUpdate, System,
    MINIMUM_CPU_UPDATE_INTERVAL,
};

const INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone, Default)]
pub struct Snapshot {
    pub cpu: f32,
    pub cores: Vec<f32>,
    pub mem_used: u64,
    pub mem_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub gpu: Option<Gpu>,
    pub disks: Vec<Disk>,
    pub net: Option<Net>,
    pub apps: Vec<App>,
    pub process_count: usize,
    pub uptime: u64,
}

#[derive(Clone, Default)]
pub struct Gpu {
    pub name: String,
    pub usage: Option<f32>,
    pub mem_used: u64,
    pub mem_total: u64,
    pub celsius: Option<u32>,
    pub watts: Option<u32>,
}

#[derive(Clone, Default)]
pub struct Disk {
    pub mount: String,
    pub used: u64,
    pub total: u64,
    pub read_ps: u64,
    pub write_ps: u64,
}

#[derive(Clone, Default)]
pub struct Net {
    pub name: String,
    pub rx_ps: u64,
    pub tx_ps: u64,
}

/// 이름이 같은 프로세스를 하나로 합친 것.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct App {
    pub name: String,
    pub count: usize,
    /// 전체 CPU 대비 비율(작업 관리자와 같은 기준)
    pub cpu: f32,
    pub mem: u64,
}

pub struct Host {
    pub name: String,
    pub os: String,
    pub cpu: String,
    pub threads: usize,
}

pub fn spawn() -> Result<(Host, Receiver<Snapshot>), sysinfo::Error> {
    let mut sys = System::new()?;
    sys.refresh_cpu_all();
    let host = Host {
        name: System::host_name().unwrap_or_default(),
        os: System::long_os_version().unwrap_or_default(),
        cpu: sys.cpus().first().map(|c| c.brand().trim().to_owned()).unwrap_or_default(),
        threads: sys.cpus().len(),
    };
    let (tx, rx) = sync_channel(2);
    thread::spawn(move || run(sys, &tx));
    Ok((host, rx))
}

fn run(mut sys: System, tx: &SyncSender<Snapshot>) {
    let mut disks = Disks::new_with_refreshed_list().ok();
    let mut nets = Networks::new_with_refreshed_list().ok();
    let mut gpus = Gpus::new_with_refreshed_list().ok();
    let nvml = Nvml::init().ok();
    refresh_processes(&mut sys);
    let mut last = Instant::now();
    // CPU 사용률은 두 번 재야 나온다.
    thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL);
    loop {
        let started = Instant::now();
        let secs = (started - last).as_secs_f64();
        last = started;
        sys.refresh_cpu_all();
        sys.refresh_memory();
        refresh_processes(&mut sys);
        if let Some(d) = &mut disks {
            d.refresh(true);
        }
        if let Some(n) = &mut nets {
            n.refresh(true);
        }
        if let Some(g) = &mut gpus {
            g.refresh(true);
        }
        let per_sec = |bytes: u64| (bytes as f64 / secs) as u64;
        let threads = sys.cpus().len().max(1) as f32;
        let snapshot = Snapshot {
            cpu: sys.global_cpu_usage(),
            cores: sys.cpus().iter().map(|c| c.usage()).collect(),
            mem_used: sys.used_memory(),
            mem_total: sys.total_memory(),
            swap_used: sys.used_swap(),
            swap_total: sys.total_swap(),
            gpu: gpus.as_ref().and_then(|g| read_gpu(g, nvml.as_ref())),
            disks: by_mount(disks
                .iter()
                .flat_map(|d| d.iter())
                .filter(|d| d.total_space() > 0)
                .map(|d| Disk {
                    mount: d.mount_point().to_string_lossy().trim_end_matches('\\').to_owned(),
                    used: d.total_space().saturating_sub(d.available_space()),
                    total: d.total_space(),
                    read_ps: per_sec(d.usage().read_bytes),
                    write_ps: per_sec(d.usage().written_bytes),
                })
                .collect()),
            net: nets.as_ref().and_then(main_adapter).map(|(name, d)| Net {
                name,
                rx_ps: per_sec(d.received()),
                tx_ps: per_sec(d.transmitted()),
            }),
            process_count: sys.processes().len(),
            apps: group(sys.processes().values().filter(|p| p.pid().as_u32() != 0).map(|p| {
                (p.name().to_string_lossy().into_owned(), p.cpu_usage() / threads, p.memory())
            })),
            uptime: System::uptime().unwrap_or(0),
        };
        if tx.send(snapshot).is_err() {
            return;
        }
        thread::sleep(INTERVAL.saturating_sub(started.elapsed()));
    }
}

fn by_mount(mut disks: Vec<Disk>) -> Vec<Disk> {
    disks.sort_by(|a, b| a.mount.cmp(&b.mount));
    disks
}

fn refresh_processes(sys: &mut System) {
    let kind = ProcessRefreshKind::nothing().with_cpu().with_memory();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
}

/// 가상 어댑터는 같은 트래픽을 다시 세므로 합치지 않고, 주소가 있는 어댑터 중
/// 지금까지 가장 많이 쓴 하나를 고른다.
fn main_adapter(nets: &Networks) -> Option<(String, &sysinfo::NetworkData)> {
    nets.iter()
        .filter(|(_, d)| {
            !d.ip_networks().is_empty() && d.ip_networks().iter().all(|n| !n.addr.is_loopback())
        })
        .max_by_key(|(_, d)| d.total_received() + d.total_transmitted())
        .map(|(name, d)| (name.to_string_lossy().into_owned(), d))
}

/// 전용 메모리가 가장 큰 GPU 하나를 보여준다. 온도와 전력은 NVIDIA에서만 나온다.
/// NVIDIA의 메모리 사용량은 sysinfo가 0으로 주는 일이 있어 드라이버 값을 쓴다.
fn read_gpu(gpus: &Gpus, nvml: Option<&Nvml>) -> Option<Gpu> {
    let gpu = gpus.iter().max_by_key(|g| g.total_memory().unwrap_or(0))?;
    let name = gpu.model().or(gpu.vendor()).unwrap_or("GPU").to_owned();
    let device = nvml
        .filter(|_| name.contains("NVIDIA"))
        .and_then(|n| n.device_by_index(0).ok());
    let mem = device.as_ref().and_then(|d| d.memory_info().ok());
    Some(Gpu {
        usage: gpu.usage(),
        mem_used: mem.as_ref().map_or(gpu.used_memory().unwrap_or(0), |m| m.used),
        mem_total: mem.as_ref().map_or(gpu.total_memory().unwrap_or(0), |m| m.total),
        celsius: device.as_ref().and_then(|d| d.temperature(TemperatureSensor::Gpu).ok()),
        watts: device.as_ref().and_then(|d| d.power_usage().ok()).map(|mw| mw / 1000),
        name,
    })
}

fn group(processes: impl Iterator<Item = (String, f32, u64)>) -> Vec<App> {
    let mut by_name: HashMap<String, App> = HashMap::new();
    for (name, cpu, mem) in processes {
        let app = by_name.entry(name).or_default();
        app.count += 1;
        app.cpu += cpu;
        app.mem += mem;
    }
    by_name
        .into_iter()
        .map(|(name, app)| App {
            name: name.strip_suffix(".exe").unwrap_or(&name).to_owned(),
            ..app
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_name_processes_are_merged() {
        let input = [("a.exe", 1.0, 10), ("b", 2.0, 5), ("a.exe", 3.0, 20)];
        let mut apps = group(input.into_iter().map(|(n, c, m)| (n.to_owned(), c, m)));
        apps.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(apps[0], App { name: "a".into(), count: 2, cpu: 4.0, mem: 30 });
        assert_eq!(apps[1], App { name: "b".into(), count: 1, cpu: 2.0, mem: 5 });
    }

    /// 이 PC의 실제 값이 말이 되는 범위인지 본다.
    #[test]
    fn live_snapshot_is_sane() {
        let (host, rx) = spawn().expect("수집 시작");
        assert!(host.threads > 0);
        rx.recv_timeout(Duration::from_secs(20)).expect("첫 수집");
        let s = rx.recv_timeout(Duration::from_secs(20)).expect("두 번째 수집");
        assert!((0.0..=100.0).contains(&s.cpu));
        assert_eq!(s.cores.len(), host.threads);
        assert!(s.mem_used > 0 && s.mem_used < s.mem_total);
        assert!(!s.disks.is_empty());
        assert!(s.process_count > 5);
        let sum: f32 = s.apps.iter().map(|a| a.cpu).sum();
        assert!(sum < 130.0, "프로세스 CPU 합계 {sum}");
    }
}
