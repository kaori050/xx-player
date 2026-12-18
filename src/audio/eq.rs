//! Ten-band equalizer: peaking biquads (RBJ Audio EQ Cookbook).
//!
//! * `EqParams`: parameters written by the UI to atomics (lock-free).
//! * `EqProcessor` lives in the audio callback: independent state per channel,
//!   coefficient recalculation on sample rate changes, and smooth crossfades.
//! * Frequency response functions for the curve and automatic preamp (called outside the audio thread).

use serde::{Deserialize, Serialize};
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

pub const BAND_HZ: [u32; 10] = [31, 62, 125, 250, 500, 1_000, 2_000, 4_000, 8_000, 16_000];
pub const BAND_COUNT: usize = BAND_HZ.len();
pub const GAIN_MIN_DB: f32 = -12.0;
pub const GAIN_MAX_DB: f32 = 12.0;
pub const GAIN_STEP_DB: f32 = 0.5;
pub const Q: f64 = 1.41;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u32)]
pub enum FilterKind {
    #[default]
    Peak,
    LowShelf,
    HighShelf,
}

impl FilterKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Peak => "PK",
            Self::LowShelf => "LS",
            Self::HighShelf => "HS",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Filter {
    pub hz: f32,
    pub gain: f32,
    pub q: f32,
    pub kind: FilterKind,
}

impl Filter {
    pub fn sanitize(&mut self) {
        self.hz = if self.hz.is_finite() {
            self.hz.clamp(20.0, 20_000.0)
        } else {
            1_000.0
        };
        self.gain = if self.gain.is_finite() {
            self.gain.clamp(-24.0, 24.0)
        } else {
            0.0
        };
        self.q = if self.q.is_finite() {
            self.q.clamp(0.1, 12.0)
        } else {
            Q as f32
        };
    }

    pub fn coefficients(self, rate: u32) -> Coeffs {
        let fs = rate as f64;
        let hz = self.hz as f64;
        let gain = self.gain as f64;
        let q = self.q as f64;
        if gain.abs() < 1e-6 || hz <= 0.0 || hz >= fs / 2.0 || q <= 0.0 {
            return Coeffs::IDENTITY;
        }
        if self.kind == FilterKind::Peak {
            return Coeffs::peaking(hz, gain, q, fs);
        }
        let a = 10f64.powf(gain / 40.0);
        let (sin, cos) = (2.0 * PI * hz / fs).sin_cos();
        let s = a.sqrt() * sin / q;
        let p = a + 1.0;
        let m = a - 1.0;
        let (b0, b1, b2, a0, a1, a2) = if self.kind == FilterKind::LowShelf {
            (
                a * (p - m * cos + s),
                2.0 * a * (m - p * cos),
                a * (p - m * cos - s),
                p + m * cos + s,
                -2.0 * (m + p * cos),
                p + m * cos - s,
            )
        } else {
            (
                a * (p + m * cos + s),
                -2.0 * a * (m + p * cos),
                a * (p + m * cos - s),
                p - m * cos + s,
                2.0 * (m - p * cos),
                p - m * cos - s,
            )
        };
        Coeffs {
            b0: (b0 / a0) as f32,
            b1: (b1 / a0) as f32,
            b2: (b2 / a0) as f32,
            a1: (a1 / a0) as f32,
            a2: (a2 / a0) as f32,
        }
    }
}

pub fn graphic_filters(gains: &[f32; BAND_COUNT]) -> [Filter; BAND_COUNT] {
    std::array::from_fn(|i| Filter {
        hz: BAND_HZ[i] as f32,
        gain: gains[i],
        q: Q as f32,
        kind: FilterKind::Peak,
    })
}
/// Automatic preamp headroom above the maximum combined frequency response.
pub const AUTO_PREAMP_HEADROOM_DB: f32 = 0.5;
/// Maximum channels with preallocated filter state.
pub const MAX_CHANNELS: usize = 8;
/// Crossfade duration between the old and new filter sets.
pub const CROSSFADE_MS: f32 = 30.0;

pub struct EqPreset {
    pub id: &'static str,
    pub gains_db: [f32; 10],
}

/// Initial values: an editable starting point for genres.
pub const EQ_PRESETS: [EqPreset; 8] = [
    EqPreset {
        id: "flat",
        gains_db: [0.0; 10],
    },
    EqPreset {
        id: "rock",
        gains_db: [2., 3., 2., 0., -1., 0., 2., 3., 2., 1.],
    },
    EqPreset {
        id: "classical",
        gains_db: [1., 1., 0., 0., 0., 0., 1., 1., 2., 1.],
    },
    EqPreset {
        id: "jazz",
        gains_db: [1., 2., 1., 0., -1., 0., 1., 2., 1., 0.],
    },
    EqPreset {
        id: "electronic",
        gains_db: [4., 4., 2., 0., -1., -1., 0., 2., 3., 2.],
    },
    EqPreset {
        id: "hip_hop",
        gains_db: [4., 4., 2., 0., -1., 0., 1., 1., 0., 0.],
    },
    EqPreset {
        id: "pop",
        gains_db: [1., 2., 1., 0., 0., 1., 2., 2., 1., 0.],
    },
    EqPreset {
        id: "metal",
        gains_db: [2., 3., 2., 0., -2., -1., 2., 3., 2., 1.],
    },
];

pub fn quantize_gain(g: f32) -> f32 {
    if !g.is_finite() {
        return 0.0;
    }
    ((g / GAIN_STEP_DB).round() * GAIN_STEP_DB).clamp(GAIN_MIN_DB, GAIN_MAX_DB)
}

/// A band is unavailable if its center frequency is at or above Nyquist.
pub fn band_active(band: usize, sample_rate: u32) -> bool {
    sample_rate > 0 && (BAND_HZ[band] as f64) < sample_rate as f64 / 2.0
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coeffs {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

impl Coeffs {
    pub const IDENTITY: Coeffs = Coeffs {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    /// RBJ peaking EQ normalized by a0. Compute in f64 for accuracy at low frequencies.
    pub fn peaking(f0: f64, gain_db: f64, q: f64, fs: f64) -> Coeffs {
        if gain_db.abs() < 1e-6 || f0 >= fs / 2.0 || fs <= 0.0 {
            return Coeffs::IDENTITY;
        }
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * f0 / fs;
        let (sn, cs) = w0.sin_cos();
        let alpha = sn / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        Coeffs {
            b0: ((1.0 + alpha * a) / a0) as f32,
            b1: ((-2.0 * cs) / a0) as f32,
            b2: ((1.0 - alpha * a) / a0) as f32,
            a1: ((-2.0 * cs) / a0) as f32,
            a2: ((1.0 - alpha / a) / a0) as f32,
        }
    }

    /// |H(e^{jw})| in dB at frequency `f`.
    pub fn magnitude_db(&self, f: f64, fs: f64) -> f64 {
        let w = 2.0 * PI * f / fs;
        let (s1, c1) = w.sin_cos();
        let (s2, c2) = (2.0 * w).sin_cos();
        let (b0, b1, b2) = (self.b0 as f64, self.b1 as f64, self.b2 as f64);
        let (a1, a2) = (self.a1 as f64, self.a2 as f64);
        let nr = b0 + b1 * c1 + b2 * c2;
        let ni = -(b1 * s1 + b2 * s2);
        let dr = 1.0 + a1 * c1 + a2 * c2;
        let di = -(a1 * s1 + a2 * s2);
        let num = nr * nr + ni * ni;
        let den = (dr * dr + di * di).max(1e-30);
        10.0 * (num / den).max(1e-30).log10()
    }
}

/// Coefficients for all bands at the given sample rate.
pub fn band_coeffs(gains_db: &[f32; BAND_COUNT], fs: u32) -> [Coeffs; BAND_COUNT] {
    let mut out = [Coeffs::IDENTITY; BAND_COUNT];
    for (i, c) in out.iter_mut().enumerate() {
        if band_active(i, fs) {
            *c = Coeffs::peaking(BAND_HZ[i] as f64, gains_db[i] as f64, Q, fs as f64);
        }
    }
    out
}

/// Cascade frequency response in dB at frequency `f`.
pub fn cascade_response_db(gains_db: &[f32; BAND_COUNT], fs: u32, f: f64) -> f64 {
    band_coeffs(gains_db, fs)
        .iter()
        .map(|c| c.magnitude_db(f, fs as f64))
        .sum()
}

/// Maximum combined response on a logarithmic grid from 20 Hz to min(20 kHz, 0.49·fs).
pub fn cascade_max_db(gains_db: &[f32; BAND_COUNT], fs: u32) -> f64 {
    if fs == 0 {
        return 0.0;
    }
    let coeffs = band_coeffs(gains_db, fs);
    let hi = (fs as f64 * 0.49).min(20_000.0);
    let lo = 20.0f64;
    let n = 400;
    let mut max = f64::NEG_INFINITY;
    for k in 0..n {
        let f = lo * (hi / lo).powf(k as f64 / (n - 1) as f64);
        let db: f64 = coeffs.iter().map(|c| c.magnitude_db(f, fs as f64)).sum();
        max = max.max(db);
    }
    // Include band centers exactly, where the peaks occur.
    for (i, &hz) in BAND_HZ.iter().enumerate() {
        if band_active(i, fs) && (hz as f64) <= hi {
            let db: f64 = coeffs.iter().map(|c| c.magnitude_db(hz as f64, fs as f64)).sum();
            max = max.max(db);
        }
    }
    max
}

/// Automatic preamp compensates for response boosts with headroom. It never adds gain.
pub fn auto_preamp_db(gains_db: &[f32; BAND_COUNT], fs: u32) -> f32 {
    let max = cascade_max_db(gains_db, fs) as f32;
    if max <= 0.0 {
        0.0
    } else {
        -(max + AUTO_PREAMP_HEADROOM_DB)
    }
}

pub fn parametric_preamp_db(filters: &[Filter; BAND_COUNT], rate: u32) -> f32 {
    let fs = rate as f64;
    let hi = (fs * 0.49).min(20_000.0);
    if hi <= 20.0 {
        return 0.0;
    }
    let coeffs = filters.map(|f| f.coefficients(rate));
    let response = |hz| coeffs.iter().map(|c| c.magnitude_db(hz, fs)).sum::<f64>();
    let max = (0..400)
        .map(|i| 20.0 * (hi / 20.0).powf(f64::from(i) / 399.0))
        .chain(filters.iter().map(|f| (f.hz as f64).min(hi)))
        .map(response)
        .fold(0.0, f64::max) as f32;
    if max > 0.0 {
        -(max + AUTO_PREAMP_HEADROOM_DB)
    } else {
        0.0
    }
}

// ---------------------------------------------------------------------------
// Shared parameters (UI → audio callback), lock-free.
// ---------------------------------------------------------------------------

pub struct EqParams {
    pub enabled: AtomicBool,
    gains: [AtomicU32; BAND_COUNT],
    frequencies: [AtomicU32; BAND_COUNT],
    quality: [AtomicU32; BAND_COUNT],
    kinds: [AtomicU32; BAND_COUNT],
    /// Increments on any change; the callback detects it and crossfades.
    pub version: AtomicU64,
}

impl Default for EqParams {
    fn default() -> Self {
        Self {
            enabled: AtomicBool::new(true),
            gains: std::array::from_fn(|_| AtomicU32::new(0f32.to_bits())),
            frequencies: BAND_HZ.map(|hz| AtomicU32::new((hz as f32).to_bits())),
            quality: std::array::from_fn(|_| AtomicU32::new((Q as f32).to_bits())),
            kinds: std::array::from_fn(|_| AtomicU32::new(0)),
            version: AtomicU64::new(0),
        }
    }
}

impl EqParams {
    #[cfg(test)]
    pub fn set(&self, enabled: bool, gains: &[f32; BAND_COUNT]) {
        self.set_filters(enabled, &graphic_filters(gains));
    }
    pub fn set_filters(&self, enabled: bool, filters: &[Filter; BAND_COUNT]) {
        // The UI is the sole writer. An odd version marks an in-progress write.
        self.version.fetch_add(1, Ordering::SeqCst);
        self.enabled.store(enabled, Ordering::SeqCst);
        for (i, f) in filters.iter().enumerate() {
            self.gains[i].store(f.gain.to_bits(), Ordering::SeqCst);
            self.frequencies[i].store(f.hz.to_bits(), Ordering::SeqCst);
            self.quality[i].store(f.q.to_bits(), Ordering::SeqCst);
            self.kinds[i].store(f.kind as u32, Ordering::SeqCst);
        }
        self.version.fetch_add(1, Ordering::SeqCst);
    }
    #[cfg(test)]
    pub fn gains(&self) -> [f32; BAND_COUNT] {
        std::array::from_fn(|i| f32::from_bits(self.gains[i].load(Ordering::Relaxed)))
    }
    fn snapshot(&self) -> Option<(u64, bool, [Filter; BAND_COUNT])> {
        let version = self.version.load(Ordering::SeqCst);
        if !version.is_multiple_of(2) {
            return None;
        }
        let enabled = self.enabled.load(Ordering::SeqCst);
        let filters = std::array::from_fn(|i| Filter {
            hz: f32::from_bits(self.frequencies[i].load(Ordering::SeqCst)),
            gain: f32::from_bits(self.gains[i].load(Ordering::SeqCst)),
            q: f32::from_bits(self.quality[i].load(Ordering::SeqCst)),
            kind: match self.kinds[i].load(Ordering::SeqCst) {
                1 => FilterKind::LowShelf,
                2 => FilterKind::HighShelf,
                _ => FilterKind::Peak,
            },
        });
        (self.version.load(Ordering::SeqCst) == version).then_some((version, enabled, filters))
    }
}

// ---------------------------------------------------------------------------
// Audio thread processing without allocations or locks.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct BiquadState {
    z1: f32,
    z2: f32,
}

#[derive(Clone, Copy)]
struct Cascade {
    coeffs: [Coeffs; BAND_COUNT],
    active: [bool; BAND_COUNT],
    state: [[BiquadState; BAND_COUNT]; MAX_CHANNELS],
    identity: bool,
}

impl Cascade {
    fn new() -> Self {
        Self {
            coeffs: [Coeffs::IDENTITY; BAND_COUNT],
            active: [false; BAND_COUNT],
            state: [[BiquadState::default(); BAND_COUNT]; MAX_CHANNELS],
            identity: true,
        }
    }

    fn configure(&mut self, filters: &[Filter; BAND_COUNT], enabled: bool, fs: u32) {
        for i in 0..BAND_COUNT {
            self.coeffs[i] = if enabled {
                filters[i].coefficients(fs)
            } else {
                Coeffs::IDENTITY
            };
            self.active[i] = self.coeffs[i] != Coeffs::IDENTITY;
        }
        self.identity = !self.active.iter().any(|&a| a);
    }

    #[inline]
    fn tick(&mut self, ch: usize, x: f32) -> f32 {
        if self.identity {
            return x;
        }
        let mut y = x;
        let st = &mut self.state[ch];
        for i in 0..BAND_COUNT {
            if !self.active[i] {
                continue;
            }
            // Transposed Direct Form II.
            let c = &self.coeffs[i];
            let s = &mut st[i];
            let out = c.b0 * y + s.z1;
            s.z1 = c.b1 * y - c.a1 * out + s.z2;
            s.z2 = c.b2 * y - c.a2 * out;
            y = out;
        }
        y
    }

    fn reset_state(&mut self) {
        self.state = [[BiquadState::default(); BAND_COUNT]; MAX_CHANNELS];
    }
}

pub struct EqProcessor {
    current: Cascade,
    next: Cascade,
    fade_pos: u32,
    fade_len: u32,
    fading: bool,
    seen_version: u64,
    sample_rate: u32,
}

impl EqProcessor {
    pub fn new(sample_rate: u32) -> Self {
        let fade_len = ((CROSSFADE_MS / 1000.0) * sample_rate as f32).max(1.0) as u32;
        Self {
            current: Cascade::new(),
            next: Cascade::new(),
            fade_pos: 0,
            fade_len,
            fading: false,
            seen_version: 0,
            sample_rate,
        }
    }

    /// Apply parameters immediately (at stream start or after a sample rate change).
    pub fn configure_now(&mut self, params: &EqParams) {
        if let Some((version, enabled, filters)) = params.snapshot() {
            self.current.configure(&filters, enabled, self.sample_rate);
            self.current.reset_state();
            self.fading = false;
            self.seen_version = version;
        }
    }

    pub fn reset(&mut self) {
        self.current.reset_state();
        self.next.reset_state();
        self.fading = false;
    }

    #[cfg(test)]
    pub fn is_fading(&self) -> bool {
        self.fading
    }

    /// Process an interleaved block in place.
    pub fn process(&mut self, buf: &mut [f32], channels: usize, params: &EqParams) {
        let channels = channels.clamp(1, MAX_CHANNELS);
        if !self.fading
            && params.version.load(Ordering::Acquire) != self.seen_version
            && let Some((version, enabled, filters)) = params.snapshot()
        {
            self.seen_version = version;
            // Delay state depends on the coefficients and does not carry over between cascades.
            self.next.configure(&filters, enabled, self.sample_rate);
            self.next.reset_state();
            self.fade_pos = 0;
            self.fading = true;
        }
        if !self.fading {
            if self.current.identity {
                return;
            }
            for frame in buf.chunks_exact_mut(channels) {
                for (ch, s) in frame.iter_mut().enumerate() {
                    *s = self.current.tick(ch, *s);
                }
            }
            return;
        }
        let len = self.fade_len as f32;
        for frame in buf.chunks_exact_mut(channels) {
            if self.fading {
                let t = self.fade_pos as f32 / len;
                for (ch, s) in frame.iter_mut().enumerate() {
                    let a = self.current.tick(ch, *s);
                    let b = self.next.tick(ch, *s);
                    *s = a + (b - a) * t;
                }
                self.fade_pos += 1;
                if self.fade_pos >= self.fade_len {
                    std::mem::swap(&mut self.current, &mut self.next);
                    self.fading = false;
                }
            } else {
                for (ch, s) in frame.iter_mut().enumerate() {
                    *s = self.current.tick(ch, *s);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, fs: u32, secs: f64, amp: f32) -> Vec<f32> {
        let n = (fs as f64 * secs) as usize;
        (0..n)
            .map(|i| amp * (2.0 * PI * freq * i as f64 / fs as f64).sin() as f32)
            .collect()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    fn run(gains: [f32; 10], enabled: bool, input: &[f32], fs: u32) -> Vec<f32> {
        let params = EqParams::default();
        params.set(enabled, &gains);
        let mut p = EqProcessor::new(fs);
        p.configure_now(&params);
        let mut buf = input.to_vec();
        for chunk in buf.chunks_mut(512) {
            p.process(chunk, 1, &params);
        }
        buf
    }

    #[test]
    fn presets_valid_and_flat_is_zero() {
        assert_eq!(EQ_PRESETS[0].id, "flat");
        assert!(EQ_PRESETS[0].gains_db.iter().all(|g| *g == 0.0));
        for p in &EQ_PRESETS {
            for g in p.gains_db {
                assert_eq!(quantize_gain(g), g);
            }
        }
    }

    #[test]
    fn quantize_steps_and_clamps() {
        assert_eq!(quantize_gain(0.26), 0.5);
        assert_eq!(quantize_gain(-0.24), 0.0);
        assert_eq!(quantize_gain(40.0), 12.0);
        assert_eq!(quantize_gain(-40.0), -12.0);
        assert_eq!(quantize_gain(f32::NAN), 0.0);
    }

    #[test]
    fn sine_at_band_center_gets_band_gain() {
        let fs = 48_000;
        for (band, gain) in [(5usize, 6.0f32), (2, -9.0), (8, 12.0)] {
            let mut gains = [0.0; 10];
            gains[band] = gain;
            let x = sine(BAND_HZ[band] as f64, fs, 1.0, 0.1);
            let y = run(gains, true, &x, fs);
            // Skip the transient response.
            let skip = fs as usize / 4;
            let measured = 20.0 * (rms(&y[skip..]) / rms(&x[skip..])).log10();
            // Adjacent bands overlap slightly, but they are at 0 dB, so an exact match is expected.
            assert!(
                (measured - gain as f64).abs() < 0.3,
                "band {band}: {measured} vs {gain}"
            );
            let analytic = cascade_response_db(&gains, fs, BAND_HZ[band] as f64);
            assert!((analytic - gain as f64).abs() < 0.05);
        }
    }

    #[test]
    fn bypass_and_flat_are_transparent() {
        let fs = 44_100;
        let x = sine(1000.0, fs, 0.2, 0.5);
        let y = run(EQ_PRESETS[4].gains_db, false, &x, fs);
        assert_eq!(x, y, "обход должен быть бит-в-бит");
        let y = run([0.0; 10], true, &x, fs);
        assert_eq!(x, y, "Flat должен быть бит-в-бит");
    }

    #[test]
    fn bands_at_or_above_nyquist_disabled() {
        assert!(band_active(9, 44_100));
        assert!(!band_active(9, 32_000)); // 16 kHz == Nyquist
        assert!(!band_active(9, 22_050));
        assert!(!band_active(8, 16_000)); // 8 kHz == Nyquist
        let c = band_coeffs(&[12.0; 10], 22_050);
        assert_eq!(c[9], Coeffs::IDENTITY);
        assert_ne!(c[8], Coeffs::IDENTITY);
    }

    #[test]
    fn coefficients_follow_sample_rate() {
        let g = [6.0; 10];
        let a = band_coeffs(&g, 44_100);
        let b = band_coeffs(&g, 96_000);
        assert_ne!(a[5], b[5]);
        // The 1 kHz center retains its gain at both sample rates.
        for fs in [44_100, 48_000, 96_000, 192_000] {
            let mut one = [0.0; 10];
            one[5] = 6.0;
            let db = cascade_response_db(&one, fs, 1000.0);
            assert!((db - 6.0).abs() < 0.05, "fs={fs}: {db}");
        }
    }

    #[test]
    fn auto_preamp_prevents_boost_over_zero() {
        let fs = 48_000;
        let gains = EQ_PRESETS[4].gains_db; // electronic
        let pre = auto_preamp_db(&gains, fs);
        let max = cascade_max_db(&gains, fs) as f32;
        assert!(pre < 0.0);
        assert!(max + pre <= -AUTO_PREAMP_HEADROOM_DB + 1e-3);
        assert_eq!(auto_preamp_db(&[-3.0; 10], fs), 0.0);
    }

    #[test]
    fn crossfade_is_smooth_and_converges() {
        let fs = 48_000;
        let params = EqParams::default();
        params.set(true, &[0.0; 10]);
        let mut p = EqProcessor::new(fs);
        p.configure_now(&params);
        let x = sine(1000.0, fs, 1.0, 0.1);
        let mut y = x.clone();
        let half = y.len() / 2;
        for c in y[..half].chunks_mut(256) {
            p.process(c, 1, &params);
        }
        let mut g = [0.0; 10];
        g[5] = 12.0;
        params.set(true, &g);
        let mut max_jump = 0.0f32;
        let mut prev = y[half - 1];
        for c in y[half..].chunks_mut(256) {
            p.process(c, 1, &params);
            for s in c.iter() {
                max_jump = max_jump.max((s - prev).abs());
                prev = *s;
            }
        }
        // A 1 kHz sine wave with amplitude 0.4 (after +12 dB) changes by no more than ~0.053 per sample.
        assert!(max_jump < 0.06, "скачок {max_jump}");
        assert!(!p.is_fading());
        let tail = &y[y.len() - fs as usize / 4..];
        let db = 20.0 * (rms(tail) / rms(&x[..tail.len()])).log10();
        assert!((db - 12.0).abs() < 0.3, "{db}");
    }

    #[test]
    fn stereo_channels_independent() {
        let fs = 48_000;
        let params = EqParams::default();
        let mut g = [0.0; 10];
        g[5] = 6.0;
        params.set(true, &g);
        let mut p = EqProcessor::new(fs);
        p.configure_now(&params);
        let l = sine(1000.0, fs, 0.5, 0.1);
        let mut buf = Vec::with_capacity(l.len() * 2);
        for s in &l {
            buf.push(*s);
            buf.push(0.0);
        }
        p.process(&mut buf, 2, &params);
        assert!(
            buf.iter().skip(1).step_by(2).all(|s| *s == 0.0),
            "правый канал без сигнала"
        );
    }
}
