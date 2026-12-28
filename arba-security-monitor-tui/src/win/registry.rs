//! 레지스트리 읽기 전용 도우미.

use super::util::{expand, from_wide, wide};
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_PATH_NOT_FOUND, NO_ERROR,
};
pub use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows::Win32::System::Registry::{
    KEY_READ, KEY_WOW64_64KEY, REG_BINARY, REG_DWORD, REG_EXPAND_SZ, REG_SZ, RegCloseKey,
    RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW,
};
use windows::core::{PCWSTR, PWSTR};

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    Number(u32),
    Bytes(Vec<u8>),
    Other,
}

pub struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

impl Key {
    /// 키가 없으면 Ok(None), 있는데 읽지 못하면 Err.
    pub fn open(root: HKEY, path: &str) -> Result<Option<Self>, u32> {
        let path = wide(path);
        let mut key = HKEY::default();
        let access = KEY_READ | KEY_WOW64_64KEY;
        match unsafe { RegOpenKeyExW(root, PCWSTR(path.as_ptr()), None, access, &mut key) } {
            NO_ERROR => Ok(Some(Self(key))),
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(None),
            e => Err(e.0),
        }
    }

    pub fn child(&self, path: &str) -> Option<Self> {
        Self::open(self.0, path).ok().flatten()
    }

    pub fn children(&self) -> Result<Vec<String>, u32> {
        let mut out = Vec::new();
        // 키 이름은 최대 255자다.
        let mut name = [0u16; 256];
        for i in 0.. {
            let mut len = name.len() as u32;
            let name_ptr = Some(PWSTR(name.as_mut_ptr()));
            match unsafe { RegEnumKeyExW(self.0, i, name_ptr, &mut len, None, None, None, None) } {
                NO_ERROR => out.push(String::from_utf16_lossy(&name[..len as usize])),
                ERROR_NO_MORE_ITEMS => break,
                e => return Err(e.0),
            }
        }
        Ok(out)
    }

    pub fn values(&self) -> Result<Vec<(String, Value)>, u32> {
        let mut out = Vec::new();
        // 값 이름은 최대 16383자다.
        let mut name = vec![0u16; 16 * 1024];
        let mut data = vec![0u8; 4096];
        let mut i = 0;
        loop {
            let (mut name_len, mut len, mut kind) = (name.len() as u32, data.len() as u32, 0u32);
            let code = unsafe {
                RegEnumValueW(
                    self.0,
                    i,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut name_len,
                    None,
                    Some(&mut kind),
                    Some(data.as_mut_ptr()),
                    Some(&mut len),
                )
            };
            match code {
                NO_ERROR => {
                    let name = String::from_utf16_lossy(&name[..name_len as usize]);
                    out.push((name, decode(kind, &data[..len as usize])));
                    i += 1;
                }
                ERROR_MORE_DATA => data.resize((len as usize).max(data.len() * 2), 0),
                ERROR_NO_MORE_ITEMS => return Ok(out),
                e => return Err(e.0),
            }
        }
    }
}

fn decode(kind: u32, data: &[u8]) -> Value {
    let text = || {
        let units: Vec<u16> =
            data.as_chunks().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
        from_wide(&units)
    };
    match kind {
        k if k == REG_SZ.0 => Value::Text(text()),
        k if k == REG_EXPAND_SZ.0 => Value::Text(expand(&text())),
        k if k == REG_DWORD.0 && data.len() == 4 => {
            Value::Number(u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
        }
        k if k == REG_BINARY.0 => Value::Bytes(data.to_vec()),
        _ => Value::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_known_values() {
        let path = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        let key = Key::open(HKEY_LOCAL_MACHINE, path).unwrap().unwrap();
        let values = key.values().unwrap();
        let get = |n: &str| values.iter().find(|v| v.0 == n).map(|v| &v.1);
        assert!(matches!(get("CurrentBuild"), Some(Value::Text(t)) if t.parse::<u32>().is_ok()));
        assert!(matches!(get("CurrentMajorVersionNumber"), Some(Value::Number(10))));
        assert!(!key.children().unwrap().is_empty());
        assert!(Key::open(HKEY_LOCAL_MACHINE, "없는 키").unwrap().is_none());
    }

    #[test]
    fn decodes() {
        let wide: Vec<u8> = "%SystemRoot%\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(REG_SZ.0, &wide), Value::Text("%SystemRoot%".into()));
        assert!(matches!(decode(REG_EXPAND_SZ.0, &wide), Value::Text(t) if t.contains(":\\")));
        assert_eq!(decode(REG_DWORD.0, &[1]), Value::Other);
    }
}
