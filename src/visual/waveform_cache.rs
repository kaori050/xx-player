use std::fs::{self, File, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{TrackWaveform, WAVEFORM_BINS, analyze_waveform};

const HEADER: &[u8; 8] = b"XXWAVE01";
const SLOTS: usize = 512;
const PEAKS_OFFSET: usize = 26;
const CHECKSUM_OFFSET: usize = PEAKS_OFFSET + WAVEFORM_BINS;
const SLOT_BYTES: usize = CHECKSUM_OFFSET + 8;
const LIMIT: u64 = (HEADER.len() + SLOTS * SLOT_BYTES) as u64;

struct Key {
    path: u64,
    stamp: u64,
}

fn hash(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn stamp(source: &Path) -> Option<u64> {
    let metadata = fs::metadata(source).ok()?;
    metadata.is_file().then_some(hash((
        metadata.len(),
        metadata.modified().ok()?,
        metadata.created().ok(),
    )))
}

impl Key {
    fn offset(&self) -> u64 {
        // A collision evicts one slot. Lookups and inserts never scan the cache.
        HEADER.len() as u64 + (self.path % SLOTS as u64) * SLOT_BYTES as u64
    }

    fn read(&self, cache: &Path) -> Option<TrackWaveform> {
        let mut file = open_cache(cache, false)?;
        file.try_lock_shared().ok()?;
        check_header(&mut file, false)?;
        let mut bytes = [0; SLOT_BYTES];
        file.seek(SeekFrom::Start(self.offset())).ok()?;
        file.read_exact(&mut bytes).ok()?;
        let stored_path = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        let stored_stamp = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
        let checksum = u64::from_le_bytes(bytes[CHECKSUM_OFFSET..].try_into().unwrap());
        if stored_path != self.path || stored_stamp != self.stamp || checksum != hash(&bytes[..CHECKSUM_OFFSET]) {
            return None;
        }
        let duration = f64::from_le_bytes(bytes[16..24].try_into().unwrap());
        let count = u16::from_le_bytes(bytes[24..26].try_into().unwrap()) as usize;
        if !duration.is_finite() || duration <= 0.0 || !(1..=WAVEFORM_BINS).contains(&count) {
            return None;
        }
        Some(TrackWaveform {
            peaks: bytes[PEAKS_OFFSET..PEAKS_OFFSET + count].to_vec(),
            duration,
        })
    }

    fn write(&self, cache: &Path, wave: &TrackWaveform) -> Option<()> {
        let mut file = open_cache(cache, true)?;
        file.try_lock().ok()?;
        check_header(&mut file, true)?;
        let mut bytes = [0; SLOT_BYTES];
        bytes[..8].copy_from_slice(&self.path.to_le_bytes());
        bytes[8..16].copy_from_slice(&self.stamp.to_le_bytes());
        bytes[16..24].copy_from_slice(&wave.duration.to_le_bytes());
        bytes[24..26].copy_from_slice(&(wave.peaks.len() as u16).to_le_bytes());
        bytes[PEAKS_OFFSET..PEAKS_OFFSET + wave.peaks.len()].copy_from_slice(&wave.peaks);
        let checksum = hash(&bytes[..CHECKSUM_OFFSET]).to_le_bytes();
        bytes[CHECKSUM_OFFSET..].copy_from_slice(&checksum);
        file.seek(SeekFrom::Start(self.offset())).ok()?;
        file.write_all(&bytes).ok()
    }
}

fn open_cache(path: &Path, write: bool) -> Option<File> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => {}
        Err(error) if write && error.kind() == std::io::ErrorKind::NotFound => {}
        _ => return None,
    }
    let mut options = OpenOptions::new();
    options.read(true).write(write).create(write);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

fn check_header(file: &mut File, initialize: bool) -> Option<()> {
    match file.metadata().ok()?.len() {
        0 if initialize => file.write_all(HEADER).ok(),
        bytes if (HEADER.len() as u64..=LIMIT).contains(&bytes) => {
            let mut found = [0; HEADER.len()];
            file.read_exact(&mut found).ok()?;
            (&found == HEADER).then_some(())
        }
        _ => None,
    }
}

pub fn analyze(cache: &Path, track: &Path, cancel: &AtomicBool) -> anyhow::Result<TrackWaveform> {
    anyhow::ensure!(!cancel.load(Ordering::Relaxed), "Analysis canceled");
    let source = crate::library::cue::source(track);
    // The full track key also distinguishes tracks from the same CUE image.
    let key = stamp(source).map(|stamp| Key {
        path: hash(track),
        stamp,
    });
    if let Some(wave) = key.as_ref().and_then(|key| key.read(cache)) {
        return Ok(wave);
    }

    let wave = analyze_waveform(track, cancel)?;
    if let Some(key) = key
        && !cancel.load(Ordering::Relaxed)
        && stamp(source) == Some(key.stamp)
    {
        let _ = key.write(cache, &wave);
    }
    Ok(wave)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_hit_avoids_decoding_and_source_edits_invalidate_it() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("waveforms.bin");
        let track = dir.path().join("example.wav");
        fs::write(&track, b"not audio").unwrap();
        let key = Key {
            path: hash(&track),
            stamp: stamp(&track).unwrap(),
        };
        let wave = TrackWaveform {
            peaks: vec![0, 90, 255],
            duration: 12.25,
        };
        key.write(&cache, &wave).unwrap();
        let cancel = AtomicBool::new(false);
        let found = analyze(&cache, &track, &cancel).unwrap();
        assert_eq!(found.peaks, wave.peaks);
        assert_eq!(found.duration, wave.duration);
        fs::write(&track, b"changed size, still not audio").unwrap();
        assert!(analyze(&cache, &track, &cancel).is_err());
    }

    #[test]
    fn file_is_bounded_and_bad_slots_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("waveforms.bin");
        let key = Key {
            path: SLOTS as u64 - 1,
            stamp: 1,
        };
        let wave = TrackWaveform {
            peaks: vec![128; WAVEFORM_BINS],
            duration: 1.0,
        };
        key.write(&cache, &wave).unwrap();
        assert_eq!(fs::metadata(&cache).unwrap().len(), LIMIT);
        {
            let mut file = OpenOptions::new().write(true).open(&cache).unwrap();
            file.seek(SeekFrom::Start(key.offset() + PEAKS_OFFSET as u64)).unwrap();
            file.write_all(&[255]).unwrap();
        }
        assert!(key.read(&cache).is_none());
        key.write(&cache, &wave).unwrap();
        assert_eq!(key.read(&cache).unwrap().peaks, wave.peaks);
    }
}
