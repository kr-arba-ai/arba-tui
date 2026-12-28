//! 실행 중인 Claude Code 세션을 찾아 지나온 역을 만든다.
//!
//! `~/.claude/sessions/<pid>.json`에서 상태를, 대화 기록에서는 프로젝트 이름과 `brief`가 만든
//! 짧은 설명만 뽑는다. 대화와 명령 전문은 저장하거나 화면으로 넘기지 않는다.
//! 같은 폴더의 `.key` 파일과 인증 파일은 열지 않는다.

use std::{
    collections::{HashMap, VecDeque},
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, sync_channel},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::Value;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use crate::{
    brief::{self, Step},
    map::Hub,
};

/// 처음 볼 때 기록 끝에서 읽는 양.
const TAIL: u64 = 4 << 20;
/// 세션마다 기억하는 역의 수.
const KEEP: usize = 40;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Busy,
    Waiting,
    Idle,
}

/// 도구 호출 하나.
#[derive(Clone, Debug)]
pub struct Stop {
    pub seq: u64,
    pub hub: Hub,
    pub text: String,
    pub at: SystemTime,
    /// 끝난 때. 없으면 아직 하는 중이다.
    pub left: Option<SystemTime>,
}

#[derive(Clone, Debug)]
pub struct Session {
    pub pid: u32,
    pub status: Status,
    /// 지금 상태가 시작된 때
    pub since: SystemTime,
    pub started: SystemTime,
    pub project: String,
    pub stops: Vec<Stop>,
    pub steps: Vec<Step>,
    pub subagents: usize,
}

impl Session {
    /// 지금 있어야 할 역, 하는 일, 거기 머문 시작 시각.
    pub fn now(&self) -> (Hub, &str, SystemTime) {
        if self.status == Status::Idle {
            return (Hub::Depot, "운행 마침", self.since);
        }
        if let Some(s) = self.stops.iter().rev().find(|s| s.left.is_none()) {
            return (s.hub, &s.text, s.at);
        }
        // 사용자가 새 일을 시킨 때가 마지막 도구보다 뒤일 수 있다.
        let last = self.stops.last().and_then(|s| s.left).unwrap_or(self.since);
        let what = if self.status == Status::Waiting { "답을 기다림" } else { "생각 중" };
        let hub = if self.status == Status::Waiting { Hub::Talk } else { Hub::Think };
        (hub, what, last.max(self.since))
    }
}

/// 1초마다 세션 목록을 보내는 스레드.
pub fn spawn(root: PathBuf, home: PathBuf) -> Result<Receiver<Vec<Session>>, sysinfo::Error> {
    let mut sys = System::new()?;
    let (tx, rx) = sync_channel(2);
    thread::spawn(move || {
        let mut watcher = Watcher::new(home, &root);
        let mut round = 0u32;
        loop {
            if round.is_multiple_of(5) {
                watcher.names.set(&folders(&root));
            }
            round = round.wrapping_add(1);
            let list = watcher.poll(|pids| {
                let pids: Vec<Pid> = pids.iter().map(|&p| Pid::from_u32(p)).collect();
                sys.refresh_processes_specifics(
                    ProcessesToUpdate::Some(&pids),
                    true,
                    ProcessRefreshKind::nothing(),
                );
                pids.iter()
                    .filter_map(|&p| Some((p.as_u32(), sys.process(p)?.start_time())))
                    .collect()
            });
            if tx.send(list).is_err() {
                return;
            }
            thread::sleep(Duration::from_secs(1));
        }
    });
    Ok(rx)
}

fn folders(root: &Path) -> Vec<String> {
    let Ok(items) = fs::read_dir(root) else { return Vec::new() };
    items
        .flatten()
        .filter(|i| i.file_type().is_ok_and(|t| t.is_dir()))
        .map(|i| i.file_name().to_string_lossy().into_owned())
        .collect()
}

/// 세션 파일에서 필요한 값만 옮긴 것.
struct Card {
    pid: u32,
    id: String,
    cwd: String,
    status: Status,
    since: SystemTime,
    started: SystemTime,
    process_start: Option<u64>,
}

struct Watcher {
    home: PathBuf,
    names: Names,
    logs: HashMap<String, Log>,
}

impl Watcher {
    fn new(home: PathBuf, root: &Path) -> Self {
        Self { home, names: Names::new(root), logs: HashMap::new() }
    }

    /// `alive`는 살아 있는 pid마다 프로세스 시작 시각(유닉스 초)을 준다.
    fn poll(&mut self, alive: impl FnOnce(&[u32]) -> HashMap<u32, u64>) -> Vec<Session> {
        let mut cards = cards(&self.home.join("sessions"));
        let alive = alive(&cards.iter().map(|c| c.pid).collect::<Vec<_>>());
        // 비정상 종료로 남은 파일이나 다른 프로그램이 물려받은 pid를 거른다.
        cards.retain(|c| {
            alive.get(&c.pid).is_some_and(|&at| c.process_start.is_none_or(|s| s.abs_diff(at) <= 3))
        });
        let mut out = Vec::new();
        for card in &cards {
            let log = self.logs.entry(card.id.clone()).or_default();
            log.update(&self.home.join("projects"), &card.id, &self.names);
            let status = match card.status {
                Status::Busy if log.asking() => Status::Waiting,
                s => s,
            };
            out.push(Session {
                pid: card.pid,
                status,
                since: card.since,
                started: card.started,
                project: log
                    .project()
                    .or_else(|| self.names.of_path(&card.cwd))
                    .unwrap_or_else(|| last_part(&card.cwd)),
                stops: log.stops.iter().cloned().collect(),
                steps: log.steps.clone(),
                subagents: if status == Status::Busy { log.subagents() } else { 0 },
            });
        }
        self.logs.retain(|id, _| cards.iter().any(|c| c.id == *id));
        out.sort_by_key(|s| (s.started, s.pid));
        out
    }
}

fn last_part(path: &str) -> String {
    let name = path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("");
    if name.is_empty() { "이름 없음".into() } else { brief::safe(name) }
}

fn cards(dir: &Path) -> Vec<Card> {
    let Ok(items) = fs::read_dir(dir) else { return Vec::new() };
    items
        .flatten()
        .map(|i| i.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        // 쓰는 중이라 깨진 파일은 다음 번에 읽는다.
        .filter_map(|p| card(&serde_json::from_slice(&fs::read(p).ok()?).ok()?))
        .collect()
}

fn card(v: &Value) -> Option<Card> {
    let millis = |key: &str| Some(UNIX_EPOCH + Duration::from_millis(v.get(key)?.as_u64()?));
    let text = |key: &str| v.get(key).and_then(Value::as_str);
    let started = millis("startedAt")?;
    Some(Card {
        pid: u32::try_from(v.get("pid")?.as_u64()?).ok()?,
        id: text("sessionId")?.to_owned(),
        cwd: text("cwd").unwrap_or_default().to_owned(),
        status: match text("status") {
            Some("busy" | "shell") => Status::Busy,
            Some("waiting") => Status::Waiting,
            _ => Status::Idle,
        },
        since: millis("statusUpdatedAt").or_else(|| millis("updatedAt")).unwrap_or(started),
        started,
        // Windows FILETIME(1601년부터 100ns 단위)
        process_start: text("procStart")
            .and_then(|s| s.parse::<u64>().ok())
            .and_then(|t| (t / 10_000_000).checked_sub(11_644_473_600)),
    })
}

/// 글에서 프로젝트 이름을 찾는 도구.
struct Names {
    /// 소문자, `/` 구분, 끝에 `/`. Windows 표기와 Git Bash 표기.
    roots: Vec<String>,
    /// (소문자 이름, 원래 이름). 긴 이름부터.
    names: Vec<(String, String)>,
}

impl Names {
    fn new(root: &Path) -> Self {
        let win = normalize(&root.to_string_lossy()).trim_end_matches('/').to_owned() + "/";
        let mut roots = vec![win.clone()];
        if let Some((drive, rest)) = win.split_once(":/") {
            roots.push(format!("/{drive}/{rest}"));
        }
        Self { roots, names: Vec::new() }
    }

    fn set(&mut self, projects: &[String]) {
        self.names = projects.iter().map(|p| (p.to_lowercase(), p.clone())).collect();
        self.names.sort_by_key(|(low, _)| std::cmp::Reverse(low.len()));
    }

    fn of_path(&self, path: &str) -> Option<String> {
        let path = normalize(path);
        self.roots.iter().find_map(|r| self.starting(path.strip_prefix(r.as_str())?))
    }

    fn starting(&self, rest: &str) -> Option<String> {
        self.names.iter().find_map(|(low, name)| {
            let after = rest.strip_prefix(low.as_str())?.chars().next();
            let ends = after.is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '-' | '_' | '.')));
            ends.then(|| name.clone())
        })
    }

    fn mentions(&self, text: &str, out: &mut Vec<String>) {
        let text = normalize(text);
        for root in &self.roots {
            for (at, _) in text.match_indices(root.as_str()) {
                if let Some(name) = self.starting(&text[at + root.len()..])
                    && !out.contains(&name)
                {
                    out.push(name);
                }
            }
        }
    }
}

fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let c = if c == '\\' { '/' } else { c };
        if !(c == '/' && out.ends_with('/')) {
            out.extend(c.to_lowercase());
        }
    }
    out
}

/// 대화 기록 하나를 이어 읽는다. 남기는 것은 짧은 설명과 프로젝트별 점수뿐이다.
#[derive(Default)]
struct Log {
    path: Option<PathBuf>,
    offset: u64,
    votes: HashMap<String, f32>,
    stops: VecDeque<Stop>,
    /// 결과가 아직 오지 않은 호출: (호출 id, 역 번호, 사용자 답을 기다리는지)
    open: Vec<(String, u64, bool)>,
    /// `open`이 속한 응답
    message: String,
    seq: u64,
    steps: Vec<Step>,
}

impl Log {
    fn asking(&self) -> bool {
        self.open.iter().any(|(_, _, ask)| *ask)
    }

    fn project(&self) -> Option<String> {
        self.votes
            .iter()
            .max_by(|a, b| a.1.total_cmp(b.1).then_with(|| b.0.cmp(a.0)))
            .map(|(name, _)| name.clone())
    }

    fn update(&mut self, projects_dir: &Path, id: &str, names: &Names) {
        if self.path.is_none() {
            self.path = find_log(projects_dir, id);
        }
        let Some(path) = &self.path else { return };
        let Ok(mut file) = File::open(path) else {
            self.path = None;
            return;
        };
        let len = file.metadata().map_or(0, |m| m.len());
        if len < self.offset {
            // 번호는 이어 가야 화면이 새 역으로 알아본다.
            *self = Self { path: self.path.take(), seq: self.seq, ..Self::default() };
        }
        if len == self.offset {
            return;
        }
        let mut cut = false;
        if len - self.offset > TAIL {
            self.offset = len - TAIL;
            cut = true;
        }
        let mut data = Vec::new();
        if file.seek(SeekFrom::Start(self.offset)).is_err()
            || file.take(len - self.offset).read_to_end(&mut data).is_err()
        {
            return;
        }
        // 마지막 줄은 아직 쓰는 중일 수 있어 줄바꿈까지만 읽는다.
        let Some(end) = data.iter().rposition(|&b| b == b'\n') else { return };
        self.offset += end as u64 + 1;
        for line in data[..end].split(|&b| b == b'\n').skip(usize::from(cut)) {
            self.line(&String::from_utf8_lossy(line), names);
        }
    }

    fn line(&mut self, line: &str, names: &Names) {
        if !line.contains("\"tool_use\"") && !line.contains("\"tool_result\"") {
            return;
        }
        // 요청 사본(api-request-blob)에도 같은 호출이 들어 있어, 큰 줄을 풀기 전에 거른다.
        if !line.contains("\"type\":\"assistant\"") && !line.contains("\"type\":\"user\"") {
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { return };
        if !matches!(v.get("type").and_then(Value::as_str), Some("assistant" | "user")) {
            return;
        }
        let Some(blocks) = v.pointer("/message/content").and_then(Value::as_array) else { return };
        let text = |b: &Value, key: &str| b.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
        let message = v.pointer("/message/id").and_then(Value::as_str).unwrap_or("");
        let at = chrono::DateTime::parse_from_rfc3339(&text(&v, "timestamp"))
            .map_or_else(|_| SystemTime::now(), SystemTime::from);
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("tool_use") => {
                    // 새 응답이 시작됐으면 앞 응답의 호출은 끝났거나 중단된 것이다.
                    if message != self.message {
                        self.message = message.to_owned();
                        for (_, seq, _) in std::mem::take(&mut self.open) {
                            self.close(seq, at);
                        }
                    }
                    let tool = text(block, "name");
                    let input = block.get("input").unwrap_or(&Value::Null);
                    self.vote(&tool, input, &text(&v, "cwd"), names);
                    if let Some(steps) = brief::steps(&tool, input) {
                        self.steps = steps;
                    }
                    let (hub, about) = brief::stop(&tool, input);
                    self.seq += 1;
                    let asks = matches!(tool.as_str(), "AskUserQuestion" | "ExitPlanMode");
                    self.open.push((text(block, "id"), self.seq, asks));
                    self.stops.push_back(Stop { seq: self.seq, hub, text: about, at, left: None });
                    if self.stops.len() > KEEP {
                        self.stops.pop_front();
                    }
                }
                Some("tool_result") => {
                    let id = text(block, "tool_use_id");
                    if let Some(i) = self.open.iter().position(|(o, ..)| *o == id) {
                        let (_, seq, _) = self.open.remove(i);
                        self.close(seq, at);
                    }
                }
                _ => {}
            }
        }
    }

    fn close(&mut self, seq: u64, at: SystemTime) {
        if let Some(s) = self.stops.iter_mut().find(|s| s.seq == seq) {
            s.left = Some(at);
        }
    }

    /// 어느 프로젝트의 일인지 도구 호출에 나온 경로로 짐작한다.
    fn vote(&mut self, tool: &str, input: &Value, cwd: &str, names: &Names) {
        let mut found = Vec::new();
        strings(input, &mut |s| names.mentions(s, &mut found));
        if found.is_empty() {
            // 경로가 없는 명령은 그때의 작업 폴더를 약한 근거로 쓴다.
            if let Some(name) = names.of_path(cwd) {
                *self.votes.entry(name).or_default() += 0.2;
            }
            return;
        }
        self.votes.values_mut().for_each(|s| *s *= 0.85);
        let writes = matches!(tool, "Write" | "Edit" | "NotebookEdit");
        let share = if writes { 4.0 } else { 1.0 } / found.len() as f32;
        for name in found {
            *self.votes.entry(name).or_default() += share;
        }
    }

    /// 최근 1분 안에 기록을 쓴 서브에이전트 수.
    fn subagents(&self) -> usize {
        let Some(dir) = self.path.as_ref().map(|p| p.with_extension("").join("subagents")) else {
            return 0;
        };
        let Ok(items) = fs::read_dir(dir) else { return 0 };
        items
            .flatten()
            .filter(|i| i.path().extension().is_some_and(|e| e == "jsonl"))
            .filter_map(|i| i.metadata().ok()?.modified().ok())
            .filter(|at| at.elapsed().map_or(true, |age| age.as_secs() < 60))
            .count()
    }
}

fn find_log(projects_dir: &Path, id: &str) -> Option<PathBuf> {
    // 파일 이름으로 쓰기 전에 경로가 섞이지 않았는지 본다.
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    let name = format!("{id}.jsonl");
    fs::read_dir(projects_dir).ok()?.flatten().map(|d| d.path().join(&name)).find(|p| p.is_file())
}

fn strings(v: &Value, f: &mut impl FnMut(&str)) {
    match v {
        Value::String(s) => f(s),
        Value::Array(a) => a.iter().for_each(|v| strings(v, f)),
        Value::Object(o) => o.values().for_each(|v| strings(v, f)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    fn names() -> Names {
        let mut n = Names::new(Path::new(r"C:\claude"));
        n.set(&["arba".into(), "arba-zip".into(), "한글 폴더".into()]);
        n
    }

    fn call(message: &str, id: &str, tool: &str, input: Value) -> String {
        json!({"type": "assistant", "cwd": "C:\\claude", "timestamp": "2026-12-25T00:00:00Z",
            "message": {"id": message, "content": [{"type": "tool_use", "id": id, "name": tool, "input": input}]}})
        .to_string()
    }

    fn result(id: &str) -> String {
        json!({"type": "user", "timestamp": "2026-12-25T00:00:09Z",
            "message": {"content": [{"type": "tool_result", "tool_use_id": id}]}})
        .to_string()
    }

    #[test]
    fn project_names_are_found_in_both_path_styles() {
        let n = names();
        let find = |s: &str| {
            let mut out = Vec::new();
            n.mentions(s, &mut out);
            out
        };
        assert_eq!(find(r"type C:\\Claude\\arba-zip\\a.rs"), ["arba-zip"]);
        assert_eq!(find("cd /c/claude/arba && ls"), ["arba"]);
        assert_eq!(find("'c:/claude/한글 폴더'"), ["한글 폴더"]);
        assert!(find("C:/claude/arba-other/x").is_empty());
        assert_eq!(n.of_path(r"C:\claude"), None);
    }

    #[test]
    fn stops_open_and_close() {
        let n = names();
        let mut log = Log::default();
        log.line(&call("m1", "1", "Write", json!({"file_path": "C:\\claude\\arba-zip\\a", "content": "비밀"})), &n);
        log.line(&call("m1", "2", "Read", json!({"file_path": "C:\\claude\\arba\\b"})), &n);
        assert_eq!(log.project(), Some("arba-zip".into()));
        // 요청 사본은 같은 호출을 한 번 더 담고 있어도 세지 않는다.
        let copy = call("", "2", "Read", json!({})).replace("\"assistant\"", "\"api-request-blob\"");
        log.line(&copy, &n);
        assert_eq!(log.stops.len(), 2);
        log.line(&result("2"), &n);
        assert_eq!(log.stops[1].left.unwrap().duration_since(log.stops[1].at).unwrap().as_secs(), 9);
        assert!(log.stops[0].left.is_none());
        // 새 응답이 오면 중단된 호출도 끝난 것으로 본다.
        log.line(&call("m2", "3", "Grep", json!({})), &n);
        assert!(log.stops[0].left.is_some());
        assert_eq!(log.open.len(), 1);
        for i in 0..100 {
            log.line(&call(&format!("x{i}"), "9", "Grep", json!({})), &n);
        }
        assert_eq!((log.stops.len(), log.stops.back().unwrap().seq), (KEEP, 103));
    }

    #[test]
    fn poll_reads_state_and_drops_dead_or_reused_pids() {
        let home = std::env::temp_dir().join(format!("arba-metro-home-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join("sessions")).unwrap();
        fs::create_dir_all(home.join("projects/p")).unwrap();
        // 유닉스 시각 1000초에 시작한 프로세스
        let start = ((1000u64 + 11_644_473_600) * 10_000_000).to_string();
        for (pid, id) in [(1, "a"), (2, "b"), (3, "c")] {
            let v = json!({"pid": pid, "sessionId": id, "cwd": "C:\\claude\\arba", "startedAt": 1_000_000,
                "procStart": start, "status": "busy", "statusUpdatedAt": 2_000_000, "name": "비밀 제목"});
            fs::write(home.join(format!("sessions/{pid}.json")), v.to_string()).unwrap();
        }
        fs::write(home.join("sessions/1.x.key"), "비밀").unwrap();
        let log = home.join("projects/p/a.jsonl");
        let line = call("m", "1", "AskUserQuestion", json!({"q": "비밀 C:/claude/arba-zip/x"}));
        fs::write(&log, format!("{line}\n{{\"반쯤")).unwrap();

        let mut w = Watcher::new(home.clone(), Path::new(r"C:\claude"));
        w.names = names();
        let alive = |_: &[u32]| HashMap::from([(1, 1000), (2, 5000)]);
        let s = w.poll(alive);
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].pid, s[0].status, s[0].now().0), (1, Status::Waiting, Hub::Talk));
        assert_eq!(s[0].project, "arba-zip");
        assert!(!format!("{s:?}").contains("비밀"));

        // 이어 쓴 부분만 읽어도 상태가 바뀐다.
        let mut f = fs::OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(f, "\"}}\n{}", result("1")).unwrap();
        let s = w.poll(alive);
        assert_eq!((s[0].status, s[0].now().0), (Status::Busy, Hub::Think));
        fs::remove_dir_all(&home).unwrap();
    }
}
