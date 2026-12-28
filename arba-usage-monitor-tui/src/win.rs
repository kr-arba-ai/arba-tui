//! 지금 쓰는 앱의 이름과 자리 비움 여부만 Windows에서 읽는다.
//! 창 제목, 키 입력, 화면 내용은 읽지 않는다.

use std::{collections::HashMap, ffi::c_void, path::Path};

use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM},
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::{
            Power::{CallNtPowerInformation, ES_DISPLAY_REQUIRED, SystemExecutionState},
            SystemInformation::GetTickCount,
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
        UI::{
            Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
            WindowsAndMessaging::{
                EnumChildWindows, GetForegroundWindow, GetWindowThreadProcessId,
            },
        },
    },
    core::{BOOL, HSTRING, PWSTR},
};

/// 이만큼 입력이 없으면 자리를 비운 것으로 본다. 영상 재생 중이면 예외.
const AWAY_SECS: u32 = 5 * 60;

#[derive(Default)]
pub struct Watcher {
    /// 실행 파일 경로별 표시 이름.
    names: HashMap<String, String>,
}

impl Watcher {
    /// 지금 쓰는 앱. 자리를 비웠거나 잠금 화면이면 None.
    pub fn current(&mut self) -> Option<String> {
        if idle_secs() >= AWAY_SECS && !display_required() {
            return None;
        }
        let path = foreground_path()?;
        let stem = Path::new(&path).file_stem()?.to_string_lossy().into_owned();
        let screensaver = path.to_ascii_lowercase().ends_with(".scr");
        if screensaver || stem.eq_ignore_ascii_case("LockApp") || stem.eq_ignore_ascii_case("LogonUI") {
            return None;
        }
        Some(self.names.entry(path).or_insert_with_key(|p| description(p).unwrap_or(stem)).clone())
    }
}

/// 마지막 입력 뒤로 지난 시간. 무엇을 입력했는지는 알 수 없는 API다.
fn idle_secs() -> u32 {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        if !GetLastInputInfo(&mut info).as_bool() {
            return 0;
        }
        GetTickCount().wrapping_sub(info.dwTime) / 1000
    }
}

/// 영상 재생처럼 화면을 켜 두라고 요청한 앱이 있는지.
fn display_required() -> bool {
    let mut state = 0u32;
    let status = unsafe {
        CallNtPowerInformation(
            SystemExecutionState,
            None,
            0,
            Some((&raw mut state).cast::<c_void>()),
            size_of::<u32>() as u32,
        )
    };
    status.is_ok() && state & ES_DISPLAY_REQUIRED.0 != 0
}

fn foreground_path() -> Option<String> {
    let window = unsafe { GetForegroundWindow() };
    if window.is_invalid() {
        return None;
    }
    let host = pid_of(window);
    let path = process_path(host)?;
    if !path.to_ascii_lowercase().ends_with("\\applicationframehost.exe") {
        return Some(path);
    }
    // 스토어 앱은 틀만 다른 프로세스라서, 안쪽 창에서 진짜 앱을 찾는다.
    let mut search = (host, 0u32);
    unsafe {
        let _ = EnumChildWindows(Some(window), Some(other_process), LPARAM((&raw mut search) as isize));
    }
    if search.1 == 0 { Some(path) } else { process_path(search.1).or(Some(path)) }
}

unsafe extern "system" fn other_process(child: HWND, param: LPARAM) -> BOOL {
    // 이 포인터는 EnumChildWindows가 끝날 때까지 살아 있는 지역 변수다.
    let search = unsafe { &mut *(param.0 as *mut (u32, u32)) };
    let pid = pid_of(child);
    if pid != 0 && pid != search.0 {
        search.1 = pid;
        return false.into();
    }
    true.into()
}

fn pid_of(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        let result =
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        result.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// 실행 파일에 적힌 설명. 예: chrome.exe → Google Chrome
fn description(path: &str) -> Option<String> {
    let path = HSTRING::from(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr().cast()).ok()?;
        let query = |key: &str| {
            let mut ptr = std::ptr::null_mut::<c_void>();
            let mut len = 0u32;
            VerQueryValueW(data.as_ptr().cast(), &HSTRING::from(key), &mut ptr, &mut len)
                .as_bool()
                .then_some((ptr, len as usize))
                .filter(|(p, n)| !p.is_null() && *n > 0)
        };
        let (lang, len) = query("\\VarFileInfo\\Translation")?;
        if len < 4 {
            return None;
        }
        let lang = std::slice::from_raw_parts(lang.cast::<u16>(), 2);
        let key = format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", lang[0], lang[1]);
        let (text, len) = query(&key)?;
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(text.cast::<u16>(), len));
        clean(&text)
    }
}

fn clean(text: &str) -> Option<String> {
    let text = text.split('\0').next()?.replace(char::is_control, " ");
    let text = text.trim();
    let text = text.strip_suffix(".exe").unwrap_or(text);
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_description_of_a_system_program() {
        let root = std::env::var("SystemRoot").unwrap();
        assert!(description(&format!("{root}\\explorer.exe")).is_some());
        assert_eq!(description("C:\\no\\such.exe"), None);
    }

    #[test]
    fn own_process_path_and_live_calls() {
        let path = process_path(std::process::id()).unwrap();
        assert!(path.to_ascii_lowercase().ends_with(".exe"));
        Watcher::default().current();
    }

    #[test]
    fn cleaning() {
        assert_eq!(clean("Foo\tBar.exe\0junk").as_deref(), Some("Foo Bar"));
        assert_eq!(clean(" \0"), None);
    }
}
