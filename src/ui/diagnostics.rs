//! Measurements run in the UI. The audio thread only provides an observer
//! when opening the device and switching the active ring buffer.
use std::time::{Duration, Instant};

use ringbuf::traits::Observer;

use crate::audio::PlaybackBuffer;
use crate::audio::output::OutputInfo;

#[derive(Default, Clone, Copy)]
pub struct Sample {
    pub cpu: Option<f64>,
    pub fps: f64,
    pub frame_ms: f64,
}

pub struct Diagnostics {
    pub buffer: Option<PlaybackBuffer>,
    pub current: Option<Sample>,
    pub previous: Option<Sample>,
    start: Instant,
    refresh: Instant,
    cpu_start: Option<f64>,
    frames: u32,
    work: Duration,
}

impl Default for Diagnostics {
    fn default() -> Self {
        Self {
            buffer: None,
            current: None,
            previous: None,
            start: Instant::now(),
            refresh: Instant::now(),
            cpu_start: process_time(),
            frames: 0,
            work: Duration::ZERO,
        }
    }
}

impl Diagnostics {
    pub fn frame(&mut self, elapsed: Duration) {
        self.frames += 1;
        self.work += elapsed;
    }

    pub fn open(&mut self) {
        // Preserve main screen load measurements before switching to infrequent redraws.
        if self.start.elapsed() >= Duration::from_millis(250) || self.current.is_none() {
            self.sample();
        } else {
            self.reset(process_time());
        }
        self.previous = self.current.take();
    }

    pub fn tick(&mut self, visible: bool) -> bool {
        if self.start.elapsed() >= Duration::from_secs(1) {
            self.sample();
        }
        if visible && self.refresh.elapsed() >= Duration::from_millis(250) {
            self.refresh = Instant::now();
            return true;
        }
        false
    }

    fn reset(&mut self, cpu: Option<f64>) {
        self.start = Instant::now();
        self.cpu_start = cpu;
        self.frames = 0;
        self.work = Duration::ZERO;
    }

    fn sample(&mut self) {
        let cpu = process_time();
        let dt = self.start.elapsed().as_secs_f64().max(1e-6);
        self.current = Some(Sample {
            cpu: cpu
                .zip(self.cpu_start)
                .map(|(end, start)| (end - start).max(0.0) * 100.0 / dt),
            fps: self.frames as f64 / dt,
            frame_ms: self.work.as_secs_f64() * 1000.0 / self.frames.max(1) as f64,
        });
        self.reset(cpu);
    }

    /// Buffered PCM and total capacity in milliseconds at the output sample rate.
    pub fn buffer_ms(&self, out: &OutputInfo) -> Option<(f64, f64)> {
        let ring = self.buffer.as_ref()?;
        let cap = ring.capacity().get();
        let rate = out.sample_rate as f64 * out.channels as f64;
        if rate == 0.0 {
            return None;
        }
        let ms = 1000.0 / rate;
        Some((ring.occupied_len().min(cap) as f64 * ms, cap as f64 * ms))
    }
}

// Total CPU time across all process threads; 100% equals one logical core.
#[cfg(windows)]
fn process_time() -> Option<f64> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: current-process pseudohandle and four independent output fields.
    unsafe {
        GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user).ok()?;
    }
    let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    Some((ticks(kernel) + ticks(user)) as f64 / 10_000_000.0)
}

#[cfg(unix)]
fn process_time() -> Option<f64> {
    let mut usage = std::mem::MaybeUninit::uninit();
    // SAFETY: read rusage only after the system successfully fills the structure.
    let usage = unsafe {
        if libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) != 0 {
            return None;
        }
        usage.assume_init()
    };
    let secs = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    Some(secs(usage.ru_utime) + secs(usage.ru_stime))
}

#[cfg(not(any(windows, unix)))]
fn process_time() -> Option<f64> {
    None
}
