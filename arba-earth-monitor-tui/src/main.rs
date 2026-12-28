mod globe;
mod net;
mod places;
mod sky;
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

const HELP: &str = "\
회전하는 지구본에 실시간 날씨와 지진을 보여주는 터미널 모니터

사용법: arba-earth [--help | --version]

  q, Esc        끝내기
  space         회전 멈춤과 다시 시작
  ← → ↑ ↓       지구본 돌리기
  Tab, S-Tab    다음, 이전 지진으로 이동
  w, W          다음, 이전 도시로 이동
  l             구름, 기온, 바람 바꾸기
  d             실제 낮밤 켜고 끄기
  t             이름표 켜고 끄기
  h             한국으로 돌아가기

자료: USGS(지진), Open-Meteo CC BY 4.0(날씨), NASA EONET(폭풍)";

fn main() -> ExitCode {
    if let Some(arg) = std::env::args().nth(1) {
        return match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                ExitCode::SUCCESS
            }
            "-V" | "--version" => {
                println!("arba-earth {}", env!("CARGO_PKG_VERSION"));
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
    execute!(stdout(), SetTitle("ARBA Earth Monitor"))?;
    let updates = net::spawn();
    let mut view = ui::View::new(net::now());
    let mut last = Instant::now();
    loop {
        let started = Instant::now();
        while let Ok(u) = updates.try_recv() {
            view.update(u);
        }
        view.advance((started - last).as_secs_f64(), net::now());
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
                let ctrl_c = key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL);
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

/// 끝내야 하면 false.
fn on_key(view: &mut ui::View, key: KeyCode) -> bool {
    match key {
        // 한글 입력 상태에서도 되도록 같은 자리의 자모를 함께 받는다.
        KeyCode::Esc | KeyCode::Char('q' | 'Q' | 'ㅂ' | 'ㅃ') => return false,
        KeyCode::Char(' ') => view.toggle_spin(),
        KeyCode::Left => view.nudge(-10.0, 0.0),
        KeyCode::Right => view.nudge(10.0, 0.0),
        KeyCode::Up => view.nudge(0.0, 5.0),
        KeyCode::Down => view.nudge(0.0, -5.0),
        KeyCode::Tab => view.step_quake(1),
        KeyCode::BackTab => view.step_quake(-1),
        KeyCode::Char('w' | 'ㅈ') => view.step_city(1),
        KeyCode::Char('W' | 'ㅉ') => view.step_city(-1),
        KeyCode::Char('l' | 'L' | 'ㅣ') => view.next_layer(),
        KeyCode::Char('d' | 'D' | 'ㅇ') => view.daylight = !view.daylight,
        KeyCode::Char('t' | 'T' | 'ㅅ') => view.labels = !view.labels,
        KeyCode::Char('h' | 'H' | 'ㅗ') => view.home(),
        _ => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let mut view = ui::View::new(0.0);
        assert!(on_key(&mut view, KeyCode::Char(' ')));
        assert!(!view.spinning);
        for _ in 0..50 {
            on_key(&mut view, KeyCode::Up);
        }
        assert_eq!(view.tilt, 80.0);
        on_key(&mut view, KeyCode::Char('ㅣ'));
        assert_eq!(view.layer, globe::Layer::Temperature);
        on_key(&mut view, KeyCode::Char('w'));
        on_key(&mut view, KeyCode::Char('W'));
        assert_eq!(view.pick, Some(ui::Pick::City(39)));
        on_key(&mut view, KeyCode::Char('d'));
        on_key(&mut view, KeyCode::Char('t'));
        assert!(!view.daylight && !view.labels);
        on_key(&mut view, KeyCode::Char('h'));
        assert!(view.spinning && view.pick.is_none());
        assert!(!on_key(&mut view, KeyCode::Char('q')));
    }

    /// 아무 키나 마구 눌러도, 자료가 언제 와도 멈추지 않아야 한다.
    #[test]
    fn random_keys_never_panic() {
        use ratatui::{Terminal, backend::TestBackend};
        let codes = [
            KeyCode::Char(' '), KeyCode::Left, KeyCode::Right, KeyCode::Up, KeyCode::Down, KeyCode::Tab,
            KeyCode::BackTab, KeyCode::Char('w'), KeyCode::Char('W'), KeyCode::Char('l'), KeyCode::Char('d'),
            KeyCode::Char('t'), KeyCode::Char('h'), KeyCode::Null,
        ];
        let mut terminal = Terminal::new(TestBackend::new(160, 45)).unwrap();
        let mut view = ui::View::new(1_798_140_000.0);
        for i in 0..800u32 {
            let n = globe::hash(i);
            on_key(&mut view, codes[n as usize % codes.len()]);
            if i % 100 == 60 {
                ui::feed_sample(&mut view);
            }
            view.advance(f64::from(n >> 8 & 63) / 100.0, 1_798_140_000.0 + f64::from(i) * 40.0);
            terminal.draw(|f| view.draw(f)).unwrap();
        }
    }
}
