mod app;
mod canvas;
mod clock;
mod scenes;

use std::{
    io::{self, stdout},
    process::ExitCode,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use app::App;
use ratatui::{
    DefaultTerminal,
    crossterm::{
        event::{
            self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind,
            KeyModifiers, MouseButton, MouseEventKind,
        },
        execute,
        terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate, SetTitle},
    },
};
use scenes::LIST;

const FRAME: Duration = Duration::from_millis(40);

const USAGE: &str = "\
우주, 비, 불꽃, 수족관, 매트릭스, AI 친구들을 골라 트는 터미널 화면 보호기 모음

사용법: arba-saver [화면] [옵션]

화면을 적지 않으면 고르는 메뉴가 나옵니다.
  space      우주
  rain       비
  fire       불꽃
  aquarium   수족관
  matrix     매트릭스
  friends    AI 친구들(클로드쨩, 제미나이쨩, 챗지피티쨩)
  random     아무거나

옵션
  --clock    시계 켜기
  --cycle    3분마다 다음 화면으로 넘기기
  --help     이 도움말
  --version  버전";

#[derive(Debug, PartialEq, Default)]
struct Options {
    scene: Option<usize>,
    clock: bool,
    cycle: bool,
}

fn parse(args: impl Iterator<Item = String>, seed: u64) -> Result<Options, String> {
    let mut o = Options::default();
    for arg in args {
        match arg.as_str() {
            "--clock" => o.clock = true,
            "--cycle" => o.cycle = true,
            "random" => o.scene = Some(seed as usize % LIST.len()),
            name => match LIST.iter().position(|s| s.id == name || s.name == name) {
                Some(i) => o.scene = Some(i),
                None => return Err(arg),
            },
        }
    }
    // 메뉴에는 이어 틀 화면이 없으므로 첫 화면부터 튼다.
    if o.cycle && o.scene.is_none() {
        o.scene = Some(0);
    }
    Ok(o)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("arba-saver {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let seed = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_millis() as u64);
    let options = match parse(args.into_iter(), seed) {
        Ok(o) => o,
        Err(arg) => {
            eprintln!("모르는 옵션입니다: {arg}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let mut app = App::new(seed);
    app.clock = options.clock;
    app.cycle = options.cycle;
    if let Some(i) = options.scene {
        app.play_direct(i);
    }
    let result = ratatui::try_init().and_then(|t| run(t, app));
    let _ = execute!(stdout(), DisableMouseCapture);
    ratatui::restore();
    if let Err(e) = result {
        eprintln!("화면을 그리지 못했습니다: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run(mut terminal: DefaultTerminal, mut app: App) -> io::Result<()> {
    execute!(stdout(), SetTitle("ARBA Screensaver"), EnableMouseCapture)?;
    let mut last = Instant::now();
    let mut dirty = true;
    loop {
        let started = Instant::now();
        // 창이 오래 멈췄다 돌아와도 그림이 건너뛰지 않게 한다.
        let dt = (started - last).min(Duration::from_millis(200));
        last = started;
        dirty |= app.tick(dt);
        if dirty {
            // 한 프레임을 한꺼번에 보여주게 해서 찢어짐을 막는다.
            execute!(stdout(), BeginSynchronizedUpdate)?;
            terminal.draw(|f| app.draw(f, dt))?;
            execute!(stdout(), EndSynchronizedUpdate)?;
            dirty = false;
        }
        // 다음 프레임까지 남은 시간 동안 입력을 기다린다.
        while event::poll(FRAME.saturating_sub(started.elapsed()))? {
            match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    let ctrl_c = key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL);
                    if ctrl_c || !app.key(key.code) {
                        return Ok(());
                    }
                    dirty = true;
                }
                Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) => {
                    app.click(m.column, m.row);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn read(args: &[&str]) -> Result<Options, String> {
        parse(args.iter().map(|a| a.to_string()), 6)
    }

    #[test]
    fn options() {
        assert_eq!(read(&[]), Ok(Options::default()));
        assert_eq!(read(&["비", "--clock"]), Ok(Options { scene: Some(1), clock: true, cycle: false }));
        assert_eq!(read(&["random"]).unwrap().scene, Some(6 % LIST.len()));
        assert_eq!(read(&["--cycle"]).unwrap().scene, Some(0));
        assert_eq!(read(&["fir"]), Err("fir".into()));
    }
}
