mod collect;
mod model;
mod tank;
mod ui;
mod win;

use std::{
    io::{self, stdout},
    process::ExitCode,
    time::{Duration, Instant},
};

use model::Sort;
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

const FRAME: Duration = Duration::from_millis(50);

const USAGE: &str = "\
프로세스가 물고기로 헤엄치는 터미널 프로세스 모니터

사용법: arba-procmon [--help | --version]

키와 그림의 뜻은 실행한 뒤 ? 를 누르면 나옵니다.";

fn main() -> ExitCode {
    if let Some(arg) = std::env::args().nth(1) {
        return match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                ExitCode::SUCCESS
            }
            "-V" | "--version" => {
                println!("arba-procmon {}", env!("CARGO_PKG_VERSION"));
                ExitCode::SUCCESS
            }
            _ => {
                eprintln!("모르는 옵션입니다: {arg}\n\n{USAGE}");
                ExitCode::from(2)
            }
        };
    }
    let result = ratatui::try_init().and_then(run);
    let _ = execute!(stdout(), DisableMouseCapture);
    ratatui::restore();
    if let Err(e) = result {
        eprintln!("화면을 그리지 못했습니다: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run(mut terminal: DefaultTerminal) -> io::Result<()> {
    execute!(stdout(), SetTitle("ARBA Process Monitor"), EnableMouseCapture)?;
    let (host, snapshots) = collect::spawn()?;
    let mut view = ui::View::new(host);
    let mut last = Instant::now();
    let mut dirty = true;
    loop {
        let started = Instant::now();
        while let Ok(s) = snapshots.try_recv() {
            // 멈춘 동안에도 받아서 버려야 다시 시작할 때 옛 값이 나오지 않는다.
            if !view.paused {
                view.update(s);
            }
        }
        if !view.paused {
            // 창이 오래 멈췄다 돌아와도 물고기가 건너뛰지 않게 한다.
            view.step((started - last).as_secs_f32().min(0.2));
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
                Event::Mouse(m) => match m.kind {
                    MouseEventKind::Down(MouseButton::Left) => {
                        view.click(m.column, m.row);
                        dirty = true;
                    }
                    MouseEventKind::ScrollUp => {
                        view.scroll(-3);
                        dirty = true;
                    }
                    MouseEventKind::ScrollDown => {
                        view.scroll(3);
                        dirty = true;
                    }
                    _ => {}
                },
                Event::Resize(..) => dirty = true,
                _ => {}
            }
            if started.elapsed() >= FRAME {
                break;
            }
        }
    }
}

/// 프로그램에서 나가야 하면 false.
fn on_key(view: &mut ui::View, key: KeyCode) -> bool {
    if view.confirming() {
        view.answer_kill(matches!(key, KeyCode::Char('y' | 'Y' | 'ㅛ')));
        return true;
    }
    if view.help {
        view.help = false;
        return true;
    }
    if view.typing {
        match key {
            KeyCode::Enter => view.typing = false,
            KeyCode::Esc => {
                view.typing = false;
                view.set_filter(String::new());
            }
            KeyCode::Backspace => {
                let mut text = view.filter.clone();
                text.pop();
                view.set_filter(text);
            }
            KeyCode::Char(c) => view.set_filter(format!("{}{c}", view.filter)),
            _ => {}
        }
        return true;
    }
    match key {
        // 한글 입력 상태에서도 되도록 같은 자리의 자모를 함께 받는다.
        KeyCode::Char('q' | 'Q' | 'ㅂ') => return false,
        KeyCode::Esc => {
            if !view.filter.is_empty() {
                view.set_filter(String::new());
            } else if view.selected.is_some() {
                view.select(None);
            } else {
                return false;
            }
        }
        KeyCode::Up => view.move_by(-1),
        KeyCode::Down => view.move_by(1),
        KeyCode::PageUp => view.move_by(-view.page()),
        KeyCode::PageDown => view.move_by(view.page()),
        KeyCode::Home => view.move_by(isize::MIN / 2),
        KeyCode::End => view.move_by(isize::MAX / 2),
        KeyCode::Char('c' | 'C' | 'ㅊ') => view.sort_by(Sort::Cpu),
        KeyCode::Char('m' | 'M' | 'ㅡ') => view.sort_by(Sort::Memory),
        KeyCode::Char('i' | 'I' | 'ㅑ') => view.sort_by(Sort::Io),
        KeyCode::Char('n' | 'N' | 'ㅜ') => view.sort_by(Sort::Name),
        KeyCode::Char('g' | 'G' | 'ㅎ') => view.toggle_group(),
        KeyCode::Delete | KeyCode::Char('x' | 'X' | 'ㅌ') => view.ask_kill(),
        KeyCode::Char('l' | 'L' | 'ㅣ') => view.labels = !view.labels,
        KeyCode::Char(' ') => view.paused = !view.paused,
        KeyCode::Char('/') => view.typing = true,
        KeyCode::Char('?') | KeyCode::F(1) => view.help = true,
        _ => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let host = collect::Host { name: String::new(), cpu: String::new() };
        let mut view = ui::View::new(host);
        on_key(&mut view, KeyCode::Char('ㅡ'));
        assert_eq!(view.sort, Sort::Memory);
        on_key(&mut view, KeyCode::Char('/'));
        // 찾는 중에는 단축키가 글자로 들어간다.
        for c in "qab".chars() {
            assert!(on_key(&mut view, KeyCode::Char(c)));
        }
        on_key(&mut view, KeyCode::Backspace);
        on_key(&mut view, KeyCode::Enter);
        assert_eq!((view.filter.as_str(), view.typing), ("qa", false));
        assert!(on_key(&mut view, KeyCode::Esc));
        assert_eq!(view.filter, "");
        on_key(&mut view, KeyCode::Char('?'));
        assert!(on_key(&mut view, KeyCode::Char('q')), "도움말만 닫힌다");
        assert!(!on_key(&mut view, KeyCode::Char('q')));
        assert!(!on_key(&mut view, KeyCode::Esc));
    }
}
