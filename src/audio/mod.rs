//! Аудиодвижок: отдельный поток декодирования, ресемплинга и управления устройством.
//!
//! Поток интерфейса общается с движком командами (`Command`) и получает события
//! (`EngineEvent`). DSP выполняется в callback устройства (`dsp::CallbackState`),
//! поэтому изменения EQ и громкости слышны сразу, а не после опустошения очереди.

pub mod decoder;
pub mod dsp;
pub mod eq;
pub mod output;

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
use rubato::{Fft, FixedSync, Indexing, Resampler};

use decoder::{Decoder, SourceInfo};
use dsp::{CallbackState, Shared};
use output::OutputInfo;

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
    Pause,
    Resume,
    TogglePause,
    Seek(f64),
    SeekBy(f64),
    Stop,
    /// Сменить устройство (`None` — по умолчанию). Текущий трек продолжается с той же позиции.
    SetDevice(Option<String>),
    Shutdown,
}

pub enum EngineEvent {
    Started(PathBuf),
    Ended(PathBuf),
    Error {
        path: Option<PathBuf>,
        message: String,
    },
    /// Новый поток устройства: отдаём потребителя копии для анализатора.
    AnalysisRing(HeapCons<f32>),
    Notice(String),
}

#[derive(Debug, Clone, Default)]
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
    rate: u32,
    channels: usize,
    info: OutputInfo,
}

struct Resamp {
    r: Fft<f32>,
    ch: usize,
    input: Vec<f32>,
    out_buf: Vec<f32>,
}

impl Resamp {
    fn new(from: u32, to: u32, ch: usize) -> Result<Self> {
        let r = Fft::<f32>::new(from as usize, to as usize, 1024, ch, FixedSync::Input)
            .map_err(|e| anyhow!("ресемплер: {e}"))?;
        let out_max = r.output_frames_max();
        Ok(Self {
            r,
            ch,
            input: Vec::with_capacity(8192),
            out_buf: vec![0.0; out_max * ch],
        })
    }

    fn process(&mut self, data: &[f32], out: &mut Vec<f32>, finish: bool) -> Result<()> {
        self.input.extend_from_slice(data);
        let ch = self.ch;
        loop {
            let need = self.r.input_frames_next();
            let have = self.input.len() / ch;
            if have >= need {
                let inp = InterleavedSlice::new(&self.input[..need * ch], ch, need).map_err(|e| anyhow!("{e:?}"))?;
                let out_frames = self.out_buf.len() / ch;
                let mut outp =
                    InterleavedSlice::new_mut(&mut self.out_buf[..], ch, out_frames).map_err(|e| anyhow!("{e:?}"))?;
                let (nin, nout) = self
                    .r
                    .process_into_buffer(&inp, &mut outp, None)
                    .map_err(|e| anyhow!("ресемплинг: {e}"))?;
                out.extend_from_slice(&self.out_buf[..nout * ch]);
                self.input.drain(..nin * ch);
            } else if finish && have > 0 {
                let mut padded = self.input.clone();
                padded.resize(need * ch, 0.0);
                let inp = InterleavedSlice::new(&padded[..], ch, need).map_err(|e| anyhow!("{e:?}"))?;
                let out_frames = self.out_buf.len() / ch;
                let mut outp =
                    InterleavedSlice::new_mut(&mut self.out_buf[..], ch, out_frames).map_err(|e| anyhow!("{e:?}"))?;
                let idx = Indexing {
                    partial_len: Some(have),
                    ..Indexing::new()
                };
                let (_nin, nout) = self
                    .r
                    .process_into_buffer(&inp, &mut outp, Some(&idx))
                    .map_err(|e| anyhow!("ресемплинг: {e}"))?;
                out.extend_from_slice(&self.out_buf[..nout * ch]);
                self.input.clear();
                break;
            } else {
                break;
            }
        }
        Ok(())
    }

    fn reset(&mut self) {
        self.r.reset();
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
    out: Option<Output>,
    dec: Option<Decoder>,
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
            out: None,
            dec: None,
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
            let busy = self.dec.is_some() && !self.draining;
            let timeout = Duration::from_millis(if busy { 4 } else { 30 });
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
            self.check_device();
            self.fill();
        }
    }

    fn handle(&mut self, c: Command) {
        match c {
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
            Command::Shutdown => {}
        }
    }

    fn set_paused(&mut self, p: bool) {
        self.shared.paused.store(p, Ordering::Relaxed);
        self.set_status(|s| {
            if s.state != PlayState::Stopped {
                s.state = if p { PlayState::Paused } else { PlayState::Playing };
            }
        });
    }

    fn stop(&mut self) {
        self.shared.paused.store(true, Ordering::Relaxed);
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
    }

    fn open_output(&mut self, want_rate: u32, want_ch: usize) -> Result<()> {
        self.out = None; // старый поток закрывается до открытия нового
        let backend = output::backend_for(self.device_pref.as_deref());
        if backend == output::Backend::NoDevice {
            return Err(anyhow!("нет устройства вывода"));
        }
        let (device, rate, channels, native, fmt) = if backend == output::Backend::Null {
            (None, want_rate, want_ch.clamp(1, 8), true, "F32".to_string())
        } else if let output::Backend::NullFixed(r) = backend {
            (None, r, 2, r == want_rate, "F32".to_string())
        } else {
            let (device, fell_back) = output::find_device(self.device_pref.as_deref())?;
            if fell_back {
                self.emit(EngineEvent::Notice(
                    "Выбранное устройство недоступно — используется устройство по умолчанию".into(),
                ));
            }
            let (cfg, native) = output::choose_config(&device, want_rate, want_ch)?;
            let (r, c, f) = (
                cfg.sample_rate(),
                cfg.channels() as usize,
                format!("{}", cfg.sample_format()).to_uppercase(),
            );
            (Some((device, cfg)), r, c, native, f)
        };
        // ~0.75 с буфера.
        let cap = ((rate as usize * channels) * 3 / 4).max(1 << 14);
        let (prod, cons) = HeapRb::<f32>::new(cap).split();
        let (aprod, acons) = HeapRb::<f32>::new(1 << 15).split();
        self.shared.out_rate.store(rate, Ordering::Relaxed);
        self.shared.out_channels.store(channels as u32, Ordering::Relaxed);
        self.shared.device_error.store(false, Ordering::Relaxed);
        let state = CallbackState::new(cons, aprod, self.shared.clone(), channels, rate);
        let (stream, device_name) = match &device {
            Some((d, cfg)) => (
                output::Sink::Cpal(output::build_stream(d, cfg, state, self.shared.clone())?),
                output::device_name(d),
            ),
            None => (
                output::Sink::Null(output::NullStream::start(state, rate, channels)),
                "Виртуальный вывод (без звука)".to_string(),
            ),
        };
        let info = OutputInfo {
            device_name,
            sample_rate: rate,
            sample_format: fmt,
            channels,
            resampled_from: if native { None } else { Some(want_rate) },
        };
        self.emit(EngineEvent::AnalysisRing(acons));
        self.set_status(|s| s.output = Some(info.clone()));
        self.out = Some(Output {
            _stream: stream,
            prod,
            rate,
            channels,
            info,
        });
        Ok(())
    }

    fn load(&mut self, path: &Path, start: f64, paused: bool) -> Result<()> {
        self.shared.paused.store(true, Ordering::Relaxed);
        let mut dec = Decoder::open(path)?;
        let src_rate = dec.info.sample_rate;
        let src_ch = dec.info.channels;
        let need_new_output = match &self.out {
            None => true,
            // Предпочитаем родную частоту трека: переоткрываем поток, если она другая.
            Some(o) => o.rate != src_rate || o.info.resampled_from.is_some_and(|r| r != src_rate),
        };
        if need_new_output {
            self.open_output(src_rate, src_ch)?;
        }
        let (out_rate, out_ch) = {
            let o = self.out.as_mut().ok_or_else(|| anyhow!("нет вывода"))?;
            if o.rate != src_rate {
                o.info.resampled_from = Some(src_rate);
            } else {
                o.info.resampled_from = None;
            }
            (o.rate, o.channels)
        };
        let info_now = self.out.as_ref().map(|o| o.info.clone());
        self.set_status(|s| s.output = info_now);
        self.resamp = if out_rate != src_rate {
            Some(Resamp::new(src_rate, out_rate, out_ch)?)
        } else {
            None
        };
        let pos = if start > 0.5 {
            dec.seek(start).unwrap_or(0.0)
        } else {
            0.0
        };
        self.flush(pos);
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
        self.fill();
        self.shared.paused.store(paused, Ordering::Relaxed);
        self.emit(EngineEvent::Started(path.to_path_buf()));
        Ok(())
    }

    fn seek(&mut self, secs: f64) {
        let Some(dec) = &mut self.dec else { return };
        let dur = dec.info.duration_secs.unwrap_or(f64::MAX);
        let target = secs.clamp(0.0, (dur - 0.25).max(0.0));
        match dec.seek(target) {
            Ok(actual) => {
                self.draining = false;
                self.ended_sent = false;
                self.flush(actual);
            }
            Err(e) => self.emit(EngineEvent::Error {
                path: self.path.clone(),
                message: format!("{e:#}"),
            }),
        }
    }

    /// Пересоздать поток (смена/потеря устройства), сохранив позицию. После восстановления — пауза.
    fn reopen_keep_position(&mut self) {
        let pos = self.shared.position_secs();
        let was_paused = self.shared.paused.load(Ordering::Relaxed);
        self.out = None;
        match (&self.path.clone(), self.dec.is_some()) {
            (Some(p), true) => {
                if let Err(e) = self.load(p, pos, was_paused) {
                    self.emit(EngineEvent::Error {
                        path: Some(p.clone()),
                        message: format!("{e:#}"),
                    });
                }
            }
            _ => {
                if let Err(e) = self.open_output(48_000, 2) {
                    self.emit(EngineEvent::Error {
                        path: None,
                        message: format!("{e:#}"),
                    });
                }
            }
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
            self.out = None;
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
                    _ => self.open_output(48_000, 2),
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

    fn fill(&mut self) {
        let Some(out) = &mut self.out else { return };
        if self.dec.is_none() {
            return;
        }
        let out_ch = out.channels;
        for _ in 0..64 {
            // Сначала дописываем то, что не влезло в прошлый раз.
            if self.pending_off < self.pending.len() {
                let n = out.prod.push_slice(&self.pending[self.pending_off..]);
                self.pending_off += n;
                if self.pending_off < self.pending.len() {
                    return; // очередь полна
                }
                self.pending.clear();
                self.pending_off = 0;
            }
            if self.draining {
                if out.prod.occupied_len() == 0 && !self.ended_sent {
                    self.ended_sent = true;
                    if let Some(p) = self.path.clone() {
                        let _ = self.events.send(EngineEvent::Ended(p));
                    }
                }
                return;
            }
            if out.prod.vacant_len() < 4096 {
                return;
            }
            let dec = self.dec.as_mut().unwrap();
            let src_ch = dec.info.channels;
            match dec.next_block() {
                Ok(Some(block)) => {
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
                Err(e) => {
                    let _ = self.events.send(EngineEvent::Error {
                        path: self.path.clone(),
                        message: format!("{e:#}"),
                    });
                    self.draining = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!((n - 48_000.0).abs() < 2048.0, "{n}");
        // Подсчёт пересечений нуля в установившейся части ≈ 2·1000 в секунду.
        let mid = &out[4800..43_200];
        let zc = mid.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f64;
        let secs = mid.len() as f64 / 48_000.0;
        assert!((zc / secs - 1000.0).abs() < 5.0, "{}", zc / secs);
    }
}
