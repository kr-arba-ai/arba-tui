//! 모든 수집기를 켜고 최신 값을 `Board` 한곳에 모은다. 어디에도 쓰거나 바꾸지 않는다.
//!
//! `copied!`로 넣은 파일은 각 모니터 프로젝트에서 옮겨 왔다(README 참고).

/// 원본이 고쳐졌을 때 비교하고 다시 가져오기 쉽게, 여기서 쓰지 않는 부분도 남겨 둔다.
macro_rules! copied {
    ($($vis:vis $name:ident)*) => { $(#[allow(dead_code)] $vis mod $name;)* };
}

copied! {
    audio
    brief
    config
    pub event
    pub eventlog
    foreground
    git
    icmp
    iface
    pub monitor
    pub places
    probe
    scope
    pub sessions
    sockets
    pub system
    util
}

#[cfg(test)]
mod demo;
pub mod earth;
mod endpoint;
pub mod net;
pub mod work;

use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, channel, sync_channel},
    thread,
    time::{Duration, Instant, SystemTime},
};

use audio::Output;
use earth::{Air, Quake};
use event::{Event, Kind};
use monitor::{Monitor, State};
use net::{Pings, Sockets};
use sessions::{Session, Status};
use system::Snapshot;
use work::{Repos, Usage, Watch};

/// 그래프에 남기는 값의 수
const HISTORY: usize = 300;
const DAY: i64 = 86_400;
/// CPU가 이만큼(초) 계속 높아야 알린다.
const BUSY_SECS: usize = 10;

pub enum Msg {
    Sockets(Sockets),
    Pings(Pings),
    Quakes(Result<Vec<Quake>, String>),
    Air(Result<Air, String>),
    Sessions(Vec<Session>),
    Repos(Repos),
    Usage(Usage),
    /// 보안 모니터를 쓴 적이 없으면 None
    Watch(Option<Watch>),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    Ok,
    Info,
    Warn,
    Alert,
}

/// 화면의 계기. 마지막 하나는 창밖이다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Panel {
    Cpu,
    Memory,
    Gpu,
    Disk,
    Network,
    Security,
    Server,
    Events,
    Claude,
    Git,
    Usage,
    Sound,
    Earth,
}

impl Panel {
    pub const GRID: [Self; 12] = [
        Self::Cpu,
        Self::Memory,
        Self::Gpu,
        Self::Disk,
        Self::Network,
        Self::Security,
        Self::Server,
        Self::Events,
        Self::Claude,
        Self::Git,
        Self::Usage,
        Self::Sound,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Memory => "메모리",
            Self::Gpu => "GPU",
            Self::Disk => "디스크",
            Self::Network => "네트워크",
            Self::Security => "보안",
            Self::Server => "서버",
            Self::Events => "이벤트 로그",
            Self::Claude => "Claude",
            Self::Git => "Git",
            Self::Usage => "앱 사용",
            Self::Sound => "소리",
            Self::Earth => "날씨·지진",
        }
    }

    /// 자세히 볼 때 여는 모니터의 폴더
    pub fn folder(self) -> &'static str {
        match self {
            Self::Cpu => "arba-resource-monitor-tui",
            Self::Memory => "arba-process-monitor-tui",
            Self::Gpu => "arba-gpu-monitor-tui",
            Self::Disk => "arba-disk-monitor-tui",
            Self::Network => "arba-network-monitor-tui",
            Self::Security => "arba-security-monitor-tui",
            Self::Server => "arba-server-monitor-tui",
            Self::Events => "arba-eventlog-monitor-tui",
            Self::Claude => "arba-claude-monitor-tui",
            Self::Git => "arba-git-monitor-tui",
            Self::Usage => "arba-usage-monitor-tui",
            Self::Sound => "arba-audio-monitor-tui",
            Self::Earth => "arba-earth-monitor-tui",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub level: Level,
    pub panel: Panel,
    pub text: String,
}

#[derive(Default)]
pub struct History {
    pub cpu: VecDeque<f32>,
    pub memory: VecDeque<f32>,
    pub gpu: VecDeque<f32>,
    pub rx: VecDeque<f32>,
    pub tx: VecDeque<f32>,
    pub sound: VecDeque<f32>,
}

fn push(list: &mut VecDeque<f32>, v: f32) {
    if list.len() == HISTORY {
        list.pop_front();
    }
    list.push_back(v);
}

pub struct Board {
    pub sys: Option<Snapshot>,
    pub history: History,
    pub sockets: Option<Sockets>,
    pub pings: Option<Pings>,
    /// 한 번이라도 답이 왔어야 끊김으로 본다. 핑을 막아 둔 곳도 있다.
    reached: bool,
    lost: u32,
    pub quakes: Option<Result<Vec<Quake>, String>>,
    pub air: Option<Result<Air, String>>,
    pub sessions: Option<Vec<Session>>,
    pub repos: Option<Repos>,
    pub usage: Option<Usage>,
    pub watch: Option<Watch>,
    pub sound: Option<Output>,
    /// 최근 하루. 최신 것이 앞에 온다.
    pub events: Vec<Event>,
    pub events_ready: bool,
    pub events_error: Option<String>,
    pub servers: Monitor,
    pub servers_error: Option<String>,
}

impl Board {
    fn new() -> Self {
        Self {
            sys: None,
            history: History::default(),
            sockets: None,
            pings: None,
            reached: false,
            lost: 0,
            quakes: None,
            air: None,
            sessions: None,
            repos: None,
            usage: None,
            watch: None,
            sound: None,
            events: Vec::new(),
            events_ready: false,
            events_error: None,
            servers: Monitor::new(),
            servers_error: None,
        }
    }

    fn system(&mut self, s: Snapshot) {
        let h = &mut self.history;
        push(&mut h.cpu, s.cpu);
        push(&mut h.memory, percent(s.mem_used, s.mem_total));
        push(&mut h.gpu, s.gpu.as_ref().and_then(|g| g.usage).unwrap_or(0.0));
        push(&mut h.rx, s.net.as_ref().map_or(0.0, |n| n.rx_ps as f32));
        push(&mut h.tx, s.net.as_ref().map_or(0.0, |n| n.tx_ps as f32));
        self.sys = Some(s);
    }

    fn output(&mut self, o: Output) {
        push(&mut self.history.sound, o.apps.iter().map(|a| a.peak).fold(0.0, f32::max));
        self.sound = Some(o);
    }

    fn apply(&mut self, m: Msg) {
        match m {
            Msg::Sockets(s) => self.sockets = Some(s),
            Msg::Pings(p) => {
                self.reached |= p.internet.is_some();
                self.lost = if p.internet.is_some() { 0 } else { self.lost + 1 };
                self.pings = Some(p);
            }
            // 잠깐 받지 못했을 때는 전에 받은 것을 계속 보여준다.
            Msg::Quakes(Err(_)) if matches!(self.quakes, Some(Ok(_))) => {}
            Msg::Air(Err(_)) if matches!(self.air, Some(Ok(_))) => {}
            Msg::Quakes(q) => self.quakes = Some(q),
            Msg::Air(a) => self.air = Some(a),
            Msg::Sessions(s) => self.sessions = Some(s),
            Msg::Repos(r) => self.repos = Some(r),
            Msg::Usage(u) => self.usage = Some(u),
            Msg::Watch(w) => self.watch = w,
        }
    }

    fn event(&mut self, m: eventlog::Msg) {
        match m {
            eventlog::Msg::Past(list) => self.events.extend(list),
            eventlog::Msg::Live(e) => self.events.insert(0, e),
            eventlog::Msg::PastDone => self.events_ready = true,
            eventlog::Msg::Failed(e) => self.events_error = Some(e),
        }
        let from = eventlog::now() - DAY;
        self.events.retain(|e| e.time >= from);
        self.events.sort_by_key(|e| std::cmp::Reverse(e.time));
    }

    pub fn connected(&self) -> bool {
        !(self.reached && self.lost >= 3)
    }

    /// 눈여겨볼 것들. 심한 것부터.
    pub fn notices(&self) -> Vec<Notice> {
        let mut out = Vec::new();
        let mut add = |level, panel, text: String| out.push(Notice { level, panel, text });
        if let Some(s) = &self.sys {
            let recent = self.history.cpu.iter().rev().take(BUSY_SECS);
            if recent.len() == BUSY_SECS && recent.clone().all(|&v| v >= 90.0) {
                add(Level::Warn, Panel::Cpu, format!("CPU {:.0}%가 이어지고 있어요", s.cpu));
            }
            let memory = percent(s.mem_used, s.mem_total);
            if memory >= 90.0 {
                add(Level::Warn, Panel::Memory, format!("메모리를 {memory:.0}% 쓰고 있어요"));
            }
            if let Some(c) = s.gpu.as_ref().and_then(|g| g.celsius).filter(|&c| c >= 85) {
                let level = if c >= 95 { Level::Alert } else { Level::Warn };
                add(level, Panel::Gpu, format!("GPU 온도가 {c}°C예요"));
            }
            for d in &s.disks {
                let used = percent(d.used, d.total);
                if used >= 90.0 {
                    let level = if used >= 97.0 { Level::Alert } else { Level::Warn };
                    let free = crate::ui::bytes(d.total.saturating_sub(d.used));
                    add(level, Panel::Disk, format!("{} {used:.0}% 참, {free} 남음", d.mount));
                }
            }
        }
        if !self.connected() {
            add(Level::Alert, Panel::Network, "인터넷이 답하지 않아요".into());
        }
        if let Some(w) = &self.watch
            && let Some(first) = w.flagged.first()
        {
            let more = match w.flagged.len() {
                1 => String::new(),
                n => format!(" 외 {}건", n - 1),
            };
            add(Level::Warn, Panel::Security, format!("확인 필요: {first}{more}"));
        }
        for lane in &self.servers.lanes {
            let name = &lane.target.name;
            match lane.state() {
                State::Down => add(Level::Alert, Panel::Server, format!("{name} 응답 없음")),
                State::Slow => add(Level::Warn, Panel::Server, format!("{name} 응답이 느려요")),
                _ => {}
            }
        }
        let hour = eventlog::now() - 3600;
        let mut seen: Vec<String> = Vec::new();
        for e in self.events.iter().filter(|e| e.time >= hour && e.kind >= Kind::Crash) {
            let name = e.name();
            if !seen.contains(&name) {
                let level = if e.kind == Kind::Critical { Level::Alert } else { Level::Warn };
                add(level, Panel::Events, format!("{} {name}", e.kind.name()));
                seen.push(name);
            }
        }
        for s in self.sessions.iter().flatten().filter(|s| s.status == Status::Waiting) {
            let name = s.project.as_deref().unwrap_or("Claude");
            add(Level::Info, Panel::Claude, format!("{name} 세션이 답을 기다려요"));
        }
        for name in self.repos.iter().flat_map(|r| &r.conflicts) {
            add(Level::Warn, Panel::Git, format!("{name} 저장소에 충돌이 있어요"));
        }
        // 가까운 곳의 지진이나 세계적으로 큰 지진만 알린다.
        for q in self.quakes.iter().flatten().flatten() {
            let near = q.mag >= 4.0 && q.distance() < 500.0;
            if near || q.mag >= 7.0 {
                let level = if near { Level::Warn } else { Level::Info };
                add(level, Panel::Earth, format!("지진 M{:.1} {}", q.mag, q.place));
            }
        }
        out.sort_by_key(|n| std::cmp::Reverse(n.level));
        out
    }
}

pub fn percent(part: u64, total: u64) -> f32 {
    if total == 0 { 0.0 } else { (part as f64 / total as f64 * 100.0) as f32 }
}

pub struct Hub {
    pub board: Board,
    system: Receiver<Snapshot>,
    sound: Receiver<Output>,
    events: Option<Receiver<eventlog::Msg>>,
    messages: Receiver<Msg>,
    servers_file: PathBuf,
    servers_stamp: Option<Option<SystemTime>>,
    checked: Instant,
}

impl Hub {
    pub fn spawn(root: &Path) -> Result<Self, String> {
        let mut board = Board::new();
        let system = system::spawn().map_err(|e| e.to_string())?;
        let events = match eventlog::spawn() {
            Ok(rx) => Some(rx),
            Err(e) => {
                board.events_error = Some(e.to_string());
                None
            }
        };
        let (tx, messages): (Sender<Msg>, _) = channel();
        net::spawn(&tx);
        earth::spawn(&tx);
        work::spawn(root, &tx);
        let mut hub = Self {
            board,
            system,
            sound: audio::spawn(),
            events,
            messages,
            servers_file: root.join("arba-server-monitor-tui/servers.toml"),
            servers_stamp: None,
            checked: Instant::now(),
        };
        hub.reload_servers();
        Ok(hub)
    }

    /// `--demo`: 이 PC에서는 아무것도 읽지 않고 가짜 값이 움직이게 한다.
    pub fn demo() -> Self {
        let (snapshots, system) = sync_channel(2);
        let (outputs, sound) = channel();
        let (keep, messages) = channel::<Msg>();
        thread::spawn(move || {
            // 받는 쪽이 끊기지 않게 붙들고 있는다.
            let _keep = keep;
            let mut i = fake::HISTORY_LEN;
            loop {
                if snapshots.send(fake::snapshot(i)).is_err() || outputs.send(fake::output(i)).is_err() {
                    return;
                }
                i += 1;
                thread::sleep(Duration::from_secs(1));
            }
        });
        Self {
            board: fake::board(),
            system,
            sound,
            events: None,
            messages,
            servers_file: PathBuf::new(),
            // 서버 목록 파일을 찾지 않는다.
            servers_stamp: Some(None),
            checked: Instant::now(),
        }
    }

    pub fn poll(&mut self) {
        for s in self.system.try_iter() {
            self.board.system(s);
        }
        for o in self.sound.try_iter() {
            self.board.output(o);
        }
        for m in self.messages.try_iter() {
            self.board.apply(m);
        }
        for m in self.events.iter().flat_map(|rx| rx.try_iter()) {
            self.board.event(m);
        }
        self.board.servers.poll();
        if self.checked.elapsed() >= Duration::from_secs(3) {
            self.checked = Instant::now();
            self.reload_servers();
        }
    }

    /// 서버 모니터의 목록이 바뀌었으면 다시 읽는다.
    fn reload_servers(&mut self) {
        let stamp = fs::metadata(&self.servers_file).and_then(|m| m.modified()).ok();
        if self.servers_stamp == Some(stamp) {
            return;
        }
        self.servers_stamp = Some(stamp);
        let result = config::read(&self.servers_file)
            .and_then(|t| self.board.servers.set_targets(t).map_err(|e| e.to_string()));
        self.board.servers_error = result.err();
    }
}

/// `--demo`에 쓰는 가짜 값. 실제 PC, 프로젝트, 서버와 관계가 없다.
mod fake {
    use super::*;
    use audio::App as SoundApp;
    use system::{App, Disk, Gpu, Net};

    const GB: u64 = 1 << 30;
    /// 처음에 미리 채워 두는 그래프 점의 수
    pub const HISTORY_LEN: u32 = 120;

    pub fn snapshot(i: u32) -> Snapshot {
        let wave = (((i as f32) / 9.0).sin() + 1.0) / 2.0;
        let app = |name: &str, cpu, gb: f64| App { name: name.into(), count: 2, cpu, mem: (gb * GB as f64) as u64 };
        let disk = |m: &str, used, total| Disk { mount: m.into(), used: used * GB, total: total * GB, read_ps: 3 << 20, write_ps: 1 << 20 };
        Snapshot {
            cpu: 15.0 + 40.0 * wave,
            cores: (0..16u32).map(|c| ((c * 37 + i) % 100) as f32).collect(),
            mem_used: 40 * GB,
            mem_total: 64 * GB,
            gpu: Some(Gpu {
                name: "Demo GPU".into(),
                usage: Some(60.0 * wave),
                mem_used: 4 * GB,
                mem_total: 10 * GB,
                celsius: Some(58),
                watts: Some(140),
            }),
            disks: vec![disk("C:", 600, 1000), disk("D:", 300, 2000)],
            net: Some(Net { name: "이더넷".into(), rx_ps: (wave * 9e6) as u64, tx_ps: 200_000 }),
            apps: vec![app("browser", 12.0, 6.0), app("editor", 5.0, 3.0), app("terminal", 3.0, 1.0)],
            process_count: 312,
            uptime: 200_000 + u64::from(i),
            ..Snapshot::default()
        }
    }

    pub fn output(i: u32) -> Output {
        let wave = (((i as f32) / 7.0).sin() + 1.0) / 2.0;
        Output {
            device: Some("스피커".into()),
            volume: 0.4,
            muted: false,
            apps: vec![SoundApp { name: "player".into(), peak: wave, volume: 1.0, muted: false }],
        }
    }

    pub fn board() -> Board {
        let mut b = Board::new();
        for i in 0..HISTORY_LEN {
            b.system(snapshot(i));
            b.output(output(i));
        }
        b.apply(Msg::Sockets(Sockets { open_ports: 21, local_ports: 34, connections: 86, remotes: 41, apps: 12 }));
        b.apply(Msg::Pings(Pings { gateway: Some(0.8), internet: Some(7.6) }));
        let now = eventlog::now();
        let quake = |mag, place: &str, ago, lat, lon| Quake { mag, place: place.into(), time: now - ago, lat, lon };
        b.apply(Msg::Quakes(Ok(vec![
            quake(4.4, "필리핀 Davao 동쪽 80km", 900, 7.0, 126.4),
            quake(5.8, "일본 Shinmachi 남동쪽 88km", 9000, 32.0, 141.0),
        ])));
        b.apply(Msg::Air(Ok(Air { temp: 3.0, humidity: 45.0, code: 3, wind: 3.2, from: 315.0 })));
        let session = |project: &str, status| Session {
            pid: 1,
            status,
            since: SystemTime::now(),
            started: SystemTime::now(),
            project: Some(project.into()),
            act: Some(brief::Act { pose: brief::Pose::Run, text: "테스트 돌리는 중".into() }),
            last: None,
            step: None,
            subagents: 0,
            jobs: vec![],
        };
        b.apply(Msg::Sessions(vec![session("demo-project-1", Status::Busy), session("demo-project-2", Status::Busy)]));
        b.apply(Msg::Repos(Repos {
            total: 8,
            dirty: vec![("demo-repo-1".into(), 12), ("demo-repo-2".into(), 3)],
            conflicts: vec![],
            ahead: 2,
            today: 5,
            failed: 0,
        }));
        b.apply(Msg::Usage(Usage {
            now: Some("browser".into()),
            apps: vec![("browser".into(), 9000), ("terminal".into(), 4000), ("editor".into(), 600)],
            recorded: true,
        }));
        b.apply(Msg::Watch(Some(Watch { fresh: 0, flagged: vec![] })));
        let ev = |ago, id, level, data: &[String]| {
            Event::new(now - ago, "Application".into(), 1, if id == 1000 { "Application Error" } else { "DCOM" }, id, level, data, "서버를 시작하지 못했습니다")
        };
        b.event(eventlog::Msg::Past(vec![ev(40_000, 1000, 2, &["demo.exe".to_owned()]), ev(5000, 10016, 3, &[])]));
        b.event(eventlog::Msg::PastDone);
        b
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use audio::App as SoundApp;
    use std::time::Duration;
    use system::{App, Disk, Gpu, Net};

    /// 화면 시험용 가짜 값. `bad`이면 문제가 여럿 있는 상태다.
    pub fn sample(bad: bool) -> Board {
        const GB: u64 = 1 << 30;
        let mut b = Board::new();
        let app = |name: &str, cpu, gb: f64| App { name: name.into(), count: 2, cpu, mem: (gb * GB as f64) as u64 };
        for i in 0..120 {
            let wave = ((i as f32 / 9.0).sin() + 1.0) / 2.0;
            let disk = |m: &str, used, total| Disk { mount: m.into(), used: used * GB, total: total * GB, read_ps: 3 << 20, write_ps: 1 << 20 };
            b.system(Snapshot {
                cpu: if bad { 97.0 } else { 15.0 + 40.0 * wave },
                cores: (0..16).map(|c| ((c * 37 + i) % 100) as f32).collect(),
                mem_used: 40 * GB,
                mem_total: 64 * GB,
                gpu: Some(Gpu {
                    name: "NVIDIA GeForce RTX 3080".into(),
                    usage: Some(60.0 * wave),
                    mem_used: 4 * GB,
                    mem_total: 10 * GB,
                    celsius: Some(if bad { 96 } else { 58 }),
                    watts: Some(140),
                }),
                disks: vec![disk("C:", 600, 1000), disk("D:", 300, 2000), disk("O:", if bad { 1960 } else { 1700 }, 2000)],
                net: Some(Net { name: "이더넷".into(), rx_ps: (wave * 9e6) as u64, tx_ps: 200_000 }),
                apps: vec![app("chrome", 12.0, 6.0), app("한글이름이아주긴프로그램이름입니다", 5.0, 9.0), app("code", 3.0, 2.0)],
                process_count: 312,
                uptime: 200_000,
                ..Snapshot::default()
            });
            b.output(Output {
                device: Some("스피커(Realtek)".into()),
                volume: 0.4,
                muted: false,
                apps: vec![SoundApp { name: "chrome".into(), peak: wave, volume: 1.0, muted: false }],
            });
        }
        b.apply(Msg::Sockets(Sockets { open_ports: 21, local_ports: 34, connections: 86, remotes: 41, apps: 12 }));
        b.apply(Msg::Pings(Pings { gateway: Some(0.8), internet: Some(7.6) }));
        if bad {
            for _ in 0..3 {
                b.apply(Msg::Pings(Pings { gateway: Some(0.8), internet: None }));
            }
        }
        let now = eventlog::now();
        let quake = |mag, place: &str, ago, lat, lon| Quake { mag, place: place.into(), time: now - ago, lat, lon };
        b.apply(Msg::Quakes(Ok(vec![
            quake(4.4, if bad { "한국 경주 남쪽 10km" } else { "필리핀 Davao 동쪽 80km" }, 900, if bad { 35.8 } else { 7.0 }, if bad { 129.2 } else { 126.4 }),
            quake(6.1, "일본 Shinmachi 남동쪽 88km", 9000, 32.0, 141.0),
        ])));
        b.apply(Msg::Air(Ok(Air { temp: -2.4, humidity: 45.0, code: 3, wind: 3.2, from: 315.0 })));
        let session = |project: &str, status| Session {
            pid: 1,
            status,
            since: SystemTime::now(),
            started: SystemTime::now(),
            project: Some(project.into()),
            act: Some(brief::Act { pose: brief::Pose::Run, text: "테스트 돌리는 중".into() }),
            last: None,
            step: None,
            subagents: 0,
            jobs: vec![],
        };
        let mut list = vec![session("arba-zip", Status::Busy), session("arba-dashboard-monitor-tui", Status::Busy)];
        if bad {
            list.insert(0, session("arba-erp", Status::Waiting));
        }
        b.apply(Msg::Sessions(list));
        b.apply(Msg::Repos(Repos {
            total: 22,
            dirty: vec![("arba-erp".into(), 34), ("topolio".into(), 3)],
            conflicts: if bad { vec!["topolio".into()] } else { vec![] },
            ahead: 4,
            today: 7,
            failed: 0,
        }));
        b.apply(Msg::Usage(Usage {
            now: Some("Google Chrome".into()),
            apps: vec![("Google Chrome".into(), 9000), ("Windows Terminal".into(), 4000), ("Code".into(), 600)],
            recorded: true,
        }));
        b.apply(Msg::Watch(Some(Watch { fresh: 2, flagged: if bad { vec!["demo.exe".into()] } else { vec![] } })));
        let ev = |ago, id, level, data: &[String]| {
            Event::new(now - ago, "Application".into(), 1, if id == 1000 { "Application Error" } else { "DCOM" }, id, level, data, "서버를 시작하지 못했습니다")
        };
        b.event(eventlog::Msg::Past(vec![
            ev(if bad { 600 } else { 40_000 }, 1000, 2, &["demo.exe".to_owned()]),
            ev(5000, 10016, 3, &[]),
            ev(200_000, 10016, 3, &[]),
        ]));
        b.event(eventlog::Msg::PastDone);
        b
    }

    #[test]
    fn calm_board_has_no_notice() {
        assert_eq!(sample(false).notices(), []);
        assert_eq!(sample(false).events.len(), 2, "하루가 지난 이벤트는 버린다");
    }

    #[test]
    fn troubles_are_listed_worst_first() {
        let list = sample(true).notices();
        assert!(list.is_sorted_by_key(|n| std::cmp::Reverse(n.level)));
        for p in [Panel::Cpu, Panel::Gpu, Panel::Disk, Panel::Network, Panel::Security, Panel::Events, Panel::Claude, Panel::Git, Panel::Earth] {
            assert!(list.iter().any(|n| n.panel == p), "{p:?}");
        }
        assert!(!list.iter().any(|n| n.panel == Panel::Memory));
    }

    #[test]
    fn ping_that_never_answers_is_not_an_outage() {
        let mut b = Board::new();
        for _ in 0..9 {
            b.apply(Msg::Pings(Pings::default()));
        }
        assert!(b.connected());
    }

    /// 실제 PC에서 모든 수집기가 첫 값을 내는지 본다. 인터넷이 필요한 것은 빼고 센다.
    #[test]
    fn live_feeds_arrive() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut hub = Hub::spawn(root).unwrap();
        let limit = Instant::now() + Duration::from_secs(60);
        let ready = |b: &Board| {
            b.sys.is_some() && b.sockets.is_some() && b.pings.is_some() && b.sessions.is_some()
                && b.repos.is_some() && b.usage.is_some() && b.sound.is_some() && b.events_ready
        };
        while !ready(&hub.board) && Instant::now() < limit {
            hub.poll();
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(ready(&hub.board));
        let r = hub.board.repos.as_ref().unwrap();
        println!("저장소 {} 변경 {} 실패 {}", r.total, r.dirty.len(), r.failed);
        println!("세션 {}", hub.board.sessions.as_ref().unwrap().len());
        println!("{:?} {:?}", hub.board.sockets, hub.board.pings);
    }
}
