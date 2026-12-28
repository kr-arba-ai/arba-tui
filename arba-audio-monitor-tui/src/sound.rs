//! 소리 분석. 주파수 띠, 크기, 박자, 가장 큰 음을 구하고 화면에 맞게 부드럽게 만든다.

use std::f32::consts::{PI, TAU};

use crate::capture::{RATE, Sample};

pub const BANDS: usize = 64;
pub const WINDOW: usize = 4096;
pub const LOW: f32 = 40.0;
pub const HIGH: f32 = 16_000.0;
/// 무음의 dB.
pub const SILENT: f32 = -120.0;
/// 장면이 쓰는 밝기 범위(dB).
const SPAN: f32 = 45.0;
/// 고음은 원래 작아서 장면에서만 이만큼(dB)까지 점점 키운다.
const TILT: f32 = 16.0;

pub type Bands = [f32; BANDS];

struct Fourier {
    window: Vec<f32>,
    turn: Vec<(f32, f32)>,
    /// 띠마다 FFT 칸으로 나타낸 시작과 끝.
    edges: Vec<(f32, f32)>,
    work: Vec<(f32, f32)>,
}

pub struct Sound {
    fourier: Fourier,
    pub wave: Vec<Sample>,
    /// 채널별 띠 크기(dB). 0dB는 최대로 큰 사인파다.
    pub bands: [Bands; 2],
    /// 두 채널 중 큰 쪽의 최근 최댓값(dB).
    pub peaks: Bands,
    held: Bands,
    pub rms: [f32; 2],
    pub peak: [f32; 2],
    pub loudest: Option<f32>,
    /// 1이면 양쪽이 같고, 0이면 관계없고, -1이면 반대다.
    pub correlation: Option<f32>,
    /// 소리가 작아도 장면이 움직이도록 최근 크기에 맞춘 값. 0에서 1.
    pub scene: [Bands; 2],
    pub bass: f32,
    pub treble: f32,
    pub beat: f32,
    /// 이번 갱신에서 새 박자가 나왔는지.
    pub struck: bool,
    reference: f32,
    /// 저음 크기의 최근 평균. 이보다 확 커지면 박자로 본다.
    bass_mean: f32,
    /// 저음이 평균으로 돌아온 뒤에만 다음 박자를 센다.
    armed: bool,
    pub quiet: f32,
}

pub fn db(amplitude: f32) -> f32 {
    (20.0 * amplitude.max(1e-6).log10()).max(SILENT)
}

/// 주파수가 띠 전체에서 차지하는 위치. 0에서 1.
pub fn place(hz: f32) -> f32 {
    (hz / LOW).ln() / (HIGH / LOW).ln()
}

/// 기준음 440Hz의 평균율로 가장 가까운 음 이름.
pub fn note(hz: f32) -> String {
    const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    let midi = (69.0 + 12.0 * (hz / 440.0).log2()).round() as i32;
    format!("{}{}", NAMES[midi.rem_euclid(12) as usize], midi.div_euclid(12) - 1)
}

impl Fourier {
    fn new() -> Self {
        let n = WINDOW as f32;
        let bin = |i: usize| {
            LOW * (HIGH / LOW).powf(i as f32 / BANDS as f32) * n / RATE as f32
        };
        Self {
            window: (0..WINDOW).map(|i| 0.5 - 0.5 * (TAU * i as f32 / n).cos()).collect(),
            turn: (0..WINDOW / 2).map(|i| TAU * i as f32 / n).map(|a| (a.cos(), -a.sin())).collect(),
            edges: (0..BANDS).map(|i| (bin(i), bin(i + 1))).collect(),
            work: vec![(0.0, 0.0); WINDOW],
        }
    }

    /// 두 채널의 칸별 세기. 최대 크기 사인파가 1이 된다.
    fn power(&mut self, wave: &[Sample]) -> [Vec<f32>; 2] {
        // 왼쪽을 실수부, 오른쪽을 허수부에 넣어 한 번에 변환한다.
        for ((w, s), k) in self.work.iter_mut().zip(wave).zip(&self.window) {
            *w = (s[0] * k, s[1] * k);
        }
        transform(&mut self.work, &self.turn);
        let half = WINDOW / 2;
        // 한 창의 합은 N/2, 사인파는 그 절반이 한 칸에 모인다.
        let scale = (2.0 / half as f32).powi(2) / 4.0;
        let mut out = [vec![0.0; half], vec![0.0; half]];
        for k in 1..half {
            let (a, b) = (self.work[k], self.work[WINDOW - k]);
            out[0][k] = ((a.0 + b.0).powi(2) + (a.1 - b.1).powi(2)) * scale;
            out[1][k] = ((a.1 + b.1).powi(2) + (a.0 - b.0).powi(2)) * scale;
        }
        out
    }

    fn bands(&self, power: &[f32]) -> Bands {
        std::array::from_fn(|i| {
            let (lo, hi) = self.edges[i];
            // 낮은 띠는 FFT 한 칸보다 좁아서 가운데 값을 이웃 칸으로 어림한다.
            let mid = (lo + hi) / 2.0;
            let k = mid as usize;
            let near = power[k] + (power[k + 1] - power[k]) * mid.fract();
            let inside = &power[lo.ceil() as usize..(hi.ceil() as usize).max(lo.ceil() as usize)];
            let top = inside.iter().copied().fold(near, f32::max);
            // 1.5는 한 창이 사인파 하나를 여러 칸으로 번지게 하는 양.
            let sum = inside.iter().sum::<f32>() / 1.5;
            db(top.max(sum).sqrt())
        })
    }
}

/// 제자리 radix-2 FFT. 길이는 2의 거듭제곱이어야 한다.
fn transform(x: &mut [(f32, f32)], turn: &[(f32, f32)]) {
    let n = x.len();
    let shift = usize::BITS - n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> shift;
        if i < j {
            x.swap(i, j);
        }
    }
    let mut size = 2;
    while size <= n {
        let (half, step) = (size / 2, n / size);
        for block in x.chunks_exact_mut(size) {
            let (left, right) = block.split_at_mut(half);
            for (i, (a, b)) in left.iter_mut().zip(right).enumerate() {
                let (c, s) = turn[i * step];
                let t = (b.0 * c - b.1 * s, b.0 * s + b.1 * c);
                *b = (a.0 - t.0, a.1 - t.1);
                *a = (a.0 + t.0, a.1 + t.1);
            }
        }
        size *= 2;
    }
}

impl Sound {
    pub fn new() -> Self {
        Self {
            fourier: Fourier::new(),
            wave: vec![[0.0; 2]; WINDOW],
            bands: [[SILENT; BANDS]; 2],
            peaks: [SILENT; BANDS],
            held: [0.0; BANDS],
            rms: [SILENT; 2],
            peak: [SILENT; 2],
            loudest: None,
            correlation: None,
            scene: [[0.0; BANDS]; 2],
            bass: 0.0,
            treble: 0.0,
            beat: 0.0,
            struck: false,
            reference: -20.0,
            bass_mean: 0.0,
            armed: true,
            quiet: 0.0,
        }
    }

    /// `self.wave`에 최근 소리를 담은 뒤 부른다. `dt`는 지난 갱신부터의 초.
    pub fn update(&mut self, dt: f32) {
        let power = self.fourier.power(&self.wave);
        let raw = [0, 1].map(|c| self.fourier.bands(&power[c]));
        let rise = 1.0 - (-dt / 0.015).exp();
        for (now, &new) in self.bands.iter_mut().flatten().zip(raw.iter().flatten()) {
            *now = if new > *now { *now + (new - *now) * rise } else { new.max(*now - 55.0 * dt) };
        }
        for i in 0..BANDS {
            let v = self.bands[0][i].max(self.bands[1][i]);
            self.held[i] += dt;
            if v >= self.peaks[i] {
                self.peaks[i] = v;
                self.held[i] = 0.0;
            } else if self.held[i] > 0.5 {
                self.peaks[i] = (self.peaks[i] - 25.0 * dt).max(v);
            }
        }
        self.levels(dt);
        self.loudest = loudest(&power);

        let tilted = self.bands.map(|c| {
            std::array::from_fn::<f32, BANDS, _>(|i| c[i] + TILT * i as f32 / BANDS as f32)
        });
        let top = tilted.iter().flatten().copied().fold(SILENT, f32::max);
        self.reference = top.max(self.reference - 5.0 * dt).max(-50.0);
        let floor = self.reference - SPAN;
        for (s, b) in self.scene.iter_mut().flatten().zip(tilted.iter().flatten()) {
            *s = ((b - floor) / SPAN).clamp(0.0, 1.0);
        }
        self.rhythm(&raw, dt);
    }

    fn levels(&mut self, dt: f32) {
        let recent = &self.wave[WINDOW - RATE as usize / 20..];
        let (mut cross, mut energy) = (0.0, [0.0; 2]);
        for c in 0..2 {
            energy[c] = recent.iter().map(|s| s[c] * s[c]).sum::<f32>();
            let rms = db((energy[c] / recent.len() as f32).sqrt());
            self.rms[c] = rms.max(self.rms[c] - 60.0 * dt);
            let peak = db(recent.iter().map(|s| s[c].abs()).fold(0.0, f32::max));
            self.peak[c] = peak.max(self.peak[c] - 15.0 * dt);
        }
        for s in recent {
            cross += s[0] * s[1];
        }
        let size = (energy[0] * energy[1]).sqrt();
        self.correlation = (size > 1e-6).then(|| (cross / size).clamp(-1.0, 1.0));
        let silent = energy[0].max(energy[1]) / (recent.len() as f32) < 1e-9;
        self.quiet = if silent { self.quiet + dt } else { 0.0 };
    }

    fn rhythm(&mut self, raw: &[Bands; 2], dt: f32) {
        let span = |from: f32, to: f32| {
            (place(from) * BANDS as f32) as usize..(place(to) * BANDS as f32) as usize
        };
        let mean = |from: f32, to: f32| {
            let range = span(from, to);
            let n = range.len() as f32 * 2.0;
            self.scene.iter().flat_map(|c| &c[range.clone()]).sum::<f32>() / n
        };
        self.bass = mean(LOW, 160.0);
        self.treble = mean(4000.0, 14_000.0);
        let now = raw
            .iter()
            .flat_map(|c| &c[span(LOW, 160.0)])
            .map(|v| 10f32.powf(v / 20.0))
            .sum::<f32>();
        // 전체 소리에 비해 저음이 거의 없으면 박자로 세지 않는다.
        let audible = self.bass > 0.2;
        self.struck = self.armed && audible && now > self.bass_mean * 1.35;
        if self.struck {
            self.armed = false;
            self.beat = 1.0;
        } else {
            self.beat *= (-dt / 0.18).exp();
            self.armed |= now < self.bass_mean;
        }
        self.bass_mean += (now - self.bass_mean) * (1.0 - (-dt / 0.4).exp());
    }

    /// 두 채널 중 큰 쪽의 띠 크기(dB).
    pub fn band(&self, i: usize) -> f32 {
        self.bands[0][i].max(self.bands[1][i])
    }
}

/// 가장 센 주파수. 이웃 칸으로 포물선을 맞춰 칸 사이 값까지 구한다.
fn loudest(power: &[Vec<f32>; 2]) -> Option<f32> {
    let at = |k: usize| power[0][k] + power[1][k];
    let bin = RATE as f32 / WINDOW as f32;
    let range = (30.0 / bin) as usize..(HIGH / bin) as usize;
    let k = range.max_by(|&a, &b| at(a).total_cmp(&at(b)))?;
    if at(k) < 1e-8 {
        return None;
    }
    let [a, b, c] = [k - 1, k, k + 1].map(|k| at(k).max(1e-20).ln());
    let bend = a - 2.0 * b + c;
    let shift = if bend < 0.0 { (0.5 * (a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 };
    Some((k as f32 + shift) * bin)
}

/// 무대 시험과 `--demo`에 쓰는 가상 음악. 소리는 내지 않는다.
pub fn demo(i: u64) -> Sample {
    let t = (i % (u64::from(RATE) * 64)) as f64 / f64::from(RATE);
    let beat = (t * 2.0).fract() as f32;
    let kick = (TAU * (25.0 * beat + 1.5 * (1.0 - (-beat * 18.0).exp()))).sin() * (-beat * 7.0).exp();
    let hat_time = (t * 4.0 + 0.5).fract() as f32;
    let noise = (i.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as f32 / 8_388_608.0 - 1.0;
    let hat = noise * (-hat_time * 22.0).exp();
    let root = [55.0, 43.65, 65.41, 49.0][(t / 2.0) as usize % 4];
    let bass = (std::f64::consts::TAU * root * t).sin() as f32;
    let step = [4.0, 6.0, 8.0, 10.0, 12.0, 10.0, 8.0, 6.0][(t * 4.0) as usize % 8];
    let pluck_time = (t * 4.0).fract() as f32;
    let tone = |k: f64| (std::f64::consts::TAU * root * step * k * t).sin() as f32;
    let pluck = (tone(1.0) + 0.5 * tone(2.0) + 0.3 * tone(3.0) + 0.2 * tone(5.0)) * (-pluck_time * 4.0).exp();
    let pan = (t as f32 * PI * 0.5).sin() * 0.5;
    let center = 0.42 * kick + 0.14 * bass;
    [
        center + 0.13 * pluck * (0.5 - pan) + 0.06 * hat,
        center + 0.13 * pluck * (0.5 + pan) + 0.045 * hat,
    ]
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn tone(hz: f32, left: f32, right: f32) -> Sound {
        let mut s = Sound::new();
        for _ in 0..20 {
            for (i, w) in s.wave.iter_mut().enumerate() {
                let v = (TAU * hz * i as f32 / RATE as f32).sin();
                *w = [v * left, v * right];
            }
            s.update(0.05);
        }
        s
    }

    /// 가상 음악을 `secs`초 동안 들은 상태.
    pub fn after(secs: f32, mut each: impl FnMut(&Sound, f32)) -> Sound {
        let mut s = Sound::new();
        let step = RATE as u64 / 30;
        for f in 1..=(secs * 30.0) as u64 {
            for (i, w) in s.wave.iter_mut().enumerate() {
                *w = (f * step + i as u64).checked_sub(WINDOW as u64).map_or([0.0; 2], demo);
            }
            s.update(1.0 / 30.0);
            each(&s, 1.0 / 30.0);
        }
        s
    }

    #[test]
    fn tone_lands_in_its_band_at_its_level() {
        for hz in [60.0, 100.0, 440.0, 1000.0, 5000.0, 12_000.0] {
            let s = tone(hz, 0.5, 0.05);
            let best = (0..BANDS).max_by(|&a, &b| s.bands[0][a].total_cmp(&s.bands[0][b])).unwrap();
            assert!((best as f32 + 0.5 - place(hz) * BANDS as f32).abs() <= 1.5, "{hz}: {best}");
            assert!((s.bands[0][best] + 6.0).abs() < 2.0, "{hz}: {}", s.bands[0][best]);
            assert!((s.bands[1][best] + 26.0).abs() < 2.0, "{hz}: {}", s.bands[1][best]);
            assert!((s.loudest.unwrap() - hz).abs() < 1.0, "{hz}: {:?}", s.loudest);
        }
    }

    #[test]
    fn levels_and_correlation() {
        let s = tone(1000.0, 1.0, -0.5);
        assert!((s.rms[0] + 3.0).abs() < 0.1 && s.peak[0].abs() < 0.1);
        assert!((s.rms[1] + 9.0).abs() < 0.1);
        assert!(s.correlation.unwrap() < -0.99);
        assert_eq!(s.quiet, 0.0);
    }

    #[test]
    fn silence_is_empty() {
        let s = tone(1000.0, 0.0, 0.0);
        assert!(s.loudest.is_none() && s.correlation.is_none());
        assert!(s.scene.iter().flatten().all(|&v| v == 0.0));
        assert!(s.quiet > 0.9);
    }

    #[test]
    fn demo_has_two_beats_a_second_and_never_clips() {
        let mut beats = 0;
        after(8.0, |s, _| beats += u32::from(s.struck));
        assert!((13..=18).contains(&beats), "{beats}");
        assert!((0..480_000).all(|i| demo(i).iter().all(|v| v.abs() < 1.0)));
    }

    #[test]
    fn note_names() {
        assert_eq!(note(440.0), "A4");
        assert_eq!(note(261.63), "C4");
        assert_eq!(note(61.7), "B1");
    }
}
