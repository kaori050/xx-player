//! WASAPI Exclusive. All COM objects are created and released on the output thread.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};

use anyhow::{Context, Result, bail};
use wasapi::{AudioClient, Device, DeviceEnumerator, Direction, SampleType, StreamMode, WasapiError, WaveFormat};
use windows::Win32::Media::Audio::{
    AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED,
};
use windows::Win32::System::Threading::{AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW};
use windows::core::w;

use super::dsp::CallbackState;

#[derive(Clone, Copy)]
pub(super) enum Format {
    Float,
    I32,
    I24In32,
    I24,
    I16,
}

impl Format {
    pub(super) fn spec(self) -> (usize, usize, SampleType, &'static str) {
        match self {
            Self::Float => (32, 32, SampleType::Float, "F32"),
            Self::I32 => (32, 32, SampleType::Int, "I32"),
            Self::I24In32 => (32, 24, SampleType::Int, "I24/32"),
            Self::I24 => (24, 24, SampleType::Int, "I24"),
            Self::I16 => (16, 16, SampleType::Int, "I16"),
        }
    }

    fn preserves(self, source_bits: u32) -> bool {
        !matches!(self, Self::Float) && self.spec().1 >= source_bits as usize
    }

    fn encode(self, samples: &[f32], data: &mut [u8]) {
        let (bits, valid, _, _) = self.spec();
        let scale = (1_u32 << (valid - 1)) as f64;
        for (&sample, dst) in samples.iter().zip(data.chunks_exact_mut(bits / 8)) {
            if matches!(self, Self::Float) {
                dst.copy_from_slice(&sample.to_le_bytes());
            } else {
                let pcm = (sample as f64 * scale).round().clamp(-scale, scale - 1.0) as i32;
                // In a 32-bit container, the 24 valid bits are aligned to the most significant end.
                let bytes = (pcm << (bits - valid)).to_le_bytes();
                dst.copy_from_slice(&bytes[..bits / 8]);
            }
        }
    }
}

fn initialize(device: &Device, rate: u32, channels: usize, exact: Option<u32>) -> Result<(AudioClient, Format)> {
    let mut client = device.get_iaudioclient()?;
    for kind in [Format::Float, Format::I32, Format::I24In32, Format::I24, Format::I16] {
        if exact.is_some_and(|bits| !kind.preserves(bits)) {
            continue;
        }
        let (bits, valid, sample_type, _) = kind.spec();
        let requested = WaveFormat::new(bits, valid, sample_type, rate as usize, channels, None);
        let Ok(format) = client.is_supported_exclusive_with_quirks(&requested) else {
            continue;
        };
        let period_hns = client.calculate_aligned_period_near(100_000, Some(128), &format)?;
        let mode = StreamMode::EventsExclusive { period_hns };
        match client.initialize_client(&format, Direction::Render, mode, None) {
            Ok(()) => {}
            Err(WasapiError::Windows(e)) if e.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED => {
                let frames = client.get_buffer_size()?;
                drop(client);
                let period_hns = wasapi::calculate_period_100ns(frames as i64, rate as i64);
                client = device.get_iaudioclient()?;
                client.initialize_client(
                    &format,
                    Direction::Render,
                    StreamMode::EventsExclusive { period_hns },
                    None,
                )?;
            }
            Err(WasapiError::Windows(e)) if e.code() == AUDCLNT_E_DEVICE_IN_USE => {
                bail!("устройство занято")
            }
            Err(WasapiError::Windows(e)) if e.code() == AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED => {
                bail!("монопольный доступ отключён в Windows")
            }
            Err(e) => return Err(e.into()),
        }
        return Ok((client, kind));
    }
    if let Some(bits) = exact {
        bail!("нет целочисленного выхода для {rate} Гц, {bits} бит, {channels} кан.")
    }
    bail!("устройство не поддерживает {rate} Гц, {channels} кан.")
}

pub struct Stream {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Stream {
    pub(super) fn start(id: String, rate: u32, mut state: CallbackState, exact: Option<u32>) -> Result<(Self, Format)> {
        state.bit_perfect = exact.is_some();
        let (tx, rx) = mpsc::sync_channel(0);
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let worker = thread::Builder::new().name("xx-wasapi".into()).spawn(move || {
            let result = wasapi::initialize_mta()
                .ok()
                .map_err(anyhow::Error::from)
                .and_then(|_| {
                    let result = render(&id, rate, &mut state, &stopping, &tx, exact);
                    // SAFETY: initialize_mta succeeded on this thread, and the render objects have already been released.
                    unsafe { wasapi::deinitialize() };
                    result
                });
            if let Err(e) = result {
                // Before startup, errors go to the thread opening the device; afterward, they go to the device-loss handler.
                if tx.send(Err(e)).is_err() && !stopping.load(Ordering::Acquire) {
                    state.shared.device_error.store(true, Ordering::Release);
                }
            }
        })?;
        let stream = Self {
            stop,
            thread: Some(worker),
        };
        let format = rx.recv().context("WASAPI startup")??;
        Ok((stream, format))
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn render(
    id: &str,
    rate: u32,
    state: &mut CallbackState,
    stop: &AtomicBool,
    ready: &mpsc::SyncSender<Result<Format>>,
    exact: Option<u32>,
) -> Result<()> {
    let device = DeviceEnumerator::new()?.get_device(id)?;
    let (client, format) = initialize(&device, rate, state.channels, exact)?;
    let event = client.set_get_eventhandle()?;
    let writer = client.get_audiorenderclient()?;
    let frames = client.get_buffer_size()? as usize;
    let (bits, _, _, _) = format.spec();
    let mut samples = vec![0.0; frames * state.channels];
    let mut data = vec![0; samples.len() * bits / 8];
    if state.dop {
        state.render(&mut samples);
        format.encode(&samples, &mut data);
    }
    writer.write_to_device(&data, None)?;
    client.start_stream()?;
    event.wait_for_event(500)?;
    ready.send(Ok(format))?;

    // SAFETY: only the current thread is registered, and registration is removed on that same thread.
    let mut task_index = 0;
    let priority = unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task_index) };
    let result = (|| -> Result<()> {
        while !stop.load(Ordering::Acquire) {
            state.render(&mut samples);
            format.encode(&samples, &mut data);
            writer.write_to_device(&data, None)?;
            event.wait_for_event(500)?;
        }
        Ok(())
    })();
    if let Ok(handle) = priority {
        unsafe { AvRevertMmThreadCharacteristics(handle) }.ok();
    }
    client.stop_stream()?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{decoder::Decoder, dsp::Shared};
    use ringbuf::HeapRb;
    use ringbuf::traits::{Producer, Split};

    #[test]
    fn bit_perfect_from_file_to_wasapi_bytes() {
        let dir = tempfile::tempdir().unwrap();
        for bits in [16, 24] {
            let max = (1_i32 << (bits - 1)) - 1;
            let codes: Vec<i32> = [-max, max, -1, 1, 0, 3, -513, max - 1].repeat(256);
            let samples: Vec<f64> = codes.iter().map(|&v| v as f64 / max as f64).collect();
            for ext in ["wav", "flac"] {
                let path = dir.path().join(format!("test-{bits}.{ext}"));
                if ext == "wav" {
                    crate::testgen::write_wav(&path, 48000, bits as u16, 2, &samples).unwrap();
                } else {
                    crate::testgen::write_flac(&path, 48000, bits, 2, &samples, &[]).unwrap();
                }
                let mut dec = Decoder::open(&path).unwrap();
                assert_eq!(dec.require_exact_pcm().unwrap(), bits);
                let (mut prod, cons) = HeapRb::<f32>::new(codes.len()).split();
                while let Some(block) = dec.next_block().unwrap() {
                    assert_eq!(prod.push_slice(block), block.len());
                }
                let sh = Arc::new(Shared::default());
                sh.volume.store(0.01);
                sh.pre_gain_db.store(-9.0);
                sh.eq.set(true, &[6.0; 10]);
                let (_, spare) = HeapRb::new(2).split();
                let (analysis, _) = HeapRb::new(2).split();
                let mut cb = CallbackState::new(cons, spare, analysis, sh.clone(), 2, 48000);
                cb.bit_perfect = true;
                let mut rendered = vec![0.0; codes.len()];
                sh.paused.store(false, Ordering::Relaxed);
                cb.render(&mut rendered[..34]);
                sh.paused.store(true, Ordering::Relaxed);
                let mut silence = [1.0; 8];
                cb.render(&mut silence);
                assert_eq!(silence, [0.0; 8]);
                sh.paused.store(false, Ordering::Relaxed);
                cb.render(&mut rendered[34..]);
                assert_eq!(sh.underruns.load(Ordering::Relaxed), 0);
                assert!(!Format::Float.preserves(bits));
                assert_eq!(Format::I16.preserves(bits), bits == 16);
                for format in [Format::I16, Format::I24, Format::I24In32, Format::I32] {
                    if !format.preserves(bits) {
                        continue;
                    }
                    let width = format.spec().0;
                    let mut data = vec![0; codes.len() * width / 8];
                    format.encode(&rendered, &mut data);
                    for (&code, bytes) in codes.iter().zip(data.chunks_exact(width / 8)) {
                        let expected = (code << (width - bits as usize)).to_le_bytes();
                        assert_eq!(bytes, &expected[..width / 8], "{ext} {bits} → {width}");
                    }
                }
            }
        }
    }

    #[test]
    fn pcm_layout_and_saturation() {
        let samples = [-1.0, 0.0, 0.5, 1.0];
        let mut bytes = [0; 16];
        Format::I24In32.encode(&samples, &mut bytes);
        assert_eq!(bytes, [0, 0, 0, 128, 0, 0, 0, 0, 0, 0, 0, 64, 0, 255, 255, 127]);
        Format::I24.encode(&samples, &mut bytes[..12]);
        assert_eq!(bytes[..12], [0, 0, 128, 0, 0, 0, 0, 0, 64, 255, 255, 127]);
        Format::I16.encode(&samples, &mut bytes[..8]);
        assert_eq!(bytes[..8], [0, 128, 0, 0, 0, 64, 255, 127]);
        Format::I32.encode(&samples, &mut bytes);
        assert_eq!(bytes[12..], i32::MAX.to_le_bytes());
        Format::Float.encode(&samples, &mut bytes);
        assert_eq!(bytes[8..12], 0.5_f32.to_le_bytes());
    }
}
