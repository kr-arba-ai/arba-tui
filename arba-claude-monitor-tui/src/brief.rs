//! 도구 호출 하나를 짧은 한국어 설명과 캐릭터 동작으로 바꾼다.
//!
//! 명령 전문, 파일 내용, 사용자의 글은 돌려주지 않는다. 설명에 섞여 들어온 비밀 값은 가린다.

use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pose {
    Think,
    Type,
    Read,
    Run,
    Web,
    Talk,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Act {
    pub pose: Pose,
    pub text: String,
}

/// 할 일 목록에서 지금 하는 단계.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Step {
    pub text: String,
    pub done: usize,
    pub total: usize,
}

const HIDDEN: &str = "•••";
const MAX: usize = 120;

pub fn act(tool: &str, input: &Value) -> Act {
    let text = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or("");
    let file = |key: &str| {
        let name = text(key).rsplit(['/', '\\']).next().unwrap_or("");
        if name.is_empty() { "파일".to_owned() } else { safe(name) }
    };
    let make = |pose, text: String| Act { pose, text };
    let short = tool.rsplit("__").next().unwrap_or(tool);
    match tool {
        "Write" => make(Pose::Type, format!("{} 쓰는 중", file("file_path"))),
        "Edit" => make(Pose::Type, format!("{} 고치는 중", file("file_path"))),
        "NotebookEdit" => make(Pose::Type, format!("{} 고치는 중", file("notebook_path"))),
        "Read" => make(Pose::Read, format!("{} 읽는 중", file("file_path"))),
        "Grep" => make(Pose::Read, "코드 검색 중".into()),
        "Glob" => make(Pose::Read, "파일 찾는 중".into()),
        "Bash" | "PowerShell" => {
            let (pose, what) = command(text("command"));
            let about = safe(text("description"));
            make(pose, if about.is_empty() { what } else { about })
        }
        "WebSearch" => make(Pose::Web, format!("웹 검색: {}", safe(text("query")))),
        "WebFetch" => make(Pose::Web, format!("웹 페이지 읽는 중 {}", host(text("url")))),
        "Agent" | "Task" => make(Pose::Talk, format!("보조에게 맡김: {}", safe(text("description")))),
        "AskUserQuestion" => make(Pose::Talk, "질문에 답을 기다리는 중".into()),
        "ExitPlanMode" => make(Pose::Talk, "계획 승인을 기다리는 중".into()),
        "TodoWrite" | "TaskCreate" | "TaskUpdate" => make(Pose::Think, "할 일 정리 중".into()),
        "ToolSearch" => make(Pose::Think, "쓸 도구 찾는 중".into()),
        "Skill" => make(Pose::Read, format!("스킬 여는 중 {}", safe(text("skill")))),
        _ if tool.contains("Browser") || tool.contains("chrome") => {
            make(Pose::Web, format!("브라우저 확인 중 {}", host(text("url"))).trim_end().into())
        }
        _ if short.contains("checklist") => make(Pose::Think, "진행 상황 적는 중".into()),
        _ if short.contains("message") => make(Pose::Talk, "메시지 쓰는 중".into()),
        _ => make(Pose::Run, format!("{} 쓰는 중", safe(short))),
    }
}

/// 체크리스트(✓ ✱ ○)나 TodoWrite에서 진행 중인 줄을 찾는다.
pub fn step(tool: &str, input: &Value) -> Option<Step> {
    let mut items: Vec<(char, String)> = Vec::new();
    if tool == "TodoWrite" {
        for t in input.get("todos")?.as_array()? {
            let mark = match t.get("status").and_then(Value::as_str) {
                Some("completed") => '✓',
                Some("in_progress") => '✱',
                _ => '○',
            };
            items.push((mark, t.get("content").and_then(Value::as_str).unwrap_or("").to_owned()));
        }
    } else if tool.ends_with("update_progress_checklist") {
        for line in input.get("text")?.as_str()?.lines() {
            let mut chars = line.trim().chars();
            if let Some(mark @ ('✓' | '✱' | '○')) = chars.next() {
                items.push((mark, chars.as_str().trim().to_owned()));
            }
        }
    }
    if items.is_empty() {
        return None;
    }
    let done = items.iter().filter(|(m, _)| *m == '✓').count();
    let now = items.iter().find(|(m, _)| *m == '✱');
    Some(Step {
        text: now.map_or(String::new(), |(_, t)| safe(t)),
        done,
        total: items.len(),
    })
}

/// 설명이 없는 명령은 종류만 말한다. 명령 자체에는 비밀 값이 들어 있을 수 있다.
fn command(cmd: &str) -> (Pose, String) {
    const KNOWN: [(&[&str], Pose, &str); 9] = [
        (&["cargo test", "pytest", "npm test", "vitest", "go test"], Pose::Run, "테스트 돌리는 중"),
        (&["clippy", "eslint", "ruff", "tsc"], Pose::Run, "코드 검사 중"),
        (&["cargo build", "npm run build", "vite build", "cargo run"], Pose::Run, "빌드하는 중"),
        (&["npm install", "npm i ", "pip install", "cargo add"], Pose::Run, "패키지 설치 중"),
        (&["git "], Pose::Run, "Git 작업 중"),
        (&["cat >", "cat <<", "set-content", "sed -i", "tee "], Pose::Type, "파일 쓰는 중"),
        (&["python", "node "], Pose::Run, "스크립트 실행 중"),
        (&["curl", "invoke-webrequest"], Pose::Web, "네트워크 요청 중"),
        (&["cat ", "sed -n", "grep", "ls ", "head", "find ", "get-childitem", "get-content"], Pose::Read, "파일 살펴보는 중"),
    ];
    let low = cmd.to_lowercase();
    KNOWN
        .iter()
        .find(|(words, ..)| words.iter().any(|w| low.contains(w)))
        .map_or((Pose::Run, "명령 실행 중".into()), |(_, pose, what)| (*pose, (*what).into()))
}

/// 주소의 경로와 쿼리에는 토큰이 붙기도 해서 호스트만 남긴다.
fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    safe(host.rsplit('@').next().unwrap_or(""))
}

/// 한 줄로 만들고, 비밀 값으로 보이는 낱말을 가린다.
pub fn safe(s: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut hide_next = false;
    for word in s.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()) {
        if std::mem::take(&mut hide_next) && word != "=" && word != ":" {
            // "Authorization: Bearer 값"처럼 이름이 이어지면 그다음 낱말까지 가린다.
            hide_next = names_secret(word);
            out.push(HIDDEN.into());
            continue;
        }
        if let Some(i) = word.find(['=', ':'])
            && names_secret(&word[..i])
        {
            hide_next = i + 1 == word.len();
            let tail = if hide_next { "" } else { HIDDEN };
            out.push(format!("{}{tail}", &word[..=i]));
        } else if looks_secret(word) {
            out.push(HIDDEN.into());
        } else {
            hide_next = word.starts_with("--") && names_secret(word) || word.eq_ignore_ascii_case("bearer");
            out.push(word.to_owned());
        }
    }
    out.join(" ").chars().take(MAX).collect()
}

fn names_secret(name: &str) -> bool {
    const NAMES: [&str; 13] = [
        "password", "passwd", "pwd", "token", "secret", "apikey", "api_key", "api-key",
        "authorization", "bearer", "credential", "비밀번호", "암호",
    ];
    let low = name.to_lowercase();
    NAMES.iter().any(|n| low.contains(n))
}

fn looks_secret(word: &str) -> bool {
    const PREFIXES: [&str; 13] = [
        "sk-", "sk_live", "ghp_", "gho_", "ghs_", "github_pat_", "xox", "AKIA", "AIza", "eyJ",
        "glpat-", "hf_", "npm_",
    ];
    let email = word.split_once('@').is_some_and(|(a, b)| !a.is_empty() && b.contains('.'));
    let run = |w: &str| {
        w.len() >= 20
            && w.bytes().any(|b| b.is_ascii_digit())
            && w.bytes().any(|b| b.is_ascii_alphabetic())
    };
    email
        || word.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).any(|w| {
            w.len() >= 12 && PREFIXES.iter().any(|p| w.starts_with(p))
        })
        || word.split(|c: char| !c.is_ascii_alphanumeric()).any(run)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn secrets_are_hidden() {
        for s in [
            "키 sk-ant-abc123def456 확인",
            "TOKEN=hunter2 실행",
            "password: hunter2",
            "--password hunter2",
            "Authorization: Bearer hunter2",
            "Bearer hunter2",
            "user@example.com",
            "값 a1b2c3d4e5f6a7b8c9d0e1f2",
            "ghp_hunter2hunter2",
            "https://x.y/?t=eyJhbGciOiJIUzI1NiJ9.e30",
        ] {
            let out = safe(s);
            assert!(out.contains(HIDDEN), "{s} -> {out}");
            for bad in ["hunter2", "abc123", "example", "a1b2", "eyJ"] {
                assert!(!out.contains(bad), "{s} -> {out}");
            }
        }
        assert_eq!(safe("arba-claude-monitor-tui  빌드\n2번"), "arba-claude-monitor-tui 빌드 2번");
    }

    #[test]
    fn acts() {
        let of = |t: &str, i: Value| act(t, &i);
        assert_eq!(of("Edit", json!({"file_path": "C:\\a\\ui.rs"})).text, "ui.rs 고치는 중");
        let run = of("Bash", json!({"command": "X=비밀 cargo test"}));
        assert_eq!((run.pose, run.text.as_str()), (Pose::Run, "테스트 돌리는 중"));
        assert_eq!(of("Bash", json!({"command": "비밀 명령"})).text, "명령 실행 중");
        let named = of("Bash", json!({"command": "ls -la", "description": "List files"}));
        assert_eq!((named.pose, named.text.as_str()), (Pose::Read, "List files"));
        let web = of("mcp__Claude_Browser__navigate", json!({"url": "https://u:p@a.com/x?token=1"}));
        assert_eq!((web.pose, web.text.as_str()), (Pose::Web, "브라우저 확인 중 a.com"));
        assert_eq!(of("mcp__x__post_message", json!({"text": "비밀"})).text, "메시지 쓰는 중");
    }

    #[test]
    fn steps() {
        let s = step("mcp__h__update_progress_checklist", &json!({"text": "제목\n\n✓ 하나\n✱ 둘\n○ 셋"}));
        assert_eq!(s, Some(Step { text: "둘".into(), done: 1, total: 3 }));
        let s = step("TodoWrite", &json!({"todos": [{"content": "가", "status": "in_progress"}]}));
        assert_eq!(s, Some(Step { text: "가".into(), done: 0, total: 1 }));
        assert_eq!(step("Bash", &json!({"command": "✓"})), None);
    }
}
