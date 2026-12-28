mod collect;
mod furnace;
mod ui;
mod win;

use std::{
    io::{self, stdout},
    process::ExitCode,
    sync::mpsc::{Receiver, TryRecvError},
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

const FRAME: Duration = Duration::from_millis(60);

const HELP: &str = "\
가운데에서 용광로가 타오르는 터미널 GPU 모니터

사용법: arba-gpumon [--demo | --help | --version]

  --demo      실제 값 대신 달아올랐다 식는 가짜 값으로 보기

  q, Esc      끝내기
  space       불꽃 멈춤과 다시 시작
  u, m        앱을 사용률순, 메모리순으로 정렬";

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
                println!("arba-gpumon {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            _ => {
                eprintln!("모르는 옵션입니다: {arg}\n\n{HELP}");
                return ExitCode::from(2);
            }
        }
    }
    let source = if demo { Ok(collect::spawn_demo()) } else { collect::spawn() };
    let (host, snapshots) = match source {
        Ok(s) => s,
        Err(e) => {
            eprintln!("GPU 정보를 읽지 못했습니다: {e}");
            return ExitCode::FAILURE;
        }
    };
    // 그림이 색으로만 되어 있어 NO_COLOR가 켜진 터미널에서도 색을 쓴다.
    force_color_output(true);
    let result = ratatui::try_init().and_then(|t| run(t, ui::View::new(host), &snapshots));
    ratatui::restore();
    if let Err(e) = result {
        eprintln!("화면을 그리지 못했습니다: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run(
    mut terminal: DefaultTerminal,
    mut view: ui::View,
    snapshots: &Receiver<collect::Snapshot>,
) -> io::Result<()> {
    execute!(stdout(), SetTitle("ARBA GPU Monitor"))?;
    let mut dirty = true;
    loop {
        let started = Instant::now();
        loop {
            match snapshots.try_recv() {
                Ok(s) => view.update(s),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    view.stopped = true;
                    break;
                }
            }
            dirty = true;
        }
        if view.burning {
            view.step();
            dirty = true;
        }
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
        KeyCode::Char(' ') => view.burning = !view.burning,
        KeyCode::Char('u' | 'U' | 'ㅕ') => view.sort = ui::Sort::Usage,
        KeyCode::Char('m' | 'M' | 'ㅡ') => view.sort = ui::Sort::Memory,
        _ => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let mut view = ui::View::new(collect::Host { gpu: String::new(), driver: None });
        assert!(on_key(&mut view, KeyCode::Char(' ')));
        assert!(!view.burning);
        on_key(&mut view, KeyCode::Char('ㅡ'));
        assert_eq!(view.sort, ui::Sort::Memory);
        on_key(&mut view, KeyCode::Char('u'));
        assert_eq!(view.sort, ui::Sort::Usage);
        assert!(!on_key(&mut view, KeyCode::Char('q')));
    }
}
