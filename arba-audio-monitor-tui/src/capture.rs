//! PC가 재생하는 소리를 WASAPI 루프백으로 받는다. 마이크는 열지 않는다.
//! 소리는 메모리의 짧은 고리 버퍼에만 있고 파일로 남기지 않는다.

use std::{
    ptr,
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Media::Audio::{
            AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
            AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient, IAudioClient,
            IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, eConsole, eRender,
        },
        System::Com::{
            CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        },
    },
    core::Result,
};

pub const RATE: u32 = 48_000;
/// 약 0.34초. 화면 한 장을 그리는 데 필요한 만큼만 둔다.
const CAPACITY: usize = 16_384;
const POLL: Duration = Duration::from_millis(8);
/// 재생 중인 소리가 없으면 루프백은 아무것도 주지 않는다. 이만큼 조용하면 무음으로 채운다.
const GAP: Duration = Duration::from_millis(40);

pub type Sample = [f32; 2];

pub struct Ring {
    data: Vec<Sample>,
    pos: usize,
    /// 지금까지 들어온 수. 새로 들어온 만큼을 알아내는 데 쓴다.
    pub total: u64,
    pub error: Option<String>,
}

impl Ring {
    pub fn new() -> Self {
        Self { data: vec![[0.0; 2]; CAPACITY], pos: 0, total: 0, error: None }
    }

    pub fn push(&mut self, samples: impl IntoIterator<Item = Sample>) {
        for s in samples {
            // 잘못된 값 하나가 분석 전체를 망치지 않게 한다.
            self.data[self.pos] = s.map(|v| if v.is_finite() { v } else { 0.0 });
            self.pos = (self.pos + 1) % CAPACITY;
            self.total += 1;
        }
    }

    /// 가장 최근 n개를 오래된 순서로 담는다.
    pub fn latest(&self, out: &mut [Sample]) {
        let start = self.pos + CAPACITY - out.len();
        for (i, s) in out.iter_mut().enumerate() {
            *s = self.data[(start + i) % CAPACITY];
        }
    }
}

pub type Shared = Arc<Mutex<Ring>>;

pub fn lock(ring: &Shared) -> MutexGuard<'_, Ring> {
    ring.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn spawn() -> Shared {
    let ring = Arc::new(Mutex::new(Ring::new()));
    let out = ring.clone();
    thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        loop {
            // 장치가 바뀌거나 빠지면 돌아오므로 다시 연다.
            match listen(&out) {
                Ok(()) => {}
                Err(e) => {
                    lock(&out).error = Some(e.message());
                    let quiet = Duration::from_secs(1);
                    lock(&out).push(silence(quiet));
                    thread::sleep(quiet);
                }
            }
        }
    });
    ring
}

pub fn default_output(devices: &IMMDeviceEnumerator) -> Result<(IMMDevice, String)> {
    unsafe {
        let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let raw = device.GetId()?;
        let id = raw.to_string().unwrap_or_default();
        CoTaskMemFree(Some(raw.as_ptr().cast()));
        Ok((device, id))
    }
}

pub fn devices() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn silence(time: Duration) -> impl Iterator<Item = Sample> {
    let n = (time.as_secs_f64() * f64::from(RATE)) as usize;
    std::iter::repeat_n([0.0; 2], n.min(CAPACITY))
}

/// 기본 출력 장치가 바뀌면 Ok로 끝난다.
fn listen(ring: &Shared) -> Result<()> {
    let devices = devices()?;
    let (device, id) = default_output(&devices)?;
    // 장치 형식이 무엇이든 48kHz 스테레오 실수로 바꿔 달라고 한다.
    let format = WAVEFORMATEX {
        wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
        nChannels: 2,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None)? };
    let capture: IAudioCaptureClient = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            2_000_000, // 0.2초(100ns 단위)
            0,
            &format,
            None,
        )?;
        let capture = client.GetService()?;
        client.Start()?;
        capture
    };
    lock(ring).error = None;

    let mut checked = Instant::now();
    let mut filled = Instant::now();
    loop {
        while unsafe { capture.GetNextPacketSize()? } > 0 {
            let (mut data, mut frames, mut flags) = (ptr::null_mut(), 0, 0);
            unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)? };
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                lock(ring).push(std::iter::repeat_n([0.0; 2], frames as usize));
            } else {
                // 요청한 형식이 [f32; 2]이고, ReleaseBuffer 전까지 유효하다.
                let samples =
                    unsafe { std::slice::from_raw_parts(data.cast::<Sample>(), frames as usize) };
                lock(ring).push(samples.iter().copied());
            }
            unsafe { capture.ReleaseBuffer(frames)? };
            filled = Instant::now();
        }
        if filled.elapsed() > GAP {
            lock(ring).push(silence(filled.elapsed()));
            filled = Instant::now();
        }
        if checked.elapsed() > Duration::from_secs(1) {
            checked = Instant::now();
            if default_output(&devices)?.1 != id {
                return Ok(());
            }
        }
        thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_returns_newest_in_order() {
        let mut r = Ring::new();
        r.push((0..CAPACITY + 5).map(|i| [i as f32, 0.0]));
        let mut out = [[0.0; 2]; 3];
        r.latest(&mut out);
        let last = CAPACITY as f32 + 4.0;
        assert_eq!(out.map(|s| s[0]), [last - 2.0, last - 1.0, last]);
        r.push([[f32::NAN, f32::INFINITY]]);
        r.latest(&mut out);
        assert_eq!(out[2], [0.0, 0.0]);
        assert_eq!(r.total, CAPACITY as u64 + 6);
    }
}
