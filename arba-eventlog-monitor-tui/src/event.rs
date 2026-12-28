//! 이벤트 한 건의 모양과 분류.

/// 뒤로 갈수록 심하다.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind {
    Warning,
    Error,
    /// 앱이나 서비스가 갑자기 끝났거나 멈춘 것
    Crash,
    /// 블루스크린, 갑작스러운 전원 꺼짐처럼 Windows 전체의 문제
    Critical,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Critical, Kind::Crash, Kind::Error, Kind::Warning];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Warning => "경고",
            Kind::Error => "오류",
            Kind::Crash => "충돌",
            Kind::Critical => "심각",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Event {
    /// 유닉스 시각(초)
    pub time: i64,
    pub channel: String,
    pub record: u64,
    pub provider: String,
    pub id: u32,
    pub kind: Kind,
    /// 문제를 일으킨 앱이나 서비스. 모르면 비어 있다.
    pub subject: String,
    /// 한 줄 설명
    pub title: String,
    pub message: String,
}

impl Event {
    /// Windows가 준 값으로 만든다. `data`는 이벤트에 딸린 값들이다.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        time: i64,
        channel: String,
        record: u64,
        provider: &str,
        id: u32,
        level: u8,
        data: &[String],
        message: &str,
    ) -> Self {
        let provider = clean(provider).replace('\n', " ");
        let message = clean(message);
        let get = |i: usize| data.get(i).map(|s| clean(s).replace('\n', " ")).unwrap_or_default();
        let mut kind = match level {
            1 => Kind::Critical,
            2 => Kind::Error,
            _ => Kind::Warning,
        };
        let mut subject = String::new();
        let mut title = String::new();
        match (provider.as_str(), id) {
            ("Application Error", 1000) => {
                kind = Kind::Crash;
                subject = get(0);
                title = format!("{} · {}", exception(&get(6)), get(3));
            }
            ("Application Hang", 1002) => {
                kind = Kind::Crash;
                subject = get(0);
                title = "응답 없음으로 종료".into();
            }
            // 같은 충돌이 Application Error로도 남으므로 충돌로 세지 않는다.
            (".NET Runtime", 1026) => {
                let first = message.lines().next().unwrap_or_default();
                subject = first.split_once(':').map_or("", |s| s.1).trim().to_owned();
                title = message
                    .lines()
                    .find_map(|l| l.strip_prefix("Exception Info:"))
                    .map_or("처리하지 못한 .NET 예외".into(), |l| l.trim().to_owned());
            }
            ("Service Control Manager", 7031 | 7034) => {
                kind = Kind::Crash;
                subject = get(0);
                title = "서비스가 갑자기 종료됨".into();
            }
            ("Service Control Manager", 7000 | 7023 | 7024) => subject = get(0),
            ("Microsoft-Windows-WER-SystemErrorReporting" | "BugCheck", 1001) => {
                kind = Kind::Critical;
                subject = "Windows".into();
                title = format!("블루스크린 {}", get(0));
            }
            ("Microsoft-Windows-Kernel-Power", 41) => {
                subject = "Windows".into();
                title = "정상 종료 없이 꺼졌다 켜짐".into();
            }
            _ => {}
        }
        subject = without_guid(&subject);
        if title.trim().is_empty() {
            let line = message.lines().find(|l| !l.trim().is_empty());
            title = line.unwrap_or("설명 없음").trim().to_owned();
        }
        Self { time, channel, record, provider, id, kind, subject, title, message }
    }

    /// 앞의 군더더기를 뺀 원본 이름
    pub fn source(&self) -> &str {
        self.provider.strip_prefix("Microsoft-Windows-").unwrap_or(&self.provider)
    }

    /// 화면에서 대표로 부를 이름
    pub fn name(&self) -> String {
        if self.subject.is_empty() {
            format!("{} {}", self.source(), self.id)
        } else {
            self.subject.clone()
        }
    }
}

/// 실행할 때마다 바뀌는 GUID를 빼야 같은 앱이나 서비스끼리 묶인다.
fn without_guid(s: &str) -> String {
    let guid = |b: &[u8]| {
        b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
    };
    // GUID는 전부 ASCII라서 찾은 자리는 항상 글자 경계다.
    let Some(at) = s.as_bytes().windows(36).position(guid) else { return s.to_owned() };
    let name = format!("{}{}", s[..at].trim_end_matches(['-', '_', '{', ' ']), s[at + 36..].trim_start_matches('}'));
    if name.is_empty() { s.to_owned() } else { name }
}

fn exception(code: &str) -> String {
    let code = code.trim().trim_start_matches("0x").to_ascii_lowercase();
    let what = match code.as_str() {
        "c0000005" => "메모리 접근 위반",
        "c0000006" => "페이지 읽기 실패",
        "c000001d" => "잘못된 명령",
        "c0000094" => "0으로 나누기",
        "c00000fd" => "스택 넘침",
        "c0000374" => "힙 손상",
        "c0000409" => "강제 종료",
        "c000027b" => "앱 내부 예외",
        "e0434352" => ".NET 예외",
        "e06d7363" => "C++ 예외",
        "80000003" => "중단점",
        "" => return "예외 코드 없음".into(),
        _ => return format!("예외 0x{code}"),
    };
    format!("{what} 0x{code}")
}

/// 로그 글은 아무 앱이나 쓸 수 있다. 터미널을 조작하거나 정렬을 깨는 글자를 뺀다.
pub fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.replace("\r\n", "\n").chars() {
        match c {
            '\n' => out.push('\n'),
            '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}' => {}
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(provider: &str, id: u32, level: u8, data: &[&str], message: &str) -> Event {
        let data: Vec<String> = data.iter().map(|s| s.to_string()).collect();
        Event::new(0, "Application".into(), 1, provider, id, level, &data, message)
    }

    #[test]
    fn crash() {
        let data = ["demo.exe", "1.0", "0", "ntdll.dll", "10", "0", "c0000005", "0"];
        let e = event("Application Error", 1000, 2, &data, "오류 있는 앱");
        assert_eq!((e.kind, e.name().as_str()), (Kind::Crash, "demo.exe"));
        assert_eq!(e.title, "메모리 접근 위반 0xc0000005 · ntdll.dll");
        // 값이 하나도 없어도 죽지 않는다.
        assert_eq!(event("Application Error", 1000, 2, &[], "").kind, Kind::Crash);
    }

    #[test]
    fn dotnet_service_and_plain() {
        let text = "Application: demo.exe\r\nDescription: x\r\nException Info: System.Exception: 끝";
        let e = event(".NET Runtime", 1026, 2, &[text], text);
        assert_eq!((e.kind, e.subject.as_str()), (Kind::Error, "demo.exe"));
        assert_eq!(e.title, "System.Exception: 끝");
        let e = event("Service Control Manager", 7034, 2, &["Demo Service", "1"], "");
        assert_eq!((e.kind, e.subject.as_str()), (Kind::Crash, "Demo Service"));
        let e = event("Microsoft-Windows-DNS-Client", 1012, 2, &[], "\r\n첫 줄\r\n둘째 줄");
        assert_eq!((e.name().as_str(), e.title.as_str()), ("DNS-Client 1012", "첫 줄"));
        assert_eq!(event("Microsoft-Windows-Kernel-Power", 41, 1, &[], "").kind, Kind::Critical);
    }

    #[test]
    fn groups_names_with_guid() {
        let id = "2ca13e3b-72e3-4391-946e-3ee3a8920000";
        assert_eq!(without_guid(&format!("시험-{id}")), "시험");
        assert_eq!(without_guid(&format!("app_{{{id}}}.exe")), "app.exe");
        assert_eq!(without_guid(id), id);
        assert_eq!(without_guid("한글 서비스"), "한글 서비스");
    }

    #[test]
    fn removes_terminal_controls() {
        assert_eq!(clean("a\u{1b}[31mb\u{202e}c\r\nd\te"), "a [31mbc\nd e");
    }
}
