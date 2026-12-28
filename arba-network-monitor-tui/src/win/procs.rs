//! PID → 실행 파일 경로, 서비스 이름.

use super::util::{Buffer, Handle, from_wide, wide};
use std::collections::HashMap;
use windows::Win32::Foundation::{HANDLE, UNICODE_STRING};
use windows::Win32::Storage::FileSystem::QueryDosDeviceW;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Services::{
    CloseServiceHandle, ENUM_SERVICE_STATUS_PROCESSW, EnumServicesStatusExW, OpenSCManagerW,
    SC_ENUM_PROCESS_INFO, SC_MANAGER_ENUMERATE_SERVICE, SERVICE_ACTIVE, SERVICE_WIN32,
};
use windows::core::{PCWSTR, PWSTR};

#[repr(C)]
struct ProcessIdInfo {
    pid: HANDLE,
    image: UNICODE_STRING,
}

// 핸들을 열지 않고 PID 만으로 경로를 돌려주므로, 다른 사용자나
// SYSTEM 의 프로세스도 관리자 권한 없이 알아낼 수 있다.
const SYSTEM_PROCESS_ID_INFORMATION: i32 = 88;

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtQuerySystemInformation(
        class: i32,
        info: *mut core::ffi::c_void,
        len: u32,
        ret_len: *mut u32,
    ) -> i32;
}

/// `\Device\HarddiskVolume3\...` 형식의 경로.
pub fn nt_image_path(pid: u32) -> Option<String> {
    if pid == 0 || pid == 4 {
        return None;
    }
    let mut buf = vec![0u16; 1024];
    let mut info = ProcessIdInfo {
        pid: HANDLE(pid as usize as *mut _),
        image: UNICODE_STRING {
            Length: 0,
            MaximumLength: (buf.len() * 2) as u16,
            Buffer: PWSTR(buf.as_mut_ptr()),
        },
    };
    let status = unsafe {
        NtQuerySystemInformation(
            SYSTEM_PROCESS_ID_INFORMATION,
            (&raw mut info).cast(),
            size_of::<ProcessIdInfo>() as u32,
            std::ptr::null_mut(),
        )
    };
    if status < 0 || info.image.Length == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..info.image.Length as usize / 2]))
}

/// NT 장치 경로를 `C:\...` 로 바꾼다.
#[derive(Debug, Default)]
pub struct DosPaths {
    /// (장치 이름 소문자, 드라이브)
    drives: Vec<(String, String)>,
}

impl DosPaths {
    pub fn load() -> Self {
        let mut drives = Vec::new();
        for letter in b'A'..=b'Z' {
            let drive = format!("{}:", letter as char);
            let name = wide(&drive);
            let mut buf = [0u16; 512];
            let n = unsafe { QueryDosDeviceW(PCWSTR(name.as_ptr()), Some(&mut buf)) };
            if n > 0 {
                drives.push((from_wide(&buf).to_lowercase(), drive));
            }
        }
        Self { drives }
    }

    pub fn to_dos(&self, nt: &str) -> String {
        let lower = nt.to_lowercase();
        for (device, drive) in &self.drives {
            if let Some(rest) = lower.strip_prefix(device.as_str())
                && rest.starts_with('\\')
            {
                // 소문자로 바꾸면서 길이가 달라지는 글자가 있을 수 있어 글자 수로 자른다.
                let skip = device.chars().count();
                let tail: String = nt.chars().skip(skip).collect();
                return format!("{drive}{tail}");
            }
        }
        nt.to_string()
    }
}

/// 경로를 얻지 못하는 프로세스를 위한 PID → 실행 파일 이름.
pub fn process_names() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return map;
        };
        let snap = Handle(snap);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snap.0, &mut entry).is_ok();
        while ok {
            map.insert(entry.th32ProcessID, from_wide(&entry.szExeFile));
            ok = Process32NextW(snap.0, &mut entry).is_ok();
        }
    }
    map
}

/// PID → 그 안에서 도는 서비스의 표시 이름.
pub fn services() -> HashMap<u32, Vec<String>> {
    let mut map: HashMap<u32, Vec<String>> = HashMap::new();
    unsafe {
        let Ok(scm) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ENUMERATE_SERVICE)
        else {
            return map;
        };
        let mut buf = Buffer::default();
        buf.ensure(256 * 1024);
        let mut resume = 0u32;
        loop {
            let (mut needed, mut count) = (0u32, 0u32);
            let len = buf.bytes();
            let slice = std::slice::from_raw_parts_mut(buf.as_mut_ptr(), len);
            let done = EnumServicesStatusExW(
                scm,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_ACTIVE,
                Some(slice),
                &mut needed,
                &mut count,
                Some(&mut resume),
                PCWSTR::null(),
            )
            .is_ok();
            let rows = std::slice::from_raw_parts(
                buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                count as usize,
            );
            for r in rows {
                if let Ok(name) = r.lpDisplayName.to_string() {
                    map.entry(r.ServiceStatusProcess.dwProcessId)
                        .or_default()
                        .push(name);
                }
            }
            if done || count == 0 {
                break;
            }
        }
        let _ = CloseServiceHandle(scm);
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_our_own_path() {
        let nt = nt_image_path(std::process::id()).expect("경로를 읽지 못함");
        let dos = DosPaths::load().to_dos(&nt);
        let expected = std::env::current_exe().unwrap();
        assert_eq!(
            dos.to_lowercase(),
            expected.to_string_lossy().to_lowercase()
        );
    }

    #[test]
    fn unknown_device_is_left_alone() {
        let p = DosPaths { drives: vec![("\\device\\harddiskvolume3".into(), "C:".into())] };
        assert_eq!(p.to_dos("\\Device\\HarddiskVolume3\\가\\a.exe"), "C:\\가\\a.exe");
        assert_eq!(p.to_dos("\\Device\\HarddiskVolume30\\a.exe"), "\\Device\\HarddiskVolume30\\a.exe");
    }

    #[test]
    fn lists_services() {
        assert!(services().values().map(Vec::len).sum::<usize>() > 10);
    }
}
