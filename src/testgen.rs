//! Генерация синтетических аудиофайлов для разработки и тестов.
//!
//! FLAC пишется минимальным кодировщиком (VERBATIM-подкадры, корректные CRC),
//! чтобы тесты не зависели от внешних утилит.

use std::f64::consts::PI;
use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::Result;

struct BitWriter {
    bytes: Vec<u8>,
    acc: u64,
    nbits: u32,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            acc: 0,
            nbits: 0,
        }
    }
    fn put(&mut self, value: u64, bits: u32) {
        for i in (0..bits).rev() {
            self.acc = (self.acc << 1) | ((value >> i) & 1);
            self.nbits += 1;
            if self.nbits == 8 {
                self.bytes.push(self.acc as u8);
                self.acc = 0;
                self.nbits = 0;
            }
        }
    }
    fn align(&mut self) {
        while self.nbits != 0 {
            self.put(0, 1);
        }
    }
}

fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 { (crc << 1) ^ 0x07 } else { crc << 1 };
        }
    }
    crc
}

fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn utf8_coded(n: u64) -> Vec<u8> {
    if n < 0x80 {
        return vec![n as u8];
    }
    let mut bytes_needed = 2;
    while n >= (1u64 << (5 * bytes_needed + 1)) {
        bytes_needed += 1;
    }
    let mut out = vec![0u8; bytes_needed];
    let mut v = n;
    for i in (1..bytes_needed).rev() {
        out[i] = 0x80 | (v & 0x3F) as u8;
        v >>= 6;
    }
    let lead_mask: u8 = !(0xFFu8 >> bytes_needed);
    out[0] = lead_mask | v as u8;
    out
}

/// Синтетический сигнал: синус с плавным нарастанием/спадом.
pub fn sine_samples(rate: u32, channels: usize, secs: f64, freq: f64, amp: f64) -> Vec<f64> {
    let frames = (rate as f64 * secs).round() as usize;
    let mut out = Vec::with_capacity(frames * channels);
    for i in 0..frames {
        let v = amp * (2.0 * PI * freq * i as f64 / rate as f64).sin();
        for _ in 0..channels {
            out.push(v);
        }
    }
    out
}

/// Только для тестов: FLAC без обложки.
#[cfg(test)]
pub fn write_flac(
    path: &Path,
    rate: u32,
    bits: u32,
    channels: usize,
    samples: &[f64],
    tags: &[(&str, &str)],
) -> Result<()> {
    write_flac_with_picture(path, rate, bits, channels, samples, tags, None)
}

/// PNG-обложка для синтетики (градиент заданного цвета).
pub fn cover_png(size: u32, rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_fn(size, size, |x, y| {
        let k = (x + y) as f32 / (2 * size) as f32;
        image::Rgb([
            (rgb[0] as f32 * (0.4 + 0.6 * k)) as u8,
            (rgb[1] as f32 * (0.4 + 0.6 * k)) as u8,
            (rgb[2] as f32 * (0.4 + 0.6 * k)) as u8,
        ])
    });
    let mut out = Vec::new();
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("png");
    out
}

/// То же, с блоком PICTURE (лицевая обложка, PNG) — как у реальных релизов.
#[allow(clippy::too_many_arguments)]
pub fn write_flac_with_picture(
    path: &Path,
    rate: u32,
    bits: u32,
    channels: usize,
    samples: &[f64],
    tags: &[(&str, &str)],
    picture_png: Option<&[u8]>,
) -> Result<()> {
    assert!((1..=8).contains(&channels) && (bits == 16 || bits == 24));
    let frames_total = samples.len() / channels;
    let block = 4096usize;
    let mut out = Vec::new();
    out.extend_from_slice(b"fLaC");

    // STREAMINFO
    let mut si = BitWriter::new();
    si.put(block as u64, 16);
    si.put(block as u64, 16);
    si.put(0, 24);
    si.put(0, 24);
    si.put(rate as u64, 20);
    si.put((channels - 1) as u64, 3);
    si.put((bits - 1) as u64, 5);
    si.put(frames_total as u64, 36);
    si.put(0, 64);
    si.put(0, 64);
    let last_si = tags.is_empty() && picture_png.is_none();
    out.push(if last_si { 0x80 } else { 0x00 });
    out.extend_from_slice(&(si.bytes.len() as u32).to_be_bytes()[1..]);
    out.extend_from_slice(&si.bytes);

    if !tags.is_empty() {
        let mut vc = Vec::new();
        let vendor = b"xx-player testgen";
        vc.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
        vc.extend_from_slice(vendor);
        vc.extend_from_slice(&(tags.len() as u32).to_le_bytes());
        for (k, v) in tags {
            let s = format!("{k}={v}");
            vc.extend_from_slice(&(s.len() as u32).to_le_bytes());
            vc.extend_from_slice(s.as_bytes());
        }
        out.push(if picture_png.is_none() { 0x80 | 4 } else { 4 });
        out.extend_from_slice(&(vc.len() as u32).to_be_bytes()[1..]);
        out.extend_from_slice(&vc);
    }
    if let Some(png) = picture_png {
        let mut pb = Vec::new();
        pb.extend_from_slice(&3u32.to_be_bytes()); // лицевая обложка
        let mime = b"image/png";
        pb.extend_from_slice(&(mime.len() as u32).to_be_bytes());
        pb.extend_from_slice(mime);
        pb.extend_from_slice(&0u32.to_be_bytes()); // описание
        for v in [0u32, 0, 24, 0] {
            pb.extend_from_slice(&v.to_be_bytes());
        }
        pb.extend_from_slice(&(png.len() as u32).to_be_bytes());
        pb.extend_from_slice(png);
        out.push(0x80 | 6);
        out.extend_from_slice(&(pb.len() as u32).to_be_bytes()[1..]);
        out.extend_from_slice(&pb);
    }

    let scale = ((1i64 << (bits - 1)) - 1) as f64;
    let ch_code: u64 = (channels - 1) as u64;
    let size_code: u64 = if bits == 16 { 0b100 } else { 0b110 };
    for (frame_no, start) in (0..frames_total).step_by(block).enumerate() {
        let n = block.min(frames_total - start);
        let mut w = BitWriter::new();
        w.put(0b11111111111110, 14);
        w.put(0, 1);
        w.put(0, 1); // фиксированный размер блока
        w.put(0b0111, 4); // размер блока: 16 бит в конце заголовка
        w.put(0b0000, 4); // частота из STREAMINFO
        w.put(ch_code, 4);
        w.put(size_code, 3);
        w.put(0, 1);
        for b in utf8_coded(frame_no as u64) {
            w.put(b as u64, 8);
        }
        w.put((n - 1) as u64, 16);
        let crc = crc8(&w.bytes);
        w.put(crc as u64, 8);
        for ch in 0..channels {
            w.put(0, 1);
            w.put(0b000001, 6); // VERBATIM
            w.put(0, 1);
            for i in 0..n {
                let v = (samples[(start + i) * channels + ch].clamp(-1.0, 1.0) * scale).round() as i64;
                w.put((v as u64) & ((1u64 << bits) - 1), bits);
            }
        }
        w.align();
        let crc = crc16(&w.bytes);
        w.put(crc as u64, 16);
        out.extend_from_slice(&w.bytes);
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, out)?;
    Ok(())
}

#[cfg(test)]
pub fn write_flac_sine(
    path: &Path,
    rate: u32,
    bits: u32,
    channels: usize,
    secs: f64,
    freq: f64,
    tags: &[(&str, &str)],
) -> Result<()> {
    let s = sine_samples(rate, channels, secs, freq, 0.5);
    write_flac(path, rate, bits, channels, &s, tags)
}

pub fn write_wav(path: &Path, rate: u32, bits: u16, channels: usize, samples: &[f64]) -> Result<()> {
    let bytes_per = (bits / 8) as usize;
    let data_len = samples.len() * bytes_per;
    let mut f = Vec::with_capacity(44 + data_len);
    f.extend_from_slice(b"RIFF");
    f.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    f.extend_from_slice(b"WAVEfmt ");
    f.extend_from_slice(&16u32.to_le_bytes());
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&(channels as u16).to_le_bytes());
    f.extend_from_slice(&rate.to_le_bytes());
    f.extend_from_slice(&(rate * channels as u32 * bytes_per as u32).to_le_bytes());
    f.extend_from_slice(&((channels * bytes_per) as u16).to_le_bytes());
    f.extend_from_slice(&bits.to_le_bytes());
    f.extend_from_slice(b"data");
    f.extend_from_slice(&(data_len as u32).to_le_bytes());
    let scale = ((1i64 << (bits - 1)) - 1) as f64;
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * scale).round() as i32;
        f.extend_from_slice(&v.to_le_bytes()[..bytes_per]);
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut file = fs::File::create(path)?;
    file.write_all(&f)?;
    Ok(())
}

pub fn write_wav_sine(path: &Path, rate: u32, bits: u16, channels: usize, secs: f64, freq: f64) -> Result<()> {
    write_wav(
        path,
        rate,
        bits,
        channels,
        &sine_samples(rate, channels, secs, freq, 0.5),
    )
}

/// Небольшая демонстрационная медиатека: два исполнителя, Hi-Res и CD-качество,
/// Unicode и пробелы в путях, плюс один повреждённый файл.
/// Исполнитель, альбом, частота, разрядность, треки (название, частота тона).
type DemoAlbum = (&'static str, &'static str, u32, u32, &'static [(&'static str, f64)]);

pub fn generate_demo_library(root: &Path) -> Result<Vec<std::path::PathBuf>> {
    let mut made = Vec::new();
    let albums: [DemoAlbum; 3] = [
        (
            "Синтетика",
            "Тоны (Hi-Res)",
            96_000,
            24,
            &[("Ля 440", 440.0), ("До 523", 523.25), ("Ми 659", 659.25)],
        ),
        (
            "Синтетика",
            "Низы",
            44_100,
            16,
            &[("Бас 62 Гц", 62.0), ("Бас 125 Гц", 125.0)],
        ),
        (
            "Test Tones",
            "Sweep Points",
            48_000,
            24,
            &[("1 kHz", 1000.0), ("8 kHz", 8000.0)],
        ),
    ];
    // Обложки: у первого альбома — встроенная (PICTURE), у второго — cover.png в папке, у третьего нет.
    let embedded = cover_png(96, [0, 180, 230]);
    fs::create_dir_all(root.join("Синтетика").join("Низы"))?;
    fs::write(
        root.join("Синтетика").join("Низы").join("cover.png"),
        cover_png(96, [230, 120, 20]),
    )?;
    for (ai, (artist, album, rate, bits, tracks)) in albums.into_iter().enumerate() {
        for (i, (title, freq)) in tracks.iter().enumerate() {
            let no = (i + 1).to_string();
            let p = root.join(artist).join(album).join(format!("{:02} {title}.flac", i + 1));
            write_flac_with_picture(
                &p,
                rate,
                bits,
                2,
                &sine_samples(rate, 2, 6.0, *freq, 0.5),
                &[
                    ("TITLE", title),
                    ("ARTIST", artist),
                    ("ALBUM", album),
                    ("TRACKNUMBER", &no),
                    ("DISCNUMBER", "1"),
                    ("REPLAYGAIN_TRACK_GAIN", "-3.50 dB"),
                    ("REPLAYGAIN_TRACK_PEAK", "0.5"),
                ],
                (ai == 0).then_some(embedded.as_slice()),
            )?;
            made.push(p);
        }
    }
    let w = root.join("Без тегов").join("wav тест 440.wav");
    write_wav_sine(&w, 44_100, 16, 2, 4.0, 440.0)?;
    made.push(w);
    let broken = root.join("Без тегов").join("повреждённый.flac");
    fs::write(&broken, b"fLaC\0\0garbage")?;
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_coding_matches_flac_spec() {
        assert_eq!(utf8_coded(0), vec![0]);
        assert_eq!(utf8_coded(127), vec![127]);
        assert_eq!(utf8_coded(128), vec![0xC2, 0x80]);
        assert_eq!(utf8_coded(0x800), vec![0xE0, 0xA0, 0x80]);
    }

    #[test]
    fn crc_reference_values() {
        assert_eq!(crc8(b"123456789"), 0xF4);
        assert_eq!(crc16(b"123456789"), 0xFEE8);
    }
}
