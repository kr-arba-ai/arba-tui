//! 1초마다 네트워크 상태를 모아 화면 쪽으로 보낸다.

use crate::{
    geo::{Geo, Place},
    names,
    scope::{Scope, scope},
    win::{
        self,
        etw::{Bytes, Flow, Tracer},
        icmp::{self, Echo},
        iface,
        procs::{self, DosPaths},
        sockets::{SocketReader, TcpState},
    },
};
use std::{
    collections::{HashMap, HashSet},
    io,
    net::IpAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, channel},
    },
    thread,
    time::{Duration, Instant},
};

const TICK: Duration = Duration::from_secs(1);
/// 이만큼 조용하면 UDP 통신이 끝난 것으로 본다.
const UDP_IDLE: Duration = Duration::from_secs(20);
const INTERNET: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(1, 1, 1, 1));

#[derive(Clone, Debug, Default)]
pub struct Net {
    pub name: String,
    pub device: String,
    pub addr: Option<IpAddr>,
    pub gateway: Option<IpAddr>,
    pub dns: Option<IpAddr>,
    pub link_bps: u64,
    pub rx_ps: u64,
    pub tx_ps: u64,
    /// 프로그램을 켠 뒤로 주고받은 양
    pub rx_sum: u64,
    pub tx_sum: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Ping {
    #[default]
    Waiting,
    Reply(f32),
    Lost,
}

#[derive(Clone, Debug)]
pub struct Conn {
    pub app: String,
    pub ip: IpAddr,
    pub port: u16,
    pub udp: bool,
    pub scope: Scope,
    pub host: Option<String>,
    pub place: Option<Place>,
    pub since: Instant,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    pub name: String,
    pub conns: usize,
    /// 초당 바이트. 관리자 권한일 때만 채워진다.
    pub rx_ps: u64,
    pub tx_ps: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Counts {
    pub established: usize,
    pub listening: usize,
    pub closing: usize,
    pub udp: usize,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub net: Option<Net>,
    pub gateway_ping: Ping,
    /// 사용자가 켰을 때만 값이 있다.
    pub internet_ping: Option<Ping>,
    /// 새로 생긴 연결이 앞에 온다.
    pub conns: Vec<Conn>,
    pub apps: Vec<App>,
    pub counts: Counts,
    /// 앱별 속도를 재고 있는지
    pub precise: bool,
    pub has_geo: bool,
}

#[derive(Default)]
struct Pings {
    gateway: Option<IpAddr>,
    gateway_ping: Ping,
    internet_ping: Ping,
}

/// 돌려주는 스위치를 켜면 인터넷 지연도 잰다.
pub fn spawn() -> io::Result<(Receiver<Snapshot>, Arc<AtomicBool>)> {
    let internet = Arc::new(AtomicBool::new(false));
    let pings = Arc::new(Mutex::new(Pings::default()));
    let names = names::spawn()?;

    let (shared, on) = (pings.clone(), internet.clone());
    thread::Builder::new().name("ping".into()).spawn(move || ping_loop(&shared, &on))?;

    let (tx, rx) = channel();
    let on = internet.clone();
    thread::Builder::new().name("collect".into()).spawn(move || {
        let mut c = Collector::new(names);
        loop {
            let started = Instant::now();
            if tx.send(c.collect(&pings, on.load(Ordering::Relaxed))).is_err() {
                return;
            }
            thread::sleep(TICK.saturating_sub(started.elapsed()));
        }
    })?;
    Ok((rx, internet))
}

fn ping_loop(shared: &Mutex<Pings>, internet: &AtomicBool) {
    let ping = |ip| match icmp::echo(ip, 128, 1000) {
        Echo::Reached { rtt_ms, .. } => Ping::Reply(rtt_ms),
        _ => Ping::Lost,
    };
    loop {
        let gateway = shared.lock().unwrap().gateway;
        let near = gateway.map_or(Ping::Waiting, ping);
        let far = if internet.load(Ordering::Relaxed) { ping(INTERNET) } else { Ping::Waiting };
        {
            let mut s = shared.lock().unwrap();
            s.gateway_ping = near;
            s.internet_ping = far;
        }
        // 공유기 주소를 아직 모르면 곧 다시 본다.
        thread::sleep(if gateway.is_some() { 2 * TICK } else { TICK / 4 });
    }
}

type Key = (bool, u32, u16, IpAddr, u16);

struct Collector {
    names: names::Names,
    geo: Option<Geo>,
    tracer: Option<Tracer>,
    sockets: SocketReader,
    apps: AppNames,
    meter: Meter,
    since: HashMap<Key, Instant>,
    /// 정밀 모드에서만 보이는 UDP 상대와 마지막으로 통신한 때
    udp: HashMap<Key, Instant>,
    last: Instant,
}

impl Collector {
    fn new(names: names::Names) -> Self {
        Self {
            names,
            geo: Geo::find(),
            // 권한이 없거나 실패하면 앱별 속도 없이 돈다.
            tracer: win::is_elevated().then(Tracer::start).and_then(Result::ok),
            sockets: SocketReader::default(),
            apps: AppNames::default(),
            meter: Meter::default(),
            since: HashMap::new(),
            udp: HashMap::new(),
            last: Instant::now(),
        }
    }

    fn collect(&mut self, pings: &Mutex<Pings>, internet: bool) -> Snapshot {
        let now = Instant::now();
        let secs = (now - self.last).as_secs_f64().max(0.001);
        self.last = now;

        let adapters = iface::adapters();
        let net = self.meter.read(&adapters, now);
        let (gateway_ping, internet_ping) = {
            let mut p = pings.lock().unwrap();
            let gateway = net.as_ref().and_then(|n| n.gateway);
            if p.gateway != gateway {
                p.gateway = gateway;
                p.gateway_ping = Ping::Waiting;
            }
            (p.gateway_ping, internet.then_some(p.internet_ping))
        };

        let (mut tcp, mut udp) = (Vec::new(), Vec::new());
        self.sockets.tcp(&mut tcp);
        self.sockets.udp(&mut udp);
        let mut counts = Counts { udp: udp.len(), ..Counts::default() };
        let mut keys: Vec<Key> = Vec::new();
        for r in &tcp {
            match r.state {
                TcpState::Listen => counts.listening += 1,
                TcpState::Established => {
                    counts.established += 1;
                    keys.push((false, r.pid, r.lport, r.raddr, r.rport));
                }
                TcpState::Closed => {}
                _ => counts.closing += 1,
            }
        }

        let flows = self.tracer.as_ref().map_or_else(HashMap::new, |t| {
            t.set_locals(adapters.iter().flat_map(|a| a.addrs.iter().copied()));
            t.drain()
        });
        for f in flows.keys().filter(|f| f.udp) {
            self.udp.insert((true, f.pid, f.lport, f.remote, f.rport), now);
        }
        self.udp.retain(|_, seen| now - *seen < UDP_IDLE);
        keys.extend(self.udp.keys().copied());

        let live: HashSet<Key> = keys.iter().copied().collect();
        self.since.retain(|k, _| live.contains(k));

        let names = self.names.lock().unwrap();
        let mut conns = Vec::with_capacity(keys.len());
        for key in live {
            let (udp, pid, _, ip, port) = key;
            let Some(scope) = scope(ip).filter(|s| *s != Scope::Loopback) else { continue };
            let public = scope == Scope::Public;
            conns.push(Conn {
                app: self.apps.name(pid),
                ip,
                port,
                udp,
                scope,
                host: names.get(&ip).cloned(),
                place: self.geo.as_mut().filter(|_| public).and_then(|g| g.lookup(ip)),
                since: *self.since.entry(key).or_insert(now),
            });
        }
        drop(names);
        conns.sort_by(|a, b| {
            b.since.cmp(&a.since).then_with(|| (&a.app, a.ip, a.port).cmp(&(&b.app, b.ip, b.port)))
        });
        let apps = by_app(&conns, &flows, secs, |pid| self.apps.name(pid));
        Snapshot {
            net,
            gateway_ping,
            internet_ping,
            conns,
            apps,
            counts,
            precise: self.tracer.is_some(),
            has_geo: self.geo.is_some(),
        }
    }
}

/// 앱마다 연결 수와 속도를 더해 많은 순서로 늘어놓는다.
fn by_app(
    conns: &[Conn],
    flows: &HashMap<Flow, Bytes>,
    secs: f64,
    mut name: impl FnMut(u32) -> String,
) -> Vec<App> {
    let mut map: HashMap<String, (usize, Bytes)> = HashMap::new();
    for c in conns {
        map.entry(c.app.clone()).or_default().0 += 1;
    }
    for (f, b) in flows {
        if matches!(scope(f.remote), None | Some(Scope::Loopback)) {
            continue;
        }
        let sum = &mut map.entry(name(f.pid)).or_default().1;
        sum.rx += b.rx;
        sum.tx += b.tx;
    }
    let mut out: Vec<App> = map
        .into_iter()
        .map(|(name, (conns, b))| App {
            name,
            conns,
            rx_ps: (b.rx as f64 / secs) as u64,
            tx_ps: (b.tx as f64 / secs) as u64,
        })
        .collect();
    out.sort_by(|a, b| {
        (b.rx_ps + b.tx_ps, b.conns).cmp(&(a.rx_ps + a.tx_ps, a.conns)).then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// 인터넷으로 나가는 어댑터의 누적 바이트로 속도를 구한다.
#[derive(Default)]
struct Meter {
    last: Option<(u32, u64, u64, Instant)>,
    rx_sum: u64,
    tx_sum: u64,
}

impl Meter {
    fn read(&mut self, adapters: &[iface::Adapter], now: Instant) -> Option<Net> {
        let index = iface::primary_index()?;
        let a = adapters.iter().find(|a| a.index == index)?;
        let c = iface::counters().into_iter().find(|c| c.index == index)?;
        let (rx_ps, tx_ps) = self.step(index, c.rx, c.tx, now);
        let v4_first = |list: &[IpAddr]| {
            list.iter().find(|i| i.is_ipv4()).or(list.first()).copied()
        };
        Some(Net {
            name: a.name.clone(),
            device: a.desc.clone(),
            addr: v4_first(&a.addrs),
            gateway: v4_first(&a.gateways),
            dns: v4_first(&a.dns),
            link_bps: c.link_bps,
            rx_ps,
            tx_ps,
            rx_sum: self.rx_sum,
            tx_sum: self.tx_sum,
        })
    }

    fn step(&mut self, index: u32, rx: u64, tx: u64, now: Instant) -> (u64, u64) {
        let before = self.last.replace((index, rx, tx, now));
        // 어댑터가 바뀌었거나 카운터가 처음으로 돌아갔으면 새로 센다.
        let Some((_, rx0, tx0, at)) =
            before.filter(|b| b.0 == index && b.1 <= rx && b.2 <= tx && b.3 < now)
        else {
            return (0, 0);
        };
        let secs = (now - at).as_secs_f64();
        self.rx_sum += rx - rx0;
        self.tx_sum += tx - tx0;
        (((rx - rx0) as f64 / secs) as u64, ((tx - tx0) as f64 / secs) as u64)
    }
}

/// PID → 화면에 보일 이름. PID 는 재사용되므로 경로가 같은지 매번 확인한다.
#[derive(Default)]
struct AppNames {
    known: HashMap<u32, (Option<String>, String)>,
    dos: Option<DosPaths>,
}

impl AppNames {
    fn name(&mut self, pid: u32) -> String {
        match pid {
            0 => return "알 수 없음".into(),
            4 => return "Windows 시스템".into(),
            _ => {}
        }
        let path = procs::nt_image_path(pid);
        if let Some((p, name)) = self.known.get(&pid)
            && *p == path
        {
            return name.clone();
        }
        let name = self.identify(pid, path.as_deref());
        if self.known.len() > 4000 {
            self.known.clear();
        }
        self.known.insert(pid, (path, name.clone()));
        name
    }

    fn identify(&mut self, pid: u32, nt: Option<&str>) -> String {
        let path = match nt {
            Some(nt) => self.dos.get_or_insert_with(DosPaths::load).to_dos(nt),
            None => procs::process_names().remove(&pid).unwrap_or_default(),
        };
        let stem = stem(&path);
        if stem.eq_ignore_ascii_case("svchost")
            && let Some(service) = procs::services().remove(&pid).and_then(|s| s.into_iter().min())
        {
            return service;
        }
        if stem.is_empty() { "알 수 없음".into() } else { stem.to_owned() }
    }
}

fn stem(path: &str) -> &str {
    let file = path.rsplit('\\').next().unwrap_or(path);
    match file.rsplit_once('.') {
        Some((name, ext)) if ext.eq_ignore_ascii_case("exe") => name,
        _ => file,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exe_names() {
        assert_eq!(stem("C:\\앱\\chrome.exe"), "chrome");
        assert_eq!(stem("Registry"), "Registry");
        assert_eq!(stem("a.b.EXE"), "a.b");
    }

    #[test]
    fn meter_handles_adapter_change_and_reset() {
        let t = Instant::now();
        let mut m = Meter::default();
        assert_eq!(m.step(1, 1000, 100, t), (0, 0));
        assert_eq!(m.step(1, 3000, 300, t + Duration::from_secs(2)), (1000, 100));
        // 다른 어댑터의 누적값과 빼지 않는다.
        assert_eq!(m.step(2, 9_000_000, 9, t + Duration::from_secs(3)), (0, 0));
        assert_eq!(m.step(2, 5, 5, t + Duration::from_secs(4)), (0, 0));
        assert_eq!((m.rx_sum, m.tx_sum), (2000, 200));
    }

    #[test]
    fn app_rates_skip_loopback() {
        let flow = |pid, remote: &str| Flow {
            udp: false,
            pid,
            local: "192.168.0.2".parse().unwrap(),
            lport: 1,
            remote: remote.parse().unwrap(),
            rport: 443,
        };
        let flows = HashMap::from([
            (flow(1, "8.8.8.8"), Bytes { rx: 4000, tx: 200 }),
            (flow(1, "8.8.4.4"), Bytes { rx: 2000, tx: 0 }),
            (flow(2, "127.0.0.1"), Bytes { rx: 9999, tx: 9999 }),
        ]);
        let apps = by_app(&[], &flows, 2.0, |pid| format!("앱{pid}"));
        assert_eq!(apps, [App { name: "앱1".into(), conns: 0, rx_ps: 3000, tx_ps: 100 }]);
    }

    #[test]
    fn collects_from_this_pc() {
        let mut c = Collector::new(names::Names::default());
        let s = c.collect(&Mutex::new(Pings::default()), false);
        assert!(s.counts.listening > 0);
        assert!(s.conns.iter().all(|c| c.scope != Scope::Loopback && !c.app.is_empty()));
    }
}
