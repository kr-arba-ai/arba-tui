mod collect;
mod geo;
mod globe;
mod names;
mod scope;
mod ui;
mod win;

use std::{
    io::{self, stdout},
    process::ExitCode,
    sync::atomic::{AtomicBool, Ordering},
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
/// 회전 속도(초당 도). 한 바퀴에 40초.
const SPIN: f64 = 9.0;
/// 연결선 위의 빛이 한 번 지나가는 시간(초)
const PULSE: f32 = 2.4;

const HELP: &str = "\
가운데에서 지구본이 도는 터미널 네트워크 모니터

사용법: arba-netmon [--help | --version]

  q, Esc      끝내기
  space       회전 멈춤과 다시 시작
  ← → ↑ ↓     지구본 돌리기
  h           내 위치로 돌아가기
  a           연결선 켜고 끄기
  PgUp PgDn   연결 목록 넘기기
  p           인터넷 응답 시간(1.1.1.1 핑) 켜고 끄기

관리자 권한 터미널에서 실행하면 앱별 속도와 UDP 상대도 보여줍니다.";

fn main() -> ExitCode {
    if let Some(arg) = std::env::args().nth(1) {
        return match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                ExitCode::SUCCESS
            }
            "-V" | "--version" => {
                println!("arba-netmon {}", env!("CARGO_PKG_VERSION"));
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
    execute!(stdout(), SetTitle("ARBA Network Monitor"))?;
    let (snapshots, internet) = collect::spawn()?;
    let mut view = ui::View::new(win::iface::computer_name(), geo::home());
    let mut last = Instant::now();
    loop {
        let started = Instant::now();
        while let Ok(s) = snapshots.try_recv() {
            view.update(s);
        }
        let secs = (started - last).as_secs_f64();
        last = started;
        if view.spinning {
            // 지구는 서쪽에서 동쪽으로 돌아서 가운데 경도가 줄어든다.
            view.cam.lon = (view.cam.lon - SPIN * secs).rem_euclid(360.0);
        }
        view.phase = (view.phase + secs as f32 / PULSE).fract();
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
                if ctrl_c || !on_key(&mut view, &internet, key.code) {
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
fn on_key(view: &mut ui::View, internet: &AtomicBool, key: KeyCode) -> bool {
    match key {
        KeyCode::Esc | KeyCode::Char('q' | 'Q' | 'ㅂ') => return false,
        KeyCode::Char(' ') => view.spinning = !view.spinning,
        KeyCode::Left => view.cam.lon -= 10.0,
        KeyCode::Right => view.cam.lon += 10.0,
        KeyCode::Up => view.cam.tilt = (view.cam.tilt + 5.0).min(80.0),
        KeyCode::Down => view.cam.tilt = (view.cam.tilt - 5.0).max(-80.0),
        KeyCode::Char('h' | 'H' | 'ㅗ') => view.face_home(),
        KeyCode::Char('a' | 'A' | 'ㅁ') => view.lines = !view.lines,
        KeyCode::Char('p' | 'P' | 'ㅔ') => {
            internet.fetch_xor(true, Ordering::Relaxed);
        }
        KeyCode::PageUp => view.scroll = view.scroll.saturating_sub(5),
        KeyCode::PageDown => {
            let last = view.now.as_ref().map_or(0, |s| s.conns.len().saturating_sub(1));
            view.scroll = (view.scroll + 5).min(last);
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
        let mut view = ui::View::new(String::new(), ("서울", 37.57, 126.98));
        view.update(ui::tests::sample());
        let internet = AtomicBool::new(false);
        let press = |v: &mut ui::View, k| on_key(v, &internet, k);
        assert!(press(&mut view, KeyCode::Char(' ')));
        assert!(!view.spinning);
        for _ in 0..50 {
            press(&mut view, KeyCode::Up);
            press(&mut view, KeyCode::PageDown);
        }
        assert_eq!((view.cam.tilt, view.scroll), (80.0, 3));
        press(&mut view, KeyCode::Char('ㅗ'));
        assert_eq!(view.cam.tilt, 20.0);
        press(&mut view, KeyCode::Char('p'));
        assert!(internet.load(Ordering::Relaxed));
        assert!(!on_key(&mut view, &internet, KeyCode::Char('q')));
    }
}
