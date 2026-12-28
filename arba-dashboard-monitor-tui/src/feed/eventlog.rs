//! Windows 이벤트 로그 읽기. 조회와 구독만 하고 로그를 바꾸는 함수는 쓰지 않는다.

// Windows API의 상수 이름을 그대로 쓴다.
#![allow(non_upper_case_globals)]

use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    io,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_ITEMS, FILETIME, HANDLE, SYSTEMTIME,
        },
        System::{
            EventLog::*,
            Threading::{CreateEventW, INFINITE, ResetEvent, WaitForSingleObject},
            Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
        },
    },
    core::{Error, HSTRING, PCWSTR, Result},
};

use crate::feed::event::Event;

pub const DAYS: i64 = 7;
/// 지난 기록에서 읽는 최대 건수. 최근 것부터 읽는다.
const MAX_PAST: usize = 5000;
const BATCH: usize = 64;
/// 1601년부터 1970년까지의 초
const EPOCH: i64 = 11_644_473_600;

pub enum Msg {
    /// 지난 기록. 최신순으로 나눠서 온다.
    Past(Vec<Event>),
    PastDone,
    /// 방금 생긴 이벤트
    Live(Event),
    Failed(String),
}

pub fn spawn() -> io::Result<Receiver<Msg>> {
    let (tx, rx) = channel();
    thread::Builder::new().name("eventlog".into()).spawn(move || {
        if let Err(e) = collect(&tx) {
            // 받는 쪽이 없으면 프로그램이 끝나는 중이다.
            let _ = tx.send(Msg::Failed(crate::feed::event::clean(&e.message())));
        }
    })?;
    Ok(rx)
}

fn collect(tx: &Sender<Msg>) -> Result<()> {
    let mut reader = Reader::new()?;
    // 읽는 사이에 생긴 것을 놓치지 않도록 구독을 먼저 시작하고 겹친 것은 버린다.
    let signal = Signal::new()?;
    let live = subscribe(&signal, EvtSubscribeToFutureEvents)?;
    let past = unsafe {
        Evt(EvtQuery(
            None,
            PCWSTR::null(),
            &query(Some(DAYS)),
            EvtQueryChannelPath.0 | EvtQueryReverseDirection.0 | EvtQueryTolerateQueryErrors.0,
        )?)
    };
    let mut seen = HashSet::new();
    while seen.len() < MAX_PAST {
        let events = reader.next(&past)?;
        if events.is_empty() {
            break;
        }
        seen.extend(events.iter().map(|e| (e.channel.clone(), e.record)));
        if tx.send(Msg::Past(events)).is_err() {
            return Ok(());
        }
    }
    drop(past);
    if tx.send(Msg::PastDone).is_err() {
        return Ok(());
    }
    loop {
        unsafe {
            WaitForSingleObject(signal.0, INFINITE);
            // 읽기 전에 내려야 읽는 도중에 온 신호가 남는다.
            ResetEvent(signal.0)?;
        }
        loop {
            let events = reader.next(&live)?;
            if events.is_empty() {
                break;
            }
            for e in events {
                if !seen.contains(&(e.channel.clone(), e.record)) && tx.send(Msg::Live(e)).is_err() {
                    return Ok(());
                }
            }
        }
    }
}

/// 심각, 오류, 경고만 고른다.
fn query(days: Option<i64>) -> HSTRING {
    let time = days.map_or(String::new(), |d| {
        format!(" and TimeCreated[timediff(@SystemTime) &lt;= {}]", d * 86_400_000)
    });
    let select = |path| {
        format!("<Select Path=\"{path}\">*[System[(Level=1 or Level=2 or Level=3){time}]]</Select>")
    };
    let (system, app) = (select("System"), select("Application"));
    HSTRING::from(format!("<QueryList><Query Id=\"0\">{system}{app}</Query></QueryList>"))
}

fn subscribe(signal: &Signal, from: EVT_SUBSCRIBE_FLAGS) -> Result<Evt> {
    let flags = from.0 | EvtSubscribeTolerateQueryErrors.0;
    unsafe { EvtSubscribe(None, Some(signal.0), PCWSTR::null(), &query(None), None, None, None, flags) }
        .map(Evt)
}

struct Evt(EVT_HANDLE);

impl Drop for Evt {
    fn drop(&mut self) {
        // 실패해도 할 수 있는 일이 없다.
        let _ = unsafe { EvtClose(self.0) };
    }
}

struct Signal(HANDLE);

impl Signal {
    fn new() -> Result<Self> {
        unsafe { CreateEventW(None, true, true, PCWSTR::null()) }.map(Self)
    }
}

impl Drop for Signal {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Reader {
    system: Evt,
    user: Evt,
    /// 메시지 틀. 여는 데 오래 걸려서 남겨 둔다. 없는 원본은 None.
    publishers: HashMap<String, Option<Evt>>,
    /// EVT_VARIANT는 8바이트 정렬이 필요하다.
    values: Vec<u64>,
    text: Vec<u16>,
}

impl Reader {
    fn new() -> Result<Self> {
        unsafe {
            Ok(Self {
                system: Evt(EvtCreateRenderContext(None, EvtRenderContextSystem.0)?),
                user: Evt(EvtCreateRenderContext(None, EvtRenderContextUser.0)?),
                publishers: HashMap::new(),
                values: vec![0; 512],
                text: vec![0; 2048],
            })
        }
    }

    /// 다음 묶음. 더 없으면 비어 있다.
    fn next(&mut self, set: &Evt) -> Result<Vec<Event>> {
        let mut raw = [0isize; BATCH];
        let mut out = Vec::new();
        // 묶음 전체를 읽지 못했을 뿐인데 끝난 것으로 보이지 않도록 다음 묶음까지 간다.
        while out.is_empty() {
            let mut got = 0;
            if let Err(e) = unsafe { EvtNext(set.0, &mut raw, 0, 0, &mut got) } {
                let timeout = windows::Win32::Foundation::ERROR_TIMEOUT.to_hresult();
                if e.code() == ERROR_NO_MORE_ITEMS.to_hresult() || e.code() == timeout {
                    return Ok(out);
                }
                return Err(e);
            }
            let handles: Vec<Evt> = raw[..got as usize].iter().map(|&h| Evt(EVT_HANDLE(h))).collect();
            // 읽는 사이 로그에서 밀려난 이벤트는 건너뛴다.
            out.extend(handles.iter().filter_map(|h| self.read(h).ok()));
        }
        Ok(out)
    }

    fn read(&mut self, h: &Evt) -> Result<Event> {
        let (provider, id, level, time, record, channel) = {
            let v = render(&self.system, h, &mut self.values)?;
            let at = |id: EVT_SYSTEM_PROPERTY_ID| v.get(id.0 as usize);
            let num = |id| at(id).and_then(number).unwrap_or(0);
            (
                at(EvtSystemProviderName).map(text).unwrap_or_default(),
                num(EvtSystemEventID) as u32,
                num(EvtSystemLevel) as u8,
                (num(EvtSystemTimeCreated) / 10_000_000) as i64 - EPOCH,
                num(EvtSystemEventRecordId),
                at(EvtSystemChannel).map(text).unwrap_or_default(),
            )
        };
        let data: Vec<String> = render(&self.user, h, &mut self.values)?.iter().map(text).collect();
        let message = self.message(&provider, h).unwrap_or_else(|| data.join("\n"));
        Ok(Event::new(time, channel, record, &provider, id, level, &data, &message))
    }

    fn message(&mut self, provider: &str, h: &Evt) -> Option<String> {
        let meta = self.publishers.entry(provider.to_owned()).or_insert_with(|| {
            unsafe { EvtOpenPublisherMetadata(None, &HSTRING::from(provider), PCWSTR::null(), 0, 0) }
                .ok()
                .map(Evt)
        });
        let meta = meta.as_ref()?.0;
        loop {
            let mut used = 0;
            let flags = EvtFormatMessageEvent.0;
            let done = unsafe {
                EvtFormatMessage(Some(meta), Some(h.0), 0, None, flags, Some(&mut self.text), &mut used)
            };
            match done {
                Err(e) if too_small(&e) && used as usize > self.text.len() => {
                    self.text.resize(used as usize, 0);
                }
                Err(_) => return None,
                Ok(()) => {
                    let s = &self.text[..(used as usize).min(self.text.len())];
                    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
                    return Some(String::from_utf16_lossy(&s[..end]));
                }
            }
        }
    }
}

fn too_small(e: &Error) -> bool {
    e.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult()
}

/// 돌려준 값 안의 포인터는 `buf`를 가리키므로 다음 호출 전까지만 쓸 수 있다.
fn render<'a>(context: &Evt, h: &Evt, buf: &'a mut Vec<u64>) -> Result<&'a [EVT_VARIANT]> {
    let (mut used, mut count) = (0, 0);
    loop {
        let size = (buf.len() * 8) as u32;
        let ptr = buf.as_mut_ptr().cast::<c_void>();
        let flags = EvtRenderEventValues.0;
        let done =
            unsafe { EvtRender(Some(context.0), h.0, flags, size, Some(ptr), &mut used, &mut count) };
        match done {
            Err(e) if too_small(&e) && used > size => buf.resize((used as usize).div_ceil(8), 0),
            Err(e) => return Err(e),
            // 성공하면 버퍼 앞부분에 EVT_VARIANT가 count개 들어 있다.
            Ok(()) => return Ok(unsafe { std::slice::from_raw_parts(buf.as_ptr().cast(), count as usize) }),
        }
    }
}

fn number(v: &EVT_VARIANT) -> Option<u64> {
    let u = &v.Anonymous;
    // Type이 알려 준 칸만 읽는다.
    unsafe {
        Some(match EVT_VARIANT_TYPE(v.Type as i32) {
            EvtVarTypeByte => u.ByteVal.into(),
            EvtVarTypeUInt16 => u.UInt16Val.into(),
            EvtVarTypeUInt32 | EvtVarTypeHexInt32 => u.UInt32Val.into(),
            EvtVarTypeUInt64 | EvtVarTypeHexInt64 | EvtVarTypeFileTime => u.UInt64Val,
            _ => return None,
        })
    }
}

fn text(v: &EVT_VARIANT) -> String {
    unsafe {
        match EVT_VARIANT_TYPE(v.Type as i32) {
            EvtVarTypeString if !v.Anonymous.StringVal.is_null() => {
                String::from_utf16_lossy(v.Anonymous.StringVal.as_wide())
            }
            EvtVarTypeHexInt32 | EvtVarTypeHexInt64 => {
                number(v).map(|n| format!("0x{n:x}")).unwrap_or_default()
            }
            _ => number(v).map(|n| n.to_string()).unwrap_or_default(),
        }
    }
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// 이 PC 시간대의 (월, 일, 시, 분, 초)
pub fn local(time: i64) -> [u16; 5] {
    let ticks = (time + EPOCH).max(0) as u64 * 10_000_000;
    let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut t) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        if FileTimeToSystemTime(&file, &mut utc).is_err()
            || SystemTimeToTzSpecificLocalTime(None, &utc, &mut t).is_err()
        {
            return [0; 5];
        }
    }
    [t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 실제 PC의 로그를 읽는다. 로그가 텅 빈 PC에서도 통과한다.
    #[test]
    fn reads_this_pc() {
        let rx = spawn().unwrap();
        let mut all = Vec::new();
        loop {
            match rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap() {
                Msg::Past(e) => all.extend(e),
                Msg::PastDone => break,
                Msg::Live(_) => {}
                Msg::Failed(e) => panic!("{e}"),
            }
        }
        let now = now();
        for e in &all {
            assert!(e.time <= now + 60 && e.time >= now - DAYS * 86_400 - 60, "{}", e.time);
            assert!(!e.provider.is_empty() && !e.title.is_empty() && e.record > 0);
            assert!(e.channel == "System" || e.channel == "Application", "{}", e.channel);
        }
        println!("{}건", all.len());
    }

    /// 실시간과 같은 구독을 가장 오래된 기록부터 시작해서 신호와 읽기가 되는지 본다.
    #[test]
    fn subscription_delivers() {
        let signal = Signal::new().unwrap();
        let set = subscribe(&signal, EvtSubscribeStartAtOldestRecord).unwrap();
        unsafe { WaitForSingleObject(signal.0, 5000) };
        let events = Reader::new().unwrap().next(&set).unwrap();
        println!("구독 첫 묶음 {}건", events.len());
        assert!(events.iter().all(|e| e.record > 0));
    }

    #[test]
    fn local_time() {
        let [month, day, hour, ..] = local(1_700_000_000);
        // 2023-11-14 22:13:20 UTC
        assert!(month == 11 && (14..=15).contains(&day) && hour < 24);
    }
}
