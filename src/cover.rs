//! Обложки. Порядок: ручной выбор → теги → `cover.*`/`folder.*` рядом с треком → кэш
//! по релизу → (если включено) MusicBrainz + Cover Art Archive. Аудиофайлы не изменяются.
//! Загрузка идёт в фоновом потоке; устаревшие запросы (сменился трек) отбрасываются.

use std::collections::BTreeMap;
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

/// Размер, до которого уменьшается обложка в памяти.
pub const COVER_PX: u32 = 512;
/// Лимиты декодирования: размер сторон и число пикселей.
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

/// Сохранённый выбор пользователя / найденное соответствие альбом → релиз.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Choice {
    Release(String),
    File(PathBuf),
    /// Пользователь выбрал «без обложки» (заглушка).
    Placeholder,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Choices {
    /// Ручной выбор: приоритет над всем.
    #[serde(default)]
    pub manual: BTreeMap<String, Choice>,
    /// Автоматически найденные релизы (однозначное совпадение).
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

/// Безопасное декодирование: лимиты размера и памяти, уменьшение до `COVER_PX`.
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

fn from_tags(track: &Path) -> (Option<RgbaImage>, Option<String>) {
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
    for tag in tagged.tags() {
        let pics = tag.pictures();
        let pic = pics
            .iter()
            .find(|p| p.pic_type() == PictureType::CoverFront)
            .or_else(|| pics.first());
        if let Some(p) = pic
            && let Some(c) = decode_limited(p.data())
        {
            return (Some(c), mbid);
        }
    }
    (None, mbid)
}

fn from_folder(track: &Path) -> Option<RgbaImage> {
    let dir = track.parent()?;
    let entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();
    for name in ["cover", "folder", "front", "album", "albumart"] {
        for p in &entries {
            let stem = p
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let ext = p
                .extension()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if stem == name && matches!(ext.as_str(), "jpg" | "jpeg" | "png") {
                let md = std::fs::metadata(p).ok()?;
                if md.len() > coverart::MAX_BYTES * 2 {
                    continue;
                }
                if let Some(c) = std::fs::read(p).ok().and_then(|b| decode_limited(&b)) {
                    return Some(c);
                }
            }
        }
    }
    None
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
        std::thread::Builder::new()
            .name("xx-covers".into())
            .spawn(move || {
                let mut w = Worker {
                    cache_dir: cd,
                    choices_path: choices_path.clone(),
                    choices: Choices::load(&choices_path),
                    latest: lt,
                    http: None,
                    http_cache,
                    limit: cache_limit,
                };
                while let Ok(mut cmd) = rx.recv() {
                    // Склеиваем очередь: из нескольких Load выполняем только последний.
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

    fn cached(&self, mbid: &str) -> Option<RgbaImage> {
        if !musicbrainz::is_mbid(mbid) {
            return None;
        }
        std::fs::read(self.cache_dir.join(format!("{mbid}.jpg")))
            .ok()
            .and_then(|b| decode_limited(&b))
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
        let done = |mut r: CoverResult, img: RgbaImage, src: CoverSource| {
            r.image = Some(Arc::new(img));
            r.source = src;
            r
        };
        // 1. Ручной выбор.
        match self.choices.manual.get(&key).cloned() {
            Some(Choice::File(p)) => {
                if let Some(img) = std::fs::read(&p).ok().and_then(|b| decode_limited(&b)) {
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
                            if let Some(img) = decode_limited(&bytes) {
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
        // 2. Теги, 3. файл рядом.
        let (tag_img, tag_mbid) = from_tags(&job.track);
        if let Some(img) = tag_img {
            return done(res, img, CoverSource::Tag);
        }
        if let Some(img) = from_folder(&job.track) {
            return done(res, img, CoverSource::Folder);
        }
        // 4. Кэш по релизу (MBID из тегов или найденный ранее).
        let known = tag_mbid.clone().or_else(|| self.choices.auto.get(&key).cloned());
        if let Some(m) = &known
            && let Some(img) = self.cached(m)
        {
            return done(res, img, CoverSource::Cache);
        }
        // 5. Сеть.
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
            Ok(bytes) => match decode_limited(&bytes) {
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

/// Выбор релиза: однозначное совпадение возвращается как лучший; несколько равных — только кандидаты.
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
    fn limits_reject_oversized_image_header() {
        // PNG-заголовок с 50000×50000 — отказ без выделения памяти.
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
        // Два релиза «Kind of Blue» с близким score → неоднозначно, кандидаты показываются.
        let (best, c) = pick_release("Miles Davis", "Kind of Blue", &list);
        assert!(best.is_none());
        assert_eq!(c.len(), 2);
        // Неправильный исполнитель — кандидатов нет.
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
        // Ручной выбор «заглушка» имеет приоритет.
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
