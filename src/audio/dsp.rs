//! Shared audio stream state and callback block processing.
//!
//! Everything called from the callback avoids memory allocation, blocking,
//! and I/O: only atomics, preallocated buffers, and ring buffers are used.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

use ringbuf::traits::{Consumer, Observer, Producer};
use ringbuf::{HeapCons, HeapProd};

use super::dsd::{DOP_SILENCE, dop_sample};
use super::eq::{EqParams, EqProcessor};

/// An atomic f32.
#[derive(Default)]
pub struct AtomicF32(AtomicU32);
impl AtomicF32 {
    pub fn new(v: f32) -> Self {
        Self(AtomicU32::new(v.to_bits()))
    }
    pub fn load(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
    pub fn store(&self, v: f32) {
        self.0.store(v.to_bits(), Ordering::Relaxed)
    }
    /// Maximum of nonnegative values (bit ordering matches numeric ordering).
    pub fn fetch_max(&self, v: f32) {
        self.0.fetch_max(v.max(0.0).to_bits(), Ordering::Relaxed);
    }
    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Ordering::Relaxed))
    }
}

// Only the engine writes to the standby buffer. The callback receives it after READY is published.
// One CAS resolves track changes and cancellation, preventing old data from mixing with new data.
pub(super) const EMPTY: u8 = 0;
pub(super) const READY: u8 = 1;
pub(super) const DISCARD: u8 = 2;
pub(super) const SWITCHING: u8 = 3;
pub(super) const SWITCHED: u8 = 4;

/// State shared by the UI, engine, and callback.
pub struct Shared {
    pub paused: AtomicBool,
    /// Linear volume from 0 to 1 (ignored in Direct mode).
    pub volume: AtomicF32,
    pub direct: AtomicBool,
    pub limiter: AtomicBool,
    pub crossfeed: AtomicF32,
    /// DSP preamp gain in dB: ReplayGain + manual + automatic (computed outside the callback).
    pub pre_gain_db: AtomicF32,
    pub next_gain_db: AtomicF32,
    pub(super) boundary: AtomicU8,
    pub eq: EqParams,
    /// The UI advances this before publishing settings for a different output.
    pub(crate) output_revision: AtomicU64,

    /// Buffer flush: engine increments `flush_gen`; callback clears the queue and acknowledges with `flush_ack`.
    pub flush_gen: AtomicU64,
    pub flush_ack: AtomicU64,
    /// Frames output since the last flush (for playback position).
    pub frames_played: AtomicU64,
    /// Position in seconds at the last flush, stored as f64 bits.
    pub base_pos: AtomicU64,
    pub out_rate: AtomicU32,
    pub out_channels: AtomicU32,

    pub clip_events: AtomicU64,
    pub underruns: AtomicU64,
    pub limiter_gr_db: AtomicF32,
    pub peak_pre: AtomicF32,
    pub peak_post: AtomicF32,
    /// Post-DSP L/R peaks for the Hi-Fi VU meters.
    pub peak_l: AtomicF32,
    pub peak_r: AtomicF32,
    pub device_error: AtomicBool,
    /// Callback heartbeat (increments on every invocation).
    pub callbacks: AtomicU64,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            paused: AtomicBool::new(true),
            volume: AtomicF32::new(0.8),
            direct: AtomicBool::new(false),
            limiter: AtomicBool::new(true),
            crossfeed: AtomicF32::new(0.0),
            pre_gain_db: AtomicF32::new(0.0),
            next_gain_db: AtomicF32::new(0.0),
            boundary: AtomicU8::new(EMPTY),
            eq: EqParams::default(),
            output_revision: AtomicU64::new(0),
            flush_gen: AtomicU64::new(0),
            flush_ack: AtomicU64::new(0),
            frames_played: AtomicU64::new(0),
            base_pos: AtomicU64::new(0f64.to_bits()),
            out_rate: AtomicU32::new(0),
            out_channels: AtomicU32::new(0),
            clip_events: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            limiter_gr_db: AtomicF32::new(0.0),
            peak_pre: AtomicF32::new(0.0),
            peak_post: AtomicF32::new(0.0),
            peak_l: AtomicF32::new(0.0),
            peak_r: AtomicF32::new(0.0),
            device_error: AtomicBool::new(false),
            callbacks: AtomicU64::new(0),
        }
    }
}

impl Shared {
    pub fn position_secs(&self) -> f64 {
        let base = f64::from_bits(self.base_pos.load(Ordering::Relaxed));
        let rate = self.out_rate.load(Ordering::Relaxed);
        if rate == 0 {
            return base;
        }
        base + self.frames_played.load(Ordering::Relaxed) as f64 / rate as f64
    }
}

pub fn db_to_lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn lin_to_db(x: f32) -> f32 {
    if x <= 1e-9 { -180.0 } else { 20.0 * x.log10() }
}

/// Peak limiter without lookahead: instant attack, exponential release.
pub struct Limiter {
    threshold: f32,
    gain: f32,
    release_coef: f32,
}

impl Limiter {
    pub fn new(sample_rate: u32) -> Self {
        let release_s = 0.08;
        Self {
            threshold: db_to_lin(-0.3),
            gain: 1.0,
            release_coef: (-1.0 / (release_s * sample_rate.max(1) as f32)).exp(),
        }
    }

    /// Returns the minimum gain across the block (for the indicator).
    pub fn process(&mut self, buf: &mut [f32], channels: usize) -> f32 {
        let mut min_gain = 1.0f32;
        for frame in buf.chunks_exact_mut(channels.max(1)) {
            let peak = frame.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            let target = if peak > self.threshold {
                self.threshold / peak
            } else {
                1.0
            };
            if target < self.gain {
                self.gain = target;
            } else {
                self.gain = target + (self.gain - target) * self.release_coef;
            }
            for s in frame.iter_mut() {
                *s *= self.gain;
            }
            min_gain = min_gain.min(self.gain);
        }
        min_gain
    }

    pub fn reset(&mut self) {
        self.gain = 1.0;
    }
}

/// Callback state: everything is preallocated when the stream is created.
pub struct CallbackState {
    pub cons: HeapCons<f32>,
    spare: HeapCons<f32>,
    pub analysis: HeapProd<f32>,
    pub shared: Arc<Shared>,
    pub eq: EqProcessor,
    pub limiter: Limiter,
    pub scratch: Vec<f32>,
    pub mono: Vec<f32>,
    pub channels: usize,
    /// Fixed when the stream is created so setting changes do not affect the already-open output.
    pub(super) bit_perfect: bool,
    pub(super) dop: bool,
    pub(super) output_revision: u64,
    dop_phase: bool,
    seen_flush: u64,
    gain: f32,
    pause_gain: f32,
    pause_step: f32,
    crossfeed_low: [f32; 2],
    crossfeed_alpha: f32,
    crossfeed_mix: f32,
}

pub const SCRATCH_FRAMES: usize = 8192;

impl CallbackState {
    pub fn new(
        cons: HeapCons<f32>,
        spare: HeapCons<f32>,
        analysis: HeapProd<f32>,
        shared: Arc<Shared>,
        channels: usize,
        sample_rate: u32,
    ) -> Self {
        let mut eq = EqProcessor::new(sample_rate);
        eq.configure_now(&shared.eq);
        let seen_flush = shared.flush_gen.load(Ordering::Acquire);
        let paused = shared.paused.load(Ordering::Relaxed);
        Self {
            cons,
            spare,
            analysis,
            eq,
            limiter: Limiter::new(sample_rate),
            scratch: vec![0.0; SCRATCH_FRAMES * channels.max(1)],
            mono: vec![0.0; SCRATCH_FRAMES],
            channels: channels.max(1),
            bit_perfect: false,
            dop: false,
            output_revision: 0,
            dop_phase: false,
            seen_flush,
            gain: shared.volume.load().clamp(0.0, 1.0) * db_to_lin(shared.pre_gain_db.load()),
            pause_gain: if paused { 0.0 } else { 1.0 },
            // ~10 ms fade when pausing or resuming.
            pause_step: 1.0 / (0.010 * sample_rate.max(1) as f32),
            crossfeed_low: [0.0; 2],
            crossfeed_alpha: 1.0 - (-std::f32::consts::TAU * 700.0 / sample_rate.max(1) as f32).exp(),
            crossfeed_mix: 0.0,
            shared,
        }
    }

    /// Fill `out` (interleaved f32). Device format conversion happens outside this function.
    pub fn render(&mut self, out: &mut [f32]) {
        let sh = &*self.shared;
        sh.callbacks.fetch_add(1, Ordering::Relaxed);
        let ch = self.channels;

        let flush_id = sh.flush_gen.load(Ordering::Acquire);
        if flush_id != self.seen_flush {
            let n = self.cons.occupied_len();
            self.cons.skip(n);
            self.spare.skip(self.spare.occupied_len());
            sh.boundary.store(EMPTY, Ordering::Release);
            self.eq.reset();
            self.limiter.reset();
            self.crossfeed_low = [0.0; 2];
            sh.frames_played.store(0, Ordering::Relaxed);
            self.seen_flush = flush_id;
            sh.flush_ack.store(flush_id, Ordering::Release);
        }
        if sh.boundary.load(Ordering::Acquire) == DISCARD {
            self.spare.skip(self.spare.occupied_len());
            sh.boundary.store(EMPTY, Ordering::Release);
        }

        let superseded = self.output_revision != sh.output_revision.load(Ordering::SeqCst);
        let paused = sh.paused.load(Ordering::Relaxed);
        if self.dop {
            self.render_dop(out, paused || superseded);
            return;
        }
        if superseded || (paused && (self.bit_perfect || self.pause_gain <= 0.0)) {
            out.fill(0.0);
            return;
        }

        let direct = self.bit_perfect || sh.direct.load(Ordering::Relaxed);
        let mut offset = 0;
        while offset < out.len() {
            let mut len = (out.len() - offset).min(self.scratch.len());
            if !paused && sh.boundary.load(Ordering::Acquire) == READY {
                let remaining = self.cons.occupied_len();
                if remaining > 0 {
                    // Process DSP up to the boundary even when it falls inside a device block.
                    len = len.min(remaining);
                } else if sh
                    .boundary
                    .compare_exchange(READY, SWITCHING, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    std::mem::swap(&mut self.cons, &mut self.spare);
                    sh.base_pos.store(0, Ordering::Relaxed);
                    sh.frames_played.store(0, Ordering::Relaxed);
                    sh.pre_gain_db.store(sh.next_gain_db.load());
                    sh.boundary.store(SWITCHED, Ordering::Release);
                }
            }
            let len = len - len % ch;
            if len == 0 {
                out[offset..].fill(0.0);
                break;
            }
            let block = &mut self.scratch[..len];
            let got = self.cons.pop_slice(block);
            if got < len {
                block[got..].fill(0.0);
                if !paused {
                    sh.underruns.fetch_add(1, Ordering::Relaxed);
                }
            }
            let frames_got = got / ch;
            sh.frames_played.fetch_add(frames_got as u64, Ordering::Relaxed);

            // Pre-DSP meter.
            let pre = block.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            sh.peak_pre.fetch_max(pre);

            if !direct {
                // Smooth preamp gain and volume changes to avoid clicks.
                let target_gain = sh.volume.load().clamp(0.0, 1.0) * db_to_lin(sh.pre_gain_db.load());
                let step = (target_gain - self.gain) / (len / ch).max(1) as f32;
                for frame in block.chunks_exact_mut(ch) {
                    self.gain += step;
                    for s in frame.iter_mut() {
                        *s *= self.gain;
                    }
                }
                self.gain = target_gain;
                self.eq.process(block, ch, &sh.eq);
                if ch == 2 {
                    let mix = sh.crossfeed.load();
                    if mix > 0.0 || self.crossfeed_mix > 0.0 {
                        let step = (mix - self.crossfeed_mix) / (block.len() / 2).max(1) as f32;
                        for frame in block.as_chunks_mut::<2>().0 {
                            self.crossfeed_mix += step;
                            for (low, &sample) in self.crossfeed_low.iter_mut().zip(frame.iter()) {
                                *low += self.crossfeed_alpha * (sample - *low);
                            }
                            let side = (self.crossfeed_low[0] - self.crossfeed_low[1]) * self.crossfeed_mix;
                            frame[0] -= side;
                            frame[1] += side;
                        }
                        self.crossfeed_mix = mix;
                        if mix == 0.0 {
                            self.crossfeed_low = [0.0; 2];
                        }
                    }
                }
                if sh.limiter.load(Ordering::Relaxed) {
                    let g = self.limiter.process(block, ch);
                    sh.limiter_gr_db.store((-lin_to_db(g)).max(0.0));
                } else {
                    sh.limiter_gr_db.store(0.0);
                }
            }

            // Pause: fade out or in.
            if !self.bit_perfect && (paused || self.pause_gain < 1.0) {
                for frame in block.chunks_exact_mut(ch) {
                    if paused {
                        self.pause_gain = (self.pause_gain - self.pause_step).max(0.0);
                    } else {
                        self.pause_gain = (self.pause_gain + self.pause_step).min(1.0);
                    }
                    for s in frame.iter_mut() {
                        *s *= self.pause_gain;
                    }
                }
            }

            let mut post = 0.0f32;
            let mut clipped = false;
            for s in block.iter_mut() {
                let a = s.abs();
                post = post.max(a);
                if !self.bit_perfect && a > 1.0 {
                    clipped = true;
                    *s = s.clamp(-1.0, 1.0);
                }
            }
            sh.peak_post.fetch_max(post);
            let (mut pl, mut pr) = (0.0f32, 0.0f32);
            for frame in block.chunks_exact(ch) {
                pl = pl.max(frame[0].abs());
                pr = pr.max(frame[if ch > 1 { 1 } else { 0 }].abs());
            }
            sh.peak_l.fetch_max(pl);
            sh.peak_r.fetch_max(pr);
            if clipped {
                sh.clip_events.fetch_add(1, Ordering::Relaxed);
            }

            // Nonblocking mono copy for the analyzer; discard excess samples.
            let frames = len / ch;
            let mono = &mut self.mono[..frames];
            for (m, frame) in mono.iter_mut().zip(block.chunks_exact(ch)) {
                *m = frame.iter().sum::<f32>() / ch as f32;
            }
            let _ = self.analysis.push_slice(mono);

            out[offset..offset + len].copy_from_slice(block);
            offset += len;
        }
        // A switch can arrive halfway through a callback, after the initial check.
        if self.output_revision != sh.output_revision.load(Ordering::SeqCst) {
            out.fill(0.0);
        }
    }

    fn render_dop(&mut self, out: &mut [f32], paused: bool) {
        let channels = self.channels;
        let frames = out.len() / channels;
        let queued_frames = if paused {
            0
        } else {
            (self.cons.occupied_len() / channels).min(frames)
        };
        let got = self.cons.pop_slice(&mut out[..queued_frames * channels]);
        out[got..].fill(f32::from(DOP_SILENCE));
        // Markers belong to the carrier, so a pause, flush, or underrun cannot reset their phase.
        for frame in out.chunks_mut(channels) {
            for sample in frame {
                *sample = dop_sample(*sample as u16, self.dop_phase);
            }
            self.dop_phase = !self.dop_phase;
        }
        self.shared
            .frames_played
            .fetch_add((got / channels) as u64, Ordering::Relaxed);
        if !paused && got < out.len() {
            self.shared.underruns.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ringbuf::HeapRb;
    use ringbuf::traits::Split;

    fn setup(ch: usize) -> (HeapProd<f32>, CallbackState, HeapCons<f32>, Arc<Shared>) {
        let (prod, cons) = HeapRb::<f32>::new(1 << 16).split();
        let (aprod, acons) = HeapRb::<f32>::new(1 << 14).split();
        let shared = Arc::new(Shared::default());
        shared.paused.store(false, Ordering::Relaxed);
        shared.volume.store(1.0);
        let (_, spare) = HeapRb::<f32>::new(1 << 16).split();
        let cb = CallbackState::new(cons, spare, aprod, shared.clone(), ch, 48_000);
        (prod, cb, acons, shared)
    }

    #[test]
    fn gapless_splits_inside_callback_without_silence_or_overlap() {
        let (mut current, mut cb, _, sh) = setup(2);
        sh.direct.store(true, Ordering::Relaxed);
        let (mut next, spare) = HeapRb::<f32>::new(64).split();
        cb.spare = spare;
        current.push_slice(&[0.1, 0.2, 0.3, 0.4, 0.5, 0.6]);
        next.push_slice(&[-0.1, -0.2, -0.3, -0.4, -0.5, -0.6]);
        sh.base_pos.store(12.0f64.to_bits(), Ordering::Relaxed);
        sh.boundary.store(READY, Ordering::Release);
        let mut out = [0.0; 10];
        cb.render(&mut out);
        assert_eq!(out, [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, -0.1, -0.2, -0.3, -0.4]);
        assert_eq!(sh.boundary.load(Ordering::Acquire), SWITCHED);
        assert_eq!(sh.frames_played.load(Ordering::Relaxed), 2);
        assert_eq!(sh.base_pos.load(Ordering::Relaxed), 0);
        assert_eq!(sh.underruns.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn crossfeed_blends_low_frequencies_only_in_dsp_mode() {
        let (mut prod, mut cb, _, sh) = setup(2);
        sh.crossfeed.store(0.32);
        let input = [0.5, 0.0].repeat(512);
        let mut output = vec![0.0; input.len()];
        prod.push_slice(&input);
        cb.render(&mut output);
        assert!(output[output.len() - 1] > 0.1);
        sh.direct.store(true, Ordering::Relaxed);
        prod.push_slice(&input);
        cb.render(&mut output);
        assert_eq!(output, input);
    }

    #[test]
    fn superseded_output_does_not_play_with_the_new_profile() {
        let (mut prod, mut cb, _, sh) = setup(2);
        sh.output_revision.store(1, Ordering::SeqCst);
        sh.volume.store(0.7);
        let input = [0.25; 4];
        prod.push_slice(&input);
        let mut out = [1.0; 4];
        cb.render(&mut out);
        assert_eq!(out, [0.0; 4]);
        assert_eq!(sh.frames_played.load(Ordering::Relaxed), 0);
        assert_eq!(cb.cons.occupied_len(), input.len());
        cb.output_revision = 1;
        cb.render(&mut out);
        assert!(out.iter().all(|sample| *sample > 0.0));
    }

    #[test]
    fn dop_sends_alternating_silence_on_pause_and_underrun() {
        let (mut prod, mut cb, analysis, sh) = setup(2);
        cb.dop = true;
        sh.paused.store(true, Ordering::Relaxed);
        prod.push_slice(&[0x1234 as f32, 0x5678 as f32]);
        let mut pause = [0.0; 2];
        cb.render(&mut pause);
        assert_eq!(pause, [dop_sample(DOP_SILENCE, false); 2]);
        assert_eq!(sh.frames_played.load(Ordering::Relaxed), 0);
        sh.paused.store(false, Ordering::Relaxed);
        let mut resumed = [0.0; 4];
        cb.render(&mut resumed);
        assert_eq!(&resumed[..2], &[dop_sample(0x1234, true), dop_sample(0x5678, true)]);
        assert_eq!(&resumed[2..], &[dop_sample(DOP_SILENCE, false); 2]);
        assert_eq!(sh.frames_played.load(Ordering::Relaxed), 1);
        assert_eq!(sh.underruns.load(Ordering::Relaxed), 1);
        assert_eq!(analysis.occupied_len(), 0);
    }

    #[test]
    fn direct_mode_is_bit_transparent() {
        let (mut prod, mut cb, _a, sh) = setup(2);
        sh.direct.store(true, Ordering::Relaxed);
        sh.volume.store(0.1);
        sh.pre_gain_db.store(-6.0);
        let mut g = [0.0; 10];
        g[5] = 12.0;
        sh.eq.set(true, &g);
        let input: Vec<f32> = (0..2048).map(|i| ((i as f32) * 0.01).sin() * 0.9).collect();
        prod.push_slice(&input);
        let mut out = vec![0.0; 2048];
        cb.render(&mut out);
        assert_eq!(out, input);
    }

    #[test]
    fn clipping_is_detected_and_limiter_prevents_it() {
        let (mut prod, mut cb, _a, sh) = setup(1);
        sh.limiter.store(false, Ordering::Relaxed);
        sh.pre_gain_db.store(6.0);
        let input = vec![0.9f32; 4096];
        prod.push_slice(&input);
        let mut out = vec![0.0; 4096];
        cb.render(&mut out);
        assert!(sh.clip_events.load(Ordering::Relaxed) > 0);
        assert!(out.iter().all(|s| s.abs() <= 1.0));

        sh.clip_events.store(0, Ordering::Relaxed);
        sh.limiter.store(true, Ordering::Relaxed);
        prod.push_slice(&input);
        cb.render(&mut out);
        assert_eq!(sh.clip_events.load(Ordering::Relaxed), 0);
        assert!(sh.limiter_gr_db.load() > 0.0);
    }

    #[test]
    fn flush_drops_old_pcm_and_acks() {
        let (mut prod, mut cb, _a, sh) = setup(1);
        sh.direct.store(true, Ordering::Relaxed);
        prod.push_slice(&[0.5f32; 1000]);
        sh.flush_gen.fetch_add(1, Ordering::Release);
        let mut out = vec![1.0; 256];
        cb.render(&mut out);
        assert!(out.iter().all(|s| *s == 0.0));
        assert_eq!(sh.flush_ack.load(Ordering::Acquire), 1);
        assert_eq!(cb.cons.occupied_len(), 0);
    }

    #[test]
    fn pause_outputs_silence_without_consuming() {
        let (mut prod, mut cb, _a, sh) = setup(1);
        sh.paused.store(true, Ordering::Relaxed);
        prod.push_slice(&[0.5f32; 4096]);
        let mut out = vec![0.0; 1024];
        cb.render(&mut out); // fade out
        cb.render(&mut out);
        assert!(out.iter().all(|s| *s == 0.0));
        let left = cb.cons.occupied_len();
        cb.render(&mut out);
        assert_eq!(cb.cons.occupied_len(), left);
    }

    #[test]
    fn analysis_copy_is_produced() {
        let (mut prod, mut cb, acons, _sh) = setup(2);
        prod.push_slice(&[0.25f32; 2048]);
        let mut out = vec![0.0; 2048];
        cb.render(&mut out);
        assert_eq!(acons.occupied_len(), 1024);
    }
}
