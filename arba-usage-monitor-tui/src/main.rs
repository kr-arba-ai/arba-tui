mod city;
mod record;
mod ui;
mod win;

use std::{
    io::{self, stdout},
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};

use ratatui::{
    DefaultTerminal,
    crossterm::{
        event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
        execute,
        terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate, SetTitle},
    },
};

const FRAME: Duration = Duration::from_millis(100);

const HELP: &str = "\
하루의 앱 사용 시간을 도시의 낮과 밤으로 보여주는 터미널 모니터

사용법: arba-usage [--demo] [--data 폴더] [--help | --version]

  --demo        꾸며 낸 예시로 화면만 보기(기록하지 않음)
  --data 폴더   기록을 둘 폴더(기본: %LOCALAPPDATA%\\arba-usage-monitor)

  q, Esc      끝내기
  ← →         시간 고르기
  ↑ ↓         전날, 다음 날
  t           오늘로 돌아가기
  space       하루 다시 보기
  p           기록 멈춤과 다시 시작

켜져 있는 동안 맨 앞 창의 앱 이름과 시간만 이 PC에 기록합니다.";

struct Options {
    demo: bool,
    data: Option<PathBuf>,
}

fn main() -> ExitCode {
    let mut options = Options { demo: false, data: None };
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            Some("-V" | "--version") => {
                println!("arba-usage {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            Some("--demo") => options.demo = true,
            Some("--data") => match args.next() {
                Some(dir) => options.data = Some(dir.into()),
                None => {
                    eprintln!("--data 뒤에 폴더를 적어 주세요");
                    return ExitCode::from(2);
                }
            },
            _ => {
                eprintln!("모르는 옵션입니다: {}\n\n{HELP}", arg.to_string_lossy());
                return ExitCode::from(2);
            }
        }
    }
    let result = start(options);
    if let Err(e) = result {
        eprintln!("실행하지 못했습니다: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn start(options: Options) -> io::Result<()> {
    let (view, recorder) = if options.demo {
        (ui::View::new(ui::Source::Demo), None)
    } else {
        let dir = match options.data {
            Some(dir) => dir,
            None => std::env::var_os("LOCALAPPDATA")
                .map(|d| PathBuf::from(d).join("arba-usage-monitor"))
                .ok_or_else(|| io::Error::other("LOCALAPPDATA가 없습니다. --data로 폴더를 정해 주세요"))?,
        };
        let recorder = record::spawn(dir.clone())?;
        (ui::View::new(ui::Source::Files(dir)), Some(recorder))
    };
    let result = ratatui::try_init().and_then(|t| run(t, view, recorder.as_ref()));
    ratatui::restore();
    result
}

fn run(
    mut terminal: DefaultTerminal,
    mut view: ui::View,
    recorder: Option<&record::Handle>,
) -> io::Result<()> {
    execute!(stdout(), SetTitle("ARBA Usage Monitor"))?;
    let mut date = view.now().date();
    loop {
        let started = Instant::now();
        view.follow_midnight(date);
        date = view.now().date();
        let status = recorder.map(|r| r.status.lock().unwrap().clone()).unwrap_or_default();
        // 한 프레임을 한꺼번에 보여주게 해서 찢어짐을 막는다.
        execute!(stdout(), BeginSynchronizedUpdate)?;
        terminal.draw(|f| view.draw(f, &status))?;
        execute!(stdout(), EndSynchronizedUpdate)?;
        // 다음 프레임까지 남은 시간 동안 입력을 기다린다.
        while event::poll(FRAME.saturating_sub(started.elapsed()))? {
            if let Event::Key(key) = event::read()?
                && key.kind != KeyEventKind::Release
            {
                let ctrl_c =
                    key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
                if ctrl_c || !on_key(&mut view, recorder, key.code) {
                    return Ok(());
                }
            }
            if started.elapsed() >= FRAME {
                break;
            }
        }
    }
}

/// 끝내야 하면 false.
fn on_key(view: &mut ui::View, recorder: Option<&record::Handle>, key: KeyCode) -> bool {
    match key {
        // 한글 입력 상태에서도 되도록 같은 자리의 자모를 함께 받는다.
        KeyCode::Esc | KeyCode::Char('q' | 'Q' | 'ㅂ') => return false,
        KeyCode::Left => view.move_focus(-1),
        KeyCode::Right => view.move_focus(1),
        KeyCode::Up => view.move_day(-1),
        KeyCode::Down => view.move_day(1),
        KeyCode::Char('t' | 'T' | 'ㅅ') => view.today(),
        KeyCode::Char(' ') => {
            view.focus = None;
            view.replay = match view.replay {
                Some(_) => None,
                None => Some(Instant::now()),
            };
        }
        KeyCode::Char('p' | 'P' | 'ㅔ') => {
            if let Some(r) = recorder {
                let mut status = r.status.lock().unwrap();
                status.paused = !status.paused;
            }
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
        let mut view = ui::View::new(ui::Source::Demo);
        let today = view.day;
        assert!(on_key(&mut view, None, KeyCode::Up));
        assert!(view.day < today);
        assert!(on_key(&mut view, None, KeyCode::Char('ㅅ')));
        assert_eq!(view.day, today);
        assert!(on_key(&mut view, None, KeyCode::Char(' ')));
        assert!(view.replay.is_some());
        assert!(on_key(&mut view, None, KeyCode::Char(' ')));
        assert!(view.replay.is_none());
        assert!(on_key(&mut view, None, KeyCode::Char('p')));
        assert!(!on_key(&mut view, None, KeyCode::Char('q')));
    }
}
