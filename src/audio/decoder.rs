//! Потоковое декодирование через Symphonia (FLAC, WAV, MP3, Ogg Vorbis, ALAC, AIFF…).

use std::fs::File;
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use symphonia::core::codecs::audio::{AudioCodecId, AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase, Timestamp};

/// Параметры исходника, как они есть в файле.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SourceInfo {
    pub codec: String,
    pub sample_rate: u32,
    pub bits_per_sample: Option<u32>,
    pub channels: usize,
    pub sample_format: String,
    pub duration_secs: Option<f64>,
}

pub struct Decoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
    pub info: SourceInfo,
    buf: Vec<f32>,
    /// Позиция (сек) первого кадра последнего блока.
    pub last_pts_secs: f64,
    eof: bool,
    pub decode_errors: u32,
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
        CODEC_ID_MP3 => "MP3".into(),
        CODEC_ID_AAC => "AAC".into(),
        _ => {
            // PCM-кодеки Symphonia лежат в диапазоне 0x100..0x200.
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
        let decoder = symphonia::default::get_codecs()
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
        };
        Ok(Self {
            track_id: track.id,
            format,
            decoder,
            time_base,
            info,
            buf: Vec::with_capacity(8192),
            last_pts_secs: 0.0,
            eof: false,
            decode_errors: 0,
        })
    }

    fn ts_to_secs(&self, ts: Timestamp) -> f64 {
        match self.time_base {
            Some(tb) => tb.calc_time_saturating(ts).as_secs_f64(),
            None => ts.get() as f64 / self.info.sample_rate as f64,
        }
    }

    /// Следующий блок interleaved f32 в каналах исходника. `None` — конец файла.
    pub fn next_block(&mut self) -> Result<Option<&[f32]>> {
        if self.eof {
            return Ok(None);
        }
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => {
                    self.eof = true;
                    return Ok(None);
                }
                Err(SymError::ResetRequired) => {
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
            match self.decoder.decode(&packet) {
                Ok(audio) => {
                    let n = audio.samples_interleaved();
                    if n == 0 {
                        continue;
                    }
                    self.buf.resize(n, 0.0);
                    audio.copy_to_slice_interleaved(&mut self.buf[..]);
                    self.last_pts_secs = pts;
                    return Ok(Some(&self.buf[..]));
                }
                Err(SymError::DecodeError(_)) | Err(SymError::IoError(_)) => {
                    // Повреждённый пакет: пропускаем, но не бесконечно.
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

    /// Перемотка. Возвращает фактическую позицию в секундах.
    pub fn seek(&mut self, secs: f64) -> Result<f64> {
        let secs = secs.max(0.0);
        let time = Time::try_from_secs_f64(secs).unwrap_or(Time::ZERO);
        let seeked = self
            .format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time,
                    track_id: Some(self.track_id),
                },
            )
            .map_err(|e| anyhow!("перемотка не удалась: {e}"))?;
        self.decoder.reset();
        self.eof = false;
        let actual = self.ts_to_secs(seeked.actual_ts);
        self.last_pts_secs = actual;
        Ok(actual)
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
    fn corrupt_file_gives_clear_error() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("broken.flac");
        std::fs::write(&p, b"this is not audio at all").unwrap();
        let e = Decoder::open(&p).err().expect("должна быть ошибка");
        assert!(e.to_string().contains("формат"), "{e}");
    }
}
