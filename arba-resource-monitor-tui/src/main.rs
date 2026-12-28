mod collect;
mod globe;
mod ui;

use std::{
    io::{self, stdout},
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

const FRAME: Duration = Duration::from_millis(50);
/// 회전 속도(초당 도). 한 바퀴에 30초.
const SPIN: f64 = 12.0;

const HELP: &str = "\
가운데에서 지구본이 도는 터미널 리소스 모니터

사용법: arba-monitor [--help | --version]

  q, Esc      끝내기
  space       회전 멈춤과 다시 시작
  ← → ↑ ↓     지구본 돌리기
  g           지구 모양 바꾸기(입체, 점)
  c, m        프로세스를 CPU순, 메모리순으로 정렬";

fn main() -> ExitCode {
    if let Some(arg) = std::env::args().nth(1) {
        return match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                ExitCode::SUCCESS
            }
            "-V" | "--version" => {
                println!("arba-monitor {}", env!("CARGO_PKG_VERSION"));
                ExitCode::SUCCESS
            }
            _ => {
                eprintln!("모르는 옵션입니다: {arg}\n\n{HELP}");
                ExitCode::from(2)
            }
        };
    }
    let result = ratatui::try_init().and_then(run);
    ratatui::restore();
    if let Err(e) = result {
        eprintln!("화면을 그리지 못했습니다: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run(mut terminal: DefaultTerminal) -> io::Result<()> {
    execute!(stdout(), SetTitle("ARBA Resource Monitor"))?;
    let (host, snapshots) = collect::spawn().map_err(|e| io::Error::other(e.to_string()))?;
    let mut view = ui::View::new(host);
    let mut last = Instant::now();
    let mut dirty = true;
    loop {
        let started = Instant::now();
        while let Ok(s) = snapshots.try_recv() {
            view.update(s);
            dirty = true;
        }
        if view.spinning {
            // 지구는 서쪽에서 동쪽으로 돌아서 가운데 경도가 줄어든다.
            view.lon = (view.lon - SPIN * (started - last).as_secs_f64()).rem_euclid(360.0);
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
        KeyCode::Char(' ') => view.spinning = !view.spinning,
        KeyCode::Left => view.lon -= 10.0,
        KeyCode::Right => view.lon += 10.0,
        KeyCode::Up => view.tilt = (view.tilt + 5.0).min(80.0),
        KeyCode::Down => view.tilt = (view.tilt - 5.0).max(-80.0),
        KeyCode::Char('g' | 'G' | 'ㅎ') => {
            view.style = match view.style {
                globe::Style::Solid => globe::Style::Dots,
                globe::Style::Dots => globe::Style::Solid,
            }
        }
        KeyCode::Char('c' | 'C' | 'ㅊ') => view.sort = ui::Sort::Cpu,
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
        let host = collect::Host { name: String::new(), os: String::new(), cpu: String::new(), threads: 1 };
        let mut view = ui::View::new(host);
        assert!(on_key(&mut view, KeyCode::Char(' ')));
        assert!(!view.spinning);
        for _ in 0..50 {
            on_key(&mut view, KeyCode::Up);
        }
        assert_eq!(view.tilt, 80.0);
        on_key(&mut view, KeyCode::Char('g'));
        assert_eq!(view.style, globe::Style::Dots);
        on_key(&mut view, KeyCode::Char('ㅡ'));
        assert!(view.sort == ui::Sort::Memory);
        assert!(!on_key(&mut view, KeyCode::Char('q')));
    }
}
