mod brief;
mod demo;
mod map;
mod sessions;
mod trains;
mod ui;

use std::{
    env,
    io::{self, stdout},
    path::PathBuf,
    process::ExitCode,
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

use ratatui::{
    DefaultTerminal,
    crossterm::{
        event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
        execute,
        style::force_color_output,
        terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate, SetTitle},
    },
};

const FRAME: Duration = Duration::from_millis(66);

const HELP: &str = "\
Claude 세션을 지하철 열차로, 작업 단계를 역으로 보여주는 터미널 노선도

사용법: arba-metro [폴더] [--night] [--demo] [--help | --version]

  폴더        프로젝트들이 들어 있는 폴더(기본값 C:\\claude)
  --night     어두운 화면으로 시작
  --demo      실제 기록 대신 가짜 열차로 화면 보기

  q, Esc      끝내기
  ↑ ↓         열차 고르기(j, k도 됨)
  a           일하는 열차를 자동으로 돌아가며 보기
  t           낮과 밤 화면 바꾸기
  space       움직임 멈춤과 다시 시작";

fn main() -> ExitCode {
    let mut root = PathBuf::from(r"C:\claude");
    let (mut night, mut fake) = (false, false);
    for arg in env::args_os().skip(1) {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            Some("-V" | "--version") => {
                println!("arba-metro {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            Some("--night") => night = true,
            Some("--demo") => fake = true,
            Some(other) if other.starts_with('-') => {
                eprintln!("모르는 옵션입니다: {other}\n\n{HELP}");
                return ExitCode::from(2);
            }
            _ => root = PathBuf::from(arg),
        }
    }
    let feed = if fake {
        demo::spawn()
    } else {
        if !root.is_dir() {
            eprintln!("폴더가 없습니다: {}", root.display());
            return ExitCode::from(2);
        }
        let Some(home) = claude_home() else {
            eprintln!("사용자 폴더를 찾지 못했습니다.");
            return ExitCode::FAILURE;
        };
        // 상대 경로로 받으면 기록에 나온 경로와 비교할 수 없다.
        match sessions::spawn(std::path::absolute(&root).unwrap_or(root), home) {
            Ok(feed) => feed,
            Err(e) => {
                eprintln!("프로세스 정보를 읽지 못했습니다: {e}");
                return ExitCode::FAILURE;
            }
        }
    };
    // 노선은 색으로만 구분되므로 NO_COLOR가 있어도 색을 쓴다.
    force_color_output(true);
    let mut view = ui::View::new();
    view.night = night;
    let result = ratatui::try_init().and_then(|t| run(t, view, &feed));
    ratatui::restore();
    if let Err(e) = result {
        eprintln!("화면을 그리지 못했습니다: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn claude_home() -> Option<PathBuf> {
    let set = |key| env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("CLAUDE_CONFIG_DIR").or_else(|| env::home_dir().map(|h| h.join(".claude")))
}

fn run(
    mut terminal: DefaultTerminal,
    mut view: ui::View,
    feed: &Receiver<Vec<sessions::Session>>,
) -> io::Result<()> {
    execute!(stdout(), SetTitle("ARBA Claude Metro"))?;
    let mut last = Instant::now();
    let mut dirty = true;
    loop {
        let started = Instant::now();
        while let Ok(s) = feed.try_recv() {
            view.update(s);
            dirty = true;
        }
        if view.running {
            view.tick((started - last).as_secs_f32());
            dirty = true;
        }
        last = started;
        if dirty {
            // 한 프레임을 한꺼번에 보여주게 해서 찢어짐을 막는다.
            execute!(stdout(), BeginSynchronizedUpdate)?;
            terminal.draw(|f| view.draw(f))?;
            execute!(stdout(), EndSynchronizedUpdate)?;
            dirty = false;
        }
        // 다음 프레임까지 남은 시간 동안 입력을 기다린다.
        while event::poll(FRAME.saturating_sub(started.elapsed()))? {
            match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    let ctrl_c = key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL);
                    if ctrl_c || !on_key(&mut view, key.code) {
                        return Ok(());
                    }
                    dirty = true;
                }
                Event::Resize(..) => dirty = true,
                _ => {}
            }
            if started.elapsed() >= FRAME {
                break;
            }
        }
    }
}

/// 끝내야 하면 false.
fn on_key(view: &mut ui::View, key: KeyCode) -> bool {
    match key {
        // 한글 입력 상태에서도 되도록 같은 자리의 자모를 함께 받는다.
        KeyCode::Esc | KeyCode::Char('q' | 'Q' | 'ㅂ') => return false,
        KeyCode::Char(' ') => view.running = !view.running,
        KeyCode::Char('t' | 'T' | 'ㅅ') => view.night = !view.night,
        KeyCode::Up | KeyCode::Char('k' | 'K' | 'ㅏ') => view.step(-1),
        KeyCode::Down | KeyCode::Char('j' | 'J' | 'ㅓ') => view.step(1),
        KeyCode::Char('a' | 'A' | 'ㅁ') => view.auto(),
        _ => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let mut view = ui::View::new();
        assert!(on_key(&mut view, KeyCode::Char(' ')));
        assert!(!view.running);
        on_key(&mut view, KeyCode::Char('ㅅ'));
        assert!(view.night);
        assert!(on_key(&mut view, KeyCode::Down));
        assert!(!on_key(&mut view, KeyCode::Char('ㅂ')));
    }
}
