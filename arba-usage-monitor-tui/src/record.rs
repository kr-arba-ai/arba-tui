//! 사용 기록 저장과 읽기. 날짜마다 텍스트 파일 하나이고, 한 줄이 "시작 끝 앱 이름"이다.

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::Duration,
};

use chrono::{Local, NaiveDate, NaiveDateTime, Timelike};

use crate::win::Watcher;

pub const DAY: u32 = 86400;
/// 이보다 오래 끊기면(절전 등) 이어서 쓴 것으로 보지 않는다.
const MAX_GAP: u32 = 5;
/// 창을 그냥 닫아도 이만큼만 잃도록 쓰는 중인 줄을 자주 고친다.
const SAVE_EVERY: u32 = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seg {
    /// 자정부터 센 초.
    pub start: u32,
    pub end: u32,
    pub app: String,
}

pub fn load(dir: &Path, date: NaiveDate) -> io::Result<Vec<Seg>> {
    match fs::read(file(dir, date)) {
        Ok(data) => Ok(String::from_utf8_lossy(&data).lines().filter_map(parse).collect()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn file(dir: &Path, date: NaiveDate) -> PathBuf {
    dir.join(format!("{date}.txt"))
}

fn parse(line: &str) -> Option<Seg> {
    let mut parts = line.splitn(3, '\t');
    let (start, end) = (seconds(parts.next()?)?, seconds(parts.next()?)?);
    let app = parts.next()?.trim();
    (start < end && !app.is_empty()).then(|| Seg { start, end, app: app.to_owned() })
}

fn seconds(text: &str) -> Option<u32> {
    let mut parts = text.split(':').map(|p| p.parse::<u32>().ok());
    let (h, m, s) = (parts.next()??, parts.next()??, parts.next()??);
    let ok = parts.next().is_none() && h <= 24 && m < 60 && s < 60;
    Some(h * 3600 + m * 60 + s).filter(|&t| ok && t <= DAY)
}

/// 길이가 늘 같아서 끝 시각을 제자리에서 고쳐 쓸 수 있다.
fn line(start: u32, end: u32, app: &str) -> String {
    let clock = |t: u32| format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60);
    format!("{}\t{}\t{app}\n", clock(start), clock(end))
}

struct Open {
    date: NaiveDate,
    start: u32,
    last: u32,
    saved: u32,
    app: String,
    file: File,
    offset: u64,
}

impl Open {
    fn save(&mut self, end: u32) -> io::Result<()> {
        self.saved = end;
        self.file.seek(SeekFrom::Start(self.offset))?;
        self.file.write_all(line(self.start, end, &self.app).as_bytes())
    }
}

pub struct Recorder {
    dir: PathBuf,
    open: Option<Open>,
}

impl Recorder {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, open: None }
    }

    /// 1초마다 부른다. app이 None이면 쓰지 않는 시간이다.
    pub fn tick(&mut self, now: NaiveDateTime, app: Option<&str>) -> io::Result<()> {
        let (date, t) = (now.date(), now.num_seconds_from_midnight());
        if let Some(mut open) = self.open.take() {
            let joined = if date == open.date {
                t >= open.last && t - open.last <= MAX_GAP
            } else {
                open.date.succ_opt() == Some(date) && DAY - open.last + t <= MAX_GAP
            };
            if joined && date == open.date && app == Some(open.app.as_str()) {
                open.last = t;
                let due = t - open.saved >= SAVE_EVERY;
                let result = if due { open.save(t) } else { Ok(()) };
                self.open = Some(open);
                return result;
            }
            let end = match joined {
                false => open.last,
                true if date == open.date => t,
                true => DAY,
            };
            open.save(end)?;
        }
        if let Some(app) = app {
            self.open = Some(self.begin(date, t, app)?);
        }
        Ok(())
    }

    fn begin(&self, date: NaiveDate, t: u32, app: &str) -> io::Result<Open> {
        fs::create_dir_all(&self.dir)?;
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(file(&self.dir, date))?;
        let mut offset = file.seek(SeekFrom::End(0))?;
        // 지난번에 줄이 쓰이다 말았으면 새 줄에서 시작한다.
        if offset > 0 {
            let mut last = [0];
            file.seek(SeekFrom::End(-1))?;
            file.read_exact(&mut last)?;
            if &last != b"\n" {
                file.write_all(b"\n")?;
                offset += 1;
            }
        }
        let mut open = Open { date, start: t, last: t, saved: t, app: app.to_owned(), file, offset };
        open.save(t)?;
        Ok(open)
    }

    pub fn finish(&mut self) -> io::Result<()> {
        match self.open.take() {
            Some(mut open) => open.save(open.last),
            None => Ok(()),
        }
    }
}

#[derive(Clone, Default)]
pub struct Status {
    pub paused: bool,
    /// 다른 창이 이미 기록하고 있어서 보기만 하는 중.
    pub viewer: bool,
    pub app: Option<String>,
    pub error: Option<String>,
}

pub struct Handle {
    pub status: Arc<Mutex<Status>>,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Handle {
    /// 마지막 구간까지 저장하고 끝낸다.
    fn drop(&mut self) {
        self.stop.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// 화면이 멈춰도 기록은 이어지도록 따로 돈다.
pub fn spawn(dir: PathBuf) -> io::Result<Handle> {
    fs::create_dir_all(&dir)?;
    let status = Arc::new(Mutex::new(Status::default()));
    let (stop, stopped) = mpsc::channel::<()>();
    let shared = status.clone();
    let thread = thread::Builder::new().name("record".into()).spawn(move || {
        let mut watcher = Watcher::default();
        let mut recorder = Recorder::new(dir.clone());
        let mut lock = None;
        loop {
            let app = watcher.current();
            let mut error = None;
            if lock.is_none() {
                match take_lock(&dir) {
                    Ok(got) => lock = got,
                    Err(e) => error = Some(e),
                }
            }
            let paused = shared.lock().unwrap().paused;
            if lock.is_some() {
                let used = app.as_deref().filter(|_| !paused);
                error = recorder.tick(Local::now().naive_local(), used).err();
            }
            {
                let mut s = shared.lock().unwrap();
                s.viewer = lock.is_none() && error.is_none();
                s.app = app;
                s.error = error.map(|e| e.to_string());
            }
            if stopped.recv_timeout(Duration::from_secs(1)) != Err(mpsc::RecvTimeoutError::Timeout) {
                let _ = recorder.finish();
                return;
            }
        }
    })?;
    Ok(Handle { status, stop: Some(stop), thread: Some(thread) })
}

/// 창을 여러 개 열어도 한 곳에서만 기록한다. 프로그램이 끝나면 잠금은 저절로 풀린다.
fn take_lock(dir: &Path) -> io::Result<Option<File>> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("recording.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("arba-usage-{}-{name}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, d).unwrap()
    }

    fn at(d: u32, t: u32) -> NaiveDateTime {
        day(d).and_hms_opt(t / 3600, t / 60 % 60, t % 60).unwrap()
    }

    fn seg(start: u32, end: u32, app: &str) -> Seg {
        Seg { start, end, app: app.into() }
    }

    #[test]
    fn switching_apps_and_leaving() {
        let tmp = Temp::new("switch");
        let mut r = Recorder::new(tmp.0.clone());
        for t in 100..=112 {
            r.tick(at(25, t), Some("편집기")).unwrap();
        }
        // 끝내지 않아도 최근 저장분은 파일에 있다.
        assert_eq!(load(&tmp.0, day(25)).unwrap(), [seg(100, 110, "편집기")]);
        r.tick(at(25, 113), Some("브라우저")).unwrap();
        r.tick(at(25, 114), Some("브라우저")).unwrap();
        r.tick(at(25, 115), None).unwrap();
        r.tick(at(25, 116), None).unwrap();
        r.tick(at(25, 117), Some("편집기")).unwrap();
        r.tick(at(25, 118), Some("편집기")).unwrap();
        r.finish().unwrap();
        assert_eq!(
            load(&tmp.0, day(25)).unwrap(),
            [seg(100, 113, "편집기"), seg(113, 115, "브라우저"), seg(117, 118, "편집기")]
        );
    }

    #[test]
    fn sleep_is_not_counted() {
        let tmp = Temp::new("sleep");
        let mut r = Recorder::new(tmp.0.clone());
        r.tick(at(25, 10), Some("a")).unwrap();
        r.tick(at(25, 12), Some("a")).unwrap();
        r.tick(at(25, 5000), Some("a")).unwrap();
        r.tick(at(25, 5001), Some("a")).unwrap();
        r.finish().unwrap();
        assert_eq!(load(&tmp.0, day(25)).unwrap(), [seg(10, 12, "a"), seg(5000, 5001, "a")]);
    }

    #[test]
    fn midnight_splits_into_two_files() {
        let tmp = Temp::new("midnight");
        let mut r = Recorder::new(tmp.0.clone());
        r.tick(at(25, DAY - 2), Some("a")).unwrap();
        r.tick(at(25, DAY - 1), Some("a")).unwrap();
        r.tick(at(26, 0), Some("a")).unwrap();
        r.tick(at(26, 3), Some("a")).unwrap();
        r.finish().unwrap();
        assert_eq!(load(&tmp.0, day(25)).unwrap(), [seg(DAY - 2, DAY, "a")]);
        assert_eq!(load(&tmp.0, day(26)).unwrap(), [seg(0, 3, "a")]);
    }

    #[test]
    fn broken_lines_are_skipped_and_kept() {
        let tmp = Temp::new("broken");
        fs::write(file(&tmp.0, day(25)), "junk\n00:00:01\t00:00:09\t앱\n99:00:00\t1\tx\n00:00:2").unwrap();
        let mut r = Recorder::new(tmp.0.clone());
        r.tick(at(25, 50), Some("b")).unwrap();
        r.tick(at(25, 52), Some("b")).unwrap();
        r.finish().unwrap();
        assert_eq!(load(&tmp.0, day(25)).unwrap(), [seg(1, 9, "앱"), seg(50, 52, "b")]);
        assert_eq!(load(&tmp.0, day(24)).unwrap(), []);
    }

    #[test]
    fn only_one_recorder() {
        let tmp = Temp::new("lock");
        let first = take_lock(&tmp.0).unwrap();
        assert!(first.is_some());
        assert!(take_lock(&tmp.0).unwrap().is_none());
        drop(first);
        assert!(take_lock(&tmp.0).unwrap().is_some());
    }
}
