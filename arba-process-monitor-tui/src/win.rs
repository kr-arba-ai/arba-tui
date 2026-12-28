//! 프로세스 목록을 Windows에서 직접 읽는다. 프로세스를 하나씩 열지 않고 커널이 주는
//! 표를 한 번에 받으므로 관리자 권한이 없어도 모든 프로세스의 값이 나온다.

use std::{ffi::c_void, mem::size_of};

use windows::{
    Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation},
    Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE, STATUS_INFO_LENGTH_MISMATCH, UNICODE_STRING},
        System::Threading::{
            GetProcessTimes, IsProcessCritical, OpenProcess, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, QueryFullProcessImageNameW,
            TerminateProcess,
        },
    },
    core::PWSTR,
};

/// SYSTEM_PROCESS_INFORMATION. windows 크레이트의 정의는 대부분이 Reserved라 직접 적는다.
#[repr(C)]
#[derive(Clone, Copy)]
struct Entry {
    next: u32,
    threads: u32,
    private_working_set: i64,
    hard_faults: u32,
    threads_peak: u32,
    cycles: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    name: UNICODE_STRING,
    priority: i32,
    pid: usize,
    parent: usize,
    handles: u32,
    session: u32,
    key: usize,
    virtual_peak: usize,
    virtual_size: usize,
    page_faults: u32,
    working_set_peak: usize,
    working_set: usize,
    pools: [usize; 4],
    pagefile: usize,
    pagefile_peak: usize,
    private_pages: usize,
    read_ops: i64,
    write_ops: i64,
    other_ops: i64,
    read_bytes: i64,
    write_bytes: i64,
    other_bytes: i64,
}

/// 부팅 이후 누적값을 그대로 담은 한 프로세스.
#[derive(Clone, Debug)]
pub struct RawProcess {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    /// 만든 시각(FILETIME, 100ns 단위)
    pub created: u64,
    /// 사용자 + 커널 시간(100ns 단위)
    pub cpu_time: u64,
    /// 다른 프로세스와 나눠 쓰지 않는 실제 메모리(작업 관리자의 기본 열)
    pub private: u64,
    pub working_set: u64,
    pub threads: u32,
    pub handles: u32,
    pub read: u64,
    pub written: u64,
}

pub fn processes() -> windows::core::Result<Vec<RawProcess>> {
    // u64로 잡아서 구조체 정렬(8바이트)을 맞춘다.
    let mut buffer: Vec<u64> = vec![0; 128 * 1024];
    loop {
        let size = (buffer.len() * 8) as u32;
        let mut needed = 0;
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessInformation,
                buffer.as_mut_ptr().cast::<c_void>(),
                size,
                &mut needed,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            // 다시 부르는 사이에 프로세스가 늘 수 있어 여유를 둔다.
            buffer.resize(needed.max(size) as usize / 8 + 16 * 1024, 0);
            continue;
        }
        status.ok()?;
        return Ok(parse(&buffer));
    }
}

fn parse(buffer: &[u64]) -> Vec<RawProcess> {
    let bytes = size_of_val(buffer);
    let base = buffer.as_ptr().cast::<u8>();
    let mut out = Vec::new();
    let mut at = 0;
    while at + size_of::<Entry>() <= bytes {
        // SAFETY: 읽는 범위가 버퍼 안인 것을 위에서 확인했다. 이름은 커널이 같은 버퍼 안을
        // 가리키게 채우고, 버퍼는 이 함수가 끝날 때까지 살아 있다.
        let e = unsafe { base.add(at).cast::<Entry>().read_unaligned() };
        let name = if e.name.Buffer.is_null() {
            String::new()
        } else {
            let wide = unsafe {
                std::slice::from_raw_parts(e.name.Buffer.0, e.name.Length as usize / 2)
            };
            String::from_utf16_lossy(wide)
        };
        out.push(RawProcess {
            pid: e.pid as u32,
            parent: e.parent as u32,
            name,
            created: e.create_time as u64,
            cpu_time: (e.user_time + e.kernel_time) as u64,
            private: e.private_working_set as u64,
            working_set: e.working_set as u64,
            threads: e.threads,
            handles: e.handles,
            read: e.read_bytes as u64,
            written: e.write_bytes as u64,
        });
        if e.next == 0 {
            break;
        }
        at += e.next as usize;
    }
    out
}

/// 실행 파일 경로. 보호된 프로세스는 열 수 없어 None이 나온다.
pub fn image_path(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        result.ok()?;
        Some(String::from_utf16_lossy(&buffer[..len as usize]))
    }
}

/// 끝내면 Windows가 멈추거나 다시 시작되는 프로세스
const VITAL: [&str; 10] = [
    "system", "secure system", "registry", "memory compression", "smss", "csrss", "wininit",
    "winlogon", "services", "lsass",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KillError {
    /// Windows가 돌아가는 데 꼭 필요하다.
    Vital,
    /// 그 사이 끝났거나 PID가 다른 프로세스로 넘어갔다.
    Gone,
    /// 권한이 없거나 보호된 프로세스다.
    Denied,
}

pub fn is_vital(name: &str) -> bool {
    VITAL.contains(&name.to_lowercase().as_str())
}

/// 프로세스를 강제로 끝낸다. 고른 뒤에 PID가 다시 쓰였을 수 있어서, 연 핸들에서
/// 만든 시각을 확인한 다음 그 핸들로 끝낸다.
pub fn terminate(pid: u32, created: u64, name: &str) -> Result<(), KillError> {
    if is_vital(name) || pid == 0 {
        return Err(KillError::Vital);
    }
    unsafe {
        let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE;
        let handle = OpenProcess(access, false, pid).map_err(|_| {
            match processes() {
                Ok(all) if !all.iter().any(|p| p.pid == pid && p.created == created) => {
                    KillError::Gone
                }
                _ => KillError::Denied,
            }
        })?;
        let result = terminate_handle(handle, created);
        let _ = CloseHandle(handle);
        result
    }
}

unsafe fn terminate_handle(handle: HANDLE, created: u64) -> Result<(), KillError> {
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    let mut critical = Default::default();
    unsafe {
        GetProcessTimes(handle, &mut start, &mut end, &mut kernel, &mut user)
            .map_err(|_| KillError::Denied)?;
        let start = u64::from(start.dwHighDateTime) << 32 | u64::from(start.dwLowDateTime);
        // 끝났어도 누가 핸들을 쥐고 있으면 열린다. 그때는 끝난 시각이 적혀 있다.
        if start != created || end != FILETIME::default() {
            return Err(KillError::Gone);
        }
        IsProcessCritical(handle, &mut critical).map_err(|_| KillError::Denied)?;
        if critical.as_bool() {
            return Err(KillError::Vital);
        }
        TerminateProcess(handle, 1).map_err(|_| KillError::Denied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminates_only_the_exact_process() {
        // 테스트가 직접 띄운 자식만 끝낸다.
        let mut child = std::process::Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let created = processes().unwrap().iter().find(|p| p.pid == pid).unwrap().created;
        assert_eq!(terminate(pid, created + 1, "ping"), Err(KillError::Gone));
        assert_eq!(terminate(pid, created, "LSASS"), Err(KillError::Vital));
        assert!(child.try_wait().unwrap().is_none(), "아직 살아 있어야 한다");
        assert_eq!(terminate(pid, created, "ping"), Ok(()));
        assert_eq!(child.wait().unwrap().code(), Some(1));
        drop(child);
        assert_eq!(terminate(pid, created, "ping"), Err(KillError::Gone));
    }

    #[test]
    fn finds_this_process() {
        let me = std::process::id();
        let all = processes().unwrap();
        assert!(all.len() > 10);
        let p = all.iter().find(|p| p.pid == me).expect("내 프로세스");
        let exe = std::env::current_exe().unwrap();
        assert_eq!(p.name, exe.file_name().unwrap().to_string_lossy());
        assert!(p.threads > 0 && p.handles > 0);
        assert!(p.private > 0 && p.private <= p.working_set);
        assert!(all.iter().any(|q| q.pid == p.parent), "부모 프로세스");
        let path = image_path(me).unwrap();
        assert!(path.eq_ignore_ascii_case(&exe.to_string_lossy()), "{path}");
        assert_eq!(image_path(0), None);
    }
}
