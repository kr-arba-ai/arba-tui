//! 실행 파일의 디지털 서명 확인. 인터넷에 묻지 않도록 폐기 목록은 보지 않는다.

use super::util::{from_wide, wide};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{HWND, TRUST_E_NOSIGNATURE, TRUST_E_SUBJECT_FORM_UNKNOWN};
use windows::Win32::Security::Cryptography::{CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW};
use windows::Win32::Security::WinTrust::{
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
    WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
    WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvCertFromChain,
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
};
use windows::core::PCWSTR;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Signature {
    /// 서명한 곳의 이름
    Valid(String),
    None,
    /// 서명은 있지만 파일이 바뀌었거나 믿을 수 없는 인증서다.
    Bad,
    /// 서명을 볼 수 없는 형식이거나 읽지 못했다.
    Unknown,
}

pub fn verify(path: &str) -> Signature {
    // 없는 파일도 "서명 없음"으로 나오므로 먼저 거른다.
    if std::fs::File::open(path).is_err() {
        return Signature::Unknown;
    }
    let wide_path = wide(path);
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide_path.as_ptr()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    unsafe {
        let code = WinVerifyTrust(HWND::default(), &mut action, (&raw mut data).cast());
        let result = match code {
            0 => Signature::Valid(signer(&data)),
            c if c == TRUST_E_NOSIGNATURE.0 => Signature::None,
            c if c == TRUST_E_SUBJECT_FORM_UNKNOWN.0 => Signature::Unknown,
            _ => Signature::Bad,
        };
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(HWND::default(), &mut action, (&raw mut data).cast());
        result
    }
}

unsafe fn signer(data: &WINTRUST_DATA) -> String {
    unsafe {
        let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
        if provider.is_null() {
            return String::new();
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
        if signer.is_null() {
            return String::new();
        }
        let cert = WTHelperGetProvCertFromChain(signer, 0);
        if cert.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 256];
        CertGetNameStringW((*cert).pCert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut buf));
        from_wide(&buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_own_build_is_unsigned() {
        let exe = std::env::current_exe().unwrap();
        assert_eq!(verify(&exe.to_string_lossy()), Signature::None);
        assert_eq!(verify("C:\\없는 파일.exe"), Signature::Unknown);
    }

    #[test]
    fn explorer_is_signed_by_microsoft() {
        let Signature::Valid(name) = verify("C:\\Windows\\explorer.exe") else { panic!() };
        assert!(name.contains("Microsoft"), "{name}");
    }
}
