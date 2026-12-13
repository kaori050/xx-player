//! Однофайловый CUE. Позиции INDEX 01 задаются в кадрах CD (75 в секунду).
use super::Track;
use anyhow::{Result, anyhow, ensure};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    pub start: u32,
    pub end: Option<u32>,
}

impl Segment {
    pub fn frames(self, sample_rate: u32) -> (u64, Option<u64>) {
        let frame = |cd: u32| (cd as u64 * sample_rate as u64 + 37) / 75;
        (frame(self.start), self.end.map(frame))
    }

    // Путь служит ключом очереди, SQLite и сессии. На диске существует только его родитель.
    pub fn key(self, file: &Path) -> PathBuf {
        file.join(format!(".xx-cue-{}-{}.flac", self.start, self.end.unwrap_or(0)))
    }

    pub fn parse(key: &Path) -> Option<Self> {
        if !key.parent()?.extension()?.eq_ignore_ascii_case("flac") {
            return None;
        }
        let name = key
            .file_name()?
            .to_str()?
            .strip_prefix(".xx-cue-")?
            .strip_suffix(".flac")?;
        Self::from_range(name)
    }

    pub fn from_range(name: &str) -> Option<Self> {
        let (a, b) = name.split_once('-')?;
        let start = a.parse().ok()?;
        let end = b.parse().ok()?;
        (end == 0 || end > start).then_some(Self {
            start,
            end: (end != 0).then_some(end),
        })
    }
}

pub fn source(key: &Path) -> &Path {
    if Segment::parse(key).is_some() {
        key.parent().unwrap()
    } else {
        key
    }
}

#[derive(Default, Debug, Hash)]
struct Entry {
    number: u32,
    title: String,
    artist: String,
    start: Option<u32>,
}

#[derive(Default, Debug, Hash)]
pub struct Sheet {
    pub file: String,
    album: String,
    artist: String,
    entries: Vec<Entry>,
}

fn timestamp(s: &str) -> Option<u32> {
    let mut parts = s.split(':');
    let m: u32 = parts.next()?.parse().ok()?;
    let sec: u32 = parts.next()?.parse().ok()?;
    let frame: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || sec >= 60 || frame >= 75 {
        return None;
    }
    m.checked_mul(4500)?.checked_add(sec * 75 + frame)
}

impl Sheet {
    pub fn read(path: &Path) -> Result<Self> {
        Self::parse(&super::sidecar_text(path)?)
    }

    pub fn file_stem(&self) -> String {
        Path::new(&self.file)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase()
    }

    pub fn segments(&self) -> impl Iterator<Item = Segment> + '_ {
        self.entries.iter().enumerate().map(|(i, e)| Segment {
            start: e.start.unwrap(),
            end: self.entries.get(i + 1).and_then(|next| next.start),
        })
    }

    fn parse(text: &str) -> Result<Self> {
        let mut sheet = Self::default();
        let mut last = None;
        for line in text.lines() {
            let Some((cmd, value)) = line.trim().split_once(char::is_whitespace) else {
                continue;
            };
            let value = value.trim();
            let label = value.trim_matches('"').trim();
            match cmd.to_ascii_uppercase().as_str() {
                "FILE" => {
                    ensure!(sheet.file.is_empty(), "ожидается один FILE");
                    let (file, _) = value.rsplit_once(char::is_whitespace).ok_or_else(|| anyhow!("FILE"))?;
                    sheet.file = file
                        .trim()
                        .trim_matches('"')
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap_or_default()
                        .to_string();
                }
                "TRACK" => {
                    let mut parts = value.split_whitespace();
                    let number = parts.next().unwrap_or_default().parse::<u32>()?;
                    ensure!(
                        parts.next().is_some_and(|v| v.eq_ignore_ascii_case("AUDIO"))
                            && number > 0
                            && sheet.entries.len() < 999
                            && sheet.entries.last().is_none_or(|e| e.number < number),
                        "TRACK"
                    );
                    sheet.entries.push(Entry {
                        number,
                        ..Default::default()
                    });
                }
                "TITLE" => match sheet.entries.last_mut() {
                    Some(e) => e.title = label.into(),
                    None => sheet.album = label.into(),
                },
                "PERFORMER" => match sheet.entries.last_mut() {
                    Some(e) => e.artist = label.into(),
                    None => sheet.artist = label.into(),
                },
                "INDEX" => {
                    let mut parts = value.split_whitespace();
                    if parts.next() != Some("01") {
                        continue;
                    }
                    let start = parts.next().and_then(timestamp).ok_or_else(|| anyhow!("INDEX 01"))?;
                    let track = sheet.entries.last_mut().ok_or_else(|| anyhow!("TRACK"))?;
                    ensure!(
                        track.start.is_none() && last.is_none_or(|p| start > p),
                        "порядок INDEX 01"
                    );
                    track.start = Some(start);
                    last = Some(start);
                }
                _ => {}
            }
        }
        ensure!(
            !sheet.file.is_empty() && !sheet.entries.is_empty() && sheet.entries.iter().all(|e| e.start.is_some()),
            "нет FILE, TRACK или INDEX 01"
        );
        Ok(sheet)
    }

    pub fn tracks(&self, base: &Track) -> Result<Vec<Track>> {
        let mut result = Vec::new();
        for (e, segment) in self.entries.iter().zip(self.segments()) {
            let Segment { start, end } = segment;
            let duration = end.map_or(base.duration, |n| n as f64 / 75.0) - start as f64 / 75.0;
            ensure!(duration > 0.0, "INDEX за пределами альбома");
            let mut track = base.clone();
            track.path = segment.key(&base.path);
            track.track_no = e.number;
            track.duration = duration;
            track.title = if e.title.is_empty() {
                format!("{} · {:02}", base.title, e.number)
            } else {
                e.title.clone()
            };
            if !self.album.is_empty() {
                track.album.clone_from(&self.album)
            }
            if !self.artist.is_empty() {
                track.album_artist.clone_from(&self.artist);
                track.artist.clone_from(&self.artist);
            }
            if !e.artist.is_empty() {
                track.artist.clone_from(&e.artist)
            }
            result.push(track);
        }
        Ok(result)
    }
}
