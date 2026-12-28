//! 기본 출력 장치의 이름과 볼륨, 소리를 내는 앱을 읽는다. 값을 바꾸지는 않는다.

use std::{
    collections::HashMap,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Foundation::{CloseHandle, S_OK},
        Media::Audio::{
            AudioSessionStateExpired, Endpoints::{IAudioEndpointVolume, IAudioMeterInformation},
            IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
            ISimpleAudioVolume,
        },
        System::{
            Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoInitializeEx, STGM_READ},
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
    },
    core::{Interface, PWSTR, Result},
};

use crate::capture;

const TICK: Duration = Duration::from_millis(100);
const RESCAN: Duration = Duration::from_secs(1);

#[derive(Clone, Default)]
pub struct Output {
    /// 없으면 출력 장치가 없는 것이다.
    pub device: Option<String>,
    /// 0에서 1.
    pub volume: f32,
    pub muted: bool,
    pub apps: Vec<App>,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct App {
    pub name: String,
    /// 지금 내는 소리의 최댓값. 0에서 1.
    pub peak: f32,
    pub volume: f32,
    pub muted: bool,
}

pub fn spawn() -> Receiver<Output> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        loop {
            if watch(&tx).is_err() && tx.send(Output::default()).is_err() {
                return;
            }
            thread::sleep(RESCAN);
        }
    });
    rx
}

struct Session {
    name: String,
    meter: IAudioMeterInformation,
    volume: ISimpleAudioVolume,
}

fn watch(tx: &Sender<Output>) -> Result<()> {
    let devices = capture::devices()?;
    let mut names = HashMap::new();
    loop {
        // 장치 변경과 새 앱을 함께 따라가려고 1초마다 처음부터 다시 연다.
        let (device, sessions, name) = scan(&devices, &mut names)?;
        let endpoint: IAudioEndpointVolume = unsafe { device.Activate(CLSCTX_ALL, None)? };
        let started = Instant::now();
        while started.elapsed() < RESCAN {
            let output = unsafe {
                Output {
                    device: Some(name.clone()),
                    volume: endpoint.GetMasterVolumeLevelScalar()?,
                    muted: endpoint.GetMute()?.as_bool(),
                    apps: merge(sessions.iter().filter_map(read)),
                }
            };
            if tx.send(output).is_err() {
                return Ok(());
            }
            thread::sleep(TICK);
        }
    }
}

fn read(s: &Session) -> Option<App> {
    unsafe {
        Some(App {
            name: s.name.clone(),
            peak: s.meter.GetPeakValue().ok()?,
            volume: s.volume.GetMasterVolume().ok()?,
            muted: s.volume.GetMute().ok()?.as_bool(),
        })
    }
}

/// 이름이 같은 앱은 합친다. 하나라도 소리가 켜져 있으면 켜진 것으로 본다.
fn merge(apps: impl Iterator<Item = App>) -> Vec<App> {
    let mut out: Vec<App> = Vec::new();
    for a in apps {
        match out.iter_mut().find(|o| o.name == a.name) {
            Some(o) => {
                o.peak = o.peak.max(a.peak);
                o.volume = o.volume.max(a.volume);
                o.muted &= a.muted;
            }
            None => out.push(a),
        }
    }
    out
}

fn scan(
    devices: &IMMDeviceEnumerator,
    names: &mut HashMap<u32, String>,
) -> Result<(IMMDevice, Vec<Session>, String)> {
    unsafe {
        let (device, _) = capture::default_output(devices)?;
        let label = device
            .OpenPropertyStore(STGM_READ)?
            .GetValue(&PKEY_Device_FriendlyName)?
            .to_string();
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        let list = manager.GetSessionEnumerator()?;
        let mut sessions = Vec::new();
        let mut alive = HashMap::new();
        // 루프백으로 듣는 이 프로그램도 세션으로 잡히므로 목록에서 뺀다.
        let own = process_name(std::process::id());
        for i in 0..list.GetCount()? {
            let Ok(control) = list.GetSession(i).and_then(|c| c.cast::<IAudioSessionControl2>())
            else {
                continue;
            };
            if control.GetState().is_ok_and(|s| s == AudioSessionStateExpired) {
                continue;
            }
            let name = if control.IsSystemSoundsSession() == S_OK {
                "시스템 소리".to_owned()
            } else {
                // 여러 프로세스가 함께 쓰는 세션은 오류와 함께 0을 줄 수 있다.
                let pid = control.GetProcessId().unwrap_or(0);
                let name = names.remove(&pid).or_else(|| process_name(pid));
                let name = name.unwrap_or_else(|| "알 수 없는 앱".to_owned());
                alive.insert(pid, name.clone());
                name
            };
            if own.as_ref() == Some(&name) {
                continue;
            }
            if let (Ok(meter), Ok(volume)) = (control.cast(), control.cast()) {
                sessions.push(Session { name, meter, volume });
            }
        }
        *names = alive;
        Ok((device, sessions, label))
    }
}

fn process_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let done = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        done.ok()?;
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    let file = path.rsplit('\\').next()?;
    Some(file.strip_suffix(".exe").unwrap_or(file).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_name_is_merged() {
        let app = |name: &str, peak, muted| App { name: name.into(), peak, volume: 0.5, muted };
        let out = merge([app("a", 0.1, true), app("b", 0.3, true), app("a", 0.4, false)].into_iter());
        assert_eq!(out, [app("a", 0.4, false), app("b", 0.3, true)]);
    }

    #[test]
    fn own_process_name() {
        assert!(process_name(std::process::id()).unwrap().contains("arba"));
        assert_eq!(process_name(0), None);
    }
}
