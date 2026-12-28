//! 정밀 모드: 커널이 보내는 네트워크 이벤트(ETW)로 연결마다 실제 바이트를 센다.
//!
//! `Microsoft-Windows-Kernel-Network` 공급자를 쓰며 관리자 권한이 필요하다.
//! 패킷 내용은 이벤트에 들어 있지 않다. 주소, 포트, 크기만 온다.

use super::util::wide;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Diagnostics::Etw::{
    CONTROLTRACE_HANDLE, CloseTrace, ControlTraceW, EVENT_CONTROL_CODE_ENABLE_PROVIDER,
    EVENT_RECORD, EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_LOGFILEW, EVENT_TRACE_PROPERTIES,
    EVENT_TRACE_REAL_TIME_MODE, EnableTraceEx2, OpenTraceW, PROCESS_TRACE_MODE_EVENT_RECORD,
    PROCESS_TRACE_MODE_REAL_TIME, PROCESSTRACE_HANDLE, ProcessTrace, StartTraceW,
    TRACE_LEVEL_INFORMATION, WNODE_FLAG_TRACED_GUID,
};
use windows::core::{GUID, PCWSTR, PWSTR};

const PROVIDER: GUID = GUID::from_u128(0x7dd42a49_5329_4832_8dfd_43d979153a88);
const SESSION: &str = "arba-network-monitor-tui";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Flow {
    pub udp: bool,
    pub pid: u32,
    pub local: IpAddr,
    pub lport: u16,
    pub remote: IpAddr,
    pub rport: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bytes {
    pub rx: u64,
    pub tx: u64,
}

#[derive(Default)]
struct Shared {
    /// 이 PC 의 주소. 수신 이벤트는 버전에 따라 양쪽이 뒤바뀌어 와서 이걸로 바로잡는다.
    locals: HashSet<IpAddr>,
    flows: HashMap<Flow, Bytes>,
}

/// 켜져 있는 동안 이벤트를 모은다. 버리면 세션도 끝난다.
pub struct Tracer {
    shared: Arc<Mutex<Shared>>,
    session: CONTROLTRACE_HANDLE,
    consumer: PROCESSTRACE_HANDLE,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[repr(C)]
struct Properties {
    base: EVENT_TRACE_PROPERTIES,
    name: [u16; 64],
}

fn properties() -> Properties {
    let mut p = Properties { base: Default::default(), name: [0; 64] };
    p.base.Wnode.BufferSize = size_of::<Properties>() as u32;
    p.base.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    p.base.Wnode.ClientContext = 1;
    p.base.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    p.base.BufferSize = 64;
    p.base.MinimumBuffers = 8;
    p.base.MaximumBuffers = 64;
    p.base.FlushTimer = 1;
    p.base.LoggerNameOffset = std::mem::offset_of!(Properties, name) as u32;
    p
}

fn stop_session() {
    let name = wide(SESSION);
    let mut p = properties();
    unsafe {
        let _ = ControlTraceW(
            CONTROLTRACE_HANDLE::default(),
            PCWSTR(name.as_ptr()),
            &mut p.base,
            EVENT_TRACE_CONTROL_STOP,
        );
    }
}

fn check(code: WIN32_ERROR, what: &str) -> Result<(), String> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("{what}: {}", code.to_hresult().message()))
    }
}

impl Tracer {
    pub fn start() -> Result<Self, String> {
        let name = wide(SESSION);
        let shared = Arc::new(Mutex::new(Shared::default()));
        unsafe {
            let mut session = CONTROLTRACE_HANDLE::default();
            let mut p = properties();
            let mut code = StartTraceW(&mut session, PCWSTR(name.as_ptr()), &mut p.base);
            if code == ERROR_ALREADY_EXISTS {
                // 지난번에 비정상 종료하면 세션이 남는다. 정리하고 다시 연다.
                stop_session();
                p = properties();
                code = StartTraceW(&mut session, PCWSTR(name.as_ptr()), &mut p.base);
            }
            check(code, "ETW 세션을 열지 못했습니다")?;

            let enabled = EnableTraceEx2(
                session,
                &PROVIDER,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                TRACE_LEVEL_INFORMATION as u8,
                0,
                0,
                0,
                None,
            );
            if let Err(e) = check(enabled, "네트워크 이벤트를 켜지 못했습니다") {
                stop_session();
                return Err(e);
            }

            let mut logfile = EVENT_TRACE_LOGFILEW {
                LoggerName: PWSTR(name.as_ptr() as *mut _),
                ..Default::default()
            };
            logfile.Anonymous1.ProcessTraceMode =
                PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
            logfile.Anonymous2.EventRecordCallback = Some(on_event);
            // 콜백이 도는 동안 살아 있도록 참조 하나를 스레드에 넘긴다.
            let context = Arc::into_raw(shared.clone());
            logfile.Context = context as *mut _;
            let consumer = OpenTraceW(&mut logfile);
            if consumer.Value == u64::MAX {
                drop(Arc::from_raw(context));
                stop_session();
                return Err("이벤트를 읽지 못했습니다".into());
            }
            let ctx = context as usize;
            let thread = std::thread::Builder::new()
                .name("etw".into())
                .spawn(move || {
                    // 세션이 멈출 때까지 돌아오지 않는다.
                    let _ = ProcessTrace(&[consumer], None, None);
                    drop(Arc::from_raw(ctx as *const Mutex<Shared>));
                })
                .map_err(|e| e.to_string())?;
            Ok(Self { shared, session, consumer, thread: Some(thread) })
        }
    }

    pub fn set_locals(&self, addrs: impl IntoIterator<Item = IpAddr>) {
        let mut s = self.shared.lock().unwrap();
        s.locals.clear();
        s.locals.extend(addrs);
    }

    /// 지난번에 부른 뒤로 쌓인 바이트를 가져가고 비운다.
    pub fn drain(&self) -> HashMap<Flow, Bytes> {
        std::mem::take(&mut self.shared.lock().unwrap().flows)
    }
}

impl Drop for Tracer {
    fn drop(&mut self) {
        let mut p = properties();
        unsafe {
            let _ =
                ControlTraceW(self.session, PCWSTR::null(), &mut p.base, EVENT_TRACE_CONTROL_STOP);
            let _ = CloseTrace(self.consumer);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    unsafe {
        let r = &*record;
        if r.EventHeader.ProviderId != PROVIDER || r.UserData.is_null() || r.UserContext.is_null() {
            return;
        }
        let data = std::slice::from_raw_parts(r.UserData.cast::<u8>(), r.UserDataLength as usize);
        let Some(ev) = parse(r.EventHeader.EventDescriptor.Id, data) else { return };
        let shared = &*(r.UserContext as *const Mutex<Shared>);
        let Ok(mut s) = shared.lock() else { return };
        let flow = ev.flow(&s.locals);
        let b = s.flows.entry(flow).or_default();
        if ev.received {
            b.rx += ev.size as u64;
        } else {
            b.tx += ev.size as u64;
        }
    }
}

#[derive(Debug, PartialEq)]
struct Event {
    udp: bool,
    received: bool,
    pid: u32,
    size: u32,
    dst: (IpAddr, u16),
    src: (IpAddr, u16),
}

impl Event {
    fn flow(&self, locals: &HashSet<IpAddr>) -> Flow {
        // 보통은 src 가 이 PC 다. 받은 이벤트인데 dst 만 이 PC 주소면 뒤집는다.
        let swap = !locals.contains(&self.src.0) && locals.contains(&self.dst.0);
        let (l, r) = if swap { (self.dst, self.src) } else { (self.src, self.dst) };
        Flow { udp: self.udp, pid: self.pid, local: l.0, lport: l.1, remote: r.0, rport: r.1 }
    }
}

/// 이벤트 본문 풀기. 배치는 공급자 매니페스트에 적힌 순서 그대로다.
fn parse(id: u16, d: &[u8]) -> Option<Event> {
    let (udp, received, v6) = match id {
        10 => (false, false, false),
        11 => (false, true, false),
        26 => (false, false, true),
        27 => (false, true, true),
        42 => (true, false, false),
        43 => (true, true, false),
        58 => (true, false, true),
        59 => (true, true, true),
        _ => return None,
    };
    let u32_at = |o: usize| Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?));
    let port_at = |o: usize| Some(u16::from_be_bytes(d.get(o..o + 2)?.try_into().ok()?));
    let ip_at = |o: usize| -> Option<IpAddr> {
        Some(if v6 {
            Ipv6Addr::from(<[u8; 16]>::try_from(d.get(o..o + 16)?).ok()?).to_canonical()
        } else {
            IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(d.get(o..o + 4)?).ok()?))
        })
    };
    let w = if v6 { 16 } else { 4 };
    Some(Event {
        udp,
        received,
        pid: u32_at(0)?,
        size: u32_at(4)?,
        dst: (ip_at(8)?, port_at(8 + 2 * w)?),
        src: (ip_at(8 + w)?, port_at(10 + 2 * w)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v4_event(dst: [u8; 4], src: [u8; 4], dport: u16, sport: u16) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend(4321u32.to_le_bytes());
        d.extend(1500u32.to_le_bytes());
        d.extend(dst);
        d.extend(src);
        d.extend(dport.to_be_bytes());
        d.extend(sport.to_be_bytes());
        d.extend([0u8; 8]);
        d
    }

    #[test]
    fn parses_tcp_send() {
        let ev = parse(10, &v4_event([1, 1, 1, 1], [192, 168, 0, 5], 443, 50000)).unwrap();
        assert_eq!((ev.pid, ev.size, ev.udp, ev.received), (4321, 1500, false, false));
        let flow = ev.flow(&HashSet::from(["192.168.0.5".parse().unwrap()]));
        assert_eq!((flow.rport, flow.lport), (443, 50000));
        assert_eq!(flow.remote, "1.1.1.1".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn swapped_receive_is_corrected() {
        let locals = HashSet::from(["192.168.0.5".parse().unwrap()]);
        let normal = parse(43, &v4_event([1, 1, 1, 1], [192, 168, 0, 5], 443, 50000)).unwrap();
        let swapped = parse(43, &v4_event([192, 168, 0, 5], [1, 1, 1, 1], 50000, 443)).unwrap();
        assert_eq!(normal.flow(&locals), swapped.flow(&locals));
    }

    #[test]
    fn parses_v6_and_rejects_short_data() {
        let mut d = Vec::new();
        d.extend(7u32.to_le_bytes());
        d.extend(99u32.to_le_bytes());
        d.extend("2606:4700::1111".parse::<Ipv6Addr>().unwrap().octets());
        d.extend("fe80::1".parse::<Ipv6Addr>().unwrap().octets());
        d.extend(443u16.to_be_bytes());
        d.extend(6000u16.to_be_bytes());
        let ev = parse(58, &d).unwrap();
        assert!(ev.udp && !ev.received);
        assert_eq!((ev.dst.1, ev.src.1), (443, 6000));
        assert!(parse(58, &d[..30]).is_none());
        assert!(parse(12, &d).is_none());
    }

    #[test]
    fn without_admin_it_reports_an_error() {
        if !crate::win::is_elevated() {
            assert!(Tracer::start().is_err());
        }
    }
}
