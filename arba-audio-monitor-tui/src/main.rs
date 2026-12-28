mod apps;
mod capture;
mod scene;
mod sound;
mod ui;

use std::{
    io::{self, stdout},
    process::ExitCode,
    sync::{Arc, Mutex, mpsc},
    thread,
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

const FRAME: Duration = Duration::from_millis(33);
/// 소리가 없을 때는 천천히 그려 PC를 쉬게 한다.
const IDLE_FRAME: Duration = Duration::from_millis(125);

const HELP: &str = "\
PC에서 나는 소리를 스펙트럼과 파형으로 보여주는 터미널 오디오 모니터

사용법: arba-audiomon [--demo | --help | --version]

  --demo      소리를 내지 않고 가상 신호로 화면 보기

  q, Esc      끝내기
  v, 1 2 3    장면 바꾸기(네온 계곡, 소리 태양, 소리 폭포)
  t           색 바꾸기(네온, 불꽃, 바다)
  f           장면만 크게 보기
  space       화면 멈춤과 다시 시작

마이크는 쓰지 않고, 소리를 녹음하거나 저장하지 않습니다.";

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
                println!("arba-audiomon {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            _ => {
                eprintln!("모르는 옵션입니다: {arg}\n\n{HELP}");
                return ExitCode::from(2);
            }
        }
    }
    // 색으로 보여주는 프로그램이라 NO_COLOR가 물려져도 색을 쓴다.
    force_color_output(true);
    let result = ratatui::try_init().and_then(|t| run(t, demo));
    ratatui::restore();
    if let Err(e) = result {
        eprintln!("화면을 그리지 못했습니다: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run(mut terminal: DefaultTerminal, demo: bool) -> io::Result<()> {
    execute!(stdout(), SetTitle("ARBA Audio Monitor"))?;
    let (ring, outputs) = if demo { pretend() } else { (capture::spawn(), apps::spawn()) };
    let mut view = ui::View::new(demo);
    let mut last = Instant::now();
    loop {
        let started = Instant::now();
        // 창을 옮기거나 PC가 잠들었다 깨도 한 번에 크게 건너뛰지 않게 한다.
        let dt = (started - last).as_secs_f32().min(0.25);
        last = started;
        if let Some(o) = outputs.try_iter().last() {
            view.output = Some(o);
        }
        if !view.paused {
            {
                let ring = capture::lock(&ring);
                ring.latest(&mut view.sound.wave);
                view.error.clone_from(&ring.error);
            }
            view.update(dt);
        }
        // 한 프레임을 한꺼번에 보여주게 해서 찢어짐을 막는다.
        execute!(stdout(), BeginSynchronizedUpdate)?;
        terminal.draw(|f| view.draw(f))?;
        execute!(stdout(), EndSynchronizedUpdate)?;

        let frame = if view.paused || view.sound.quiet > 3.0 { IDLE_FRAME } else { FRAME };
        // 다음 프레임까지 남은 시간 동안 입력을 기다린다.
        while event::poll(frame.saturating_sub(started.elapsed()))? {
            match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    let ctrl_c = key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL);
                    if ctrl_c || !on_key(&mut view, key.code) {
                        return Ok(());
                    }
                    break;
                }
                Event::Resize(..) => break,
                _ => {}
            }
            if started.elapsed() >= frame {
                break;
            }
        }
    }
}

/// 가상 음악과 가상 앱 목록. 스피커로는 아무것도 보내지 않는다.
fn pretend() -> (capture::Shared, mpsc::Receiver<apps::Output>) {
    let ring = Arc::new(Mutex::new(capture::Ring::new()));
    let (tx, rx) = mpsc::channel();
    let out = ring.clone();
    thread::spawn(move || {
        let started = Instant::now();
        loop {
            let until = (started.elapsed().as_secs_f64() * f64::from(capture::RATE)) as u64;
            let mut peak = 0.0f32;
            {
                let mut ring = capture::lock(&out);
                for i in ring.total..until {
                    let s = sound::demo(i);
                    peak = peak.max(s[0].abs()).max(s[1].abs());
                    ring.push([s]);
                }
            }
            let app = apps::App { name: "가상 음악".into(), peak, volume: 1.0, muted: false };
            let output = apps::Output {
                device: Some("가상 신호(소리 안 남)".into()),
                volume: 1.0,
                muted: false,
                apps: vec![app],
            };
            if tx.send(output).is_err() {
                return;
            }
            thread::sleep(Duration::from_millis(12));
        }
    });
    (ring, rx)
}

/// 끝내야 하면 false.
fn on_key(view: &mut ui::View, key: KeyCode) -> bool {
    match key {
        // 한글 입력 상태에서도 되도록 같은 자리의 자모를 함께 받는다.
        KeyCode::Esc | KeyCode::Char('q' | 'Q' | 'ㅂ') => return false,
        KeyCode::Char(' ') => view.paused = !view.paused,
        KeyCode::Char('v' | 'V' | 'ㅍ') => view.kind = view.kind.next(),
        KeyCode::Char(c @ '1'..='3') => view.kind = scene::Kind::ALL[c as usize - '1' as usize],
        KeyCode::Char('t' | 'T' | 'ㅅ') => view.theme = view.theme.next(),
        KeyCode::Char('f' | 'F' | 'ㄹ') => view.full = !view.full,
        _ => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let mut view = ui::View::new(false);
        for key in [' ', 'ㄹ', 'ㅍ', 't'] {
            assert!(on_key(&mut view, KeyCode::Char(key)));
        }
        assert!(view.paused && view.full);
        assert_eq!((view.kind, view.theme), (scene::Kind::Star, scene::Theme::Fire));
        on_key(&mut view, KeyCode::Char('3'));
        assert_eq!(view.kind, scene::Kind::Fall);
        on_key(&mut view, KeyCode::Char('v'));
        assert_eq!(view.kind, scene::Kind::Valley);
        assert!(!on_key(&mut view, KeyCode::Char('q')));
    }
}
