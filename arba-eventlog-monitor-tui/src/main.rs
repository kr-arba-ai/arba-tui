mod demo;
mod event;
mod log;
mod rain;
mod ui;

use std::{
    io::{self, stdout},
    process::ExitCode,
    time::{Duration, Instant},
};

use ratatui::{
    DefaultTerminal,
    crossterm::{
        event::{self as input, Event, KeyCode, KeyEventKind, KeyModifiers},
        execute,
        terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate, SetTitle},
    },
};

use event::Kind;

const FRAME: Duration = Duration::from_millis(50);

const HELP: &str = "\
Windows 오류와 앱 충돌을 매트릭스처럼 흘려 보여주는 터미널 모니터

사용법: arba-eventmon [--demo | --help | --version]

  --demo      실제 로그 대신 가짜 이벤트로 화면을 본다

  q, Esc      끝내기
  ↑ ↓         기록 고르기 (PgUp PgDn 열 줄씩, Home 맨 위)
  f           보기: 전부, 오류부터, 충돌부터
  t           기간: 7일, 24시간
  g           같은 문제끼리 묶기, 하나씩 보기
  z           비만 보기
  space       비 멈춤과 다시 시작

이벤트 로그는 읽기만 하고 지우거나 바꾸지 않는다.";

fn main() -> ExitCode {
    let mut demo = false;
    if let Some(arg) = std::env::args().nth(1) {
        match arg.as_str() {
            "--demo" => demo = true,
            "-h" | "--help" => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("arba-eventmon {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            _ => {
                eprintln!("모르는 옵션입니다: {arg}\n\n{HELP}");
                return ExitCode::from(2);
            }
        }
    }
    let result = ratatui::try_init().and_then(|t| run(t, demo));
    ratatui::restore();
    if let Err(e) = result {
        eprintln!("화면을 그리지 못했습니다: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run(mut terminal: DefaultTerminal, demo: bool) -> io::Result<()> {
    execute!(stdout(), SetTitle("ARBA Event Log Monitor"))?;
    let (messages, host) = if demo {
        (demo::spawn(), "데모 (가짜 이벤트)".to_owned())
    } else {
        (log::spawn()?, std::env::var("COMPUTERNAME").unwrap_or_default())
    };
    let mut view = ui::View::new(host);
    let mut last = Instant::now();
    loop {
        let started = Instant::now();
        let mut changed = false;
        while let Ok(m) = messages.try_recv() {
            view.receive(m);
            changed = true;
        }
        if changed {
            view.rebuild();
        }
        // 창을 옮기는 동안처럼 오래 멈췄다 돌아와도 비가 건너뛰지 않게 한다.
        let secs = (started - last).as_secs_f32().min(0.2);
        last = started;
        view.step(secs, terminal.get_frame().area());
        // 한 프레임을 한꺼번에 보여주게 해서 찢어짐을 막는다.
        execute!(stdout(), BeginSynchronizedUpdate)?;
        terminal.draw(|f| view.draw(f))?;
        execute!(stdout(), EndSynchronizedUpdate)?;
        // 다음 프레임까지 남은 시간 동안 입력을 기다린다.
        while input::poll(FRAME.saturating_sub(started.elapsed()))? {
            if let Event::Key(key) = input::read()?
                && key.kind != KeyEventKind::Release
            {
                let ctrl_c =
                    key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
                if ctrl_c || !on_key(&mut view, key.code) {
                    return Ok(());
                }
            }
            if started.elapsed() >= FRAME {
                break;
            }
        }
    }
}

/// 끝내야 하면 false. 한글 입력 상태에서도 되도록 같은 자리의 자모를 함께 받는다.
fn on_key(view: &mut ui::View, key: KeyCode) -> bool {
    match key {
        KeyCode::Esc | KeyCode::Char('q' | 'Q' | 'ㅂ') => return false,
        KeyCode::Char(' ') => view.paused = !view.paused,
        KeyCode::Up => view.select(-1),
        KeyCode::Down => view.select(1),
        KeyCode::PageUp => view.select(-10),
        KeyCode::PageDown => view.select(10),
        KeyCode::Home => view.selected = 0,
        KeyCode::Char('z' | 'Z' | 'ㅋ') => view.full = !view.full,
        KeyCode::Char('f' | 'F' | 'ㄹ') => {
            view.least = match view.least {
                Kind::Warning => Kind::Error,
                Kind::Error => Kind::Crash,
                _ => Kind::Warning,
            };
            view.rebuild();
        }
        KeyCode::Char('t' | 'T' | 'ㅅ') => {
            view.week = !view.week;
            view.rebuild();
        }
        KeyCode::Char('g' | 'G' | 'ㅎ') => {
            view.grouped = !view.grouped;
            view.rebuild();
        }
        _ => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let mut view = ui::tests::sample();
        for _ in 0..9 {
            on_key(&mut view, KeyCode::Down);
        }
        assert_eq!(view.selected, 2);
        on_key(&mut view, KeyCode::Home);
        assert_eq!(view.selected, 0);
        on_key(&mut view, KeyCode::Char('ㄹ'));
        assert_eq!(view.least, Kind::Error);
        on_key(&mut view, KeyCode::Char('f'));
        on_key(&mut view, KeyCode::Char('f'));
        assert_eq!(view.least, Kind::Warning);
        for key in [' ', 'z', 't', 'g'] {
            assert!(on_key(&mut view, KeyCode::Char(key)));
        }
        assert!(view.paused && view.full && !view.week && !view.grouped);
        assert!(!on_key(&mut view, KeyCode::Char('q')));
    }
}
