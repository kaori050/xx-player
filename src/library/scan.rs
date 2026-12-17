//! Сканирование папок: рекурсивный обход без циклов по симлинкам, чтение тегов через Lofty,
//! инкрементальное обновление индекса. Работает в отдельном потоке.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::UNIX_EPOCH;

use anyhow::{Result, anyhow};
use lofty::prelude::*;
use rusqlite::params;

use super::{Library, Root, Track, is_audio_file, path_to_db};

#[derive(Debug, Default, Clone)]
pub struct ScanReport {
    pub root: PathBuf,
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub unchanged: usize,
    pub skipped: Vec<String>,
}

#[derive(Debug)]
pub struct FileEntry {
    cue: Option<super::cue::Sheet>,
    pub path: PathBuf,
    pub mtime: i64,
    pub size: i64,
}

/// Рекурсивный обход. Каталоги канонизируются, повторно посещённые (циклы симлинков) пропускаются.
pub fn walk(root: &Path) -> (Vec<FileEntry>, Vec<String>) {
    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut visited: HashSet<PathBuf> = HashSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let canon = match fs::canonicalize(&dir) {
            Ok(c) => c,
            Err(e) => {
                errors.push(format!("{}: {e}", dir.display()));
                continue;
            }
        };
        if !visited.insert(canon) {
            continue; // цикл или повторная ссылка
        }
        let rd = match fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) => {
                errors.push(format!("папка недоступна {}: {e}", dir.display()));
                continue;
            }
        };
        let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
        entries.sort_by_key(|e| e.file_name());
        let first = files.len();
        let mut cues = Vec::new();
        for e in entries {
            let p = e.path();
            // metadata() следует по симлинкам.
            let md = match fs::metadata(&p) {
                Ok(m) => m,
                Err(err) => {
                    errors.push(format!("{}: {err}", p.display()));
                    continue;
                }
            };
            if md.is_dir() {
                stack.push(p);
            } else if md.is_file() && p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("cue")) {
                cues.push(p);
            } else if md.is_file() && is_audio_file(&p) {
                let mtime = md
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                files.push(FileEntry {
                    cue: None,
                    path: p,
                    mtime,
                    size: md.len() as i64,
                });
            }
        }
        for path in cues {
            let sheet = match super::cue::Sheet::read(&path) {
                Ok(v) => v,
                Err(e) => {
                    errors.push(format!("{}: {e}", path.display()));
                    continue;
                }
            };
            // Сопоставляем только уже найденные FLAC в той же папке.
            let target = sheet.file_stem();
            let index = files[first..]
                .iter()
                .position(|f| {
                    f.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("flac"))
                        && f.path.file_stem().unwrap_or_default().to_string_lossy().to_lowercase() == target
                })
                .or_else(|| {
                    files[first..].iter().position(|f| {
                        f.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("flac"))
                            && f.path.file_stem() == path.file_stem()
                    })
                });
            if let Some(i) = index {
                files[first + i].cue.get_or_insert(sheet);
            }
        }
    }
    (files, errors)
}

fn parse_rg(s: &str) -> Option<f32> {
    s.split_whitespace().next()?.trim_end_matches("dB").parse::<f32>().ok()
}

/// Прочитать метаданные трека. Теги — Lofty; если Lofty не справился, но Symphonia
/// открывает файл — индексируем с именем файла.
pub fn read_track(path: &Path) -> Result<Track> {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let codec_from_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_uppercase();
    match lofty::read_from_path(path) {
        Ok(tagged) => {
            let props = tagged.properties();
            let mut t = Track {
                path: path.to_path_buf(),
                title: stem,
                duration: props.duration().as_secs_f64(),
                sample_rate: props.sample_rate().unwrap_or(0),
                bits: props.bit_depth().unwrap_or(0) as u32,
                channels: props.channels().unwrap_or(0) as u32,
                codec: codec_from_ext,
                ..Default::default()
            };
            if tagged.file_type() == lofty::file::FileType::Opus {
                t.codec = "Opus".into();
            } else if matches!(t.codec.as_str(), "M4A" | "M4B") {
                t.codec = if t.bits > 0 { "ALAC".into() } else { "AAC".into() };
            }
            if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
                if let Some(v) = tag.title()
                    && !v.trim().is_empty()
                {
                    t.title = v.trim().to_string();
                }
                t.artist = tag.artist().map(|s| s.trim().to_string()).unwrap_or_default();
                t.album = tag.album().map(|s| s.trim().to_string()).unwrap_or_default();
                t.album_artist = tag
                    .get_string(ItemKey::AlbumArtist)
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                t.track_no = tag.track().unwrap_or(0);
                t.disc = tag.disk().unwrap_or(1);
                t.rg_track_db = tag.get_string(ItemKey::ReplayGainTrackGain).and_then(parse_rg);
                t.rg_album_db = tag.get_string(ItemKey::ReplayGainAlbumGain).and_then(parse_rg);
                t.rg_track_peak = tag.get_string(ItemKey::ReplayGainTrackPeak).and_then(parse_rg);
                t.rg_album_peak = tag.get_string(ItemKey::ReplayGainAlbumPeak).and_then(parse_rg);
            }
            if t.disc == 0 {
                t.disc = 1;
            }
            if t.sample_rate == 0 {
                return Err(anyhow!("нет аудиопараметров"));
            }
            Ok(t)
        }
        Err(lofty_err) => match crate::audio::decoder::Decoder::open(path) {
            Ok(d) => Ok(Track {
                path: path.to_path_buf(),
                title: stem,
                duration: d.info.duration_secs.unwrap_or(0.0),
                sample_rate: d.info.dsd_rate.unwrap_or(d.info.sample_rate),
                bits: d.info.bits_per_sample.unwrap_or(0),
                channels: d.info.channels as u32,
                codec: d.info.codec.clone(),
                disc: 1,
                ..Default::default()
            }),
            Err(e) => Err(anyhow!("{lofty_err}; {e}")),
        },
    }
}

/// Инкрементальное сканирование одного корня.
pub fn scan_root(lib: &mut Library, root: &Root, mut progress: impl FnMut(usize, usize)) -> Result<ScanReport> {
    let mut report = ScanReport {
        root: root.path.clone(),
        ..Default::default()
    };
    if !root.path.is_dir() {
        report
            .skipped
            .push(format!("папка недоступна: {}", root.path.display()));
        return Ok(report);
    }
    let (files, errors) = walk(&root.path);
    report.skipped.extend(errors);
    let mut known: HashMap<String, (i64, i64)> = HashMap::new();
    {
        let mut st = lib
            .conn
            .prepare("SELECT path, mtime, size FROM tracks WHERE root_id = ?1")?;
        let rows = st.query_map(params![root.id], |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?)))?;
        for row in rows {
            let (p, m, s) = row?;
            known.insert(p, (m, s));
        }
    }
    let total = files.len();
    let mut seen: HashSet<String> = HashSet::with_capacity(total);
    let tx = lib.conn.transaction()?;
    for (i, f) in files.iter().enumerate() {
        if i % 25 == 0 {
            progress(i, total);
        }
        // Обновление текста или границ CUE меняет индекс, даже если сам FLAC остался прежним.
        let (stamp, keys) = if let Some(sheet) = &f.cue {
            use std::hash::{Hash, Hasher};
            let mut hash = std::hash::DefaultHasher::new();
            (f.mtime, sheet).hash(&mut hash);
            let keys: Vec<_> = sheet.segments().map(|s| path_to_db(&s.key(&f.path))).collect();
            (hash.finish() as i64, keys)
        } else {
            (f.mtime, vec![path_to_db(&f.path)])
        };
        if keys.iter().all(|key| known.get(key) == Some(&(stamp, f.size))) {
            report.unchanged += keys.len();
            seen.extend(keys);
            continue;
        }
        match read_track(&f.path) {
            Ok(base) => {
                let tracks = match &f.cue {
                    Some(sheet) => sheet.tracks(&base).unwrap_or_else(|e| {
                        report.skipped.push(format!("CUE {}: {e}", f.path.display()));
                        vec![base]
                    }),
                    None => vec![base],
                };
                for t in tracks {
                    let key = path_to_db(&t.path);
                    seen.insert(key.clone());
                    tx.execute(
                    "INSERT INTO tracks(root_id, path, mtime, size, title, artist, album, album_artist, disc, track_no,
                        duration, sample_rate, bits, channels, codec, rg_track, rg_album, rg_track_peak, rg_album_peak)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)
                     ON CONFLICT(path) DO UPDATE SET root_id=excluded.root_id, mtime=excluded.mtime, size=excluded.size,
                        title=excluded.title, artist=excluded.artist, album=excluded.album, album_artist=excluded.album_artist,
                        disc=excluded.disc, track_no=excluded.track_no, duration=excluded.duration,
                        sample_rate=excluded.sample_rate, bits=excluded.bits, channels=excluded.channels, codec=excluded.codec,
                        rg_track=excluded.rg_track, rg_album=excluded.rg_album,
                        rg_track_peak=excluded.rg_track_peak, rg_album_peak=excluded.rg_album_peak",
                    params![
                        root.id, key, stamp, f.size, t.title, t.artist, t.album, t.album_artist, t.disc, t.track_no,
                        t.duration, t.sample_rate, t.bits, t.channels, t.codec, t.rg_track_db, t.rg_album_db,
                        t.rg_track_peak, t.rg_album_peak
                    ],
                )?;
                    if known.contains_key(&key) {
                        report.updated += 1;
                    } else {
                        report.added += 1;
                    }
                }
            }
            Err(e) => {
                report.skipped.push(format!("пропущен {}: {e}", f.path.display()));
            }
        }
    }
    for p in known.keys() {
        if !seen.contains(p) {
            tx.execute("DELETE FROM tracks WHERE path = ?1", params![p])?;
            report.removed += 1;
        }
    }
    tx.commit()?;
    progress(total, total);
    Ok(report)
}

pub enum ScanJob {
    Roots(Vec<Root>),
}

pub struct TrackIndex {
    pub roots: Vec<Root>,
    pub tracks: std::sync::Arc<[Track]>,
    pub search: crate::search::local::Index,
    pub by_path: HashMap<PathBuf, usize>,
    pub counts: (usize, usize, usize),
}

impl TrackIndex {
    pub fn counts<'a>(tracks: impl Iterator<Item = &'a Track>) -> (usize, usize, usize) {
        let mut artists = HashSet::new();
        let mut albums = HashSet::new();
        let mut count = 0;
        for t in tracks {
            count += 1;
            artists.insert(t.group_artist());
            albums.insert((t.group_artist(), t.album.as_str()));
        }
        (count, artists.len(), albums.len())
    }

    pub fn read(lib: &Library) -> Result<Self> {
        let roots = lib.roots()?;
        let tracks = lib.tracks()?;
        let by_path = tracks.iter().enumerate().map(|(i, t)| (t.path.clone(), i)).collect();
        let counts = Self::counts(tracks.iter());
        Ok(Self {
            roots,
            search: crate::search::local::Index::new(&tracks),
            tracks: tracks.into(),
            by_path,
            counts,
        })
    }
}

pub enum ScanEvent {
    Index(TrackIndex),
    Progress { root: PathBuf, done: usize, total: usize },
    Finished(ScanReport),
    Error(String),
    BatchFinished(usize),
}

/// Фоновый сканер со своим соединением с базой.
pub struct Scanner {
    pub tx: Sender<ScanJob>,
    pub events: Receiver<ScanEvent>,
}

impl Scanner {
    pub fn spawn(db_path: PathBuf, load_index: bool) -> Self {
        let (tx, rx) = mpsc::channel::<ScanJob>();
        let (etx, erx) = mpsc::channel();
        std::thread::Builder::new()
            .name("xx-scanner".into())
            .spawn(move || {
                let mut lib = match Library::open(&db_path) {
                    Ok(l) => l,
                    Err(e) => {
                        let _ = etx.send(ScanEvent::Error(format!("{e:#}")));
                        return;
                    }
                };
                let publish = |lib: &Library| {
                    let event = match TrackIndex::read(lib) {
                        Ok(index) => ScanEvent::Index(index),
                        Err(e) => ScanEvent::Error(format!("{e:#}")),
                    };
                    etx.send(event).is_ok()
                };
                // Сначала отдать сохранённую медиатеку, даже если диск сейчас недоступен.
                if load_index && !publish(&lib) {
                    return;
                }
                while let Ok(job) = rx.recv() {
                    let ScanJob::Roots(mut roots) = job;
                    let mut job_count = 1;
                    // Склеиваем накопившиеся задания.
                    while let Ok(ScanJob::Roots(more)) = rx.try_recv() {
                        job_count += 1;
                        roots.extend(more);
                    }
                    roots.sort_by_key(|r| r.id);
                    roots.dedup_by_key(|r| r.id);
                    let mut changed = false;
                    for root in roots {
                        let etx2 = etx.clone();
                        let rp = root.path.clone();
                        let res = scan_root(&mut lib, &root, |done, total| {
                            let _ = etx2.send(ScanEvent::Progress {
                                root: rp.clone(),
                                done,
                                total,
                            });
                        });
                        let _ = match res {
                            Ok(r) => {
                                changed |= r.added + r.updated + r.removed > 0;
                                etx.send(ScanEvent::Finished(r))
                            }
                            Err(e) => etx.send(ScanEvent::Error(format!("{}: {e:#}", root.path.display()))),
                        };
                    }
                    if changed && !publish(&lib) {
                        return;
                    }
                    let _ = etx.send(ScanEvent::BatchFinished(job_count));
                }
            })
            .expect("не удалось создать поток сканера");
        Self { tx, events: erx }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testgen;

    #[test]
    fn scanner_publishes_one_index_for_two_changed_roots_and_none_for_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("lib.sqlite");
        let lib = Library::open(&db).unwrap();
        let mut roots = Vec::new();
        for folder in ["a", "b"] {
            let music = dir.path().join(folder);
            testgen::write_flac_sine(&music.join("test.flac"), 44100, 16, 2, 0.1, 440.0, &[]).unwrap();
            roots.push(lib.add_root(&music).unwrap());
        }
        let scanner = Scanner::spawn(db, false);
        for expected in [1, 0] {
            scanner.tx.send(ScanJob::Roots(roots.clone())).unwrap();
            let mut indexes = 0;
            loop {
                match scanner.events.recv_timeout(std::time::Duration::from_secs(5)).unwrap() {
                    ScanEvent::Index(index) => {
                        indexes += 1;
                        assert_eq!(index.tracks.len(), 2);
                        assert_eq!(index.by_path.len(), 2);
                    }
                    ScanEvent::Error(error) => panic!("{error}"),
                    ScanEvent::BatchFinished(_) => break,
                    _ => {}
                }
            }
            assert_eq!(indexes, expected);
        }
    }

    #[test]
    fn scan_unicode_symlink_loop_and_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let music = dir.path().join("Моя музыка");
        testgen::generate_demo_library(&music).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&music, music.join("Синтетика").join("петля")).unwrap();

        let mut lib = Library::open(&dir.path().join("lib.sqlite")).unwrap();
        let root = lib.add_root(&music).unwrap();
        let r = scan_root(&mut lib, &root, |_, _| {}).unwrap();
        assert_eq!(r.added, 8, "{:?}", r.skipped);
        assert_eq!(r.skipped.len(), 1, "{:?}", r.skipped);
        assert!(r.skipped[0].contains("повреждённый.flac"));

        let tracks = lib.tracks().unwrap();
        assert_eq!(tracks.len(), 8);
        let hi: Vec<_> = tracks.iter().filter(|t| t.is_hires()).collect();
        assert_eq!(hi.len(), 5);
        assert_eq!(tracks.iter().filter(|t| t.is_flac()).count(), 7);
        let t = tracks.iter().find(|t| t.title == "До 523").unwrap();
        assert_eq!(t.artist, "Синтетика");
        assert_eq!(t.album, "Тоны (Hi-Res)");
        assert_eq!(t.track_no, 2);
        assert_eq!(t.bits, 24);
        assert_eq!(t.sample_rate, 96_000);
        assert_eq!(t.rg_track_db, Some(-3.5));

        // Повторный скан ничего не меняет; удалённый файл исчезает из индекса.
        let r2 = scan_root(&mut lib, &root, |_, _| {}).unwrap();
        assert_eq!(r2.unchanged, 8);
        fs::remove_file(&t.path).unwrap();
        let r3 = scan_root(&mut lib, &root, |_, _| {}).unwrap();
        assert_eq!(r3.removed, 1);

        lib.remove_root(root.id).unwrap();
        assert!(lib.tracks().unwrap().is_empty());
    }
}
