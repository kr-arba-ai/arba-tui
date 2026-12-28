//! 프로그램 열기와, 목록과 실행 여부를 2초마다 다시 살피는 스레드.

use std::{
    collections::HashSet,
    io,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

use crate::catalog::{self, Program, State};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const REFRESH: Duration = Duration::from_secs(2);

pub fn watch(home: PathBuf) -> Receiver<Result<Vec<Program>, String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        // 프로세스를 볼 수 없으면 실행 중 표시만 빠진다.
        let mut system = System::new().ok();
        loop {
            let list = catalog::load(&home).map(|mut list| {
                let Some(system) = &mut system else { return list };
                system.refresh_processes_specifics(
                    ProcessesToUpdate::All,
                    true,
                    ProcessRefreshKind::nothing(),
                );
                let names: HashSet<String> = system
                    .processes()
                    .values()
                    .map(|p| p.name().to_string_lossy().to_lowercase())
                    .collect();
                for p in &mut list {
                    p.running = p.exe.as_ref().is_some_and(|x| names.contains(x));
                }
                list
            });
            if tx.send(list).is_err() {
                return;
            }
            thread::sleep(REFRESH);
        }
    });
    rx
}

/// bat 을 실행한다. 나중에 실패하면 errors 로 알린다.
pub fn open(p: &Program, demo: bool, errors: &Sender<String>) -> io::Result<()> {
    if let Some(exe) = &p.bundled {
        return open_bundled(p, exe, demo, errors);
    }
    let bat = p.dir.join(if demo { p.demo.as_deref().unwrap_or("start.bat") } else { "start.bat" });
    let mut command = if p.state == State::NeedsBuild {
        // 빌드하는 모습과 오류가 보이도록 새 창에서 실행한다.
        let mut c = Command::new("wt.exe");
        c.args(["-w", "new", "cmd.exe", "/c"]).arg(&bat);
        c
    } else {
        let mut c = Command::new(&bat);
        c.creation_flags(CREATE_NO_WINDOW);
        c
    };
    let mut child = command
        .current_dir(&p.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let (errors, title) = (errors.clone(), p.title.clone());
    thread::spawn(move || {
        if let Ok(status) = child.wait()
            && !status.success()
        {
            let code = status.code().unwrap_or(-1);
            let _ = errors.send(format!("{title}을(를) 열지 못했어요 (오류 코드 {code})"));
        }
    });
    Ok(())
}

/// 묶음 배포의 실행 파일을 Windows Terminal 새 창에서 연다. wt.exe 가 없으면 기본 콘솔 창을 쓴다.
fn open_bundled(p: &Program, exe: &std::path::Path, demo: bool, errors: &Sender<String>) -> io::Result<()> {
    let mut wt = Command::new("wt.exe");
    wt.args(["-w", "new"]);
    match p.size.as_deref() {
        Some("fullscreen") => {
            wt.arg("--fullscreen");
        }
        Some(size) => {
            wt.args(["--size", size]);
        }
        None => {}
    }
    wt.arg("-d").arg(&p.dir).arg(exe);
    if demo {
        wt.arg("--demo");
    }
    let spawned = wt.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(_) => {
            let mut c = Command::new("cmd.exe");
            c.args(["/c", "start", "", "/D"]).arg(&p.dir).arg(exe);
            if demo {
                c.arg("--demo");
            }
            c.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?
        }
    };
    let (errors, title) = (errors.clone(), p.title.clone());
    thread::spawn(move || {
        if let Ok(status) = child.wait()
            && !status.success()
        {
            let code = status.code().unwrap_or(-1);
            let _ = errors.send(format!("{title}을(를) 열지 못했어요 (오류 코드 {code})"));
        }
    });
    Ok(())
}
