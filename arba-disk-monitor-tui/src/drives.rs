//! 드라이브 목록과 남은 공간. 읽기만 한다.

use windows::{
    Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    },
    core::HSTRING,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    pub letter: char,
    pub label: String,
    pub total: u64,
    pub free: u64,
}

impl Drive {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }

    pub fn percent(&self) -> f32 {
        if self.total == 0 { 0.0 } else { (self.used() as f64 / self.total as f64 * 100.0) as f32 }
    }
}

/// 로컬 드라이브와 이동식 드라이브만. 네트워크와 광학 드라이브는 응답이 늦을 수 있어 뺀다.
pub fn list() -> Vec<Drive> {
    const REMOVABLE: u32 = 2;
    const FIXED: u32 = 3;
    // SAFETY: 인자가 없는 조회 함수다.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask >> i & 1 == 1)
        .filter_map(|i| {
            let letter = char::from(b'A' + i);
            let root = HSTRING::from(format!("{letter}:\\"));
            // SAFETY: root는 널로 끝나는 문자열이고 호출 동안 살아 있다.
            let kind = unsafe { GetDriveTypeW(&root) };
            if kind != REMOVABLE && kind != FIXED {
                return None;
            }
            let (mut total, mut free) = (0u64, 0u64);
            // SAFETY: 출력 포인터는 모두 이 함수의 지역 변수를 가리킨다.
            unsafe { GetDiskFreeSpaceExW(&root, None, Some(&mut total), Some(&mut free)) }.ok()?;
            let mut name = [0u16; 261];
            // SAFETY: 버퍼 길이는 슬라이스에서 온다.
            let named =
                unsafe { GetVolumeInformationW(&root, Some(&mut name), None, None, None, None) };
            let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            let label =
                if named.is_ok() { String::from_utf16_lossy(&name[..len]) } else { String::new() };
            Some(Drive { letter, label, total, free })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn system_drive_is_listed() {
        let drives = super::list();
        let c = drives.iter().find(|d| d.letter == 'C').expect("C 드라이브");
        assert!(c.total > 0 && c.used() > 0 && c.percent() <= 100.0);
    }
}
