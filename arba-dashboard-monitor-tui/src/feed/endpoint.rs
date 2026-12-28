//! 기본 출력 장치 찾기.

use windows::{
    Win32::{
        Media::Audio::{IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender},
        System::Com::{CLSCTX_ALL, CoCreateInstance},
    },
    core::Result,
};

pub fn default_output(devices: &IMMDeviceEnumerator) -> Result<IMMDevice> {
    unsafe { devices.GetDefaultAudioEndpoint(eRender, eConsole) }
}

pub fn devices() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}
