//! Bounded, streaming readers for DSF and uncompressed DSDIFF.
use anyhow::{Result, bail, ensure};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const TAPS_BYTES: usize = 64;
const SILENCE: u8 = 0x69;
pub(super) const DOP_SILENCE: u16 = u16::from_be_bytes([SILENCE; 2]);

enum Layout {
    Dsf { block: usize, reversed: bool },
    Dff,
}

pub struct Dsd {
    reader: BufReader<File>,
    layout: Layout,
    offset: u64,
    frames: u64,
    frame: u64,
    pub rate: u32,
    pub channels: usize,
    cached_group: Option<u64>,
    cache: Vec<u8>,
    lut: Vec<[f32; 256]>,
    history: [[u8; TAPS_BYTES]; 2],
    cursor: usize,
    dop: bool,
}

pub fn is_dsd(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dsf") || e.eq_ignore_ascii_case("dff"))
}

impl Dsd {
    pub fn open(path: &Path) -> Result<Self> {
        let mut reader = BufReader::new(File::open(path)?);
        let length = reader.get_ref().metadata()?.len();
        let mut tag = [0; 4];
        reader.read_exact(&mut tag)?;
        reader.rewind()?;
        let (layout, offset, frames, rate, channels) = match &tag {
            b"DSD " => dsf(&mut reader, length)?,
            b"FRM8" => dff(&mut reader, length)?,
            _ => bail!("Unrecognized DSD container"),
        };
        ensure!(matches!(channels, 1 | 2), "DSD playback supports mono and stereo");
        ensure!(
            matches!(
                rate,
                2_822_400 | 3_072_000 | 5_644_800 | 6_144_000 | 11_289_600 | 12_288_000
            ),
            "Unsupported DSD rate"
        );
        ensure!(frames > 0, "Empty DSD stream");
        let cache = match layout {
            Layout::Dsf { block, .. } => vec![0; block * channels],
            Layout::Dff => Vec::new(),
        };
        let mut reader = Self {
            reader,
            layout,
            offset,
            frames,
            frame: 0,
            rate,
            channels,
            cached_group: None,
            cache,
            lut: pcm_table(rate),
            history: [[SILENCE; TAPS_BYTES]; 2],
            cursor: 0,
            dop: false,
        };
        reader.seek(0.0)?;
        Ok(reader)
    }

    pub fn duration(&self) -> f64 {
        self.frames as f64 * 16.0 / self.rate as f64
    }

    pub fn set_dop(&mut self) {
        self.dop = true;
    }

    pub fn seek(&mut self, seconds: f64) -> Result<f64> {
        self.frame = ((seconds * self.rate as f64 / 16.0).round() as u64).min(self.frames);
        self.history.fill([SILENCE; TAPS_BYTES]);
        self.cursor = 0;
        if matches!(self.layout, Layout::Dff) {
            self.reader
                .seek(SeekFrom::Start(self.offset + self.frame * 2 * self.channels as u64))?;
        }
        Ok(self.frame as f64 * 16.0 / self.rate as f64)
    }

    fn bytes(&mut self, index: u64) -> Result<[u8; 2]> {
        let mut bytes = [0; 2];
        match self.layout {
            Layout::Dff => self.reader.read_exact(&mut bytes[..self.channels])?,
            Layout::Dsf { block, reversed } => {
                let group = index / block as u64;
                if self.cached_group != Some(group) {
                    self.reader
                        .seek(SeekFrom::Start(self.offset + group * self.cache.len() as u64))?;
                    self.reader.read_exact(&mut self.cache)?;
                    self.cached_group = Some(group);
                }
                let i = index as usize % block;
                for (ch, byte) in bytes.iter_mut().take(self.channels).enumerate() {
                    let data = self.cache[ch * block + i];
                    *byte = if reversed { data.reverse_bits() } else { data };
                }
            }
        }
        Ok(bytes)
    }

    pub fn decode(&mut self, buf: &mut Vec<f32>) -> Result<bool> {
        buf.clear();
        for _ in 0..2048 {
            if self.frame == self.frames {
                break;
            }
            let a = self.bytes(self.frame * 2)?;
            let b = self.bytes(self.frame * 2 + 1)?;
            if self.dop {
                for ch in 0..self.channels {
                    buf.push(f32::from(u16::from_be_bytes([a[ch], b[ch]])));
                }
            } else {
                for ch in 0..self.channels {
                    let ring = &mut self.history[ch];
                    ring[self.cursor] = a[ch];
                    ring[(self.cursor + 1) % TAPS_BYTES] = b[ch];
                    let next = (self.cursor + 2) % TAPS_BYTES;
                    let value = self
                        .lut
                        .iter()
                        .enumerate()
                        .map(|(i, table)| table[ring[(next + i) % TAPS_BYTES] as usize])
                        .sum::<f32>();
                    buf.push(value.clamp(-1.0, 1.0));
                }
                self.cursor = (self.cursor + 2) % TAPS_BYTES;
            }
            self.frame += 1;
        }
        Ok(!buf.is_empty())
    }
}

pub(super) fn dop_sample(payload: u16, odd: bool) -> f32 {
    let signed = (if odd { -0x06_0000 } else { 0x05_0000 }) | i32::from(payload);
    signed as f32 / 8_388_608.0
}

fn pcm_table(rate: u32) -> Vec<[f32; 256]> {
    let len = TAPS_BYTES * 8;
    let fc = 26_000.0 / rate as f64;
    let pi = std::f64::consts::PI;
    let mut taps = Vec::with_capacity(len);
    for i in 0..len {
        let x = i as f64 - (len - 1) as f64 / 2.0;
        let phase = 2.0 * pi * i as f64 / (len - 1) as f64;
        let window = 0.42 - 0.5 * phase.cos() + 0.08 * (2.0 * phase).cos();
        taps.push((2.0 * pi * fc * x).sin() / (pi * x) * window);
    }
    let sum: f64 = taps.iter().sum();
    taps.as_chunks::<8>()
        .0
        .iter()
        .map(|tap| {
            std::array::from_fn(|value| {
                (tap.iter()
                    .enumerate()
                    .map(|(i, w)| if value & (128 >> i) == 0 { -w } else { *w })
                    .sum::<f64>()
                    / sum) as f32
            })
        })
        .collect()
}

type Info = (Layout, u64, u64, u32, usize);

fn chunk(reader: &mut BufReader<File>, bound: u64, little: bool) -> Result<([u8; 4], u64, u64)> {
    let start = reader.stream_position()?;
    ensure!(bound.saturating_sub(start) >= 12, "Incomplete DSD chunk");
    let mut header = [0; 12];
    reader.read_exact(&mut header)?;
    let length: [u8; 8] = header[4..].try_into()?;
    let offset = start + 12;
    let size = if little {
        u64::from_le_bytes(length).checked_sub(12)
    } else {
        Some(u64::from_be_bytes(length))
    };
    let Some(size) = size.filter(|&size| size <= bound - offset) else {
        bail!("Invalid DSD chunk length");
    };
    Ok((header[..4].try_into()?, offset, size))
}

fn dsf(reader: &mut BufReader<File>, length: u64) -> Result<Info> {
    let (tag, offset, size) = chunk(reader, length, true)?;
    ensure!(&tag == b"DSD " && size == 16, "Invalid DSF header");
    reader.seek(SeekFrom::Start(offset + size))?;
    let (tag, offset, size) = chunk(reader, length, true)?;
    ensure!(&tag == b"fmt " && size >= 40, "Missing DSF format chunk");
    let mut fmt = [0; 40];
    reader.read_exact(&mut fmt)?;
    let le = |i: usize| u32::from_le_bytes([fmt[i], fmt[i + 1], fmt[i + 2], fmt[i + 3]]);
    ensure!(le(0) == 1 && le(4) == 0, "Unsupported DSF format");
    let channels = le(12) as usize;
    let rate = le(16);
    let order = le(20);
    let frames = u64::from_le_bytes(fmt[24..32].try_into()?) / 16;
    let block = le(32) as usize;
    ensure!(
        matches!(channels, 1 | 2) && matches!(order, 1 | 8) && (1..=1_048_576).contains(&block),
        "Invalid DSF channel or block layout"
    );
    reader.seek(SeekFrom::Start(offset + size))?;
    let (tag, offset, size) = chunk(reader, length, true)?;
    let bytes = frames * 2;
    let expected = bytes.div_ceil(block as u64).checked_mul((block * channels) as u64);
    ensure!(
        &tag == b"data" && expected.is_some_and(|n| n <= size),
        "Incomplete DSF audio"
    );
    Ok((
        Layout::Dsf {
            block,
            reversed: order == 1,
        },
        offset,
        frames,
        rate,
        channels,
    ))
}

fn dff(reader: &mut BufReader<File>, length: u64) -> Result<Info> {
    let (tag, offset, size) = chunk(reader, length, false)?;
    let mut form = [0; 4];
    ensure!(&tag == b"FRM8" && size >= 4, "Invalid DSDIFF header");
    reader.read_exact(&mut form)?;
    ensure!(&form == b"DSD ", "Unsupported DSDIFF form");
    let bound = offset + size;
    let (mut audio, mut rate, mut channels, mut uncompressed) = (None, 0, 0, false);
    while reader.stream_position()? < bound {
        let (tag, offset, size) = chunk(reader, bound, false)?;
        if &tag == b"PROP" && size >= 4 {
            reader.read_exact(&mut form)?;
            let prop_end = offset + size;
            if &form == b"SND " {
                while reader.stream_position()? < prop_end {
                    let (key, start, len) = chunk(reader, prop_end, false)?;
                    match &key {
                        b"FS  " if len >= 4 => {
                            reader.read_exact(&mut form)?;
                            rate = u32::from_be_bytes(form);
                        }
                        b"CHNL" if len >= 2 => {
                            let mut data = [0; 2];
                            reader.read_exact(&mut data)?;
                            channels = u16::from_be_bytes(data) as usize;
                        }
                        b"CMPR" if len >= 4 => {
                            reader.read_exact(&mut form)?;
                            uncompressed = &form == b"DSD ";
                        }
                        _ => {}
                    }
                    reader.seek(SeekFrom::Start(start + len + len % 2))?;
                }
            }
        } else if &tag == b"DSD " {
            audio = Some((offset, size));
        }
        reader.seek(SeekFrom::Start(offset + size + size % 2))?;
    }
    ensure!(
        uncompressed && matches!(channels, 1 | 2),
        "Compressed DST and multichannel DSDIFF are unsupported"
    );
    let Some((offset, bytes)) = audio else {
        bail!("Missing DSDIFF audio");
    };
    Ok((Layout::Dff, offset, bytes / (2 * channels) as u64, rate, channels))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn dop_words_preserve_payload_and_alternate_markers() {
        for (odd, expected) in [(false, 0x051234), (true, -0x05edcc)] {
            assert_eq!((dop_sample(0x1234, odd) * 8_388_608.0) as i32, expected);
        }
        let table = pcm_table(2_822_400);
        assert!(table.iter().map(|row| row[SILENCE as usize]).sum::<f32>().abs() < 0.01);
    }

    fn dsf_chunk(tag: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
        [tag.as_slice(), &((bytes.len() + 12) as u64).to_le_bytes(), bytes].concat()
    }

    fn dff_chunk(tag: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
        let mut out = [tag.as_slice(), &(bytes.len() as u64).to_be_bytes(), bytes].concat();
        if !bytes.len().is_multiple_of(2) {
            out.push(0);
        }
        out
    }

    #[test]
    fn dsf_and_dff_decode_and_seek_by_frames() {
        let dir = tempfile::tempdir().unwrap();
        let dsf_path = dir.path().join("tone.dsf");
        let mut fmt: Vec<u8> = [1_u32, 0, 2, 2, 2_822_400, 1]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        fmt.extend(32_u64.to_le_bytes());
        fmt.extend(4_u32.to_le_bytes());
        fmt.extend(0_u32.to_le_bytes());
        fs::write(
            &dsf_path,
            [
                dsf_chunk(b"DSD ", &[0; 16]),
                dsf_chunk(b"fmt ", &fmt),
                dsf_chunk(b"data", &[0x48, 0x2c, 0x6a, 0x1e, 0xf0, 0x57, 0x3a, 0x7d]),
            ]
            .concat(),
        )
        .unwrap();
        let dff_path = dir.path().join("tone.dff");
        let prop = [
            b"SND ".to_vec(),
            dff_chunk(b"FS  ", &2_822_400_u32.to_be_bytes()),
            dff_chunk(b"CHNL", &2_u16.to_be_bytes()),
            dff_chunk(b"CMPR", b"DSD "),
        ]
        .concat();
        let form = [
            b"DSD ".to_vec(),
            dff_chunk(b"PROP", &prop),
            dff_chunk(b"DSD ", &[0x12, 0x0f, 0x34, 0xea, 0x56, 0x5c, 0x78, 0xbe]),
        ]
        .concat();
        fs::write(&dff_path, dff_chunk(b"FRM8", &form)).unwrap();
        for path in [&dsf_path, &dff_path] {
            let mut dsd = Dsd::open(path).unwrap();
            let mut out = Vec::new();
            assert!(dsd.decode(&mut out).unwrap());
            assert_eq!(out.len(), 4);
            assert!(out.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
            dsd.seek(0.0).unwrap();
            dsd.set_dop();
            assert!(dsd.decode(&mut out).unwrap());
            assert_eq!(out[0], f32::from(0x1234_u16));
            assert_eq!(out[2], f32::from(0x5678_u16));
            dsd.seek(1.0 / 176_400.0).unwrap();
            assert!(dsd.decode(&mut out).unwrap());
            assert_eq!(out.len(), 2);
            assert_eq!(out[0], f32::from(0x5678_u16));
        }
    }
}
