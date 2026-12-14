//! Аудиодвижок: отдельный поток декодирования, ресемплинга и управления устройством.
//!
//! Поток интерфейса общается с движком командами (`Command`) и получает события
//! (`EngineEvent`). DSP выполняется в callback устройства (`dsp::CallbackState`),
//! поэтому изменения EQ и громкости слышны сразу, а не после опустошения очереди.

pub mod autoeq;
pub mod decoder;
pub mod dsd;
pub mod dsp;
pub mod eq;
#[cfg(windows)]
mod exclusive;
#[cfg(target_os = "macos")]
mod hog;
pub mod output;
mod preload;

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use audioadapter_buffers::direct::InterleavedSlice;
use ringbuf::traits::{Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use rubato::{Fft, FixedSync, Resampler};

use decoder::{Decoder, SourceInfo};
use dsp::{CallbackState, Shared};
use output::{Access, OutputInfo};
use preload::{Preloader, Target};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayState {
    #[default]
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug)]
pub enum Command {
    Load {
        path: PathBuf,
        start_secs: f64,
        paused: bool,
    },
    Prepare(Option<PathBuf>),
    Pause,
    Resume,
    TogglePause,
    Seek(f64),
    SeekBy(f64),
    Stop,
    /// Сменить устройство (`None` — по умолчанию). Текущий трек продолжается с той же позиции.
    SetDevice(Option<String>),
    SetExclusive(bool),
    #[cfg(windows)]
    SetDop(bool),
    #[cfg(windows)]
    SetBitPerfect(bool),
    Shutdown,
}

pub type PlaybackBuffer = ringbuf::wrap::Obs<Arc<HeapRb<f32>>>;

pub enum EngineEvent {
    /// Только наблюдение: UI не забирает звук и не меняет работу callback.
    PlaybackBuffer(Option<PlaybackBuffer>),
    Started(PathBuf),
    Advanced {
        from: PathBuf,
        path: PathBuf,
    },
    Ended(PathBuf),
    Error {
        path: Option<PathBuf>,
        message: String,
    },
    /// Новый поток устройства: отдаём потребителя копии для анализатора.
    AnalysisRing(HeapCons<f32>),
    Notice(String),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Status {
    pub state: PlayState,
    pub path: Option<PathBuf>,
    pub source: Option<SourceInfo>,
    pub output: Option<OutputInfo>,
    pub duration: Option<f64>,
}

pub struct EngineHandle {
    pub tx: Sender<Command>,
    pub events: Receiver<EngineEvent>,
    pub shared: Arc<Shared>,
    pub status: Arc<Mutex<Status>>,
    thread: Option<JoinHandle<()>>,
}

impl EngineHandle {
    pub fn spawn(shared: Arc<Shared>, device: Option<String>) -> Self {
        let (tx, rx) = mpsc::channel();
        let (etx, erx) = mpsc::channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let st = status.clone();
        let sh = shared.clone();
        let thread = std::thread::Builder::new()
            .name("xx-audio-engine".into())
            .spawn(move || Engine::new(sh, st, etx, device).run(rx))
            .expect("не удалось создать поток движка");
        Self {
            tx,
            events: erx,
            shared,
            status,
            thread: Some(thread),
        }
    }

    pub fn send(&self, c: Command) {
        let _ = self.tx.send(c);
    }

    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn position(&self) -> f64 {
        self.shared.position_secs()
    }
}

impl Drop for EngineHandle {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Output {
    _stream: output::Sink,
    prod: HeapProd<f32>,
    spare: HeapProd<f32>,
    rate: u32,
    fixed_rate: bool,
    channels: usize,
    info: OutputInfo,
}

struct Resamp {
    r: Fft<f32>,
    ch: usize,
    input: Vec<f32>,
    out_buf: Vec<f32>,
    from: u32,
    to: u32,
    delay: usize,
    received: u64,
    emitted: u64,
}

impl Resamp {
    fn new(from: u32, to: u32, ch: usize) -> Result<Self> {
        let r = Fft::<f32>::new(from as usize, to as usize, 1024, ch, FixedSync::Input)
            .map_err(|e| anyhow!("ресемплер: {e}"))?;
        let out_max = r.output_frames_max();
        Ok(Self {
            from,
            to,
            delay: r.output_delay(),
            received: 0,
            emitted: 0,
            r,
            ch,
            input: Vec::with_capacity(8192),
            out_buf: vec![0.0; out_max * ch],
        })
    }

    fn process(&mut self, data: &[f32], out: &mut Vec<f32>, finish: bool) -> Result<()> {
        self.input.extend_from_slice(data);
        let ch = self.ch;
        self.received += (data.len() / ch) as u64;
        let total = (self.received * self.to as u64 + self.from as u64 / 2) / self.from as u64;
        loop {
            let need = self.r.input_frames_next();
            if self.input.len() < need * ch {
                if !finish || self.emitted >= total {
                    break;
                }
                // Вывести хвост фильтра, не добавляя тишину последнего FFT-блока.
                self.input.resize(need * ch, 0.0);
            }
            let inp = InterleavedSlice::new(&self.input[..need * ch], ch, need).map_err(|e| anyhow!("{e:?}"))?;
            let out_frames = self.out_buf.len() / ch;
            let mut outp =
                InterleavedSlice::new_mut(&mut self.out_buf[..], ch, out_frames).map_err(|e| anyhow!("{e:?}"))?;
            let (nin, nout) = self
                .r
                .process_into_buffer(&inp, &mut outp, None)
                .map_err(|e| anyhow!("ресемплинг: {e}"))?;
            let skip = self.delay.min(nout);
            self.delay -= skip;
            let take = (nout - skip).min(total.saturating_sub(self.emitted) as usize);
            out.extend_from_slice(&self.out_buf[skip * ch..(skip + take) * ch]);
            self.emitted += take as u64;
            self.input.drain(..nin * ch);
        }
        Ok(())
    }

    fn reset(&mut self) {
        self.r.reset();
        self.delay = self.r.output_delay();
        self.received = 0;
        self.emitted = 0;
        self.input.clear();
    }
}

/// Отобразить каналы исходника в каналы устройства.
pub fn map_channels(src: &[f32], src_ch: usize, dst_ch: usize, out: &mut Vec<f32>) {
    let frames = src.len() / src_ch.max(1);
    out.reserve(frames * dst_ch);
    if src_ch == dst_ch {
        out.extend_from_slice(src);
        return;
    }
    for f in src.chunks_exact(src_ch) {
        if src_ch == 1 {
            for _ in 0..dst_ch {
                out.push(f[0]);
            }
        } else if dst_ch == 1 {
            out.push(f.iter().sum::<f32>() / src_ch as f32);
        } else {
            let take = src_ch.min(dst_ch);
            out.extend_from_slice(&f[..take]);
            out.extend(std::iter::repeat_n(0.0, dst_ch - take));
        }
    }
}

struct Engine {
    shared: Arc<Shared>,
    status: Arc<Mutex<Status>>,
    events: Sender<EngineEvent>,
    device_pref: Option<String>,
    exclusive: bool,
    bit_perfect: bool,
    dop_enabled: bool,
    dop_active: bool,
    underruns_at_start: u64,
    drain_until: Option<u64>,
    release_at: Option<Instant>,
    out: Option<Output>,
    dec: Option<Decoder>,
    preload: Preloader,
    staged_samples: usize,
    path: Option<PathBuf>,
    resamp: Option<Resamp>,
    pending: Vec<f32>,
    pending_off: usize,
    mapped: Vec<f32>,
    draining: bool,
    ended_sent: bool,
    last_device_try: Option<Instant>,
    device_lost: bool,
}

impl Engine {
    fn new(
        shared: Arc<Shared>,
        status: Arc<Mutex<Status>>,
        events: Sender<EngineEvent>,
        device: Option<String>,
    ) -> Self {
        Self {
            shared,
            status,
            events,
            device_pref: device,
            exclusive: false,
            bit_perfect: false,
            dop_enabled: false,
            dop_active: false,
            underruns_at_start: 0,
            drain_until: None,
            release_at: None,
            out: None,
            dec: None,
            preload: Preloader::new(),
            staged_samples: 0,
            path: None,
            resamp: None,
            pending: Vec::with_capacity(1 << 16),
            pending_off: 0,
            mapped: Vec::with_capacity(1 << 16),
            draining: false,
            ended_sent: false,
            last_device_try: None,
            device_lost: false,
        }
    }

    fn emit(&self, e: EngineEvent) {
        let _ = self.events.send(e);
    }

    fn set_status<F: FnOnce(&mut Status)>(&self, f: F) {
        if let Ok(mut s) = self.status.lock() {
            f(&mut s);
        }
    }

    fn run(mut self, rx: Receiver<Command>) {
        loop {
            // Команды будят recv_timeout сразу. На паузе достаточно проверять устройство.
            let timeout = if self.dec.is_none() || self.shared.paused.load(Ordering::Relaxed) {
                Duration::from_millis(250)
            } else if self.draining && self.preload.path.is_none() {
                Duration::from_millis(30)
            } else {
                Duration::from_millis(4)
            };
            match rx.recv_timeout(timeout) {
                Ok(Command::Shutdown) => break,
                Ok(c) => self.handle(c),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            while let Ok(c) = rx.try_recv() {
                if matches!(c, Command::Shutdown) {
                    return;
                }
                self.handle(c);
            }
            self.commit_boundary();
            self.check_device();
            if self.release_at.is_some_and(|at| Instant::now() >= at) {
                self.close_output();
            }
            if let Err(e) = self.fill() {
                self.emit(EngineEvent::Error {
                    path: self.path.clone(),
                    message: format!("{e:#}"),
                });
                self.stop();
                continue;
            }
            self.stage_next();
        }
    }

    fn handle(&mut self, c: Command) {
        self.commit_boundary();
        match c {
            Command::Prepare(next) => self.prepare(next),
            Command::Load {
                path,
                start_secs,
                paused,
            } => {
                if let Err(e) = self.load(&path, start_secs, paused) {
                    self.stop();
                    self.emit(EngineEvent::Error {
                        path: Some(path),
                        message: format!("{e:#}"),
                    });
                }
            }
            Command::Pause => self.set_paused(true),
            Command::Resume => {
                if self.dec.is_some() {
                    self.set_paused(false)
                }
            }
            Command::TogglePause => {
                if self.dec.is_some() {
                    let p = self.shared.paused.load(Ordering::Relaxed);
                    self.set_paused(!p);
                }
            }
            Command::Seek(s) => self.seek(s),
            Command::SeekBy(d) => {
                let pos = self.shared.position_secs();
                self.seek(pos + d);
            }
            Command::Stop => self.stop(),
            Command::SetDevice(dev) => {
                self.device_pref = dev;
                self.reopen_keep_position();
            }
            Command::SetExclusive(enabled) => {
                if self.exclusive != enabled {
                    self.exclusive = enabled;
                    if !self.bit_perfect {
                        self.reopen_keep_position();
                    }
                }
            }
            #[cfg(windows)]
            Command::SetDop(enabled) => {
                if self.dop_enabled != enabled {
                    self.dop_enabled = enabled;
                    if self.dec.as_ref().is_some_and(|d| d.info.dsd_rate.is_some()) {
                        self.reopen(true);
                    }
                }
            }
            #[cfg(windows)]
            Command::SetBitPerfect(enabled) => {
                if self.bit_perfect != enabled {
                    self.bit_perfect = enabled;
                    // При включении не переходим на полную громкость посреди трека.
                    self.reopen(enabled || self.shared.paused.load(Ordering::Relaxed));
                }
            }
            Command::Shutdown => {}
        }
    }

    fn use_exclusive(&self) -> bool {
        self.exclusive || self.exact_output()
    }

    fn exact_output(&self) -> bool {
        self.bit_perfect || self.dop_active
    }

    fn set_paused(&mut self, p: bool) {
        if !p && self.out.is_none() {
            self.reopen(false);
            return;
        }
        // Даём callback завершить плавное затухание, затем освобождаем устройство.
        self.release_at =
            (p && self.use_exclusive() && self.out.as_ref().is_some_and(|o| o.info.access == Access::Exclusive))
                .then(|| Instant::now() + Duration::from_millis(100));
        self.shared.paused.store(p, Ordering::Relaxed);
        self.set_status(|s| {
            if s.state != PlayState::Stopped {
                s.state = if p { PlayState::Paused } else { PlayState::Playing };
            }
        });
    }

    fn stop(&mut self) {
        self.shared.paused.store(true, Ordering::Relaxed);
        if self.use_exclusive() {
            self.close_output();
        } else {
            self.cancel_boundary();
            self.preload.clear();
        }
        self.flush(0.0);
        self.dec = None;
        self.path = None;
        self.resamp = None;
        self.draining = false;
        self.set_status(|s| {
            s.state = PlayState::Stopped;
            s.path = None;
            s.source = None;
            s.duration = None;
        });
    }

    /// Сбросить старый PCM: очередь, хвост ресемплера, ожидающие данные.
    fn flush(&mut self, base_pos: f64) {
        self.drain_until = None;
        self.pending.clear();
        self.pending_off = 0;
        if let Some(r) = &mut self.resamp {
            r.reset();
        }
        self.shared.base_pos.store(base_pos.to_bits(), Ordering::Relaxed);
        self.shared.frames_played.store(0, Ordering::Relaxed);
        let flush_id = self.shared.flush_gen.fetch_add(1, Ordering::AcqRel) + 1;
        if self.out.is_some() {
            // Ждём, пока callback подтвердит сброс, иначе новые данные могут быть выброшены.
            let t0 = Instant::now();
            while self.shared.flush_ack.load(Ordering::Acquire) < flush_id && t0.elapsed() < Duration::from_millis(250)
            {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.shared.frames_played.store(0, Ordering::Relaxed);
        self.underruns_at_start = self.shared.underruns.load(Ordering::Acquire);
    }

    fn close_output(&mut self) {
        self.cancel_boundary();
        self.preload.clear();
        self.release_at = None;
        self.out = None;
        self.emit(EngineEvent::PlaybackBuffer(None));
        self.set_status(|s| s.output = None);
        self.shared.boundary.store(dsp::EMPTY, Ordering::Release);
        self.shared.device_error.store(false, Ordering::Release);
    }

    fn open_output(&mut self, want_rate: u32, want_ch: usize, exact: Option<u32>) -> Result<()> {
        self.close_output();
        let backend = output::backend_for(self.device_pref.as_deref());
        let exact_output = self.exact_output();
        if exact_output {
            anyhow::ensure!(
                cfg!(windows) && backend == output::Backend::Cpal && exact.is_some(),
                "Bit-perfect / DoP requires a WASAPI Exclusive device"
            );
        }
        if backend == output::Backend::NoDevice {
            return Err(anyhow!("нет устройства вывода"));
        }
        let (device, rate, channels, fixed_rate, fmt) = if backend == output::Backend::Null {
            (None, want_rate, want_ch.clamp(1, 8), false, "F32".to_string())
        } else if let output::Backend::NullFixed(r) = backend {
            (None, r, 2, true, "F32".to_string())
        } else {
            let (device, fell_back) = output::find_device(self.device_pref.as_deref())?;
            #[cfg(windows)]
            anyhow::ensure!(
                !exact_output || !output::is_asio(&device),
                "Bit-perfect / DoP requires a WASAPI device"
            );
            #[cfg(target_os = "linux")]
            if self.use_exclusive() {
                anyhow::ensure!(
                    output::is_direct_alsa(&device),
                    "ALSA Exclusive requires a direct hardware (hw:) output device"
                );
            }
            if fell_back {
                anyhow::ensure!(!exact_output, "Bit-perfect / DoP: selected device is unavailable");
                self.emit(EngineEvent::Notice(
                    "Выбранное устройство недоступно — используется устройство по умолчанию".into(),
                ));
            }
            #[cfg(windows)]
            if self.use_exclusive() && !fell_back && !output::is_asio(&device) {
                use cpal::traits::DeviceTrait;
                let channels = if exact_output { want_ch } else { want_ch.clamp(2, 8) };
                let dop = self.dop_active;
                let result = self.start_output(want_rate, channels, false, |mut state| {
                    state.dop = dop;
                    let id = device.id()?.id().to_owned();
                    let (stream, format) = exclusive::Stream::start(id, want_rate, state, exact)?;
                    let (_, valid, _, label) = format.spec();
                    let info = OutputInfo {
                        access: Access::Exclusive,
                        exact_bits: exact.map(|_| valid as u32),
                        device_name: output::device_name(&device),
                        sample_rate: want_rate,
                        sample_format: if dop { format!("DoP {label}") } else { label.into() },
                        channels,
                        resampled_from: None,
                    };
                    Ok((output::Sink::Exclusive(stream), info))
                });
                match result {
                    Ok(()) => return Ok(()),
                    Err(e) if exact_output => return Err(e.context("Bit-perfect / DoP: WASAPI Exclusive")),
                    Err(e) => self.emit(EngineEvent::Notice(format!("WASAPI Exclusive → Shared: {e:#}"))),
                }
            }
            let (cfg, fixed_rate) = output::choose_config(&device, want_rate, want_ch)?;
            let (r, c, f) = (
                cfg.sample_rate(),
                cfg.channels() as usize,
                format!("{}", cfg.sample_format()).to_uppercase(),
            );
            (Some((device, cfg)), r, c, fixed_rate, f)
        };
        let shared = self.shared.clone();
        #[cfg(target_os = "macos")]
        let exclusive = self.use_exclusive();
        self.start_output(rate, channels, fixed_rate, |state| {
            let (stream, device_name, access) = match &device {
                Some((d, cfg)) => {
                    #[cfg(target_os = "macos")]
                    let hog = exclusive.then(|| hog::HogMode::take(d)).transpose()?;
                    let stream = output::build_stream(d, cfg, state, shared)?;
                    #[cfg(target_os = "macos")]
                    let (stream, access) = match hog {
                        Some(hog) => (output::Sink::CoreAudioExclusive(stream, hog), Access::Exclusive),
                        None => (output::Sink::Cpal(stream), Access::Shared),
                    };
                    #[cfg(not(target_os = "macos"))]
                    let stream = output::Sink::Cpal(stream);
                    #[cfg(windows)]
                    let access = match output::is_asio(d) {
                        #[cfg(feature = "asio")]
                        true => Access::Asio,
                        _ => Access::Shared,
                    };
                    #[cfg(target_os = "linux")]
                    let access = if output::is_direct_alsa(d) {
                        Access::Exclusive
                    } else {
                        Access::Shared
                    };
                    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
                    let access = Access::Shared;
                    (stream, output::device_name(d), access)
                }
                None => (
                    output::Sink::Null(output::NullStream::start(state, rate, channels)),
                    "Виртуальный вывод (без звука)".to_string(),
                    Access::Other,
                ),
            };
            let info = OutputInfo {
                exact_bits: None,
                access,
                device_name,
                sample_rate: rate,
                sample_format: fmt,
                channels,
                resampled_from: (rate != want_rate).then_some(want_rate),
            };
            Ok((stream, info))
        })
    }

    fn start_output(
        &mut self,
        rate: u32,
        channels: usize,
        fixed_rate: bool,
        start: impl FnOnce(CallbackState) -> Result<(output::Sink, OutputInfo)>,
    ) -> Result<()> {
        // ~0.75 с буфера.
        let cap = (rate as usize * 3 / 4).max((1 << 14) / channels) * channels;
        let (prod, cons) = HeapRb::<f32>::new(cap).split();
        let (spare, spare_cons) = HeapRb::<f32>::new(cap).split();
        let (aprod, acons) = HeapRb::<f32>::new(1 << 15).split();
        self.shared.out_rate.store(rate, Ordering::Relaxed);
        self.shared.out_channels.store(channels as u32, Ordering::Relaxed);
        self.shared.device_error.store(false, Ordering::Relaxed);
        let state = CallbackState::new(cons, spare_cons, aprod, self.shared.clone(), channels, rate);
        let (stream, info) = start(state)?;
        self.emit(EngineEvent::AnalysisRing(acons));
        self.emit(EngineEvent::PlaybackBuffer(Some(prod.observe())));
        self.set_status(|s| s.output = Some(info.clone()));
        self.out = Some(Output {
            _stream: stream,
            prod,
            spare,
            rate,
            fixed_rate,
            channels,
            info,
        });
        Ok(())
    }

    fn load(&mut self, path: &Path, start: f64, paused: bool) -> Result<()> {
        self.open_track(path, start, paused)?;
        self.emit(EngineEvent::Started(path.to_path_buf()));
        Ok(())
    }

    fn open_track(&mut self, path: &Path, start: f64, paused: bool) -> Result<()> {
        self.release_at = None;
        self.cancel_boundary();
        self.shared.paused.store(true, Ordering::Relaxed);
        self.preload.poll();
        let want_dop = self.dop_enabled && dsd::is_dsd(crate::library::cue::source(path));
        let dop_changed = self.dop_active != want_dop;
        self.dop_active = want_dop;
        let prepared = self
            .preload
            .ready
            .take()
            .filter(|next| !want_dop && !dop_changed && next.path == path && start == 0.0);
        self.preload.clear();
        let (mut dec, head, compatible, converter) = match prepared {
            Some(next) => (next.decoder, next.samples, next.compatible, next.resamp),
            None => (Decoder::open(path)?, Vec::new(), false, None),
        };
        let src_rate = dec.info.sample_rate;
        let src_ch = dec.info.channels;
        // Восстановление сессии на паузе не должно захватывать звуковую карту.
        if paused
            && (self.exact_output()
                || (self.exclusive && output::backend_for(self.device_pref.as_deref()) == output::Backend::Cpal))
        {
            self.close_output();
            self.resamp = None;
            self.flush(start);
            self.set_track(path, dec, true);
            return Ok(());
        }
        let exact = if want_dop {
            Some(dec.set_dop()?)
        } else {
            self.bit_perfect.then(|| dec.require_exact_pcm()).transpose()?
        };
        if dop_changed || self.target().is_none_or(|t| !t.compatible(src_rate, src_ch, exact)) {
            self.open_output(src_rate, src_ch, exact)?;
        }
        let (out_rate, out_ch) = {
            let o = self.out.as_mut().ok_or_else(|| anyhow!("нет вывода"))?;
            if let Some(bits) = exact {
                anyhow::ensure!(
                    o.info.exact_bits.is_some_and(|valid| valid >= bits)
                        && o.rate == src_rate
                        && o.channels == src_ch
                        && converter.is_none(),
                    "Bit-perfect: требуется преобразование формата"
                );
            }
            if o.rate != src_rate {
                o.info.resampled_from = Some(src_rate);
            } else {
                o.info.resampled_from = None;
            }
            (o.rate, o.channels)
        };
        let info_now = self.out.as_ref().map(|o| o.info.clone());
        self.set_status(|s| s.output = info_now);
        let pos = if start > 0.0 {
            if self.exact_output() {
                dec.seek(start)?
            } else {
                dec.seek(start).unwrap_or(0.0)
            }
        } else {
            0.0
        };
        self.flush(pos);
        self.resamp = if compatible {
            converter
        } else if out_rate != src_rate {
            Some(Resamp::new(src_rate, out_rate, out_ch)?)
        } else {
            None
        };
        if compatible {
            self.pending = head;
        } else if !head.is_empty() {
            self.mapped.clear();
            map_channels(&head, src_ch, out_ch, &mut self.mapped);
            if let Some(resamp) = &mut self.resamp {
                resamp.process(&self.mapped, &mut self.pending, false)?;
            } else {
                self.pending.extend_from_slice(&self.mapped);
            }
        }
        self.set_track(path, dec, paused);
        self.fill()?;
        self.shared.paused.store(paused, Ordering::Relaxed);
        Ok(())
    }

    fn set_track(&mut self, path: &Path, dec: Decoder, paused: bool) {
        self.draining = false;
        self.ended_sent = false;
        let source = dec.info.clone();
        let duration = source.duration_secs;
        self.dec = Some(dec);
        self.path = Some(path.to_path_buf());
        self.set_status(|s| {
            s.path = Some(path.to_path_buf());
            s.source = Some(source);
            s.duration = duration;
            s.state = if paused { PlayState::Paused } else { PlayState::Playing };
        });
    }

    fn seek(&mut self, secs: f64) {
        self.cancel_boundary();
        let exact = self.exact_output();
        let Some(dec) = &mut self.dec else { return };
        let dur = dec.info.duration_secs.unwrap_or(f64::MAX);
        let target = secs.clamp(0.0, (dur - 0.25).max(0.0));
        match dec.seek(target) {
            Ok(actual) => {
                self.draining = false;
                self.ended_sent = false;
                if !exact {
                    self.flush(actual);
                    return;
                }
                let was_paused = self.shared.paused.swap(true, Ordering::AcqRel);
                self.flush(actual);
                if let Err(e) = self.fill() {
                    self.emit(EngineEvent::Error {
                        path: self.path.clone(),
                        message: format!("{e:#}"),
                    });
                    self.stop();
                    return;
                }
                self.shared.paused.store(was_paused, Ordering::Release);
            }
            Err(e) => self.emit(EngineEvent::Error {
                path: self.path.clone(),
                message: format!("{e:#}"),
            }),
        }
    }

    fn reopen_keep_position(&mut self) {
        self.reopen(self.shared.paused.load(Ordering::Relaxed));
    }

    fn reopen(&mut self, paused: bool) {
        self.close_output();
        self.device_lost = false;
        let Some(path) = self.path.clone() else { return };
        let pos = self.shared.position_secs();
        if let Err(e) = self.load(&path, pos, paused) {
            self.close_output();
            self.set_paused(true);
            self.emit(EngineEvent::Error {
                path: Some(path),
                message: format!("{e:#}"),
            });
        }
    }

    fn check_device(&mut self) {
        if self.shared.device_error.load(Ordering::Relaxed) && !self.device_lost {
            self.device_lost = true;
            self.shared.paused.store(true, Ordering::Relaxed);
            self.set_status(|s| {
                if s.state == PlayState::Playing {
                    s.state = PlayState::Paused
                }
            });
            self.close_output();
            if self.use_exclusive() {
                self.device_lost = false;
                self.emit(EngineEvent::Notice(
                    "Устройство вывода пропало — нажмите Space для переподключения".into(),
                ));
                return;
            }
            self.emit(EngineEvent::Notice(
                "Устройство вывода пропало — воспроизведение на паузе, пробую переподключиться…".into(),
            ));
        }
        if self.device_lost {
            let due = self
                .last_device_try
                .is_none_or(|t| t.elapsed() > Duration::from_secs(2));
            if due {
                self.last_device_try = Some(Instant::now());
                let pos = self.shared.position_secs();
                let res = match self.path.clone() {
                    Some(p) if self.dec.is_some() => self.load(&p, pos, true),
                    _ => self.open_output(48_000, 2, None),
                };
                if res.is_ok() {
                    self.device_lost = false;
                    let name = self
                        .out
                        .as_ref()
                        .map(|o| o.info.device_name.clone())
                        .unwrap_or_default();
                    self.emit(EngineEvent::Notice(format!(
                        "Вывод восстановлен: {name}. Нажмите Space для продолжения"
                    )));
                }
            }
        }
    }

    fn target(&self) -> Option<Target> {
        let out = self.out.as_ref()?;
        let exclusive_channels = if self.exclusive && out.info.access != Access::Other {
            Some(self.dec.as_ref()?.info.channels.clamp(2, 8))
        } else {
            None
        };
        Some(Target {
            source_rate: out.info.resampled_from.unwrap_or(out.rate),
            rate: out.rate,
            channels: out.channels,
            fixed_rate: out.fixed_rate,
            exclusive_channels,
            exact_bits: out.info.exact_bits,
        })
    }

    fn prepare(&mut self, next: Option<PathBuf>) {
        let next = next
            .filter(|path| !self.dop_active && !(self.dop_enabled && dsd::is_dsd(crate::library::cue::source(path))));
        if self.preload.path == next {
            return;
        }
        self.cancel_boundary();
        self.preload.clear();
        if let (Some(path), Some(target), Some(_)) = (next, self.target(), &self.dec) {
            self.preload.request(path, target);
        }
    }

    // Разрешаем переход только после записи последнего сэмпла текущего трека.
    fn stage_next(&mut self) {
        self.preload.poll();
        if !self.draining
            || self.ended_sent
            || !self.pending.is_empty()
            || self.shared.boundary.load(Ordering::Acquire) != dsp::EMPTY
        {
            return;
        }
        let Some(out) = &mut self.out else { return };
        if let Some(next) = &self.preload.ready
            && next.compatible
        {
            self.staged_samples = out.spare.push_slice(&next.samples);
            self.shared.boundary.store(dsp::READY, Ordering::Release);
            return;
        }
        if out.prod.occupied_len() > 0 || self.shared.paused.load(Ordering::Relaxed) {
            return;
        }
        // WASAPI мог только что забрать последний блок. При смене формата или
        // остановке даём обоим буферам устройства доиграть перед закрытием.
        if self.exact_output() {
            let callbacks = self.shared.callbacks.load(Ordering::Acquire);
            if callbacks < *self.drain_until.get_or_insert(callbacks + 2) {
                return;
            }
        }
        let Some(from) = self.path.clone() else { return };
        self.ended_sent = true;
        if let Some(next) = &self.preload.ready {
            // Другая родная частота: открываем выход из движка, не дожидаясь кадра TUI.
            let path = next.path.clone();
            self.shared.pre_gain_db.store(self.shared.next_gain_db.load());
            match self.open_track(&path, 0.0, false) {
                Ok(()) => self.emit(EngineEvent::Advanced { from, path }),
                Err(e) => {
                    self.stop();
                    self.emit(EngineEvent::Error {
                        path: Some(path),
                        message: format!("{e:#}"),
                    });
                }
            }
        } else {
            self.emit(EngineEvent::Ended(from));
        }
    }

    fn cancel_boundary(&mut self) {
        let state = &self.shared.boundary;
        let _ = state.compare_exchange(dsp::READY, dsp::DISCARD, Ordering::AcqRel, Ordering::Acquire);
        // Если callback уже забрал буфер, сначала синхронизируем декодер с ним.
        while state.load(Ordering::Acquire) == dsp::SWITCHING {
            std::thread::yield_now();
        }
        self.commit_boundary();
    }

    fn commit_boundary(&mut self) {
        if self.shared.boundary.load(Ordering::Acquire) != dsp::SWITCHED {
            return;
        }
        let next = self.preload.ready.take().expect("опубликованный трек");
        self.preload.clear();
        let out = self.out.as_mut().expect("активный выход");
        std::mem::swap(&mut out.prod, &mut out.spare);
        let buffer = out.prod.observe();
        let source = next.decoder.info.clone();
        out.info.resampled_from = (source.sample_rate != out.rate).then_some(source.sample_rate);
        let info = out.info.clone();
        let from = self.path.replace(next.path.clone()).expect("текущий трек");
        self.dec = Some(next.decoder);
        self.drain_until = None;
        self.underruns_at_start = self.shared.underruns.load(Ordering::Acquire);
        self.resamp = next.resamp;
        self.pending = next.samples;
        self.pending_off = self.staged_samples;
        if self.pending_off == self.pending.len() {
            self.pending.clear();
            self.pending_off = 0;
        }
        self.draining = false;
        self.ended_sent = false;
        self.set_status(|s| {
            s.path = Some(next.path.clone());
            s.duration = source.duration_secs;
            s.source = Some(source);
            s.output = Some(info);
        });
        self.shared.boundary.store(dsp::EMPTY, Ordering::Release);
        self.emit(EngineEvent::PlaybackBuffer(Some(buffer)));
        self.emit(EngineEvent::Advanced { from, path: next.path });
    }

    fn fill(&mut self) -> Result<()> {
        let exact = self.exact_output();
        let Some(out) = &mut self.out else { return Ok(()) };
        if self.dec.is_none() {
            return Ok(());
        }
        if exact && !self.draining && self.shared.underruns.load(Ordering::Acquire) != self.underruns_at_start {
            anyhow::bail!("Bit-perfect: прерывание потока, буфер опустел");
        }
        let out_ch = out.channels;
        for _ in 0..64 {
            // Сначала дописываем то, что не влезло в прошлый раз.
            if self.pending_off < self.pending.len() {
                let n = out.prod.push_slice(&self.pending[self.pending_off..]);
                self.pending_off += n;
                if self.pending_off < self.pending.len() {
                    return Ok(()); // очередь полна
                }
                self.pending.clear();
                self.pending_off = 0;
            }
            if self.draining {
                return Ok(());
            }
            if out.prod.vacant_len() < 4096 {
                return Ok(());
            }
            let dec = self.dec.as_mut().unwrap();
            let src_ch = dec.info.channels;
            match dec.next_block() {
                Ok(Some(block)) => {
                    if exact {
                        self.pending.extend_from_slice(block);
                        continue;
                    }
                    self.mapped.clear();
                    map_channels(block, src_ch, out_ch, &mut self.mapped);
                    if let Some(r) = &mut self.resamp {
                        if let Err(e) = r.process(&self.mapped, &mut self.pending, false) {
                            let _ = self.events.send(EngineEvent::Error {
                                path: self.path.clone(),
                                message: format!("{e:#}"),
                            });
                            self.draining = true;
                        }
                    } else {
                        self.pending.extend_from_slice(&self.mapped);
                    }
                }
                Ok(None) => {
                    if let Some(r) = &mut self.resamp {
                        let _ = r.process(&[], &mut self.pending, true);
                    }
                    self.draining = true;
                }
                Err(e) if exact => return Err(e),
                Err(e) => {
                    let _ = self.events.send(EngineEvent::Error {
                        path: self.path.clone(),
                        message: format!("{e:#}"),
                    });
                    self.draining = true;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    #[ignore = "requires XX_PLAYER_OUTPUT=cpal and an idle, non-default XX_PLAYER_TEST_DEVICE"]
    fn wasapi_exclusive_silent_device() {
        use cpal::traits::DeviceTrait;
        let id = std::env::var("XX_PLAYER_TEST_DEVICE").unwrap();
        assert_eq!(output::backend_for(Some(&id)), output::Backend::Cpal);
        assert!(!output::find_device(Some(&id)).unwrap().1);
        assert_ne!(output::find_device(None).unwrap().0.id().unwrap().to_string(), id);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("silence.flac");
        crate::testgen::write_flac(&path, 48000, 16, 2, &vec![0.0; 48000 * 2 * 4], &[]).unwrap();
        let h = EngineHandle::spawn(Arc::new(Shared::default()), Some(id));
        let wait = |condition: &dyn Fn(&Status) -> bool| {
            let start = Instant::now();
            loop {
                for event in h.events.try_iter() {
                    match event {
                        EngineEvent::Error { message, .. } => panic!("{message}"),
                        EngineEvent::Notice(message) => eprintln!("{message}"),
                        _ => {}
                    }
                }
                let status = h.status();
                if condition(&status) {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(3), "{status:?}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        h.send(Command::SetExclusive(true));
        h.send(Command::Load {
            path,
            start_secs: 0.125,
            paused: true,
        });
        wait(&|s| s.state == PlayState::Paused && s.output.is_none());
        h.send(Command::Resume);
        let exclusive = |s: &Status| {
            s.output
                .as_ref()
                .is_some_and(|o| o.access == Access::Exclusive && o.sample_rate == 48000)
        };
        wait(&|s| exclusive(s) && h.position() > 0.25);
        eprintln!("{:?}", h.status().output);
        h.send(Command::Pause);
        wait(&|s| s.state == PlayState::Paused && s.output.is_none());
        let pos = h.position();
        h.send(Command::Resume);
        wait(&|s| exclusive(s) && h.position() > pos);
        assert!(h.position() < pos + 0.15);
        h.send(Command::SetExclusive(false));
        wait(&|s| s.output.as_ref().is_some_and(|o| o.access == Access::Shared) && s.state == PlayState::Playing);
        h.send(Command::SetExclusive(true));
        wait(&exclusive);
        h.send(Command::Stop);
        wait(&|s| s.state == PlayState::Stopped && s.output.is_none());
        let odd = dir.path().join("odd-rate.wav");
        crate::testgen::write_wav(&odd, 12345, 16, 2, &vec![0.0; 12345 * 4]).unwrap();
        h.send(Command::Load {
            path: odd,
            start_secs: 0.0,
            paused: false,
        });
        wait(&|s| s.output.as_ref().is_some_and(|o| o.access == Access::Shared) && h.position() > 0.05);
        h.send(Command::Load {
            path: dir.path().join("silence.flac"),
            start_secs: 0.0,
            paused: false,
        });
        wait(&exclusive);
        h.send(Command::SetExclusive(false));
        h.send(Command::SetBitPerfect(true));
        wait(&|s| s.state == PlayState::Paused && s.output.is_none());
        h.send(Command::Resume);
        wait(&|s| exclusive(s) && s.output.as_ref().unwrap().exact_bits.is_some() && h.position() > 0.1);
        eprintln!("Bit-perfect: {:?}", h.status().output);
        let next = dir.path().join("next-24.flac");
        crate::testgen::write_flac(&next, 48000, 24, 2, &vec![0.0; 48000 * 2], &[]).unwrap();
        h.send(Command::Seek(3.55));
        h.send(Command::Prepare(Some(next.clone())));
        wait(&|s| s.path.as_ref() == Some(&next) && exclusive(s) && h.position() > 0.05);
        assert!(h.status().output.unwrap().exact_bits.unwrap() >= 24);
        h.send(Command::Pause);
        wait(&|s| s.state == PlayState::Paused && s.output.is_none());
        let pos = h.position();
        h.send(Command::Resume);
        wait(&|s| exclusive(s) && h.position() > pos);
        h.send(Command::Load {
            path: dir.path().join("odd-rate.wav"),
            start_secs: 0.0,
            paused: false,
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let event = h
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap();
            if let EngineEvent::Error { message, .. } = event {
                assert!(message.contains("Bit-perfect"), "{message}");
                assert!(h.status().output.is_none());
                break;
            }
        }
    }

    #[test]
    fn bit_perfect_rejects_mismatches_and_virtual_outputs() {
        let target = Target {
            rate: 48000,
            source_rate: 48000,
            channels: 2,
            fixed_rate: false,
            exclusive_channels: None,
            exact_bits: Some(16),
        };
        assert!(target.compatible(48000, 2, Some(16)));
        assert!(!target.compatible(48000, 2, Some(24)));
        assert!(!target.compatible(44100, 2, Some(16)));
        assert!(!target.compatible(48000, 1, Some(16)));
        assert!(!target.compatible(48000, 2, None));
        let (tx, _) = mpsc::channel();
        let mut engine = Engine::new(Arc::default(), Arc::default(), tx, Some("xx:null".into()));
        engine.bit_perfect = true;
        assert!(engine.open_output(48000, 2, Some(16)).is_err());
        assert!(engine.out.is_none());
    }

    #[test]
    fn channel_mapping() {
        let mut out = Vec::new();
        map_channels(&[0.1, 0.2], 1, 2, &mut out);
        assert_eq!(out, vec![0.1, 0.1, 0.2, 0.2]);
        out.clear();
        map_channels(&[0.2, 0.4], 2, 1, &mut out);
        assert!((out[0] - 0.3).abs() < 1e-6);
        out.clear();
        map_channels(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 6, 2, &mut out);
        assert_eq!(out, vec![1.0, 2.0]);
    }

    #[test]
    fn resampler_converts_rate_and_keeps_frequency() {
        let mut r = Resamp::new(44_100, 48_000, 1).unwrap();
        let input: Vec<f32> = (0..44_100)
            .map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 44_100.0).sin() * 0.5)
            .collect();
        let mut out = Vec::new();
        for c in input.chunks(777) {
            r.process(c, &mut out, false).unwrap();
        }
        r.process(&[], &mut out, true).unwrap();
        let n = out.len() as f64;
        assert_eq!(n, 48_000.0);
        // Подсчёт пересечений нуля в установившейся части ≈ 2·1000 в секунду.
        let mid = &out[4800..43_200];
        let zc = mid.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f64;
        let secs = mid.len() as f64 / 48_000.0;
        assert!((zc / secs - 1000.0).abs() < 5.0, "{}", zc / secs);
    }
}
