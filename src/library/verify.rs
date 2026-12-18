//! Verify an imported file through the decoder: STREAMINFO (sample rate, bit depth, channels),
//! effective bit depth (zero low-order bits indicate 16→24 padding), and signs of upsampling
//! (a sharp spectral cutoff at 22.05/24 kHz in files at 88.2 kHz or above). Ignore the filename.

use std::path::Path;

use anyhow::{Result, bail};
use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;

use crate::audio::decoder::Decoder;

#[derive(Debug, Clone, PartialEq)]
pub struct VerifyReport {
    pub codec: String,
    pub sample_rate: u32,
    pub declared_bits: Option<u32>,
    pub channels: usize,
    /// Effective bit depth from the data (low-order bits nonzero in at least one sample).
    pub effective_bits: Option<u32>,
    /// Likely original sample rate if a spectral cutoff is found.
    pub upsampled_from: Option<u32>,
    pub analysed_secs: f64,
}

impl VerifyReport {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_flac(&self) -> bool {
        self.codec == "FLAC"
    }
    pub fn bits(&self) -> Option<u32> {
        self.effective_bits.or(self.declared_bits)
    }
    pub fn upsampled(&self) -> bool {
        self.upsampled_from.is_some()
    }
    /// Hi-Res based only on verified data.
    pub fn hires(&self) -> bool {
        !self.upsampled() && (self.bits().unwrap_or(0) > 16 || self.sample_rate > 48_000)
    }
    pub fn summary(&self, lang: crate::i18n::Lang) -> String {
        use crate::i18n::tr;
        let mut s = format!(
            "{} · {} Hz · {} {} ({} {}) · {} {}",
            self.codec,
            self.sample_rate,
            self.effective_bits.map(|b| b.to_string()).unwrap_or_else(|| "?".into()),
            tr(lang, "bit"),
            tr(lang, "declared"),
            self.declared_bits.map(|b| b.to_string()).unwrap_or_else(|| "?".into()),
            self.channels,
            tr(lang, "ch")
        );
        if let Some(f) = self.upsampled_from {
            s.push_str(&format!(
                " · {} ({:.1} kHz)",
                tr(lang, "possible_upsampling"),
                f as f32 / 1000.0
            ));
        }
        s.push_str(" · ");
        s.push_str(tr(lang, if self.hires() { "confirmed_hires" } else { "not_hires" }));
        s
    }
}

const FFT: usize = 8192;
const MAX_SECS: f64 = 45.0;

/// Find a cutoff: energy above `cut` is tens of dB lower than in the preceding band.
pub fn detect_cutoff(spectrum_db: &[f32], rate: u32) -> Option<u32> {
    if rate < 88_200 {
        return None;
    }
    let bin_hz = rate as f32 / FFT as f32;
    let band = |lo: f32, hi: f32| {
        let (a, b) = ((lo / bin_hz) as usize, ((hi / bin_hz) as usize).min(spectrum_db.len()));
        if b <= a {
            return -200.0;
        }
        // Average in linear power.
        let p: f32 = spectrum_db[a..b].iter().map(|d| 10f32.powf(d / 10.0)).sum::<f32>() / (b - a) as f32;
        10.0 * p.max(1e-30).log10()
    };
    let music = band(1_000.0, 16_000.0);
    if music < -100.0 {
        return None; // silence; nothing to evaluate
    }
    for (src, cut) in [(44_100u32, 22_050.0f32), (48_000, 24_000.0)] {
        let below = band(cut - 3_000.0, cut - 600.0);
        let above = band(cut + 600.0, (cut * 1.6).min(rate as f32 / 2.0 - 500.0));
        // There is musical signal at 19–21.5 kHz and almost none above the cutoff: a brick wall.
        if below > music - 50.0 && above < below - 45.0 && above < music - 70.0 {
            return Some(src);
        }
    }
    None
}

pub fn verify(path: &Path) -> Result<VerifyReport> {
    let mut dec = Decoder::open(path)?;
    let info = dec.info.clone();
    if info.sample_rate == 0 {
        bail!("частота не указана");
    }
    let ch = info.channels.max(1);
    let bits = info.bits_per_sample;
    let scale = bits.filter(|b| *b <= 24).map(|b| (1u32 << (b - 1)) as f32);
    let mut or_bits: u32 = 0;
    let mut any_nonzero = false;
    let window: Vec<f32> = (0..FFT)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos())
        .collect();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(FFT);
    let mut acc = vec![0f32; FFT / 2];
    let mut frames = 0usize;
    let mut segments = 0usize;
    let mut mono = Vec::with_capacity(FFT);
    let mut buf = vec![Complex32::new(0.0, 0.0); FFT];
    let max_frames = (MAX_SECS * info.sample_rate as f64) as usize;
    while let Some(block) = dec.next_block()? {
        if let Some(sc) = scale {
            for &s in block {
                let v = (s * sc).round() as i32;
                if v != 0 {
                    any_nonzero = true;
                    or_bits |= v as u32;
                }
            }
        }
        for f in block.chunks_exact(ch) {
            mono.push(f.iter().sum::<f32>() / ch as f32);
            if mono.len() == FFT {
                for (i, b) in buf.iter_mut().enumerate() {
                    *b = Complex32::new(mono[i] * window[i], 0.0);
                }
                fft.process(&mut buf);
                for (a, b) in acc.iter_mut().zip(&buf[..FFT / 2]) {
                    *a += b.norm_sqr();
                }
                segments += 1;
                mono.clear();
            }
        }
        frames += block.len() / ch;
        if frames >= max_frames {
            break;
        }
    }
    let effective_bits = match (bits, scale) {
        (Some(b), Some(_)) if any_nonzero => Some(b - or_bits.trailing_zeros().min(b - 1)),
        (Some(b), _) => Some(b),
        _ => None,
    };
    let upsampled_from = if segments > 0 {
        let db: Vec<f32> = acc
            .iter()
            .map(|p| 10.0 * (p / segments as f32).max(1e-30).log10())
            .collect();
        detect_cutoff(&db, info.sample_rate)
    } else {
        None
    };
    Ok(VerifyReport {
        codec: info.codec,
        sample_rate: info.sample_rate,
        declared_bits: bits,
        channels: ch,
        effective_bits,
        upsampled_from,
        analysed_secs: frames as f64 / info.sample_rate as f64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testgen;

    /// White noise band-limited to `cut` Hz (windowed-sinc FIR), simulating upsampling.
    fn band_limited_noise(rate: u32, secs: f64, cut: Option<f32>) -> Vec<f32> {
        let n = (rate as f64 * secs) as usize;
        let mut seed = 0x1234_5678u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f32 / (1u64 << 53) as f32 * 2.0 - 1.0
        };
        let white: Vec<f32> = (0..n + 512).map(|_| rnd() * 0.3).collect();
        match cut {
            None => white[..n].to_vec(),
            Some(fc) => {
                let taps = 511;
                let wc = fc / rate as f32;
                let h: Vec<f32> = (0..taps)
                    .map(|i| {
                        let m = i as f32 - (taps / 2) as f32;
                        let sinc = if m == 0.0 {
                            2.0 * wc
                        } else {
                            (std::f32::consts::TAU * wc * m).sin() / (std::f32::consts::PI * m)
                        };
                        let w = 0.42 - 0.5 * (std::f32::consts::TAU * i as f32 / (taps - 1) as f32).cos()
                            + 0.08 * (2.0 * std::f32::consts::TAU * i as f32 / (taps - 1) as f32).cos();
                        sinc * w
                    })
                    .collect();
                (0..n)
                    .map(|i| (0..taps).map(|k| white[i + k] * h[k]).sum::<f32>())
                    .collect()
            }
        }
    }

    #[test]
    fn detects_upsampled_96k_and_padded_bits() {
        let dir = tempfile::tempdir().unwrap();
        // 44.1 → 96 kHz: spectrum cut off at 22.05 kHz; 16 bits padded to 24.
        let up = dir.path().join("up.flac");
        let s = band_limited_noise(96_000, 2.0, Some(21_000.0));
        // 24-bit samples are multiples of 256 (the lowest 8 bits are zero).
        let scale = ((1i64 << 23) - 1) as f64;
        let q16: Vec<f64> = s
            .iter()
            .map(|x| ((*x as f64 * 32767.0).round() * 256.0) / scale)
            .collect();
        testgen::write_flac(&up, 96_000, 24, 1, &q16, &[]).unwrap();
        let r = verify(&up).unwrap();
        assert_eq!(r.declared_bits, Some(24));
        assert_eq!(r.effective_bits, Some(16), "{r:?}");
        assert_eq!(r.upsampled_from, Some(44_100), "{r:?}");
        assert!(!r.hires());

        // Genuine 24/96 with a full spectrum.
        let real = dir.path().join("real.flac");
        let s = band_limited_noise(96_000, 2.0, None);
        let s: Vec<f64> = s.iter().map(|x| *x as f64).collect();
        testgen::write_flac(&real, 96_000, 24, 1, &s, &[]).unwrap();
        let r = verify(&real).unwrap();
        assert_eq!(r.effective_bits, Some(24));
        assert_eq!(r.upsampled_from, None, "{r:?}");
        assert!(r.hires());
    }

    #[test]
    fn cd_quality_is_not_hires_regardless_of_name() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("Album [24-192 Hi-Res].flac");
        testgen::write_flac_sine(&p, 44_100, 16, 2, 0.5, 440.0, &[]).unwrap();
        let r = verify(&p).unwrap();
        assert_eq!((r.sample_rate, r.declared_bits), (44_100, Some(16)));
        assert!(!r.hires());
        assert!(r.is_flac());
    }
}
