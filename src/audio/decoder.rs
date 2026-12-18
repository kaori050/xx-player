//! Streaming decoding with Symphonia (FLAC, WAV, MP3, Opus, Vorbis, ALAC, AIFF…).

use std::fs::File;
use std::path::Path;
use std::sync::OnceLock;

use anyhow::{Context, Result, anyhow};
use symphonia::core::codecs::audio::well_known::{CODEC_ID_ADPCM_IMA_WAV, CODEC_ID_ADPCM_MS, CODEC_ID_OPUS};
use symphonia::core::codecs::audio::{AudioCodecId, AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::common::Tier;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::well_known::FORMAT_ID_WAVE;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::packet::Packet;
use symphonia::core::units::{Time, TimeBase, Timestamp};

use super::adpcm_wave::AdpcmWave;

/// Source parameters as stored in the file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SourceInfo {
    pub codec: String,
    pub sample_rate: u32,
    pub bits_per_sample: Option<u32>,
    pub channels: usize,
    pub sample_format: String,
    pub duration_secs: Option<f64>,
    pub dsd_rate: Option<u32>,
}

pub struct Decoder {
    format: Option<Demuxer>,
    decoder: Option<Box<dyn AudioDecoder>>,
    dsd: Option<super::dsd::Dsd>,
    track_id: u32,
    time_base: Option<TimeBase>,
    pub info: SourceInfo,
    buf: Vec<f32>,
    exact_bits: Option<u32>,
    pcm: Vec<i32>,
    /// Position in seconds of the first frame of the last block.
    pub last_pts_secs: f64,
    skip_frames: usize,
    start_frame: u64,
    segment_frames: Option<u64>,
    remaining: Option<u64>,
    eof: bool,
    pub decode_errors: u32,
}

enum Demuxer {
    Standard(Box<dyn FormatReader>),
    Adpcm(AdpcmWave),
}

impl Demuxer {
    fn next_packet(&mut self) -> symphonia::core::errors::Result<Option<Packet>> {
        match self {
            Self::Standard(format) => format.next_packet(),
            Self::Adpcm(format) => format.next_packet(),
        }
    }
}

fn codecs() -> &'static CodecRegistry {
    static CODECS: OnceLock<CodecRegistry> = OnceLock::new();
    CODECS.get_or_init(|| {
        let mut registry = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut registry);
        registry.register_audio_decoder_at_tier::<symphonia_opus::OpusDecoder>(Tier::Fallback);
        registry
    })
}

fn codec_name(path: &Path, id: AudioCodecId) -> String {
    use symphonia::core::codecs::audio::well_known::*;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_uppercase();
    match id {
        CODEC_ID_FLAC => "FLAC".into(),
        CODEC_ID_ALAC => "ALAC".into(),
        CODEC_ID_VORBIS => "Vorbis".into(),
        CODEC_ID_OPUS => "Opus".into(),
        CODEC_ID_MP2 => "MP2".into(),
        CODEC_ID_MP3 => "MP3".into(),
        CODEC_ID_AAC => "AAC".into(),
        _ => {
            // Symphonia's PCM codec IDs are in the range 0x100..0x200.
            let hex = u32::from_str_radix(format!("{id}").trim_start_matches("0x"), 16).unwrap_or(0);
            if (0x100..0x200).contains(&hex) {
                format!("PCM {ext}")
            } else {
                ext
            }
        }
    }
}

impl Decoder {
    pub fn open(path: &Path) -> Result<Self> {
        let segment = crate::library::cue::Segment::parse(path);
        let path = crate::library::cue::source(path);
        if super::dsd::is_dsd(path) {
            anyhow::ensure!(segment.is_none(), "CUE segments are only supported for FLAC");
            let dsd = super::dsd::Dsd::open(path)?;
            let info = SourceInfo {
                codec: path
                    .extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_uppercase(),
                sample_rate: dsd.rate / 16,
                bits_per_sample: Some(1),
                channels: dsd.channels,
                sample_format: "DSD".into(),
                duration_secs: Some(dsd.duration()),
                dsd_rate: Some(dsd.rate),
            };
            return Ok(Self {
                format: None,
                decoder: None,
                dsd: Some(dsd),
                track_id: 0,
                time_base: None,
                info,
                buf: Vec::with_capacity(8192),
                exact_bits: None,
                pcm: Vec::new(),
                last_pts_secs: 0.0,
                skip_frames: 0,
                start_frame: 0,
                segment_frames: None,
                remaining: None,
                eof: false,
                decode_errors: 0,
            });
        }
        let file = File::open(path).with_context(|| format!("не удалось открыть {}", path.display()))?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let format = symphonia::default::get_probe()
            .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
            .map_err(|e| anyhow!("формат не распознан: {e}"))?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or_else(|| anyhow!("в файле нет аудиодорожки"))?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or_else(|| anyhow!("нет параметров аудиокодека"))?
            .clone();
        let decoder = codecs()
            .make_audio_decoder(&params, &AudioDecoderOptions::default())
            .map_err(|e| anyhow!("кодек не поддерживается: {e}"))?;
        let sample_rate = params.sample_rate.ok_or_else(|| anyhow!("неизвестна частота"))?;
        let channels = params.channels.as_ref().map(|c| c.count()).unwrap_or(2).max(1);
        let time_base = track.time_base;
        let duration_secs = match (track.num_frames, time_base) {
            (Some(n), Some(tb)) => tb.calc_time(Timestamp::new(n as i64)).map(|t| t.as_secs_f64()),
            (Some(n), None) => Some(n as f64 / sample_rate as f64),
            _ => None,
        };
        let info = SourceInfo {
            codec: codec_name(path, params.codec),
            sample_rate,
            bits_per_sample: params.bits_per_sample,
            channels,
            sample_format: params.sample_format.map(|f| format!("{f:?}")).unwrap_or_default(),
            duration_secs,
            dsd_rate: None,
        };
        let track_frames = track.num_frames;
        let track_id = track.id;
        let format = if format.format_info().format == FORMAT_ID_WAVE
            && matches!(params.codec, CODEC_ID_ADPCM_IMA_WAV | CODEC_ID_ADPCM_MS)
        {
            Demuxer::Adpcm(AdpcmWave::new(format.into_inner(), &params, channels, track_frames)?)
        } else {
            Demuxer::Standard(format)
        };
        let mut result = Self {
            track_id,
            format: Some(format),
            decoder: Some(decoder),
            dsd: None,
            time_base,
            info,
            buf: Vec::with_capacity(8192),
            exact_bits: None,
            pcm: Vec::new(),
            last_pts_secs: 0.0,
            skip_frames: 0,
            start_frame: 0,
            segment_frames: None,
            remaining: None,
            eof: false,
            decode_errors: 0,
        };
        if let Some(segment) = segment {
            let (start, end) = segment.frames(sample_rate);
            result.start_frame = start;
            let end = end.or(track_frames);
            if let Some(end) = end {
                anyhow::ensure!(
                    end > result.start_frame && track_frames.is_none_or(|n| end <= n),
                    "CUE: неверные границы"
                );
                let frames = end - result.start_frame;
                result.segment_frames = Some(frames);
                result.remaining = Some(frames);
                result.info.duration_secs = Some(frames as f64 / sample_rate as f64);
            }
            if result.start_frame > 0 {
                result.seek(0.0)?;
            }
        }
        Ok(result)
    }

    /// Check the codec identifier rather than the extension or container name.
    pub fn require_exact_pcm(&mut self) -> Result<u32> {
        use symphonia::core::codecs::audio::well_known::*;
        let params = self
            .decoder
            .as_ref()
            .context("DSD requires DoP for exact output")?
            .codec_params();
        let bits = match params.codec {
            CODEC_ID_FLAC | CODEC_ID_ALAC => params.bits_per_sample.or(self.info.bits_per_sample),
            CODEC_ID_PCM_S16LE | CODEC_ID_PCM_S16BE => Some(16),
            CODEC_ID_PCM_S24LE | CODEC_ID_PCM_S24BE => Some(24),
            _ => None,
        };
        let Some(bits @ (16 | 24)) = bits else {
            anyhow::bail!("Bit-perfect: требуется FLAC, ALAC или целочисленный PCM с разрядностью 16 или 24 бита");
        };
        anyhow::ensure!(
            (1..=2).contains(&self.info.channels),
            "Bit-perfect: поддерживаются моно и стерео"
        );
        self.exact_bits = Some(bits);
        Ok(bits)
    }

    pub fn set_dop(&mut self) -> Result<u32> {
        self.dsd.as_mut().context("DoP requires a DSD file")?.set_dop();
        Ok(24)
    }

    fn ts_to_secs(&self, ts: Timestamp) -> f64 {
        match self.time_base {
            Some(tb) => tb.calc_time_saturating(ts).as_secs_f64(),
            None => ts.get() as f64 / self.info.sample_rate as f64,
        }
    }

    /// Next interleaved f32 block in the source channel configuration. `None` means end of file.
    pub fn next_block(&mut self) -> Result<Option<&[f32]>> {
        if let Some(dsd) = &mut self.dsd {
            return Ok(dsd.decode(&mut self.buf)?.then_some(&self.buf));
        }
        if self.eof || self.remaining == Some(0) {
            return Ok(None);
        }
        loop {
            let packet = match self.format.as_mut().context("Missing audio reader")?.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => {
                    self.eof = true;
                    return Ok(None);
                }
                Err(SymError::ResetRequired) => {
                    anyhow::ensure!(self.exact_bits.is_none(), "Bit-perfect: формат потока изменился");
                    self.eof = true;
                    return Ok(None);
                }
                Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    self.eof = true;
                    return Ok(None);
                }
                Err(e) => return Err(anyhow!("ошибка чтения: {e}")),
            };
            if packet.track_id != self.track_id {
                continue;
            }
            let pts = self.ts_to_secs(packet.pts);
            let decoder = self.decoder.as_mut().context("Missing audio decoder")?;
            let trim_opus = decoder.codec_params().codec == CODEC_ID_OPUS;
            match decoder.decode(&packet) {
                Ok(audio) => {
                    let n = audio.samples_interleaved();
                    if n == 0 {
                        continue;
                    }
                    self.buf.resize(n, 0.0);
                    if let Some(bits) = self.exact_bits {
                        anyhow::ensure!(
                            audio.spec().rate() == self.info.sample_rate
                                && audio.spec().channels().count() == self.info.channels,
                            "Bit-perfect: параметры декодера изменились"
                        );
                        // Symphonia aligns integer samples to the most significant bits of i32.
                        // After this check, power-of-two normalization is reversible in f32.
                        self.pcm.resize(n, 0);
                        audio.copy_to_slice_interleaved(&mut self.pcm[..]);
                        let mask = (1_i32 << (32 - bits)) - 1;
                        for (&sample, out) in self.pcm.iter().zip(&mut self.buf) {
                            anyhow::ensure!(
                                sample & mask == 0,
                                "Bit-perfect: разрядность PCM не совпадает с заявленной"
                            );
                            *out = sample as f32 * (1.0 / 2147483648.0);
                        }
                    } else {
                        audio.copy_to_slice_interleaved(&mut self.buf[..]);
                    }
                    let frames = n / self.info.channels;
                    // The Opus decoder returns every frame; Ogg puts pre-skip and padding in the packet.
                    let (trim_start, end) = if trim_opus {
                        (
                            packet.trim_start.get() as usize,
                            frames.saturating_sub(packet.trim_end.get() as usize),
                        )
                    } else {
                        (0, frames)
                    };
                    let skip = self.skip_frames.max(trim_start).min(end);
                    self.skip_frames = self.skip_frames.saturating_sub(frames);
                    let offset = skip * self.info.channels;
                    if skip == end {
                        continue;
                    }
                    let available = (end - skip) * self.info.channels;
                    self.last_pts_secs = pts + (skip as f64 - self.start_frame as f64) / self.info.sample_rate as f64;
                    let count = if let Some(left) = &mut self.remaining {
                        let take = (*left).min((end - skip) as u64);
                        *left -= take;
                        take as usize * self.info.channels
                    } else {
                        available
                    };
                    return Ok(Some(&self.buf[offset..offset + count]));
                }
                Err(SymError::DecodeError(_)) | Err(SymError::IoError(_)) => {
                    anyhow::ensure!(self.exact_bits.is_none(), "Bit-perfect: повреждённый пакет");
                    // Skip damaged packets, but only up to the error limit.
                    self.decode_errors += 1;
                    if self.decode_errors > 500 {
                        return Err(anyhow!("слишком много ошибок декодирования"));
                    }
                    continue;
                }
                Err(e) => return Err(anyhow!("ошибка декодирования: {e}")),
            }
        }
    }

    /// Seek, returning the actual position in seconds.
    pub fn seek(&mut self, secs: f64) -> Result<f64> {
        if let Some(dsd) = &mut self.dsd {
            return dsd.seek(secs);
        }
        let rate = self.info.sample_rate as f64;
        let secs = secs.max(0.0) + self.start_frame as f64 / rate;
        let time = Time::try_from_secs_f64(secs).unwrap_or(Time::ZERO);
        let actual_ts = match self.format.as_mut().context("Missing audio reader")? {
            Demuxer::Standard(format) => {
                format
                    .seek(
                        SeekMode::Accurate,
                        SeekTo::Time {
                            time,
                            track_id: Some(self.track_id),
                        },
                    )
                    .map_err(|e| anyhow!("перемотка не удалась: {e}"))?
                    .actual_ts
            }
            Demuxer::Adpcm(format) => format.seek((secs * rate).round() as u64)?,
        };
        self.decoder.as_mut().context("Missing audio decoder")?.reset();
        self.eof = false;
        let actual = self.ts_to_secs(actual_ts);
        // Do not replay the beginning of a packet after releasing WASAPI while paused.
        self.skip_frames = ((secs - actual).max(0.0) * rate).round() as usize;
        self.last_pts_secs = (actual + self.skip_frames as f64 / rate - self.start_frame as f64 / rate).max(0.0);
        self.remaining = self
            .segment_frames
            .map(|frames| frames.saturating_sub((self.last_pts_secs * rate).round() as u64));
        Ok(self.last_pts_secs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testgen;

    #[test]
    fn decodes_flac_24bit_with_unicode_path() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("Папка с пробелами");
        std::fs::create_dir_all(&sub).unwrap();
        let p = sub.join("Трек №1 — тест.flac");
        testgen::write_flac_sine(&p, 96_000, 24, 2, 1.5, 1000.0, &[("TITLE", "Синус")]).unwrap();
        let mut d = Decoder::open(&p).unwrap();
        assert_eq!(d.info.codec, "FLAC");
        assert_eq!(d.info.sample_rate, 96_000);
        assert_eq!(d.info.bits_per_sample, Some(24));
        assert_eq!(d.info.channels, 2);
        assert!((d.info.duration_secs.unwrap() - 1.5).abs() < 0.01);
        let mut total = 0usize;
        let mut peak = 0.0f32;
        while let Some(b) = d.next_block().unwrap() {
            total += b.len();
            peak = b.iter().fold(peak, |m, s| m.max(s.abs()));
        }
        assert_eq!(total, 96_000 * 3 / 2 * 2);
        assert!((peak - 0.5).abs() < 0.01, "peak {peak}");
    }

    #[test]
    fn bit_perfect_refuses_32_bit_pcm_in_float_pipeline() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("32.wav");
        testgen::write_wav(&p, 48000, 32, 2, &[0.1; 2048]).unwrap();
        let mut d = Decoder::open(&p).unwrap();
        assert!(d.require_exact_pcm().is_err());
    }

    #[test]
    fn flac_resume_does_not_repeat_the_start_of_a_packet() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("resume.flac");
        testgen::write_flac_sine(&p, 48000, 16, 2, 1.0, 440.0, &[]).unwrap();
        let mut d = Decoder::open(&p).unwrap();
        let mut samples = Vec::new();
        while let Some(block) = d.next_block().unwrap() {
            samples.extend_from_slice(block);
        }
        let frame = 9437;
        d.seek(frame as f64 / 48000.0).unwrap();
        let next = d.next_block().unwrap().unwrap();
        assert_eq!(next, &samples[frame * 2..frame * 2 + next.len()]);
    }

    #[test]
    fn decodes_wav_and_seeks() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("tone 440.wav");
        testgen::write_wav_sine(&p, 44_100, 16, 2, 3.0, 440.0).unwrap();
        let mut d = Decoder::open(&p).unwrap();
        assert_eq!(d.info.sample_rate, 44_100);
        assert_eq!(d.info.bits_per_sample, Some(16));
        let pos = d.seek(2.0).unwrap();
        assert!((pos - 2.0).abs() < 0.05, "{pos}");
        let mut total = 0;
        while let Some(b) = d.next_block().unwrap() {
            total += b.len() / 2;
        }
        let rest = total as f64 / 44_100.0;
        assert!((rest - 1.0).abs() < 0.05, "осталось {rest}");
        let pos = d.seek(0.5).unwrap();
        assert!((pos - 0.5).abs() < 0.05);
        assert!(d.next_block().unwrap().is_some());
    }

    #[test]
    fn wav_adpcm_seek_matches_sequential_decoding() {
        const RATE: u32 = 8_000;
        const BLOCK_BYTES: u16 = 16;
        const BLOCKS: usize = 200;

        let dir = tempfile::tempdir().unwrap();
        for (tag, frames_per_block) in [(0x11_u16, 25_u16), (0x02, 20)] {
            let mut fmt = Vec::new();
            fmt.extend(tag.to_le_bytes());
            fmt.extend(1_u16.to_le_bytes()); // mono
            fmt.extend(RATE.to_le_bytes());
            fmt.extend((RATE * u32::from(BLOCK_BYTES) / u32::from(frames_per_block)).to_le_bytes());
            fmt.extend(BLOCK_BYTES.to_le_bytes());
            fmt.extend(4_u16.to_le_bytes());
            let extra_size: u16 = if tag == 0x11 { 2 } else { 32 };
            fmt.extend(extra_size.to_le_bytes());
            fmt.extend(frames_per_block.to_le_bytes());
            if tag == 0x02 {
                fmt.extend(7_u16.to_le_bytes());
                for coefficient in [256_i16, 0, 512, -256, 0, 0, 192, 64, 240, 0, 460, -208, 392, -232] {
                    fmt.extend(coefficient.to_le_bytes());
                }
            }

            let mut data = Vec::new();
            for idx in 0..BLOCKS {
                let mut block = [0; BLOCK_BYTES as usize];
                let seed = (100 + 10 * idx as i16).to_le_bytes();
                if tag == 0x11 {
                    block[..2].copy_from_slice(&seed);
                } else {
                    block[1] = 16; // initial delta
                    block[3..5].copy_from_slice(&seed);
                    block[5..7].copy_from_slice(&seed);
                }
                data.extend(block);
            }

            let mut wav = b"RIFF".to_vec();
            wav.extend(((4 + 8 + fmt.len() + 8 + data.len()) as u32).to_le_bytes());
            wav.extend(b"WAVEfmt ");
            wav.extend((fmt.len() as u32).to_le_bytes());
            wav.extend(fmt);
            wav.extend(b"data");
            wav.extend((data.len() as u32).to_le_bytes());
            wav.extend(data);
            let path = dir.path().join(format!("adpcm-{tag}.wav"));
            std::fs::write(&path, wav).unwrap();

            let mut decoder = Decoder::open(&path).unwrap();
            let mut samples = Vec::new();
            while let Some(block) = decoder.next_block().unwrap() {
                samples.extend_from_slice(block);
            }
            assert_eq!(samples.len(), BLOCKS * usize::from(frames_per_block));
            assert_ne!(samples[0], samples[samples.len() / 2]);
            for frame in [samples.len() / 2 + 3, 11, samples.len() - 3] {
                let time = frame as f64 / f64::from(RATE);
                assert!((decoder.seek(time).unwrap() - time).abs() < 1e-8);
                let block = decoder.next_block().unwrap().unwrap();
                assert_eq!(block, &samples[frame..frame + block.len()]);
            }
        }
    }

    #[test]
    fn corrupt_file_gives_clear_error() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("broken.flac");
        std::fs::write(&p, b"this is not audio at all").unwrap();
        let e = Decoder::open(&p).err().expect("должна быть ошибка");
        assert!(e.to_string().contains("формат"), "{e}");
    }
}
