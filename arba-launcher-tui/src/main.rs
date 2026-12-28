mod catalog;
mod launch;
mod scene;
mod ui;

use std::{
    io::{self, stdout},
    path::PathBuf,
    process::ExitCode,
    sync::mpsc::{self, Sender},
    time::{Duration, Instant},
};

use ratatui::{
    DefaultTerminal,
    crossterm::{
        event::{
            self, DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture,
            Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
        },
        execute,
        terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate, SetTitle},
    },
};

const FRAME: Duration = Duration::from_millis(66);
/// 다른 창을 쓰는 동안에는 천천히 그려 CPU를 아낀다.
const IDLE_FRAME: Duration = Duration::from_millis(500);
/// Enter 를 누르고 있어도 창이 여러 개 열리지 않게 한다.
const REOPEN: Duration = Duration::from_millis(1500);

const USAGE: &str = "\
ARBA TUI 프로그램을 한 메뉴에서 골라 여는 터미널 런처

사용법: arba-launcher [--list | --help | --version]

  --list  프로그램과 상태를 글자로만 출력

목록은 programs.toml 에서 고칩니다. 키는 실행한 뒤 ? 를 누르면 나옵니다.";

fn main() -> ExitCode {
    let arg = std::env::args().nth(1);
    match arg.as_deref() {
        None | Some("--list") => {}
        Some("-h" | "--help") => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Some("-V" | "--version") => {
            println!("arba-launcher {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some(other) => {
            eprintln!("모르는 옵션입니다: {other}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    }
    let Some(home) = catalog::home() else {
        eprintln!("실행 파일의 위쪽 폴더에서 {} 을 찾지 못했습니다.", catalog::LIST);
        return ExitCode::FAILURE;
    };
    if arg.is_some() {
        return match catalog::load(&home) {
            Ok(list) => {
                for p in list {
                    println!("{:?}\t{}\t{}", p.state, p.folder, p.title);
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    let result = ratatui::try_init().and_then(|t| run(t, home));
    let _ = execute!(stdout(), DisableMouseCapture, DisableFocusChange);
    ratatui::restore();
    if let Err(e) = result {
        eprintln!("화면을 그리지 못했습니다: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

struct App {
    view: ui::View,
    errors: Sender<String>,
    opened: Option<(String, Instant)>,
}

fn run(mut terminal: DefaultTerminal, home: PathBuf) -> io::Result<()> {
    execute!(stdout(), SetTitle("ARBA Launcher"), EnableMouseCapture, EnableFocusChange)?;
    let lists = launch::watch(home);
    let (errors, failed) = mpsc::channel();
    let mut app = App { view: ui::View::new(), errors, opened: None };
    let begin = Instant::now();
    let mut focused = true;
    loop {
        let started = Instant::now();
        while let Ok(list) = lists.try_recv() {
            app.view.update(list);
        }
        while let Ok(e) = failed.try_recv() {
            app.view.say(e, false);
        }
        app.view.time = begin.elapsed().as_secs_f32();
        // 한 프레임을 한꺼번에 보여주게 해서 찢어짐을 막는다.
        execute!(stdout(), BeginSynchronizedUpdate)?;
        terminal.draw(|f| app.view.draw(f))?;
        execute!(stdout(), EndSynchronizedUpdate)?;

        let frame = if focused { FRAME } else { IDLE_FRAME };
        while event::poll(frame.saturating_sub(started.elapsed()))? {
            match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    let ctrl_c = key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL);
                    if ctrl_c || !app.on_key(key.code) {
                        return Ok(());
                    }
                }
                Event::Mouse(m) => match m.kind {
                    MouseEventKind::Down(MouseButton::Left) => {
                        if app.view.click(m.column, m.row) {
                            app.open(false);
                        }
                    }
                    MouseEventKind::ScrollUp => app.view.move_by(-1),
                    MouseEventKind::ScrollDown => app.view.move_by(1),
                    _ => continue,
                },
                Event::FocusGained => focused = true,
                Event::FocusLost => focused = false,
                _ => {}
            }
            // 느리게 그리는 중에도 입력에는 바로 반응한다.
            if !focused || started.elapsed() >= FRAME {
                break;
            }
        }
    }
}

impl App {
    /// 끝내야 하면 false.
    fn on_key(&mut self, key: KeyCode) -> bool {
        let view = &mut self.view;
        if view.help {
            view.help = false;
            return true;
        }
        match key {
            // 한글 입력 상태에서도 되도록 같은 자리의 자모를 함께 받는다.
            KeyCode::Char('q' | 'Q' | 'ㅂ') | KeyCode::Esc => return false,
            KeyCode::Up | KeyCode::Char('k' | 'ㅏ') => view.move_by(-1),
            KeyCode::Down | KeyCode::Char('j' | 'ㅓ') => view.move_by(1),
            KeyCode::PageUp => view.move_by(-5),
            KeyCode::PageDown => view.move_by(5),
            KeyCode::Home => view.move_by(isize::MIN),
            KeyCode::End => view.move_by(isize::MAX),
            KeyCode::Char('?') | KeyCode::F(1) => view.help = true,
            KeyCode::Enter => self.open(false),
            KeyCode::Char('d' | 'D' | 'ㅇ') => self.open(true),
            _ => {}
        }
        true
    }

    fn open(&mut self, demo: bool) {
        let Some(p) = self.view.current().cloned() else { return };
        if !p.state.can_open() {
            self.view.say(format!("{}: 아직 열 수 없어요", p.title), false);
            return;
        }
        if demo && p.demo.is_none() {
            self.view.say(format!("{}: 데모가 없어요. Enter로 열어 주세요", p.title), false);
            return;
        }
        if self.opened.as_ref().is_some_and(|(f, at)| *f == p.folder && at.elapsed() < REOPEN) {
            return;
        }
        match launch::open(&p, demo, &self.errors) {
            Ok(()) => {
                self.opened = Some((p.folder, Instant::now()));
                self.view.say(format!("{} 여는 중", p.title), true);
            }
            Err(e) => self.view.say(format!("{}: 열지 못했어요 ({e})", p.title), false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use catalog::{Program, State};

    #[test]
    fn keys() {
        let (errors, _rx) = mpsc::channel();
        let mut app = App { view: ui::View::new(), errors, opened: None };
        assert!(app.on_key(KeyCode::Enter), "목록이 비어도 괜찮다");
        let program = |folder: &str| Program {
            folder: folder.into(),
            title: folder.into(),
            group: "g".into(),
            scene: String::new(),
            about: String::new(),
            state: State::InProgress,
            dir: Default::default(),
            demo: None,
            exe: None,
            running: false,
            bundled: None,
            size: None,
        };
        app.view.update(Ok(vec![program("a"), program("b")]));
        app.on_key(KeyCode::Down);
        app.on_key(KeyCode::Down);
        assert_eq!(app.view.current().unwrap().folder, "b");
        app.on_key(KeyCode::Enter);
        app.on_key(KeyCode::Char('d'));
        assert!(app.opened.is_none(), "완성 전에는 열리지 않는다");
        app.on_key(KeyCode::Char('?'));
        assert!(app.on_key(KeyCode::Char('q')), "도움말만 닫힌다");
        assert!(!app.on_key(KeyCode::Char('ㅂ')));
    }
}
