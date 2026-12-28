mod brief;
mod collect;
mod office;
mod radar;
mod scan;
mod sessions;
mod ui;

use std::{
    env,
    f32::consts::TAU,
    io::{self, stdout},
    path::{Path, PathBuf},
    process::ExitCode,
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
/// 레이더 바늘이 한 바퀴 도는 시간(초).
const TURN: f32 = 6.0;

const HELP: &str = "\
Claude 세션이 일하는 모습과 프로젝트 변경을 보여주는 터미널 모니터

사용법: arba-tower [폴더] [--help | --version]

  폴더        프로젝트들이 들어 있는 폴더(기본값 C:\\claude)

  q, Esc      끝내기
  Tab         작업실(캐릭터)과 레이더 바꾸기
  space       움직임 멈춤과 다시 시작
  ↑ ↓         프로젝트 고르기(j, k도 됨)
  a           가장 최근에 바뀐 프로젝트를 자동으로 따라가기";

fn main() -> ExitCode {
    let mut root = PathBuf::from(r"C:\claude");
    if let Some(arg) = env::args_os().nth(1) {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            Some("-V" | "--version") => {
                println!("arba-tower {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            Some(other) if other.starts_with('-') => {
                eprintln!("모르는 옵션입니다: {other}\n\n{HELP}");
                return ExitCode::from(2);
            }
            _ => root = PathBuf::from(arg),
        }
    }
    if !root.is_dir() {
        eprintln!("폴더가 없습니다: {}", root.display());
        return ExitCode::from(2);
    }
    // 상대 경로로 받으면 감시 알림과 프로세스 경로를 비교할 수 없다.
    let root = std::path::absolute(&root).unwrap_or(root);
    let Some(home) = claude_home() else {
        eprintln!("사용자 폴더를 찾지 못했습니다.");
        return ExitCode::FAILURE;
    };
    // 레이더는 색으로만 그리므로 NO_COLOR가 있으면 줄무늬만 남는다.
    force_color_output(true);
    let result = ratatui::try_init().and_then(|t| run(t, &root, home));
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

fn run(mut terminal: DefaultTerminal, root: &Path, home: PathBuf) -> io::Result<()> {
    execute!(stdout(), SetTitle("ARBA Claude Tower"))?;
    let snapshots =
        collect::spawn(root.to_owned(), home).map_err(|e| io::Error::other(e.to_string()))?;
    let mut view = ui::View::new(root.display().to_string());
    let mut last = Instant::now();
    let mut dirty = true;
    loop {
        let started = Instant::now();
        while let Ok(s) = snapshots.try_recv() {
            view.update(s);
            dirty = true;
        }
        if view.spinning {
            let secs = (started - last).as_secs_f32();
            view.sweep = (view.sweep + TAU * secs / TURN).rem_euclid(TAU);
            view.clock += secs;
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
        KeyCode::Tab => view.radar_mode = !view.radar_mode,
        KeyCode::Char(' ') => view.spinning = !view.spinning,
        KeyCode::Up | KeyCode::Char('k' | 'K' | 'ㅏ') => view.step(-1),
        KeyCode::Down | KeyCode::Char('j' | 'J' | 'ㅓ') => view.step(1),
        KeyCode::Char('a' | 'A' | 'ㅁ') => view.follow_latest(),
        _ => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let mut view = ui::View::new(String::new());
        assert!(on_key(&mut view, KeyCode::Char(' ')));
        assert!(!view.spinning);
        on_key(&mut view, KeyCode::Tab);
        assert!(view.radar_mode);
        assert!(on_key(&mut view, KeyCode::Down));
        assert!(on_key(&mut view, KeyCode::Char('ㅁ')));
        assert!(!on_key(&mut view, KeyCode::Char('ㅂ')));
    }
}
