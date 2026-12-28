mod config;
mod demo;
mod ecg;
mod monitor;
mod probe;
mod ui;

use std::{
    fs,
    io::{self, Write, stdout},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    time::{Duration, Instant, SystemTime},
};

use chrono::Local;
use ratatui::{
    DefaultTerminal,
    crossterm::{
        event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
        execute,
        terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate, SetTitle},
    },
};

const FRAME: Duration = Duration::from_millis(50);
/// 설정 파일이 바뀌었는지 보는 간격
const RELOAD: Duration = Duration::from_secs(1);

const HELP: &str = "\
서버 응답 시간과 장애를 심전도로 보여주는 터미널 모니터

사용법: arba-server-monitor [--config <파일> | --demo | --help | --version]

  --config <파일>  감시할 주소를 적은 파일(기본: servers.toml)
  --demo           이 PC 안의 가짜 서버로 구경하기

  q, Esc      끝내기
  ↑ ↓         서버 고르기
  r           모든 서버를 지금 확인
  e           메모장으로 주소 편집(저장하면 바로 반영)
  v           파형 방식 바꾸기(훑기, 흘리기)
  ← →         파형 속도
  s           장애가 나면 소리 내기";

struct App {
    monitor: monitor::Monitor,
    view: ui::View,
    /// 데모에서는 None
    file: Option<PathBuf>,
    stamp: Option<SystemTime>,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let file = match args[..] {
        [] => Some(config::locate()),
        ["--config", path] => Some(PathBuf::from(path)),
        ["--demo"] => None,
        ["-h" | "--help"] => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        ["-V" | "--version"] => {
            println!("arba-server-monitor {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("모르는 옵션입니다: {}\n\n{HELP}", args.join(" "));
            return ExitCode::from(2);
        }
    };
    let result = App::new(file).and_then(|app| ratatui::try_init().and_then(|t| run(t, app)));
    ratatui::restore();
    if let Err(e) = result {
        eprintln!("실행하지 못했습니다: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run(mut terminal: DefaultTerminal, mut app: App) -> io::Result<()> {
    execute!(stdout(), SetTitle("ARBA Server Monitor"))?;
    let mut checked = Instant::now();
    loop {
        let started = Instant::now();
        if started - checked >= RELOAD {
            checked = started;
            app.reload()?;
        }
        if app.monitor.poll() && app.view.sound {
            stdout().write_all(b"\x07")?;
        }
        // 한 프레임을 한꺼번에 보여주게 해서 찢어짐을 막는다.
        execute!(stdout(), BeginSynchronizedUpdate)?;
        terminal.draw(|f| app.view.draw(f, &app.monitor, app.monitor.now(), Local::now()))?;
        execute!(stdout(), EndSynchronizedUpdate)?;
        // 다음 프레임까지 남은 시간 동안 입력을 기다린다.
        while event::poll(FRAME.saturating_sub(started.elapsed()))? {
            if let Event::Key(key) = event::read()?
                && key.kind != KeyEventKind::Release
            {
                let ctrl_c =
                    key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
                if ctrl_c || !app.on_key(key.code) {
                    return Ok(());
                }
            }
            if started.elapsed() >= FRAME {
                break;
            }
        }
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl App {
    fn new(file: Option<PathBuf>) -> io::Result<Self> {
        let mut app = Self {
            monitor: monitor::Monitor::new(),
            view: ui::View {
                selected: 0,
                mode: ecg::Mode::Sweep,
                dots_per_sec: 8.0,
                sound: false,
                demo: file.is_none(),
                path: file.as_deref().map_or(String::new(), |p| p.display().to_string()),
                error: None,
            },
            file,
            stamp: None,
        };
        match &app.file {
            Some(path) => {
                app.stamp = modified(path);
                app.load()?;
            }
            None => app.monitor.set_targets(demo::targets()?)?,
        }
        Ok(app)
    }

    fn reload(&mut self) -> io::Result<()> {
        let Some(path) = &self.file else { return Ok(()) };
        let stamp = modified(path);
        if stamp != self.stamp {
            self.stamp = stamp;
            self.load()?;
        }
        Ok(())
    }

    /// 잘못 적은 파일이면 오류만 알리고 이전 목록을 유지한다.
    fn load(&mut self) -> io::Result<()> {
        let Some(path) = &self.file else { return Ok(()) };
        match config::read(path) {
            Ok(targets) => {
                self.view.error = None;
                self.monitor.set_targets(targets)?;
                self.view.selected =
                    self.view.selected.min(self.monitor.lanes.len().saturating_sub(1));
            }
            Err(e) => self.view.error = Some(e),
        }
        Ok(())
    }

    fn edit(&mut self) {
        let Some(path) = &self.file else { return };
        let opened = if path.exists() { Ok(()) } else { fs::write(path, config::EXAMPLE) }
            .and_then(|()| Command::new("notepad.exe").arg(path).spawn());
        if let Err(e) = opened {
            self.view.error = Some(format!("설정 파일을 열지 못했습니다: {e}"));
        }
    }

    /// 끝내야 하면 false.
    fn on_key(&mut self, key: KeyCode) -> bool {
        let view = &mut self.view;
        match key {
            // 한글 입력 상태에서도 되도록 같은 자리의 자모를 함께 받는다.
            KeyCode::Esc | KeyCode::Char('q' | 'Q' | 'ㅂ') => return false,
            KeyCode::Up => view.selected = view.selected.saturating_sub(1),
            KeyCode::Down => {
                view.selected = (view.selected + 1).min(self.monitor.lanes.len().saturating_sub(1));
            }
            KeyCode::Left => view.dots_per_sec = (view.dots_per_sec / 2.0).max(2.0),
            KeyCode::Right => view.dots_per_sec = (view.dots_per_sec * 2.0).min(32.0),
            KeyCode::Char('v' | 'V' | 'ㅍ') => {
                view.mode = match view.mode {
                    ecg::Mode::Sweep => ecg::Mode::Scroll,
                    ecg::Mode::Scroll => ecg::Mode::Sweep,
                }
            }
            KeyCode::Char('s' | 'S' | 'ㄴ') => view.sound = !view.sound,
            KeyCode::Char('r' | 'R' | 'ㄱ') => self.monitor.check_now(),
            KeyCode::Char('e' | 'E' | 'ㄷ') => self.edit(),
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_the_file_updates_the_list_and_mistakes_keep_it() {
        let dir = std::env::temp_dir().join(format!("arba-server-monitor-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("servers.toml");
        let mut app = App::new(Some(path.clone())).unwrap();
        assert!(app.monitor.lanes.is_empty() && app.view.error.is_none());
        let addr = demo::serve(|_| (Duration::ZERO, 200)).unwrap();
        let mut save = |text: String| {
            // 저장 시각이 같게 찍히지 않도록 잠깐 쉰다.
            std::thread::sleep(Duration::from_millis(30));
            fs::write(&path, text).unwrap();
            app.reload().unwrap();
            (app.monitor.lanes.len(), app.view.error.is_some())
        };
        assert_eq!(save(format!("[[server]]\nurl = \"tcp://{addr}\"")), (1, false));
        assert_eq!(save("[[server]\n".into()), (1, true));
        assert_eq!(save(String::new()), (0, false));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn keys() {
        let mut app = App::new(None).unwrap();
        for _ in 0..9 {
            assert!(app.on_key(KeyCode::Down));
            app.on_key(KeyCode::Right);
        }
        assert_eq!((app.view.selected, app.view.dots_per_sec), (3, 32.0));
        app.on_key(KeyCode::Char('ㅍ'));
        assert_eq!(app.view.mode, ecg::Mode::Scroll);
        app.on_key(KeyCode::Char('s'));
        assert!(app.view.sound);
        assert!(!app.on_key(KeyCode::Char('q')));
    }
}
