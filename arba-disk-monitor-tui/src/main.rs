mod drives;
mod scan;
mod space;
mod ui;

use std::{
    io::{self, stdout},
    path::PathBuf,
    process::ExitCode,
    sync::mpsc,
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

const FRAME: Duration = Duration::from_millis(50);
const DRIVE_EVERY: Duration = Duration::from_secs(2);

const HELP: &str = "\
폴더 용량을 행성계로 보여주는 터미널 디스크 모니터

사용법: arba-diskmon [폴더 또는 드라이브 | --help | --version]

  폴더를 적지 않으면 가장 많이 찬 드라이브부터 봅니다.

  q, Esc             끝내기
  ↑ ↓ PgUp PgDn      고르기
  Enter, →           고른 폴더로 들어가기
  ←, Backspace       상위 폴더로 나가기
  Tab                다음 드라이브
  r                  처음부터 다시 스캔
  space              공전 멈춤과 다시 시작

파일 내용은 읽지 않고 크기만 봅니다. 지우거나 바꾸는 기능은 없습니다.";

fn main() -> ExitCode {
    let drives = drives::list();
    let root = match std::env::args_os().nth(1) {
        None => {
            let fullest = drives.iter().max_by(|a, b| a.percent().total_cmp(&b.percent()));
            ui::drive_root(fullest.map_or('C', |d| d.letter))
        }
        Some(arg) => match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            Some("-V" | "--version") => {
                println!("arba-diskmon {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            text => {
                // "D:"만 쓰면 그 드라이브의 현재 폴더가 되므로 맨 위로 바꾼다.
                let path = match text.map(str::as_bytes) {
                    Some([letter, b':']) if letter.is_ascii_alphabetic() => {
                        ui::drive_root(char::from(letter.to_ascii_uppercase()))
                    }
                    _ => PathBuf::from(&arg),
                };
                match path.canonicalize() {
                    Ok(p) if p.is_dir() => p,
                    _ => {
                        eprintln!("폴더를 찾지 못했습니다: {}\n\n{HELP}", arg.display());
                        return ExitCode::from(2);
                    }
                }
            }
        },
    };
    let result = ratatui::try_init().and_then(|t| run(t, ui::View::new(drives, root)));
    ratatui::restore();
    if let Err(e) = result {
        eprintln!("화면을 그리지 못했습니다: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run(mut terminal: DefaultTerminal, mut view: ui::View) -> io::Result<()> {
    execute!(stdout(), SetTitle("ARBA Disk Monitor"))?;
    // 잠든 하드디스크는 응답에 몇 초가 걸려서 화면과 다른 스레드에서 묻는다.
    let (send, fresh) = mpsc::channel();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(DRIVE_EVERY);
            if send.send(drives::list()).is_err() {
                return;
            }
        }
    });
    let mut last = Instant::now();
    loop {
        let started = Instant::now();
        while let Ok(drives) = fresh.try_recv() {
            view.set_drives(drives);
        }
        view.tick();
        if view.moving {
            view.time += (started - last).as_secs_f32();
        }
        last = started;
        // 한 프레임을 한꺼번에 보여주게 해서 찢어짐을 막는다.
        execute!(stdout(), BeginSynchronizedUpdate)?;
        terminal.draw(|f| view.draw(f))?;
        execute!(stdout(), EndSynchronizedUpdate)?;
        // 다음 프레임까지 남은 시간 동안 입력을 기다린다.
        while event::poll(FRAME.saturating_sub(started.elapsed()))? {
            if let Event::Key(key) = event::read()?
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
        KeyCode::Char(' ') => view.moving = !view.moving,
        KeyCode::Up => view.step(-1),
        KeyCode::Down => view.step(1),
        KeyCode::PageUp => view.step(-10),
        KeyCode::PageDown => view.step(10),
        KeyCode::Enter | KeyCode::Right => view.enter(),
        KeyCode::Left | KeyCode::Backspace => view.leave(),
        KeyCode::Tab => view.next_drive(),
        KeyCode::Char('r' | 'R' | 'ㄱ') => view.rescan(),
        _ => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_walk_the_tree() {
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut view = ui::tests::view();
        view.open(project);
        scan::tests::finish(&view.scan);
        on_key(&mut view, KeyCode::Char('r'));
        scan::tests::finish(&view.scan);
        // 새 결과를 읽게 한다.
        std::thread::sleep(Duration::from_millis(350));
        view.tick();
        let src = view.entries.iter().position(|e| e.name == "src").expect("src 폴더");
        for _ in 0..src {
            on_key(&mut view, KeyCode::Down);
        }
        assert_eq!(view.selected(), src);
        on_key(&mut view, KeyCode::Enter);
        assert_ne!(view.dir, scan::ROOT);
        on_key(&mut view, KeyCode::Left);
        assert_eq!((view.dir, view.selected()), (scan::ROOT, src));
        on_key(&mut view, KeyCode::Left);
        assert_eq!(view.dir, scan::ROOT);
        for _ in 0..3 {
            on_key(&mut view, KeyCode::PageDown);
        }
        assert_eq!(view.selected(), view.entries.len() - 1);
        on_key(&mut view, KeyCode::Char(' '));
        assert!(!view.moving);
        assert!(!on_key(&mut view, KeyCode::Char('ㅂ')));
    }
}
