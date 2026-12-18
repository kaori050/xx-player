//! Cover art priority: manual selection → tags → `cover.*`/`folder.*` alongside the track → release cache
//! → MusicBrainz + Cover Art Archive (if enabled). Audio files remain unchanged.
//! Downloads run in a background thread; stale requests are discarded when the track changes.

use std::collections::{BTreeMap, VecDeque};
use std::hash::{BuildHasher, RandomState};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use image::{ImageReader, Limits, RgbaImage};
use lofty::picture::PictureType;
use lofty::prelude::*;
use serde::{Deserialize, Serialize};

use crate::net::{self, Http, coverart, musicbrainz};
use crate::search::matching;

/// Cover art size after downscaling in memory.
pub const COVER_PX: u32 = 512;
/// Decoding limits for image dimensions and pixel count.
pub const MAX_SIDE: u32 = 10_000;
pub const MAX_PIXELS: u64 = 40_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoverSource {
    Manual,
    Tag,
    Folder,
    Cache,
    Online,
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CoverCandidate {
    pub mbid: String,
    pub title: String,
    pub artist: String,
    pub date: String,
    pub country: String,
    pub score: u32,
}

#[derive(Clone)]
pub struct CoverResult {
    #[allow(dead_code)]
    pub track: PathBuf,
    pub generation: u64,
    pub image: Option<Arc<RgbaImage>>,
    pub source: CoverSource,
    pub candidates: Vec<CoverCandidate>,
    pub message: Option<String>,
}

/// Saved user selection or resolved album-to-release mapping.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Choice {
    Release(String),
    File(PathBuf),
    /// The user selected "no cover" (placeholder).
    Placeholder,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Choices {
    /// Manual selection takes precedence over everything.
    #[serde(default)]
    pub manual: BTreeMap<String, Choice>,
    /// Automatically found releases with an unambiguous match.
    #[serde(default)]
    pub auto: BTreeMap<String, String>,
}

impl Choices {
    fn load(p: &Path) -> Self {
        std::fs::read_to_string(p)
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default()
    }
    fn save(&self, p: &Path) {
        if let Ok(t) = toml::to_string_pretty(self) {
            let _ = crate::config::write_atomic(p, t.as_bytes());
        }
    }
}

pub fn album_key(artist: &str, album: &str) -> String {
    format!("{}|{}", matching::normalize(artist), matching::normalize(album))
}

/// Bound image dimensions and memory during decoding, then downscale to `COVER_PX`.
pub fn decode_limited(bytes: &[u8]) -> Option<RgbaImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_PIXELS * 4);
    reader.limits(limits);
    let (w, h) = reader.into_dimensions().ok()?;
    if w as u64 * h as u64 > MAX_PIXELS || w == 0 || h == 0 {
        return None;
    }
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_PIXELS * 4);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    Some(img.thumbnail(COVER_PX, COVER_PX).to_rgba8())
}

pub const RAM_LIMIT: usize = 32 << 20;
const MAX_LOCAL_COVER_BYTES: u64 = coverart::MAX_BYTES * 2;

#[derive(Default)]
pub struct CacheStats {
    pub bytes: AtomicU64,
    pub hits: AtomicU64,
    pub misses: AtomicU64,
}

#[derive(PartialEq)]
struct FileStamp {
    path: PathBuf,
    size: u64,
    modified: std::time::SystemTime,
    embedded: bool,
}

impl FileStamp {
    fn read(path: &Path, embedded: bool) -> Option<Self> {
        let md = std::fs::metadata(path).ok()?;
        Some(Self {
            path: path.to_owned(),
            size: md.len(),
            modified: md.modified().ok()?,
            embedded,
        })
    }
}

type Image = Arc<RgbaImage>;
type TagResult = (Option<Image>, Option<String>);

/// A single owner in the cover art thread. Content keys deduplicate identical
/// images from different FLAC files, and file stamps avoid rereading tags.
#[derive(Default)]
struct Decoded {
    hash: RandomState,
    images: VecDeque<(u64, Image)>,
    files: VecDeque<(FileStamp, Option<u64>, Option<String>)>,
    bytes: usize,
    stats: Arc<CacheStats>,
}

impl Decoded {
    fn get(&mut self, id: u64) -> Option<Image> {
        let i = self.images.iter().position(|e| e.0 == id)?;
        let entry = self.images.remove(i)?;
        let img = entry.1.clone();
        self.images.push_front(entry);
        self.stats.hits.fetch_add(1, Ordering::Relaxed);
        Some(img)
    }

    fn decode(&mut self, data: &[u8]) -> Option<Image> {
        let id = self.hash.hash_one(data);
        if let Some(img) = self.get(id) {
            return Some(img);
        }
        self.stats.misses.fetch_add(1, Ordering::Relaxed);
        let img = Arc::new(decode_limited(data)?);
        self.bytes += img.len();
        self.images.push_front((id, img.clone()));
        while self.bytes > RAM_LIMIT || self.images.len() > 64 {
            self.bytes -= self.images.pop_back().unwrap().1.len();
        }
        self.stats.bytes.store(self.bytes as u64, Ordering::Relaxed);
        Some(img)
    }

    fn lookup(&mut self, stamp: &FileStamp) -> Option<TagResult> {
        let i = self.files.iter().position(|e| &e.0 == stamp)?;
        let entry = self.files.remove(i)?;
        let image = match entry.1 {
            Some(id) => Some(self.get(id)?),
            None => None,
        };
        let mbid = entry.2.clone();
        self.files.push_front(entry);
        Some((image, mbid))
    }

    fn remember(&mut self, stamp: FileStamp, image: Option<&Image>, mbid: Option<String>) {
        let id = image.and_then(|img| self.images.iter().find(|(_, v)| Arc::ptr_eq(img, v)).map(|e| e.0));
        self.files
            .retain(|(s, _, _)| s.path != stamp.path || s.embedded != stamp.embedded);
        self.files.push_front((stamp, id, mbid));
        self.files.truncate(256);
    }

    fn file(&mut self, path: &Path) -> Option<Image> {
        let stamp = FileStamp::read(path, false)?;
        if stamp.size > MAX_LOCAL_COVER_BYTES {
            return None;
        }
        if let Some((Some(image), _)) = self.lookup(&stamp) {
            return Some(image);
        }
        let image = self.decode(&crate::file_io::read_limited(path, MAX_LOCAL_COVER_BYTES).ok()?)?;
        self.remember(stamp, Some(&image), None);
        Some(image)
    }

    fn clear(&mut self) {
        self.images.clear();
        self.files.clear();
        self.bytes = 0;
        self.stats.bytes.store(0, Ordering::Relaxed);
        self.stats.hits.store(0, Ordering::Relaxed);
        self.stats.misses.store(0, Ordering::Relaxed);
    }
}

fn from_tags(track: &Path, cache: &mut Decoded) -> TagResult {
    let stamp = FileStamp::read(track, true);
    if let Some(hit) = stamp.as_ref().and_then(|s| cache.lookup(s)) {
        return hit;
    }
    let Ok(tagged) = lofty::read_from_path(track) else {
        return (None, None);
    };
    let mut mbid = None;
    for tag in tagged.tags() {
        if mbid.is_none() {
            mbid = tag
                .get_string(ItemKey::MusicBrainzReleaseId)
                .map(|s| s.trim().to_string())
                .filter(|s| musicbrainz::is_mbid(s));
        }
    }
    let image = tagged.tags().iter().find_map(|tag| {
        let pics = tag.pictures();
        let pic = pics
            .iter()
            .find(|p| p.pic_type() == PictureType::CoverFront)
            .or_else(|| pics.first());
        cache.decode(pic?.data())
    });
    if let Some(stamp) = stamp {
        cache.remember(stamp, image.as_ref(), mbid.clone());
    }
    (image, mbid)
}

fn from_folder(track: &Path, cache: &mut Decoded) -> Option<Image> {
    let dir = track.parent()?;
    let names = ["cover", "folder", "front", "album", "albumart"];
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|entry| {
            let p = entry.ok()?.path();
            let ext = p.extension()?;
            if !["jpg", "jpeg", "png"].iter().any(|e| ext.eq_ignore_ascii_case(e)) {
                return None;
            }
            let stem = p.file_stem()?;
            let rank = names.iter().position(|name| stem.eq_ignore_ascii_case(name))?;
            Some((rank, p))
        })
        .collect();
    entries.sort_by_key(|e| e.0);
    entries.iter().find_map(|(_, path)| cache.file(path))
}

pub struct CoverJob {
    pub track: PathBuf,
    pub artist: String,
    pub album: String,
    pub generation: u64,
    pub online: bool,
    pub contact: String,
}

pub enum CoverCommand {
    Load(CoverJob),
    ChooseRelease { album_key: String, mbid: String },
    ChooseFile { album_key: String, path: PathBuf },
    ChoosePlaceholder { album_key: String },
    ClearCache,
    SetCacheLimit(u64),
}

pub struct CoverService {
    pub stats: Arc<CacheStats>,
    tx: Sender<CoverCommand>,
    pub results: Receiver<CoverResult>,
    pub latest: Arc<AtomicU64>,
    pub cache_dir: PathBuf,
}

impl CoverService {
    pub fn spawn(data_dir: &Path, cache_limit: u64) -> Self {
        let cache_dir = data_dir.join("covers");
        let choices_path = data_dir.join("cover_choices.toml");
        let (tx, rx) = mpsc::channel::<CoverCommand>();
        let (rtx, results) = mpsc::channel();
        let latest = Arc::new(AtomicU64::new(0));
        let lt = latest.clone();
        let cd = cache_dir.clone();
        let http_cache = data_dir.join("http-cache");
        let decoded = Decoded::default();
        let stats = decoded.stats.clone();
        std::thread::Builder::new()
            .name("xx-covers".into())
            .spawn(move || {
                let mut w = Worker {
                    decoded,
                    cache_dir: cd,
                    choices_path: choices_path.clone(),
                    choices: Choices::load(&choices_path),
                    latest: lt,
                    http: None,
                    http_cache,
                    limit: cache_limit,
                };
                while let Ok(mut cmd) = rx.recv() {
                    // Coalesce queued requests: only execute the newest Load.
                    while let Ok(next) = rx.try_recv() {
                        if let CoverCommand::Load(_) = cmd {
                            if !matches!(next, CoverCommand::Load(_)) {
                                w.handle(cmd, &rtx);
                            }
                        } else {
                            w.handle(cmd, &rtx);
                        }
                        cmd = next;
                    }
                    w.handle(cmd, &rtx);
                }
            })
            .expect("поток обложек");
        Self {
            stats,
            tx,
            results,
            latest,
            cache_dir,
        }
    }

    pub fn request(&self, job: CoverJob) {
        self.latest.store(job.generation, Ordering::SeqCst);
        let _ = self.tx.send(CoverCommand::Load(job));
    }

    pub fn send(&self, c: CoverCommand) {
        let _ = self.tx.send(c);
    }

    pub fn cache_size(&self) -> u64 {
        net::dir_size(&self.cache_dir)
    }
}

struct Worker {
    decoded: Decoded,
    cache_dir: PathBuf,
    choices_path: PathBuf,
    choices: Choices,
    latest: Arc<AtomicU64>,
    http: Option<(String, Http)>,
    http_cache: PathBuf,
    limit: u64,
}

impl Worker {
    fn stale(&self, generation: u64) -> bool {
        self.latest.load(Ordering::SeqCst) != generation
    }

    fn http(&mut self, contact: &str) -> &Http {
        if self.http.as_ref().is_none_or(|(c, _)| c != contact) {
            self.http = Some((
                contact.to_string(),
                Http::new(contact, Some(self.http_cache.clone()), Duration::from_secs(10)),
            ));
        }
        &self.http.as_ref().unwrap().1
    }

    fn cached(&mut self, mbid: &str) -> Option<Image> {
        if !musicbrainz::is_mbid(mbid) {
            return None;
        }
        self.decoded.file(&self.cache_dir.join(format!("{mbid}.jpg")))
    }

    fn store(&self, mbid: &str, bytes: &[u8]) {
        let _ = std::fs::create_dir_all(&self.cache_dir);
        let _ = crate::config::write_atomic(&self.cache_dir.join(format!("{mbid}.jpg")), bytes);
        net::trim_dir(&self.cache_dir, self.limit);
    }

    fn handle(&mut self, cmd: CoverCommand, out: &Sender<CoverResult>) {
        match cmd {
            CoverCommand::Load(job) => {
                if self.stale(job.generation) {
                    return;
                }
                let r = self.load(&job);
                if !self.stale(job.generation) {
                    let _ = out.send(r);
                }
            }
            CoverCommand::ChooseRelease { album_key, mbid } => {
                self.choices.manual.insert(album_key, Choice::Release(mbid));
                self.choices.save(&self.choices_path);
            }
            CoverCommand::ChooseFile { album_key, path } => {
                self.choices.manual.insert(album_key, Choice::File(path));
                self.choices.save(&self.choices_path);
            }
            CoverCommand::ChoosePlaceholder { album_key } => {
                self.choices.manual.insert(album_key, Choice::Placeholder);
                self.choices.save(&self.choices_path);
            }
            CoverCommand::ClearCache => {
                self.decoded.clear();
                let _ = std::fs::remove_dir_all(&self.cache_dir);
                self.choices.auto.clear();
                self.choices.save(&self.choices_path);
            }
            CoverCommand::SetCacheLimit(l) => {
                self.limit = l;
                net::trim_dir(&self.cache_dir, l);
            }
        }
    }

    fn load(&mut self, job: &CoverJob) -> CoverResult {
        let key = album_key(&job.artist, &job.album);
        let mut res = CoverResult {
            track: job.track.clone(),
            generation: job.generation,
            image: None,
            source: CoverSource::None,
            candidates: vec![],
            message: None,
        };
        let done = |mut r: CoverResult, img: Image, src: CoverSource| {
            r.image = Some(img);
            r.source = src;
            r
        };
        // 1. Manual selection.
        match self.choices.manual.get(&key).cloned() {
            Some(Choice::File(p)) => {
                if let Some(img) = self.decoded.file(&p) {
                    return done(res, img, CoverSource::Manual);
                }
            }
            Some(Choice::Release(mbid)) => {
                if let Some(img) = self.cached(&mbid) {
                    return done(res, img, CoverSource::Manual);
                }
                if job.online {
                    match coverart::fetch_front(self.http(&job.contact), &mbid) {
                        Ok(bytes) => {
                            if let Some(img) = self.decoded.decode(&bytes) {
                                self.store(&mbid, &bytes);
                                return done(res, img, CoverSource::Manual);
                            }
                        }
                        Err(e) => res.message = Some(format!("Cover Art Archive: {e}")),
                    }
                }
            }
            Some(Choice::Placeholder) => return res,
            None => {}
        }
        // 2. Tags, 3. adjacent file.
        let (tag_img, tag_mbid) = from_tags(&job.track, &mut self.decoded);
        if let Some(img) = tag_img {
            return done(res, img, CoverSource::Tag);
        }
        if let Some(img) = from_folder(&job.track, &mut self.decoded) {
            return done(res, img, CoverSource::Folder);
        }
        // 4. Release cache (MBID from tags or a prior lookup).
        let known = tag_mbid.clone().or_else(|| self.choices.auto.get(&key).cloned());
        if let Some(m) = &known
            && let Some(img) = self.cached(m)
        {
            return done(res, img, CoverSource::Cache);
        }
        // 5. Network.
        if !job.online || job.album.trim().is_empty() || self.stale(job.generation) {
            return res;
        }
        let mbid = match known {
            Some(m) => Some(m),
            None => {
                let q = musicbrainz::album_query(&job.artist, &job.album);
                match musicbrainz::search_releases(self.http(&job.contact), &q, 10, 0) {
                    Ok(list) => {
                        let (best, cands) = pick_release(&job.artist, &job.album, &list);
                        res.candidates = cands;
                        if best.is_none() && !res.candidates.is_empty() {
                            res.message = Some(format!("найдено вариантов обложки: {}", res.candidates.len()));
                        }
                        best
                    }
                    Err(e) => {
                        res.message = Some(format!("MusicBrainz: {e}"));
                        None
                    }
                }
            }
        };
        let Some(mbid) = mbid else { return res };
        if self.stale(job.generation) {
            return res;
        }
        match coverart::fetch_front(self.http(&job.contact), &mbid) {
            Ok(bytes) => match self.decoded.decode(&bytes) {
                Some(img) => {
                    self.store(&mbid, &bytes);
                    self.choices.auto.insert(key, mbid);
                    self.choices.save(&self.choices_path);
                    done(res, img, CoverSource::Online)
                }
                None => {
                    res.message = Some("обложка не декодируется или превышает лимиты".into());
                    res
                }
            },
            Err(e) => {
                res.message = Some(format!("Cover Art Archive: {e}"));
                res
            }
        }
    }
}

/// Release selection: return an unambiguous winner; return only candidates when multiple matches tie.
pub fn pick_release(
    artist: &str,
    album: &str,
    list: &[musicbrainz::MbRelease],
) -> (Option<String>, Vec<CoverCandidate>) {
    let mut cands: Vec<CoverCandidate> = list
        .iter()
        .filter_map(|r| {
            let title_ok = matching::base_title(&r.title) == matching::base_title(album);
            let artist_ok = artist.is_empty() || matching::artist_matches(artist, &r.artist);
            (title_ok && artist_ok).then(|| CoverCandidate {
                mbid: r.id.clone(),
                title: r.title.clone(),
                artist: r.artist.clone(),
                date: r.date.clone(),
                country: r.country.clone(),
                score: r.score,
            })
        })
        .collect();
    cands.sort_by_key(|c| std::cmp::Reverse(c.score));
    let best = match cands.as_slice() {
        [one] => Some(one.mbid.clone()),
        [a, b, ..] if a.score >= 90 && a.score > b.score + 10 => Some(a.mbid.clone()),
        _ => None,
    };
    (best, cands)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoded_reuses_embedded_and_folder_art_and_detects_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut cache = Decoded::default();
        let cover = crate::testgen::cover_png(32, [25, 15, 250]);
        let track = dir.path().join("a.flac");
        let other = dir.path().join("b.flac");
        for p in [&track, &other] {
            crate::testgen::write_flac_with_picture(p, 44100, 16, 1, &[0.0; 512], &[], Some(&cover)).unwrap();
        }
        let image = from_tags(&track, &mut cache).0.unwrap();
        for p in [&track, &other] {
            assert!(Arc::ptr_eq(&image, &from_tags(p, &mut cache).0.unwrap()));
        }
        let file = dir.path().join("folder.PNG");
        std::fs::write(&file, &cover).unwrap();
        assert!(Arc::ptr_eq(&image, &from_folder(&other, &mut cache).unwrap()));
        assert!(Arc::ptr_eq(&image, &cache.file(&file).unwrap()));
        assert_eq!(cache.stats.misses.load(Ordering::Relaxed), 1);
        assert_eq!(cache.stats.hits.load(Ordering::Relaxed), 4);
        std::fs::write(&file, crate::testgen::cover_png(128, [0, 255, 0])).unwrap();
        let changed = cache.file(&file).unwrap();
        assert!(!Arc::ptr_eq(&image, &changed));
        cache.clear();
        assert_eq!(cache.stats.bytes.load(Ordering::Relaxed), 0);
        assert!(!Arc::ptr_eq(&changed, &cache.file(&file).unwrap()));
    }

    #[test]
    fn decoded_evicts_least_recently_used_within_memory_budget() {
        let mut cache = Decoded::default();
        let picture = |n: u8| crate::testgen::cover_png(16, [3 * n, 44, 22]);
        let first = cache.decode(&picture(0)).unwrap();
        let second = cache.decode(&picture(1)).unwrap();
        let count = (RAM_LIMIT / first.len()).min(64);
        for n in 2..count {
            cache.decode(&picture(n as u8)).unwrap();
        }
        assert!(Arc::ptr_eq(&first, &cache.decode(&picture(0)).unwrap()));
        cache.decode(&picture(count as u8)).unwrap();
        assert!(Arc::ptr_eq(&first, &cache.decode(&picture(0)).unwrap()));
        assert!(!Arc::ptr_eq(&second, &cache.decode(&picture(1)).unwrap()));
        assert!(cache.bytes <= RAM_LIMIT);
        assert_eq!(cache.images.len(), count);
    }

    #[test]
    fn limits_reject_oversized_image_header() {
        // A 50000×50000 PNG header is rejected without allocating image memory.
        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
        png.extend_from_slice(&50_000u32.to_be_bytes());
        png.extend_from_slice(&50_000u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        assert!(decode_limited(&png).is_none());
    }

    #[test]
    fn decodes_and_downscales() {
        let img = RgbaImage::from_pixel(1200, 800, image::Rgba([200, 10, 10, 255]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        let d = decode_limited(&bytes).unwrap();
        assert_eq!(d.width(), COVER_PX);
    }

    #[test]
    fn release_choice_ambiguity() {
        let list = musicbrainz::parse_release_search(&crate::net::fixture("mb_release_search.json"));
        // Two "Kind of Blue" releases with similar scores are ambiguous; show the candidates.
        let (best, c) = pick_release("Miles Davis", "Kind of Blue", &list);
        assert!(best.is_none());
        assert_eq!(c.len(), 2);
        // Wrong artist: no candidates.
        let (best, c) = pick_release("Someone Else", "Kind of Blue", &list);
        assert!(best.is_none() && c.is_empty());
        let (best, _) = pick_release("Various Artists", "Jazz Masters", &list);
        assert_eq!(best.as_deref(), Some("33333333-3333-4333-8333-333333333333"));
    }

    #[test]
    fn folder_cover_and_tags_without_modifying_audio() {
        let dir = tempfile::tempdir().unwrap();
        let track = dir.path().join("a.flac");
        crate::testgen::write_flac_sine(&track, 44_100, 16, 2, 0.2, 440.0, &[]).unwrap();
        let before = std::fs::read(&track).unwrap();
        image::RgbaImage::from_pixel(64, 64, image::Rgba([0, 200, 0, 255]))
            .save(dir.path().join("Folder.PNG"))
            .unwrap();
        let service = CoverService::spawn(dir.path(), 10 << 20);
        service.request(CoverJob {
            track: track.clone(),
            artist: "A".into(),
            album: "B".into(),
            generation: 1,
            online: false,
            contact: String::new(),
        });
        let r = service.results.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(r.source, CoverSource::Folder);
        assert_eq!(std::fs::read(&track).unwrap(), before, "аудиофайл не должен меняться");
        // Manual placeholder selection takes precedence.
        service.send(CoverCommand::ChoosePlaceholder {
            album_key: album_key("A", "B"),
        });
        service.request(CoverJob {
            track: track.clone(),
            artist: "A".into(),
            album: "B".into(),
            generation: 2,
            online: false,
            contact: String::new(),
        });
        let r = service.results.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(r.source, CoverSource::None);
        assert!(
            std::fs::read_to_string(dir.path().join("cover_choices.toml"))
                .unwrap()
                .contains("placeholder")
        );
    }

    #[test]
    fn stale_requests_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let service = CoverService::spawn(dir.path(), 10 << 20);
        for g in 1..=20 {
            service.request(CoverJob {
                track: dir.path().join(format!("{g}.flac")),
                artist: String::new(),
                album: String::new(),
                generation: g,
                online: false,
                contact: String::new(),
            });
        }
        let mut got = vec![];
        while let Ok(r) = service.results.recv_timeout(Duration::from_millis(500)) {
            got.push(r.generation);
        }
        assert_eq!(got.last(), Some(&20));
        assert!(
            got.iter().all(|g| *g == 20),
            "устаревшие ответы не должны приходить: {got:?}"
        );
    }
}
