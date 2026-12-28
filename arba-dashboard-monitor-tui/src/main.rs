mod cockpit;
mod feed;
mod globe;
mod ui;

use std::{
    env,
    io::{self, stdout},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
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

use feed::{Hub, Panel};

const FRAME: Duration = Duration::from_millis(66);
/// 멈춰 두었을 때 숫자만 새로 그리는 간격
const SLOW: Duration = Duration::from_millis(500);
const MESSAGE: Duration = Duration::from_secs(5);

const HELP: &str = "\
여러 모니터의 핵심 수치를 우주선 조종석처럼 모아 보여주는 터미널 프로그램

사용법: arba-dashboard [프로젝트들이 모인 폴더]
        arba-dashboard [--demo | --help | --version]

  --demo      이 PC의 값을 읽지 않고 가짜 값으로 화면만 보여줍니다

  q, Esc      끝내기
  방향키      계기 고르기(맨 위에서 ↑를 누르면 창밖의 날씨·지진)
  Enter       고른 계기의 모니터를 새 창으로 열기
  space       움직임 멈춤과 다시 시작";

fn main() -> ExitCode {
    let mut root = None;
    let mut demo = false;
    if let Some(arg) = env::args_os().nth(1) {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            Some("-V" | "--version") => {
                println!("arba-dashboard {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            Some("--demo") => demo = true,
            Some(other) if other.starts_with('-') => {
                eprintln!("모르는 옵션입니다: {other}\n\n{HELP}");
                return ExitCode::from(2);
            }
            _ => root = Some(PathBuf::from(arg)),
        }
    }
    let root = root.unwrap_or_else(find_root);
    let root = std::path::absolute(&root).unwrap_or(root);
    if !root.is_dir() {
        eprintln!("폴더가 없습니다: {}", root.display());
        return ExitCode::from(2);
    }
    let result = ratatui::try_init().and_then(|t| run(t, &root, demo));
    ratatui::restore();
    if let Err(e) = result {
        eprintln!("화면을 그리지 못했습니다: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// 다른 모니터들이 있는 폴더. 실행 파일이나 지금 폴더에서 위로 올라가며 찾는다.
fn find_root() -> PathBuf {
    let here = env::current_dir().unwrap_or_default();
    let exe = env::current_exe().unwrap_or_default();
    exe.ancestors()
        .skip(1)
        .chain(here.ancestors())
        .find(|d| d.join(Panel::Cpu.folder()).is_dir())
        .map_or_else(|| here.clone(), Path::to_path_buf)
}

fn run(mut terminal: DefaultTerminal, root: &Path, demo: bool) -> io::Result<()> {
    execute!(stdout(), SetTitle("ARBA Dashboard"))?;
    let mut hub = if demo { Hub::demo() } else { Hub::spawn(root).map_err(io::Error::other)? };
    let mut view = ui::View::new();
    let mut last = Instant::now();
    let mut told = Instant::now();
    loop {
        let started = Instant::now();
        hub.poll();
        view.advance((started - last).as_secs_f32().min(0.5), &hub.board);
        last = started;
        if told.elapsed() > MESSAGE {
            view.message = None;
        }
        // 한 프레임을 한꺼번에 보여주게 해서 찢어짐을 막는다.
        execute!(stdout(), BeginSynchronizedUpdate)?;
        terminal.draw(|f| view.draw(f, &hub.board))?;
        execute!(stdout(), EndSynchronizedUpdate)?;
        let frame = if view.paused { SLOW } else { FRAME };
        // 다음 프레임까지 남은 시간 동안 입력을 기다린다.
        while event::poll(frame.saturating_sub(started.elapsed()))? {
            match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    let ctrl_c = key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL);
                    match on_key(&mut view, key.code) {
                        _ if ctrl_c => return Ok(()),
                        Act::Quit => return Ok(()),
                        // 누르고 있어도 창이 여러 개 열리지 않게 한다.
                        Act::Open if key.kind == KeyEventKind::Press => {
                            view.message = Some(open(root, view.picked));
                            told = Instant::now();
                        }
                        _ => {}
                    }
                    break;
                }
                Event::Resize(..) => break,
                _ => {}
            }
        }
    }
}

#[derive(PartialEq, Debug)]
enum Act {
    None,
    Open,
    Quit,
}

fn on_key(view: &mut ui::View, key: KeyCode) -> Act {
    match key {
        // 한글 입력 상태에서도 되도록 같은 자리의 자모를 함께 받는다.
        KeyCode::Esc | KeyCode::Char('q' | 'Q' | 'ㅂ') => return Act::Quit,
        KeyCode::Enter => return Act::Open,
        KeyCode::Char(' ') => view.paused = !view.paused,
        KeyCode::Left => view.step(-1, 0),
        KeyCode::Right => view.step(1, 0),
        KeyCode::Up => view.step(0, -1),
        KeyCode::Down => view.step(0, 1),
        _ => {}
    }
    Act::None
}

/// 고른 모니터의 start.bat을 실행하고 화면에 보일 말을 돌려준다.
fn open(root: &Path, panel: Panel) -> String {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let dir = root.join(panel.folder());
    let bat = dir.join("start.bat");
    if !bat.is_file() {
        return format!("{} 폴더에 start.bat이 없어요", panel.folder());
    }
    // 아직 빌드하지 않았으면 빌드하는 모습이 보이도록 새 창에서 실행한다.
    let built = std::fs::read_dir(dir.join("target/release"))
        .is_ok_and(|d| d.flatten().any(|e| e.path().extension().is_some_and(|x| x == "exe")));
    let mut command = if built {
        let mut c = Command::new(&bat);
        c.creation_flags(CREATE_NO_WINDOW);
        c
    } else {
        let mut c = Command::new("wt.exe");
        c.args(["-w", "new", "cmd.exe", "/c"]).arg(&bat);
        c
    };
    let started = command
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match started {
        Ok(_) => format!("{} 모니터를 새 창으로 열어요", panel.name()),
        Err(e) => format!("{} 모니터를 열지 못했어요: {e}", panel.name()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let mut view = ui::View::new();
        assert_eq!(on_key(&mut view, KeyCode::Char(' ')), Act::None);
        assert!(view.paused);
        on_key(&mut view, KeyCode::Right);
        assert_eq!(view.picked, Panel::Memory);
        assert_eq!(on_key(&mut view, KeyCode::Enter), Act::Open);
        assert_eq!(on_key(&mut view, KeyCode::Char('ㅂ')), Act::Quit);
    }

    #[test]
    fn finds_the_folder_with_the_other_monitors() {
        assert_eq!(Some(find_root().as_path()), Path::new(env!("CARGO_MANIFEST_DIR")).parent());
    }

    #[test]
    fn missing_monitor_is_explained() {
        assert!(open(Path::new(r"C:\no-such-folder"), Panel::Gpu).contains("start.bat이 없어요"));
    }
}
