//! 작업 스케줄러에서 부팅이나 로그인 때 도는 작업을 찾는다. 읽기만 한다.

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::TaskScheduler::{ITaskFolder, ITaskService, TaskScheduler};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, Result};

const SHOW_HIDDEN: i32 = 1;

pub struct Task {
    pub path: String,
    pub command: String,
    pub enabled: bool,
}

/// 이 권한으로 볼 수 있는 작업만 나온다. 관리자면 더 많이 보인다.
pub fn at_startup() -> Result<Vec<Task>> {
    let mut out = Vec::new();
    unsafe {
        // 이미 초기화된 스레드면 S_FALSE 가 오고, 그대로 써도 된다.
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let none = VARIANT::default();
        service.Connect(&none, &none, &none, &none)?;
        walk(&service.GetFolder(&BSTR::from("\\"))?, &mut out)?;
    }
    Ok(out)
}

unsafe fn walk(folder: &ITaskFolder, out: &mut Vec<Task>) -> Result<()> {
    unsafe {
        let tasks = folder.GetTasks(SHOW_HIDDEN)?;
        for i in 1..=tasks.Count()? {
            // 훑는 사이에 지워진 작업은 건너뛴다.
            let Ok(task) = tasks.get_Item(&VARIANT::from(i)) else { continue };
            let (Ok(path), Ok(xml)) = (task.Path(), task.Xml()) else { continue };
            if let Some(command) = startup_command(&xml.to_string()) {
                let enabled = task.Enabled().is_ok_and(|e| e.as_bool());
                out.push(Task { path: path.to_string(), command, enabled });
            }
        }
        let folders = folder.GetFolders(0)?;
        for i in 1..=folders.Count()? {
            // 권한이 없는 폴더는 건너뛴다.
            if let Ok(f) = folders.get_Item(&VARIANT::from(i)) {
                let _ = walk(&f, out);
            }
        }
    }
    Ok(())
}

/// 부팅이나 로그인 때 도는 작업이면 실행하는 명령을 돌려준다.
fn startup_command(xml: &str) -> Option<String> {
    if !xml.contains("<BootTrigger") && !xml.contains("<LogonTrigger") {
        return None;
    }
    let actions = xml.split_once("<Actions")?.1;
    let mut out = Vec::new();
    for part in actions.split("<Exec").skip(1) {
        let command = tag(part, "Command").unwrap_or_default();
        out.push(match tag(part, "Arguments") {
            // 따옴표가 없으면 인자와 구분되지 않으므로 붙여 준다.
            Some(args) => format!("\"{}\" {args}", command.trim_matches('"')),
            None => format!("\"{}\"", command.trim_matches('"')),
        });
    }
    for part in actions.split("<ComHandler").skip(1) {
        out.push(format!("COM {}", tag(part, "ClassId").unwrap_or_default()));
    }
    Some(out.join(" && "))
}

fn tag(xml: &str, name: &str) -> Option<String> {
    let rest = xml.split_once(&format!("<{name}>"))?.1;
    let text = rest.split_once(&format!("</{name}>"))?.0;
    let plain = text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"");
    Some(plain.replace("&apos;", "'").replace("&amp;", "&").trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_task_xml() {
        let xml = r#"<Task><Triggers><LogonTrigger><Enabled>true</Enabled></LogonTrigger></Triggers>
            <Actions Context="Author"><Exec><Command>C:\Program Files\a.exe</Command>
            <Arguments>-x &quot;1&quot; &amp; 2</Arguments></Exec></Actions></Task>"#;
        assert_eq!(startup_command(xml).unwrap(), r#""C:\Program Files\a.exe" -x "1" & 2"#);
        assert_eq!(startup_command(&xml.replace("LogonTrigger", "TimeTrigger")), None);
    }

    #[test]
    fn lists_from_this_pc() {
        assert!(!at_startup().unwrap().is_empty());
    }
}
