//! 외부에 묻지 않고 이 PC 의 시간대와 나라 이름을 읽는다.

use super::util::{from_wide, wide};
use windows::Win32::Globalization::{GEO_FRIENDLYNAME, GetGeoInfoEx};
use windows::Win32::System::Time::{DYNAMIC_TIME_ZONE_INFORMATION, GetDynamicTimeZoneInformation};
use windows::core::PCWSTR;

/// 예: `Korea Standard Time`
pub fn time_zone_key() -> String {
    let mut info = DYNAMIC_TIME_ZONE_INFORMATION::default();
    unsafe { GetDynamicTimeZoneInformation(&mut info) };
    from_wide(&info.TimeZoneKeyName)
}

/// 두 글자 나라 코드를 Windows 표시 언어의 이름으로 바꾼다.
pub fn country_name(code: &str) -> Option<String> {
    let code = wide(code);
    let mut buf = [0u16; 128];
    let n = unsafe { GetGeoInfoEx(PCWSTR(code.as_ptr()), GEO_FRIENDLYNAME, Some(&mut buf)) };
    (n > 0).then(|| from_wide(&buf))
}
