//! Audio output via CPAL: device and format selection, stream creation.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use anyhow::{Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, ErrorKind, FromSample, SampleFormat, SizedSample, StreamConfig, SupportedStreamConfig};

use super::dsp::{CallbackState, Shared};

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceEntry {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Access {
    #[default]
    Other,
    Shared,
    Exclusive,
    #[cfg(all(windows, feature = "asio"))]
    Asio,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct OutputInfo {
    pub access: Access,
    /// Number of valid device bits, only for verified integer output.
    pub exact_bits: Option<u32>,
    pub device_name: String,
    pub sample_rate: u32,
    pub sample_format: String,
    pub channels: usize,
    /// Source sample rate when resampling is active.
    pub resampled_from: Option<u32>,
}

/// Output backend selection. `xx:null` is a virtual device (clock-driven, any sample rate, silent):
/// for CI and tests without a sound card. `xx:none` simulates having no devices.
/// The `XX_PLAYER_OUTPUT=null|none` variable does the same for the entire process; `cargo test` defaults to `null`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Cpal,
    Null,
    /// Single-rate virtual device (`xx:null@48000`) for resampler testing.
    NullFixed(u32),
    NoDevice,
}

pub const NULL_ID: &str = "xx:null";
pub const NONE_ID: &str = "xx:none";

pub fn backend_for(pref: Option<&str>) -> Backend {
    match pref {
        Some(NULL_ID) => return Backend::Null,
        Some(NONE_ID) => return Backend::NoDevice,
        Some(p) if p.starts_with("xx:null@") => {
            if let Ok(r) = p["xx:null@".len()..].parse::<u32>() {
                return Backend::NullFixed(r);
            }
        }
        _ => {}
    }
    match std::env::var("XX_PLAYER_OUTPUT").as_deref() {
        Ok("null") => Backend::Null,
        Ok("none") => Backend::NoDevice,
        Ok("cpal") => Backend::Cpal,
        _ if cfg!(test) => Backend::Null,
        _ => Backend::Cpal,
    }
}

/// Virtual output: a dedicated thread calls the same DSP callback in clock-driven 10 ms blocks.
pub struct NullStream {
    stop: Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl NullStream {
    pub fn start(mut state: CallbackState, rate: u32, channels: usize) -> Self {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let st = stop.clone();
        let thread = std::thread::Builder::new()
            .name("xx-null-out".into())
            .spawn(move || {
                let frames = (rate as usize / 100).max(1);
                let mut buf = vec![0.0f32; frames * channels];
                let period = std::time::Duration::from_secs_f64(frames as f64 / rate as f64);
                let mut next = std::time::Instant::now();
                while !st.load(Ordering::Relaxed) {
                    state.render(&mut buf);
                    next += period;
                    let now = std::time::Instant::now();
                    // Use deadlines instead of sleeping for each period: with a coarse timer (Windows ~15.6 ms),
                    // the thread catches up and playback speed stays at 1.0; resynchronize if it falls more than 200 ms behind.
                    if next > now {
                        std::thread::sleep(next - now);
                    } else if now - next > std::time::Duration::from_millis(200) {
                        next = now;
                    }
                }
            })
            .ok();
        Self { stop, thread }
    }
}

impl Drop for NullStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub enum Sink {
    #[cfg(windows)]
    #[allow(dead_code)]
    Exclusive(super::exclusive::Stream),
    #[allow(dead_code)]
    Cpal(cpal::Stream),
    #[cfg(target_os = "macos")]
    #[allow(dead_code)]
    CoreAudioExclusive(cpal::Stream, super::hog::HogMode),
    #[allow(dead_code)]
    Null(NullStream),
}

pub fn list_devices() -> Vec<DeviceEntry> {
    match backend_for(None) {
        Backend::Null => {
            return vec![DeviceEntry {
                id: NULL_ID.into(),
                name: "Виртуальный вывод (без звука)".into(),
            }];
        }
        Backend::NoDevice => return vec![],
        Backend::NullFixed(_) | Backend::Cpal => {}
    }
    let mut out = Vec::new();
    append_devices(cpal::default_host(), false, &mut out);
    #[cfg(all(windows, feature = "asio"))]
    if let Ok(asio) = cpal::host_from_id(cpal::HostId::Asio) {
        append_devices(asio, true, &mut out);
    }
    out
}

fn append_devices(host: cpal::Host, asio: bool, out: &mut Vec<DeviceEntry>) {
    if let Ok(devs) = host.output_devices() {
        for d in devs {
            let id = match d.id() {
                Ok(id) => id.to_string(),
                Err(_) => continue,
            };
            let name = d
                .description()
                .map(|x| x.name().to_string())
                .unwrap_or_else(|_| id.clone());
            #[cfg(target_os = "linux")]
            let name = if is_direct_alsa(&d) {
                format!("ALSA hw · {name}")
            } else {
                name
            };
            let name = if asio { format!("ASIO · {name}") } else { name };
            out.push(DeviceEntry { id, name });
        }
    }
}

pub fn device_name(d: &Device) -> String {
    d.description()
        .map(|x| x.name().to_string())
        .or_else(|_| d.id().map(|i| i.to_string()))
        .unwrap_or_else(|_| "?".into())
}

/// Resolve the system default without letting an already-open stream follow it implicitly.
pub fn default_output_id() -> Option<String> {
    match backend_for(None) {
        Backend::Cpal => Some(cpal::default_host().default_output_device()?.id().ok()?.to_string()),
        Backend::Null => Some(NULL_ID.into()),
        Backend::NoDevice => None,
        Backend::NullFixed(rate) => Some(format!("{NULL_ID}@{rate}")),
    }
}

pub fn output_is_available(id: &str) -> bool {
    match backend_for(Some(id)) {
        Backend::Null | Backend::NullFixed(_) => true,
        Backend::NoDevice => false,
        Backend::Cpal => find_device(Some(id)).is_ok(),
    }
}

/// A pinned endpoint must never open a different device with its DSP profile.
pub fn find_device(pref: Option<&str>) -> Result<Device> {
    let host = cpal::default_host();
    if let Some(id) = pref {
        #[cfg(all(windows, feature = "asio"))]
        if let Ok(parsed) = id.parse::<cpal::DeviceId>()
            && parsed.host() == cpal::HostId::Asio
        {
            let asio = cpal::host_from_id(cpal::HostId::Asio)?;
            return asio
                .device_by_id(&parsed)
                .ok_or_else(|| anyhow!("ASIO device is unavailable"));
        }
        if let Ok(parsed) = id.parse()
            && let Some(d) = host.device_by_id(&parsed)
        {
            return Ok(d);
        }
        if let Ok(devs) = host.output_devices() {
            for d in devs {
                if d.id().map(|i| i.to_string()).ok().as_deref() == Some(id) {
                    return Ok(d);
                }
            }
        }
        // Some hosts expose a virtual default endpoint separately from enumeration.
        if let Some(device) = host.default_output_device()
            && device.id().map(|value| value.to_string()).ok().as_deref() == Some(id)
        {
            return Ok(device);
        }
        return Err(anyhow!("Selected output device is unavailable"));
    }
    host.default_output_device()
        .ok_or_else(|| anyhow!("нет устройства вывода"))
}

#[cfg(windows)]
pub fn is_asio(device: &Device) -> bool {
    #[cfg(feature = "asio")]
    {
        device.id().is_ok_and(|id| id.host() == cpal::HostId::Asio)
    }
    #[cfg(not(feature = "asio"))]
    {
        let _ = device;
        false
    }
}

#[cfg(target_os = "linux")]
pub fn is_direct_alsa(device: &Device) -> bool {
    device
        .id()
        .is_ok_and(|id| id.host() == cpal::HostId::Alsa && id.id().starts_with("hw:"))
}

fn format_rank(f: SampleFormat) -> i32 {
    match f {
        SampleFormat::F32 => 100,
        SampleFormat::I32 => 90,
        SampleFormat::I24 => 85,
        SampleFormat::F64 => 80,
        SampleFormat::I16 => 50,
        SampleFormat::U16 => 40,
        _ => 10,
    }
}

/// Prefer the track's native sample rate, falling back to the device's default configuration.
/// Returns the configuration and whether output supports only one sample rate.
pub fn choose_config(device: &Device, want_rate: u32, want_channels: usize) -> Result<(SupportedStreamConfig, bool)> {
    let ranges: Vec<_> = device
        .supported_output_configs()
        .map_err(|e| anyhow!("устройство не отдаёт форматы: {e}"))?
        .collect();
    let fixed_rate = ranges.first().is_some_and(|first| {
        let rate = first.min_sample_rate();
        ranges
            .iter()
            .all(|r| r.min_sample_rate() == rate && r.max_sample_rate() == rate)
    });
    let mut best: Option<(i32, SupportedStreamConfig)> = None;
    for r in ranges {
        if r.min_sample_rate() <= want_rate && want_rate <= r.max_sample_rate() {
            let ch = r.channels() as usize;
            let preferred = if want_channels <= 2 { 2 } else { want_channels };
            let ch_score = if ch == preferred {
                50
            } else if ch == want_channels {
                45
            } else if ch >= 2 {
                20
            } else {
                0
            };
            let score = ch_score + format_rank(r.sample_format());
            if let Some(cfg) = r.try_with_sample_rate(want_rate)
                && best.as_ref().is_none_or(|(s, _)| score > *s)
            {
                best = Some((score, cfg));
            }
        }
    }
    if let Some((_, cfg)) = best {
        return Ok((cfg, fixed_rate));
    }
    let def = device
        .default_output_config()
        .map_err(|e| anyhow!("нет конфигурации по умолчанию: {e}"))?;
    Ok((def, fixed_rate))
}

pub fn build_stream(
    device: &Device,
    cfg: &SupportedStreamConfig,
    state: CallbackState,
    shared: Arc<Shared>,
) -> Result<cpal::Stream> {
    let config: StreamConfig = cfg.config();
    let stream = match cfg.sample_format() {
        SampleFormat::F32 => build::<f32>(device, config, state, shared),
        SampleFormat::F64 => build::<f64>(device, config, state, shared),
        SampleFormat::I32 => build::<i32>(device, config, state, shared),
        SampleFormat::I24 => build::<cpal::I24>(device, config, state, shared),
        SampleFormat::I16 => build::<i16>(device, config, state, shared),
        SampleFormat::I8 => build::<i8>(device, config, state, shared),
        SampleFormat::U16 => build::<u16>(device, config, state, shared),
        SampleFormat::U8 => build::<u8>(device, config, state, shared),
        SampleFormat::U32 => build::<u32>(device, config, state, shared),
        other => return Err(anyhow!("формат вывода {other} не поддерживается")),
    }?;
    stream.play().map_err(|e| anyhow!("не удалось запустить поток: {e}"))?;
    Ok(stream)
}

fn build<T>(
    device: &Device,
    config: StreamConfig,
    mut state: CallbackState,
    shared: Arc<Shared>,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    // Allocate the conversion buffer here, before starting the stream.
    let mut tmp = vec![0.0f32; state.scratch.len()];
    let err_shared = shared.clone();
    device
        .build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _info: &cpal::OutputCallbackInfo| {
                for chunk in data.chunks_mut(tmp.len()) {
                    let t = &mut tmp[..chunk.len()];
                    state.render(t);
                    for (d, s) in chunk.iter_mut().zip(t.iter()) {
                        *d = T::from_sample(*s);
                    }
                }
            },
            move |err: cpal::Error| match err.kind() {
                ErrorKind::Xrun | ErrorKind::RealtimeDenied => {}
                _ => err_shared.device_error.store(true, Ordering::Release),
            },
            None,
        )
        .map_err(|e| anyhow!("не удалось открыть поток: {e}"))
}
