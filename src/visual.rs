//! Визуализатор спектра: только рисует, звук не меняет.
//! FFT с окном Hann, логарифмические полосы, ограничение частоты кадров,
//! плавное отпускание столбцов. Отдельно — генератор деморежима (без звука).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

pub mod waveform_cache;

pub const FFT_SIZE: usize = 4096;
const FLOOR_DB: f32 = -72.0;

pub struct Analyzer {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    window_sum: f32,
    history: Vec<f32>,
    write: usize,
    filled: usize,
    fresh: usize,
    buf: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    mags: Vec<f32>,
    pub bars: Vec<f32>,
    peaks: Vec<f32>,
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl Analyzer {
    pub fn new() -> Self {
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let window: Vec<f32> = (0..FFT_SIZE)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (FFT_SIZE - 1) as f32).cos())
            .collect();
        let window_sum = window.iter().sum();
        let scratch_len = fft.get_inplace_scratch_len();
        Self {
            fft,
            window,
            window_sum,
            history: vec![0.0; FFT_SIZE],
            write: 0,
            filled: 0,
            fresh: 0,
            buf: vec![Complex::new(0.0, 0.0); FFT_SIZE],
            scratch: vec![Complex::new(0.0, 0.0); scratch_len],
            mags: vec![0.0; FFT_SIZE / 2],
            bars: Vec::new(),
            peaks: Vec::new(),
        }
    }

    pub fn push(&mut self, samples: &[f32]) {
        for &s in samples {
            self.history[self.write] = s;
            self.write = (self.write + 1) % FFT_SIZE;
        }
        self.filled = (self.filled + samples.len()).min(FFT_SIZE);
        self.fresh += samples.len();
    }

    pub fn clear(&mut self) {
        self.history.fill(0.0);
        self.filled = 0;
        self.fresh = 0;
    }

    /// Логарифмические границы полос.
    pub fn band_edges(sample_rate: u32, bands: usize) -> Vec<f32> {
        let lo = 40.0f32;
        let hi = (sample_rate as f32 * 0.5 * 0.95).min(18_000.0).max(lo * 2.0);
        (0..=bands)
            .map(|i| lo * (hi / lo).powf(i as f32 / bands as f32))
            .collect()
    }

    /// Текущие уровни полос 0..1 без сглаживания.
    pub fn compute(&mut self, sample_rate: u32, bands: usize) -> Vec<f32> {
        let n = FFT_SIZE;
        for i in 0..n {
            let s = self.history[(self.write + i) % n];
            self.buf[i] = Complex::new(s * self.window[i], 0.0);
        }
        self.fft.process_with_scratch(&mut self.buf, &mut self.scratch);
        let norm = 2.0 / self.window_sum;
        for (m, c) in self.mags.iter_mut().zip(&self.buf) {
            *m = c.norm() * norm;
        }
        let edges = Self::band_edges(sample_rate, bands);
        let bin_hz = sample_rate as f32 / n as f32;
        (0..bands)
            .map(|b| {
                let lo = (edges[b] / bin_hz).floor() as usize;
                let hi = ((edges[b + 1] / bin_hz).ceil() as usize)
                    .max(lo + 1)
                    .min(self.mags.len());
                let lo = lo.min(hi - 1);
                let peak = self.mags[lo..hi].iter().fold(0.0f32, |m, v| m.max(*v));
                let db = 20.0 * peak.max(1e-9).log10();
                ((db - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0)
            })
            .collect()
    }

    /// Обновить столбцы. `active == false` (пауза/нет данных) — столбцы затухают.
    pub fn update(&mut self, sample_rate: u32, bands: usize, dt: f32, active: bool, reduce_motion: bool) -> &[f32] {
        if self.bars.len() != bands {
            self.bars = vec![0.0; bands];
            self.peaks = vec![0.0; bands];
        }
        let have_data = active && self.fresh > 0 && self.filled > 0 && sample_rate > 0;
        let target = if have_data {
            self.compute(sample_rate, bands)
        } else {
            vec![0.0; bands]
        };
        self.fresh = 0;
        let release = if reduce_motion { 0.5 } else { 1.6 } * dt;
        for (bar, t) in self.bars.iter_mut().zip(target) {
            if t > *bar {
                *bar = if reduce_motion { *bar + (t - *bar) * 0.35 } else { t };
            } else {
                *bar = (*bar - release).max(t);
            }
        }
        for (p, b) in self.peaks.iter_mut().zip(&self.bars) {
            *p = (*p - 0.4 * dt).max(*b);
        }
        &self.bars
    }

    pub fn peaks(&self) -> &[f32] {
        &self.peaks
    }

    pub fn waveform(&self, column: usize, width: usize) -> f32 {
        let span = self.filled.min(2048);
        if span == 0 || width < 2 {
            return 0.0;
        }
        let first = (self.write + FFT_SIZE - span) % FFT_SIZE;
        self.history[(first + column.min(width - 1) * (span - 1) / (width - 1)) % FFT_SIZE]
    }
}

pub const SPECTROGRAM_COLUMNS: usize = 160;
pub const SPECTROGRAM_BANDS: usize = 56;

pub struct Spectrogram {
    pub columns: Vec<Vec<f32>>,
    pub duration: f64,
}

pub struct TrackAnalysis<T> {
    path: Option<PathBuf>,
    cancel: Option<Arc<AtomicBool>>,
    pending: Option<Receiver<anyhow::Result<T>>>,
    pub result: Option<anyhow::Result<T>>,
}

impl<T> Default for TrackAnalysis<T> {
    fn default() -> Self {
        Self {
            path: None,
            cancel: None,
            pending: None,
            result: None,
        }
    }
}

impl<T> Drop for TrackAnalysis<T> {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl<T: Send + 'static> TrackAnalysis<T> {
    pub fn result_for(&self, track: Option<&Path>) -> Option<&anyhow::Result<T>> {
        (self.path.as_deref() == track)
            .then_some(self.result.as_ref())
            .flatten()
    }

    pub fn update<F>(&mut self, track: Option<&Path>, prepare: impl FnOnce() -> F) -> bool
    where
        F: FnOnce(&Path, &AtomicBool) -> anyhow::Result<T> + Send + 'static,
    {
        if self.path.as_deref() != track {
            *self = Self::default();
            if let Some(path) = track {
                let path = path.to_path_buf();
                self.path = Some(path.clone());
                let (tx, rx) = sync_channel(1);
                let cancel = Arc::new(AtomicBool::new(false));
                self.cancel = Some(cancel.clone());
                let analyze = prepare();
                match std::thread::Builder::new()
                    .name("xx-track-analysis".into())
                    .spawn(move || {
                        let _ = tx.send(analyze(&path, &cancel));
                    }) {
                    Ok(_) => self.pending = Some(rx),
                    Err(err) => self.result = Some(Err(err.into())),
                }
            }
            return true;
        }
        if let Some(pending) = &self.pending {
            match pending.try_recv() {
                Ok(result) => self.result = Some(result),
                Err(TryRecvError::Disconnected) => self.result = Some(Err(anyhow::anyhow!("Analysis worker stopped"))),
                Err(TryRecvError::Empty) => return false,
            }
            self.pending = None;
            return true;
        }
        false
    }
}

pub fn analyze_track(path: &Path, cancel: &AtomicBool) -> anyhow::Result<Spectrogram> {
    let mut decoder = crate::audio::decoder::Decoder::open(path)?;
    let rate = decoder.info.sample_rate;
    let channels = decoder.info.channels;
    let duration = decoder
        .info
        .duration_secs
        .filter(|d| d.is_finite() && *d > 0.0)
        .ok_or_else(|| anyhow::anyhow!("Track duration is unknown"))?;
    anyhow::ensure!(rate > 0 && channels > 0, "Invalid audio format");
    let mut analyzer = Analyzer::new();
    let mut mono = Vec::with_capacity(FFT_SIZE);
    let mut columns = Vec::with_capacity(SPECTROGRAM_COLUMNS);
    let window_seconds = FFT_SIZE as f64 / rate as f64;
    for x in 0..SPECTROGRAM_COLUMNS {
        anyhow::ensure!(!cancel.load(Ordering::Relaxed), "Analysis canceled");
        let seconds = duration * (x as f64 + 0.5) / SPECTROGRAM_COLUMNS as f64;
        decoder.seek((seconds - window_seconds * 0.5).clamp(0.0, (duration - window_seconds).max(0.0)))?;
        mono.clear();
        while mono.len() < FFT_SIZE {
            let Some(block) = decoder.next_block()? else { break };
            mono.extend(
                block
                    .chunks_exact(channels)
                    .take(FFT_SIZE - mono.len())
                    .map(|frame| frame.iter().sum::<f32>() / channels as f32),
            );
        }
        analyzer.clear();
        analyzer.push(&mono);
        columns.push(analyzer.compute(rate, SPECTROGRAM_BANDS));
    }
    Ok(Spectrogram { columns, duration })
}

const WAVEFORM_BINS: usize = 512;

pub struct TrackWaveform {
    /// Square-root scaled heights in the same range used by the terminal renderer.
    pub peaks: Vec<u8>,
    pub duration: f64,
}

fn analyze_waveform(path: &Path, cancel: &AtomicBool) -> anyhow::Result<TrackWaveform> {
    let mut decoder = crate::audio::decoder::Decoder::open(path)?;
    let rate = decoder.info.sample_rate;
    let channels = decoder.info.channels;
    anyhow::ensure!(rate > 0 && channels > 0, "Invalid audio format");
    let length = decoder.info.duration_secs.filter(|d| d.is_finite() && *d > 0.0);
    let mut bin_frames = length
        .map_or(u64::from(rate), |d| {
            ((d * f64::from(rate)) / WAVEFORM_BINS as f64).ceil() as u64
        })
        .max(1);
    let mut peaks = Vec::<f32>::with_capacity(WAVEFORM_BINS);
    let mut position = 0_u64;
    loop {
        anyhow::ensure!(!cancel.load(Ordering::Relaxed), "Analysis canceled");
        let Some(block) = decoder.next_block()? else { break };
        let mut frames = block.chunks_exact(channels).len();
        let mut offset = 0;
        while frames > 0 {
            let mut bin = (position / bin_frames) as usize;
            if bin == WAVEFORM_BINS {
                for i in 0..WAVEFORM_BINS / 2 {
                    peaks[i] = peaks[i * 2].max(peaks[i * 2 + 1]);
                }
                peaks.truncate(WAVEFORM_BINS / 2);
                bin_frames *= 2;
                bin /= 2;
            }
            if bin == peaks.len() {
                peaks.push(0.0);
            }
            let count = frames.min((bin_frames - position % bin_frames) as usize);
            let end = offset + count * channels;
            let peak = block[offset..end].iter().fold(0.0_f32, |p, &s| p.max(s.abs()));
            peaks[bin] = peaks[bin].max(peak.min(1.0));
            position += count as u64;
            frames -= count;
            offset = end;
        }
    }
    anyhow::ensure!(!peaks.is_empty(), "No audio samples");
    Ok(TrackWaveform {
        peaks: peaks
            .into_iter()
            .map(|peak| (peak.sqrt() * 255.0).round() as u8)
            .collect(),
        duration: length.unwrap_or(position as f64 / f64::from(rate)),
    })
}

/// Деморежим: декоративная анимация без файла и без звука.
pub fn demo_bars(t: f64, bands: usize, reduce_motion: bool) -> Vec<f32> {
    let speed = if reduce_motion { 0.35 } else { 1.0 };
    let t = t * speed;
    let beat = (t * 2.0 * std::f64::consts::PI * 2.0).sin().max(0.0).powi(4);
    (0..bands)
        .map(|i| {
            let x = i as f64 / bands.max(1) as f64;
            let base = 0.55 - 0.35 * x;
            let w1 = (t * 1.7 + x * 9.0).sin() * 0.18;
            let w2 = (t * 3.1 - x * 15.0).sin() * 0.12;
            let w3 = ((t * 7.3 + x * 31.0).sin() * (t * 0.7).cos()) * 0.08;
            let kick = beat * (1.0 - x).powi(2) * 0.35;
            (base + w1 + w2 + w3 + kick).clamp(0.02, 1.0) as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_lands_in_matching_band() {
        let fs = 48_000;
        let bands = 24;
        let edges = Analyzer::band_edges(fs, bands);
        for freq in [125.0f32, 1000.0, 8000.0] {
            let mut a = Analyzer::new();
            let s: Vec<f32> = (0..FFT_SIZE * 2)
                .map(|i| 0.5 * (2.0 * std::f32::consts::PI * freq * i as f32 / fs as f32).sin())
                .collect();
            a.push(&s);
            let v = a.compute(fs, bands);
            let (imax, _) = v
                .iter()
                .enumerate()
                .fold((0, 0.0), |m, (i, x)| if *x > m.1 { (i, *x) } else { m });
            assert!(edges[imax] <= freq && freq <= edges[imax + 1], "{freq}: band {imax}");
            assert!(v[imax] > 0.8);
        }
    }

    #[test]
    fn bars_decay_when_paused() {
        let mut a = Analyzer::new();
        let s: Vec<f32> = (0..FFT_SIZE).map(|i| (i as f32 * 0.13).sin() * 0.5).collect();
        a.push(&s);
        let peak = a
            .update(48_000, 16, 1.0 / 30.0, true, false)
            .iter()
            .cloned()
            .fold(0.0, f32::max);
        assert!(peak > 0.5);
        for _ in 0..60 {
            a.update(48_000, 16, 1.0 / 30.0, false, false);
        }
        assert!(a.bars.iter().all(|b| *b == 0.0));
    }

    #[test]
    fn demo_is_bounded() {
        for k in 0..100 {
            for v in demo_bars(k as f64 * 0.1, 32, false) {
                assert!((0.0..=1.0).contains(&v));
            }
        }
    }
}
#[test]
fn offline_spectrogram_detects_the_test_tone() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("tone.wav");
    crate::testgen::write_wav_sine(&file, 44_100, 16, 2, 0.5, 440.0).unwrap();
    let result = analyze_track(&file, &AtomicBool::new(false)).unwrap();
    let edges = Analyzer::band_edges(44_100, SPECTROGRAM_BANDS);
    let peak = result.columns[50]
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .unwrap()
        .0;
    assert!(edges[peak] < 480.0 && edges[peak + 1] > 400.0);
    assert!((result.duration - 0.5).abs() < 0.01);
}
