//! 1초마다 프로세스와 CPU, 메모리를 모아 화면 쪽으로 보내는 수집 스레드.

use std::{
    collections::HashMap,
    io,
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use sysinfo::System;

use crate::win::{self, RawProcess};

const INTERVAL: Duration = Duration::from_secs(1);
/// 1601년과 1970년의 차이(초). FILETIME은 1601년부터 센다.
const FILETIME_EPOCH: u64 = 11_644_473_600;

#[derive(Clone, Default)]
pub struct Snapshot {
    pub cpu: f32,
    pub cores: Vec<f32>,
    pub mem_used: u64,
    pub mem_total: u64,
    pub processes: Vec<Process>,
    pub uptime: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    /// 만든 시각. PID는 다시 쓰이므로 둘을 합쳐야 한 프로세스를 가리킨다.
    pub created: u64,
    /// 켜진 뒤 지난 시간(초)
    pub age: u64,
    /// 전체 CPU 대비 비율(작업 관리자와 같은 기준)
    pub cpu: f32,
    pub mem: u64,
    pub working_set: u64,
    pub threads: u32,
    pub handles: u32,
    pub read_ps: u64,
    pub write_ps: u64,
}

pub struct Host {
    pub name: String,
    pub cpu: String,
}

pub fn spawn() -> io::Result<(Host, Receiver<Snapshot>)> {
    let mut sys = System::new().map_err(|e| io::Error::other(e.to_string()))?;
    sys.refresh_cpu_all();
    let host = Host {
        name: System::host_name().unwrap_or_default(),
        cpu: sys.cpus().first().map(|c| c.brand().trim().to_owned()).unwrap_or_default(),

    };
    let first = win::processes().map_err(|e| io::Error::other(e.to_string()))?;
    let (tx, rx) = sync_channel(2);
    thread::spawn(move || run(sys, first, &tx));
    Ok((host, rx))
}

fn run(mut sys: System, mut before: Vec<RawProcess>, tx: &SyncSender<Snapshot>) {
    let mut last = Instant::now();
    // CPU 사용률은 두 번 재야 나온다.
    thread::sleep(Duration::from_millis(400));
    loop {
        let started = Instant::now();
        // 한 번 실패하면 이번 차례만 건너뛴다.
        if let Ok(raw) = win::processes() {
            let elapsed = started - last;
            last = started;
            sys.refresh_cpu_all();
            sys.refresh_memory();
            let snapshot = Snapshot {
                cpu: sys.global_cpu_usage(),
                cores: sys.cpus().iter().map(|c| c.usage()).collect(),
                mem_used: sys.used_memory(),
                mem_total: sys.total_memory(),
                processes: rates(&before, &raw, elapsed, sys.cpus().len(), filetime_now()),
                uptime: System::uptime().unwrap_or(0),
            };
            before = raw;
            if tx.send(snapshot).is_err() {
                return;
            }
        }
        thread::sleep(INTERVAL.saturating_sub(started.elapsed()));
    }
}

fn filetime_now() -> u64 {
    let unix = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    (unix.as_secs() + FILETIME_EPOCH) * 10_000_000 + u64::from(unix.subsec_nanos()) / 100
}

/// PING.EXE처럼 대문자로 적힌 이름도 있다.
fn without_exe(name: &str) -> &str {
    match name.len().checked_sub(4).and_then(|at| name.split_at_checked(at)) {
        Some((stem, end)) if !stem.is_empty() && end.eq_ignore_ascii_case(".exe") => stem,
        _ => name,
    }
}

/// 두 번 잰 누적값의 차이로 초당 값을 만든다. 처음 보는 프로세스는 켜진 뒤 쓴 값 전부가
/// 이번 구간에서 쓴 것이다.
fn rates(
    before: &[RawProcess],
    now: &[RawProcess],
    elapsed: Duration,
    cpus: usize,
    filetime: u64,
) -> Vec<Process> {
    let old: HashMap<(u32, u64), &RawProcess> =
        before.iter().map(|p| ((p.pid, p.created), p)).collect();
    let secs = elapsed.as_secs_f64().max(0.001);
    now.iter()
        // PID 0은 쉬는 시간을 세는 가짜 프로세스다.
        .filter(|p| p.pid != 0)
        .map(|p| {
            let o = old.get(&(p.pid, p.created));
            let since = |now: u64, old: Option<u64>| now.saturating_sub(old.unwrap_or(0)) as f64;
            let cpu_secs = since(p.cpu_time, o.map(|o| o.cpu_time)) / 1e7;
            Process {
                pid: p.pid,
                parent: p.parent,
                name: without_exe(&p.name).to_owned(),
                created: p.created,
                age: if p.created == 0 { 0 } else { filetime.saturating_sub(p.created) / 10_000_000 },
                cpu: (cpu_secs / secs / cpus.max(1) as f64 * 100.0).min(100.0) as f32,
                mem: p.private,
                working_set: p.working_set,
                threads: p.threads,
                handles: p.handles,
                read_ps: (since(p.read, o.map(|o| o.read)) / secs) as u64,
                write_ps: (since(p.written, o.map(|o| o.written)) / secs) as u64,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(pid: u32, created: u64, cpu_time: u64, read: u64) -> RawProcess {
        RawProcess {
            pid,
            parent: 1,
            name: "a.exe".into(),
            created,
            cpu_time,
            private: 10,
            working_set: 20,
            threads: 1,
            handles: 1,
            read,
            written: 0,
        }
    }

    #[test]
    fn rates_use_the_difference_and_notice_reused_pids() {
        let before = [raw(0, 0, 0, 0), raw(5, 100, 10_000_000, 1000), raw(6, 100, 90_000_000, 0)];
        // 6번은 다른 시각에 만들어진 새 프로세스다.
        let now = [raw(0, 0, 9, 0), raw(5, 100, 30_000_000, 5000), raw(6, 200, 10_000_000, 0)];
        let out = rates(&before, &now, Duration::from_secs(2), 4, 50_000_100);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].name, "a");
        assert_eq!(out[0].cpu, 25.0);
        assert_eq!(out[0].read_ps, 2000);
        assert_eq!(out[0].age, 5);
        assert_eq!(out[1].cpu, 12.5);
    }

    #[test]
    fn exe_is_dropped_from_names() {
        let names = ["a.exe", "PING.EXE", "System", ".exe", "한글", ""];
        assert_eq!(names.map(without_exe), ["a", "PING", "System", ".exe", "한글", ""]);
    }

    /// 이 PC의 실제 값이 말이 되는 범위인지 본다.
    #[test]
    fn live_snapshot_is_sane() {
        let (_, rx) = spawn().unwrap();
        rx.recv_timeout(Duration::from_secs(20)).expect("첫 수집");
        let s = rx.recv_timeout(Duration::from_secs(20)).expect("두 번째 수집");
        assert!(!s.cores.is_empty());
        assert!((0.0..=100.0).contains(&s.cpu));
        assert!(s.mem_used > 0 && s.mem_used < s.mem_total);
        let cpu: f32 = s.processes.iter().map(|p| p.cpu).sum();
        assert!(cpu < 110.0, "프로세스 CPU 합계 {cpu}");
        let mem: u64 = s.processes.iter().map(|p| p.mem).sum();
        assert!(mem < s.mem_total, "프로세스 메모리 합계 {mem}");
        let me = s.processes.iter().find(|p| p.pid == std::process::id()).unwrap();
        assert!(me.age < 600, "{}", me.age);
    }
}
