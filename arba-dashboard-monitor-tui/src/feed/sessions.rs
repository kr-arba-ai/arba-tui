//! 실행 중인 Claude Code 세션을 찾는다.
//!
//! `~/.claude/sessions/<pid>.json`에서 상태를, 대화 기록에서는 작업 중인 프로젝트 이름과
//! `brief`가 만든 짧은 설명만 뽑는다. 대화와 명령 전문은 저장하거나 화면으로 넘기지 않는다.
//! 같은 폴더의 `.key` 파일과 인증 파일은 열지 않는다.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::Value;

use super::brief::{self, Act, Step};

/// 처음 볼 때 기록 끝에서 읽는 양.
const TAIL: u64 = 4 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Busy,
    Waiting,
    Idle,
}

#[derive(Clone, Debug)]
pub struct Session {
    pub pid: u32,
    pub status: Status,
    /// 지금 상태가 시작된 때
    pub since: SystemTime,
    pub started: SystemTime,
    pub project: Option<String>,
    /// 지금 쓰는 도구. 없으면 생각 중이다.
    pub act: Option<Act>,
    /// 바로 전에 끝낸 일
    pub last: Option<Act>,
    pub step: Option<Step>,
    pub subagents: usize,
    /// 세션이 실행한 프로그램 이름
    pub jobs: Vec<String>,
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

pub struct Watcher {
    home: PathBuf,
    names: Names,
    logs: HashMap<String, Log>,
}

impl Watcher {
    pub fn new(home: PathBuf, root: &Path) -> Self {
        Self { home, names: Names::new(root), logs: HashMap::new() }
    }

    /// `alive`는 pid가 살아 있으면 프로세스 시작 시각(유닉스 초)을 준다.
    pub fn poll(&mut self, projects: &[String], alive: impl Fn(u32) -> Option<u64>) -> Vec<Session> {
        self.names.set(projects);
        let mut out = Vec::new();
        let mut seen = Vec::new();
        for card in cards(&self.home.join("sessions")) {
            // 비정상 종료로 남은 파일이나 다른 프로그램이 물려받은 pid를 거른다.
            let Some(start) = alive(card.pid) else { continue };
            if card.process_start.is_some_and(|s| s.abs_diff(start) > 3) {
                continue;
            }
            let log = self.logs.entry(card.id.clone()).or_default();
            log.update(&self.home.join("projects"), &card.id, &self.names);
            let asking = log
                .pending
                .iter()
                .any(|p| p.tool == "AskUserQuestion" || p.tool == "ExitPlanMode");
            let status = match card.status {
                Status::Busy if asking => Status::Waiting,
                s => s,
            };
            out.push(Session {
                pid: card.pid,
                status,
                since: card.since,
                started: card.started,
                project: log.project().or_else(|| self.names.of_path(&card.cwd)),
                act: (status != Status::Idle)
                    .then(|| log.pending.last().map(|p| p.act.clone()))
                    .flatten(),
                last: log.last.clone(),
                step: log.step.clone(),
                subagents: if status == Status::Busy { log.subagents() } else { 0 },
                jobs: Vec::new(),
            });
            seen.push(card.id);
        }
        self.logs.retain(|id, _| seen.contains(id));
        out.sort_by_key(|s| (s.status != Status::Waiting, s.status != Status::Busy, s.started, s.pid));
        out
    }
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

/// 결과가 아직 오지 않은 도구 호출.
struct Call {
    id: String,
    tool: String,
    act: Act,
}

/// 대화 기록 하나를 이어 읽는다. 남기는 것은 짧은 설명과 프로젝트별 점수뿐이다.
#[derive(Default)]
struct Log {
    path: Option<PathBuf>,
    offset: u64,
    votes: HashMap<String, f32>,
    pending: Vec<Call>,
    /// `pending`이 속한 응답
    message: String,
    last: Option<Act>,
    step: Option<Step>,
}

impl Log {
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
            *self = Self { path: self.path.take(), ..Self::default() };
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
        let Ok(v) = serde_json::from_str::<Value>(line) else { return };
        // `api-request-blob` 줄에는 이미 지나간 호출과 결과의 사본이 들어 있다.
        if !matches!(v.get("type").and_then(Value::as_str), Some("assistant" | "user")) {
            return;
        }
        let Some(blocks) = v.pointer("/message/content").and_then(Value::as_array) else { return };
        let text = |b: &Value, key: &str| b.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
        let message = v.pointer("/message/id").and_then(Value::as_str).unwrap_or("");
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("tool_use") => {
                    let tool = text(block, "name");
                    // 새 응답이 시작됐으면 앞 응답의 호출은 끝났거나 중단된 것이다.
                    if message != self.message {
                        self.message = message.to_owned();
                        self.pending.clear();
                    }
                    let mut found = Vec::new();
                    if let Some(input) = block.get("input") {
                        strings(input, &mut |s| names.mentions(s, &mut found));
                    }
                    if found.is_empty() {
                        // 경로가 없는 명령은 그때의 작업 폴더를 약한 근거로 쓴다.
                        if let Some(name) = names.of_path(&text(&v, "cwd")) {
                            *self.votes.entry(name).or_default() += 0.2;
                        }
                    } else {
                        self.votes.values_mut().for_each(|s| *s *= 0.85);
                        let writes = matches!(tool.as_str(), "Write" | "Edit" | "NotebookEdit");
                        let share = if writes { 4.0 } else { 1.0 } / found.len() as f32;
                        for name in found {
                            *self.votes.entry(name).or_default() += share;
                        }
                    }
                    let input = block.get("input").unwrap_or(&Value::Null);
                    if let Some(step) = brief::step(&tool, input) {
                        self.step = Some(step);
                    }
                    let act = brief::act(&tool, input);
                    self.pending.push(Call { id: text(block, "id"), tool, act });
                }
                Some("tool_result") => {
                    let id = text(block, "tool_use_id");
                    if let Some(i) = self.pending.iter().position(|p| p.id == id) {
                        self.last = Some(self.pending.remove(i).act);
                    }
                }
                _ => {}
            }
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

    fn call(id: &str, tool: &str, input: Value) -> String {
        json!({"type": "assistant", "cwd": "C:\\claude", "message": {"content": [
            {"type": "tool_use", "id": id, "name": tool, "input": input}]}})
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
        assert_eq!(n.of_path(r"C:\claude\arba-zip"), Some("arba-zip".into()));
        assert_eq!(n.of_path(r"C:\claude"), None);
    }

    #[test]
    fn writing_counts_more_than_reading() {
        let n = names();
        let mut log = Log::default();
        log.line(&call("1", "Write", json!({"file_path": "C:\\claude\\arba-zip\\a", "content": "비밀"})), &n);
        log.line(&call("2", "Read", json!({"file_path": "C:\\claude\\arba\\a"})), &n);
        log.line(&call("3", "mcp__x__send", json!({"n": 1})), &n);
        assert_eq!(log.project(), Some("arba-zip".into()));
        log.line(&json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "3"}]}}).to_string(), &n);
        assert_eq!(log.pending.last().unwrap().tool, "Read");
        assert_eq!(log.last.as_ref().unwrap().text, "send 쓰는 중");
        // 새 응답이 오면 중단된 호출은 버린다.
        let next = json!({"type": "assistant", "message": {"id": "m2", "content": [{"type": "tool_use", "id": "4", "name": "Grep", "input": {}}]}});
        log.line(&next.to_string(), &n);
        assert_eq!(log.pending.len(), 1);
    }

    #[test]
    fn copies_in_request_records_are_ignored() {
        let n = names();
        let mut log = Log::default();
        log.line(&call("1", "Read", json!({"file_path": "C:/claude/arba/a"})), &n);
        let votes = log.votes.clone();
        let copy = json!({"type": "api-request-blob", "message": {"content": [
            {"type": "tool_use", "id": "0", "name": "Write", "input": {"file_path": "C:/claude/arba-zip/a"}},
            {"type": "tool_result", "tool_use_id": "1"}]}});
        log.line(&copy.to_string(), &n);
        assert_eq!(log.votes, votes);
        assert_eq!(log.pending.len(), 1);
        assert_eq!(log.pending[0].id, "1");
        assert!(log.last.is_none());
    }

    #[test]
    fn poll_reads_state_and_drops_dead_or_reused_pids() {
        let home = std::env::temp_dir().join(format!("arba-tower-home-{}", std::process::id()));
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
        let line = call("1", "AskUserQuestion", json!({"q": "비밀 C:/claude/arba-zip/x"}));
        fs::write(&log, format!("{line}\n{{\"반쯤")).unwrap();

        let mut w = Watcher::new(home.clone(), Path::new(r"C:\claude"));
        let projects = ["arba".to_owned(), "arba-zip".to_owned()];
        let alive = |pid| match pid {
            1 => Some(1000),
            2 => Some(5000),
            _ => None,
        };
        let s = w.poll(&projects, alive);
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].pid, s[0].status), (1, Status::Waiting));
        assert_eq!(s[0].project.as_deref(), Some("arba-zip"));
        assert_eq!(s[0].since, UNIX_EPOCH + Duration::from_secs(2000));
        assert!(!format!("{s:?}").contains("비밀"));

        // 이어 쓴 부분만 읽어도 상태가 바뀐다.
        let mut f = fs::OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(f, "\"}}\n{}", json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "1"}]}})).unwrap();
        assert_eq!(w.poll(&projects, alive)[0].status, Status::Busy);
        fs::remove_dir_all(&home).unwrap();
    }
}
