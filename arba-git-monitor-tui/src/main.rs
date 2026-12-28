mod canvas;
mod collect;
mod git;
mod tree;
mod ui;

use std::{
    io::{self, stdout},
    path::{Path, PathBuf},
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

const FRAME: Duration = Duration::from_millis(60);

const HELP: &str = "\
저장소의 커밋과 변경을 자라나는 나무로 보여주는 터미널 Git 모니터

사용법: arba-git-monitor [폴더 | --help | --version]

  폴더        저장소를 찾을 곳. 없으면 지금 폴더에서 위로 올라가며 찾습니다.

  ↑ ↓         저장소 고르기
  Tab, f      나무 한 그루와 숲 전체 바꾸기
  t           첫 커밋부터 다시 자라게 하기
  s           정렬 바꾸기(최근 커밋, 변경 많은, 이름)
  r           지금 다시 읽기
  space       바람 멈춤과 다시 불기
  q, Esc      끝내기

저장소는 읽기만 합니다. 커밋, 페치, 설정 변경을 하지 않습니다.";

fn main() -> ExitCode {
    let mut root = None;
    if let Some(arg) = std::env::args_os().nth(1) {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            Some("-V" | "--version") => {
                println!("arba-git-monitor {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            _ => match std::path::absolute(&arg) {
                Ok(p) if p.is_dir() => root = Some(p),
                _ => {
                    eprintln!("없는 폴더이거나 모르는 옵션입니다: {}\n\n{HELP}", arg.display());
                    return ExitCode::from(2);
                }
            },
        }
    }
    let (root, own) = match (root, std::env::current_dir()) {
        (Some(r), _) => (r, None),
        (None, Ok(cwd)) => collect::default_root(&cwd),
        (None, Err(e)) => {
            eprintln!("지금 폴더를 알 수 없습니다: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = ratatui::try_init().and_then(|t| run(t, &root, own));
    ratatui::restore();
    if let Err(e) = result {
        eprintln!("화면을 그리지 못했습니다: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn run(mut terminal: DefaultTerminal, root: &Path, own: Option<PathBuf>) -> io::Result<()> {
    execute!(stdout(), SetTitle("ARBA Git Monitor"))?;
    let collector = collect::Collector::spawn(root.to_owned())?;
    let mut view = ui::View::new(root.display().to_string(), own);
    let mut last = Instant::now();
    let mut dirty = true;
    loop {
        let started = Instant::now();
        while let Ok(m) = collector.messages.try_recv() {
            view.update(m);
            dirty = true;
        }
        collector.focus(view.selected_path());
        dirty |= view.tick((started - last).as_secs_f32());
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
                    if ctrl_c || !on_key(&mut view, key.code, || collector.refresh()) {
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
fn on_key(view: &mut ui::View, key: KeyCode, refresh: impl Fn()) -> bool {
    match key {
        // 한글 입력 상태에서도 되도록 같은 자리의 자모를 함께 받는다.
        KeyCode::Esc | KeyCode::Char('q' | 'Q' | 'ㅂ') => return false,
        KeyCode::Up => view.step(0, -1),
        KeyCode::Down => view.step(0, 1),
        KeyCode::Left => view.step(-1, 0),
        KeyCode::Right => view.step(1, 0),
        KeyCode::Tab | KeyCode::Char('f' | 'F' | 'ㄹ') => view.toggle_forest(),
        KeyCode::Enter if view.forest => view.toggle_forest(),
        KeyCode::Char('t' | 'T' | 'ㅅ') => view.replay(),
        KeyCode::Char('s' | 'S' | 'ㄴ') => view.next_sort(),
        KeyCode::Char('r' | 'R' | 'ㄱ') => refresh(),
        KeyCode::Char(' ') => view.windy = !view.windy,
        _ => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn keys() {
        let mut view = ui::View::new("C:\\x".into(), None);
        let refreshed = Cell::new(false);
        let mut press = |k| (on_key(&mut view, k, || refreshed.set(true)), view.forest, view.windy);
        assert_eq!(press(KeyCode::Tab), (true, true, true));
        assert_eq!(press(KeyCode::Enter), (true, false, true));
        assert_eq!(press(KeyCode::Enter), (true, false, true));
        assert_eq!(press(KeyCode::Char(' ')), (true, false, false));
        assert!(press(KeyCode::Char('ㄱ')).0 && refreshed.get());
        // 저장소가 하나도 없어도 죽지 않는다.
        for k in [KeyCode::Up, KeyCode::Down, KeyCode::Left, KeyCode::Char('t'), KeyCode::Char('s')] {
            assert!(press(k).0);
        }
        assert!(!press(KeyCode::Char('ㅂ')).0);
    }
}
