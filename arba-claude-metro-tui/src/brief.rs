//! 도구 호출 하나를 도착역과 짧은 설명으로 바꾼다.
//!
//! 명령 전문, 파일 내용, 사용자의 글은 돌려주지 않는다. 설명에 섞여 들어온 비밀 값은 가린다.

use serde_json::Value;

use crate::map::Hub;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    Done,
    Now,
    Todo,
}

/// 진행 상황 목록의 한 줄.
pub type Step = (Mark, String);

const HIDDEN: &str = "•••";
const MAX: usize = 120;

pub fn stop(tool: &str, input: &Value) -> (Hub, String) {
    let text = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or("");
    let file = |key: &str| {
        let name = text(key).rsplit(['/', '\\']).next().unwrap_or("");
        if name.is_empty() { "파일".to_owned() } else { safe(name) }
    };
    // 뒤에 붙일 말이 없으면 앞말만 쓴다.
    let with = |head: &str, tail: String| {
        if tail.is_empty() { head.to_owned() } else { format!("{head}: {tail}") }
    };
    let short = tool.rsplit("__").next().unwrap_or(tool);
    match tool {
        "Write" => (Hub::Edit, format!("{} 쓰기", file("file_path"))),
        "Edit" => (Hub::Edit, format!("{} 수정", file("file_path"))),
        "NotebookEdit" => (Hub::Edit, format!("{} 수정", file("notebook_path"))),
        "Read" => (Hub::Read, format!("{} 읽기", file("file_path"))),
        "Skill" => (Hub::Read, with("스킬", safe(text("skill")))),
        "Grep" => (Hub::Search, "코드 검색".into()),
        "Glob" => (Hub::Search, "파일 찾기".into()),
        "ToolSearch" => (Hub::Search, "도구 찾기".into()),
        "Bash" | "PowerShell" => {
            let (hub, what) = command(text("command"));
            let about = safe(text("description"));
            (hub, if about.is_empty() { what.into() } else { about })
        }
        "WebSearch" => (Hub::Web, with("웹 검색", safe(text("query")))),
        "WebFetch" => (Hub::Web, with("웹 페이지", host(text("url")))),
        "Agent" | "Task" => (Hub::Helper, with("보조에게 맡김", safe(text("description")))),
        "AskUserQuestion" => (Hub::Talk, "질문하고 답을 기다림".into()),
        "ExitPlanMode" => (Hub::Talk, "계획 승인을 기다림".into()),
        "TodoWrite" | "TaskCreate" | "TaskUpdate" => (Hub::Plan, "할 일 정리".into()),
        _ if tool.contains("Browser") || tool.contains("chrome") => {
            (Hub::Web, with("브라우저", host(text("url"))))
        }
        _ if short.contains("checklist") => (Hub::Plan, "진행 상황 정리".into()),
        _ if short.contains("message") || short == "SendUserFile" => (Hub::Talk, "메시지 보내기".into()),
        _ => (Hub::Run, with("도구", safe(short))),
    }
}

/// 체크리스트(✓ ✱ ○)나 TodoWrite의 목록.
pub fn steps(tool: &str, input: &Value) -> Option<Vec<Step>> {
    let mut items = Vec::new();
    if tool == "TodoWrite" {
        for t in input.get("todos")?.as_array()? {
            let mark = match t.get("status").and_then(Value::as_str) {
                Some("completed") => Mark::Done,
                Some("in_progress") => Mark::Now,
                _ => Mark::Todo,
            };
            items.push((mark, safe(t.get("content").and_then(Value::as_str).unwrap_or(""))));
        }
    } else if tool.ends_with("update_progress_checklist") {
        for line in input.get("text")?.as_str()?.lines() {
            let mut chars = line.trim().chars();
            let mark = match chars.next() {
                Some('✓') => Mark::Done,
                Some('✱') => Mark::Now,
                Some('○') => Mark::Todo,
                _ => continue,
            };
            items.push((mark, safe(chars.as_str())));
        }
    }
    (!items.is_empty()).then_some(items)
}

/// 명령의 종류만 말한다. 명령 자체에는 비밀 값이 들어 있을 수 있다.
fn command(cmd: &str) -> (Hub, &'static str) {
    const KNOWN: [(&[&str], Hub, &str); 9] = [
        (&["cargo test", "pytest", "npm test", "npm run test", "vitest", "go test"], Hub::Test, "테스트"),
        (&["cargo clippy", "eslint", "ruff", "tsc"], Hub::Test, "코드 검사"),
        (&["cargo build", "cargo check", "npm run build", "vite build"], Hub::Test, "빌드"),
        (&["git", "gh"], Hub::Git, "Git 작업"),
        (&["cat >", "cat <<", "set-content", "out-file", "sed -i", "tee"], Hub::Edit, "파일 쓰기"),
        (&["curl", "wget", "invoke-webrequest", "invoke-restmethod"], Hub::Web, "네트워크 요청"),
        (&["grep", "rg", "find", "select-string"], Hub::Search, "검색"),
        (&["python", "node", "cargo run"], Hub::Run, "스크립트 실행"),
        (&["cat", "sed -n", "ls", "head", "tail", "get-childitem", "get-content"], Hub::Read, "파일 살펴보기"),
    ];
    let low = cmd.to_lowercase();
    // "digit "의 git처럼 낱말 중간에 걸린 것은 세지 않는다.
    let has = |w: &str| {
        let part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '\\');
        low.match_indices(w).any(|(i, _)| {
            !low[..i].ends_with(part) && !low[i + w.len()..].starts_with(part)
        })
    };
    KNOWN
        .iter()
        .find(|(words, ..)| words.iter().any(|w| has(w)))
        .map_or((Hub::Run, "명령 실행"), |(_, hub, what)| (*hub, *what))
}

/// 주소의 경로와 쿼리에는 토큰이 붙기도 해서 호스트만 남긴다.
fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    safe(host.rsplit('@').next().unwrap_or(""))
}

/// 한 줄로 만들고, 비밀 값으로 보이는 낱말을 가린다.
pub fn safe(s: &str) -> String {
    #[derive(PartialEq)]
    enum Next {
        Show,
        Hide,
        /// 이름만 나온 경우. "token 사용량"은 두고 "token abc123"은 가린다.
        HideOdd,
    }
    let odd = |w: &str| w.chars().any(|c| c.is_ascii_digit()) && w.len() >= 4;
    let mut out: Vec<String> = Vec::new();
    let mut next = Next::Show;
    for word in s.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()) {
        if matches!(word, "=" | ":") && next != Next::Show {
            next = Next::Hide;
            out.push(word.into());
            continue;
        }
        if next == Next::Hide || next == Next::HideOdd && odd(word) {
            // "Authorization: Bearer 값"처럼 이름이 이어지면 그다음 낱말까지 가린다.
            next = if names_secret(word) { Next::Hide } else { Next::Show };
            out.push(HIDDEN.into());
            continue;
        }
        next = Next::Show;
        if let Some(i) = word.find(['=', ':'])
            && names_secret(&word[..i])
        {
            let ends = i + 1 == word.len();
            if ends {
                next = Next::Hide;
            }
            out.push(format!("{}{}", &word[..=i], if ends { "" } else { HIDDEN }));
        } else if looks_secret(word) {
            out.push(HIDDEN.into());
        } else {
            if word.starts_with("--") && names_secret(word) || word.eq_ignore_ascii_case("bearer") {
                next = Next::Hide;
            } else if names_secret(word) {
                next = Next::HideOdd;
            }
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
        || word
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .any(|w| w.len() >= 12 && PREFIXES.iter().any(|p| w.starts_with(p)))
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
            "password : hunter2",
            "password hunter2",
            "비밀번호 hunter2 입력",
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
        assert_eq!(safe("Check token usage\n두 번"), "Check token usage 두 번");
    }

    #[test]
    fn stops() {
        let of = |t: &str, i: Value| stop(t, &i);
        assert_eq!(of("Edit", json!({"file_path": "C:\\a\\ui.rs"})), (Hub::Edit, "ui.rs 수정".into()));
        assert_eq!(of("Bash", json!({"command": "X=비밀 cargo test"})), (Hub::Test, "테스트".into()));
        assert_eq!(of("Bash", json!({"command": "비밀 digit x"})), (Hub::Run, "명령 실행".into()));
        assert_eq!(of("Bash", json!({"command": "cd a && git status"})).0, Hub::Git);
        assert_eq!(
            of("Bash", json!({"command": "ls -la", "description": "List files"})),
            (Hub::Read, "List files".into())
        );
        assert_eq!(
            of("mcp__Claude_Browser__navigate", json!({"url": "https://u:p@a.com/x?token=1"})),
            (Hub::Web, "브라우저: a.com".into())
        );
        assert_eq!(of("mcp__x__post_message", json!({"text": "비밀"})), (Hub::Talk, "메시지 보내기".into()));
    }

    #[test]
    fn checklists() {
        let s = steps("mcp__h__update_progress_checklist", &json!({"text": "제목\n\n✓ 하나\n✱ 둘\n○ 셋"}));
        assert_eq!(
            s,
            Some(vec![(Mark::Done, "하나".into()), (Mark::Now, "둘".into()), (Mark::Todo, "셋".into())])
        );
        let s = steps("TodoWrite", &json!({"todos": [{"content": "가", "status": "in_progress"}]}));
        assert_eq!(s, Some(vec![(Mark::Now, "가".into())]));
        assert_eq!(steps("Bash", &json!({"command": "✓"})), None);
    }
}
