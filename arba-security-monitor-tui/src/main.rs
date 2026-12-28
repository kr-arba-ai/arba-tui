mod apps;
mod collect;
mod geo;
mod names;
mod radar;
mod scope;
mod startup;
mod store;
mod ui;
mod win;

use collect::Command;
use ratatui::{
    DefaultTerminal,
    crossterm::{
        event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
        execute,
        terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate, SetTitle},
    },
};
use std::{
    fs::File,
    io::{self, stdout},
    process::ExitCode,
    sync::mpsc::{Receiver, Sender},
    time::{Duration, Instant},
};

const FRAME: Duration = Duration::from_millis(50);
/// 빛줄기가 한 바퀴 도는 시간(초)
const TURN: f32 = 5.0;

const HELP: &str = "\
새 포트, 처음 보는 연결, 새 시작 프로그램을 레이더에 보여주는 터미널 보안 모니터

사용법: arba-secmon [--help | --version]

  q, Esc      끝내기
  Tab         목록 바꾸기(새로 발견, 포트, 연결, 시작 프로그램)
  ↑ ↓         고르기 (PgUp, PgDn 은 열 줄씩)
  Enter       고른 것을 확인함으로 바꾸기
  a           새로 발견한 것을 모두 확인함으로 바꾸기
  u           방금 확인한 것 되돌리기
  space       레이더 멈춤과 다시 시작

이 PC의 상태를 읽어서 보여주기만 하며, 막거나 지우지 않습니다.";

fn main() -> ExitCode {
    if let Some(arg) = std::env::args().nth(1) {
        return match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                ExitCode::SUCCESS
            }
            "-V" | "--version" => {
                println!("arba-secmon {}", env!("CARGO_PKG_VERSION"));
                ExitCode::SUCCESS
            }
            _ => {
                eprintln!("모르는 옵션입니다: {arg}\n\n{HELP}");
                ExitCode::from(2)
            }
        };
    }
    match start() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn start() -> Result<(), String> {
    let dir = store::data_dir().map_err(|e| format!("data 폴더를 만들지 못했습니다: {e}"))?;
    // 두 개가 함께 돌면 서로의 기억을 덮어쓴다. 잠금은 끝날 때 저절로 풀린다.
    let lock = File::create(dir.join("lock")).map_err(|e| format!("잠금 파일을 만들지 못했습니다: {e}"))?;
    if lock.try_lock().is_err() {
        return Err("이미 실행 중입니다.".into());
    }
    let path = dir.join("known.json");
    let store = store::Store::open(path.clone()).map_err(|e| {
        format!("기억 파일을 읽지 못했습니다: {e}\n{}\n파일을 고치거나 옮긴 뒤 다시 실행하세요.", path.display())
    })?;
    let (snapshots, commands, worker) =
        collect::spawn(store).map_err(|e| format!("수집을 시작하지 못했습니다: {e}"))?;
    let result = ratatui::try_init().and_then(|t| run(t, &snapshots, &commands));
    ratatui::restore();
    // 마지막 저장이 끝날 때까지 기다린다.
    drop(commands);
    let _ = worker.join();
    result.map_err(|e| format!("화면을 그리지 못했습니다: {e}"))
}

fn run(
    mut terminal: DefaultTerminal,
    snapshots: &Receiver<collect::Snapshot>,
    commands: &Sender<Command>,
) -> io::Result<()> {
    execute!(stdout(), SetTitle("ARBA Security Monitor"))?;
    let mut view = ui::View::new();
    let mut last = Instant::now();
    loop {
        let started = Instant::now();
        if let Some(s) = snapshots.try_iter().last() {
            view.update(s);
        }
        let secs = (started - last).as_secs_f32();
        last = started;
        if view.spinning {
            view.sweep = (view.sweep + secs / TURN).fract();
        }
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
                if ctrl_c || !on_key(&mut view, commands, key.code) {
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
fn on_key(view: &mut ui::View, commands: &Sender<Command>, key: KeyCode) -> bool {
    let set = |keys: Option<Vec<String>>, known| {
        if let Some(keys) = keys {
            // 받는 쪽이 끝났으면 곧 이 프로그램도 끝난다.
            let _ = commands.send(Command::SetKnown(keys, known));
        }
    };
    match key {
        KeyCode::Esc | KeyCode::Char('q' | 'Q' | 'ㅂ') => return false,
        KeyCode::Char(' ') => view.spinning = !view.spinning,
        KeyCode::Tab => view.move_focus(1),
        KeyCode::BackTab => view.move_focus(3),
        KeyCode::Up => view.move_pick(-1),
        KeyCode::Down => view.move_pick(1),
        KeyCode::PageUp => view.move_pick(-10),
        KeyCode::PageDown => view.move_pick(10),
        KeyCode::Enter => set(view.confirm(false), true),
        KeyCode::Char('a' | 'A' | 'ㅁ') => set(view.confirm(true), true),
        KeyCode::Char('u' | 'U' | 'ㅕ') => set(view.undo(), false),
        _ => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut view = ui::View::new();
        view.update(ui::tests::sample());
        let mut press = |k| on_key(&mut view, &tx, k);
        assert!(press(KeyCode::Enter));
        assert!(press(KeyCode::Char('ㅕ')));
        // 더 되돌릴 것이 없으면 아무것도 보내지 않는다.
        assert!(press(KeyCode::Char('u')));
        assert!(press(KeyCode::Char('a')));
        assert!(!press(KeyCode::Char('q')));
        let sent: Vec<_> =
            rx.try_iter().map(|Command::SetKnown(keys, known)| (keys.len(), known)).collect();
        assert_eq!(sent, [(1, true), (1, false), (2, true)]);
    }
}
