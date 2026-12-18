//! Music library: SQLite index (bundled), roots, tracks, playlists.

pub mod cue;
pub mod import;
pub mod lyrics;
pub mod m3u;
pub mod scan;
pub mod verify;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};

use crate::config::LibraryFilter;

/// Small album and lyrics sidecar files, including older Russian releases.
fn sidecar_text(path: &Path) -> Result<String> {
    use std::io::Read;
    const LIMIT: u64 = 2 * 1024 * 1024;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= LIMIT as usize, "файл разметки больше 2 МиБ");
    let encoding = encoding_rs::Encoding::for_bom(&bytes)
        .map(|(enc, _)| enc)
        .unwrap_or_else(|| {
            if std::str::from_utf8(&bytes).is_ok() {
                encoding_rs::UTF_8
            } else {
                encoding_rs::WINDOWS_1251
            }
        });
    let (text, _, _) = encoding.decode(&bytes);
    Ok(text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
        .collect())
}

pub const AUDIO_EXTENSIONS: &[&str] = &[
    "flac", "wav", "mp3", "ogg", "oga", "m4a", "alac", "aif", "aiff", "caf", "dsf", "dff", "aac", "aifc", "m4b", "mka",
    "mp2", "opus", "webm",
];

pub fn is_audio_file(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Track {
    pub id: i64,
    pub root_id: i64,
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub disc: u32,
    pub track_no: u32,
    pub duration: f64,
    pub sample_rate: u32,
    pub bits: u32,
    pub channels: u32,
    pub codec: String,
    pub rg_track_db: Option<f32>,
    pub rg_album_db: Option<f32>,
    pub rg_track_peak: Option<f32>,
    pub rg_album_peak: Option<f32>,
}

impl Track {
    pub fn group_artist(&self) -> &str {
        if !self.album_artist.is_empty() {
            &self.album_artist
        } else {
            &self.artist
        }
    }
    pub fn is_flac(&self) -> bool {
        self.codec.eq_ignore_ascii_case("flac")
    }
    /// Hi-Res according to file metadata: ≥24 bits or a sample rate above 48 kHz.
    pub fn is_hires(&self) -> bool {
        self.bits >= 24 || self.sample_rate > 48_000
    }
    pub fn matches(&self, f: LibraryFilter) -> bool {
        match f {
            LibraryFilter::All => true,
            LibraryFilter::Flac => self.is_flac(),
            LibraryFilter::HiRes => self.is_hires(),
        }
    }
    pub fn quality_label(&self) -> String {
        let khz = self.sample_rate as f64 / 1000.0;
        let khz = if (khz.fract()).abs() < 1e-9 {
            format!("{khz:.0}")
        } else {
            format!("{khz:.1}")
        };
        if self.bits > 0 {
            format!("{} {}/{}", self.codec, self.bits, khz)
        } else {
            format!("{} {} kHz", self.codec, khz)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Root {
    pub id: i64,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Playlist {
    pub id: i64,
    pub name: String,
}

pub struct Library {
    pub conn: Connection,
}

const SCHEMA: &str = r#"
PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS roots(
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS tracks(
    id INTEGER PRIMARY KEY,
    root_id INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
    path TEXT NOT NULL UNIQUE,
    mtime INTEGER NOT NULL,
    size INTEGER NOT NULL,
    title TEXT NOT NULL,
    artist TEXT NOT NULL,
    album TEXT NOT NULL,
    album_artist TEXT NOT NULL,
    disc INTEGER NOT NULL,
    track_no INTEGER NOT NULL,
    duration REAL NOT NULL,
    sample_rate INTEGER NOT NULL,
    bits INTEGER NOT NULL,
    channels INTEGER NOT NULL,
    codec TEXT NOT NULL,
    rg_track REAL, rg_album REAL, rg_track_peak REAL, rg_album_peak REAL
);
CREATE INDEX IF NOT EXISTS tracks_root ON tracks(root_id);
CREATE TABLE IF NOT EXISTS favorites(path TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS recent(id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE);
CREATE TABLE IF NOT EXISTS playlists(
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS playlist_items(
    playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    pos INTEGER NOT NULL,
    path TEXT NOT NULL
);
"#;

pub fn path_to_db(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

impl Library {
    pub fn favorites(&self) -> Result<std::collections::HashSet<PathBuf>> {
        let mut stmt = self.conn.prepare("SELECT path FROM favorites")?;
        Ok(stmt
            .query_map([], |r| Ok(PathBuf::from(r.get::<_, String>(0)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_favorite(&self, path: &Path, add: bool) -> Result<()> {
        let query = if add {
            "INSERT OR IGNORE INTO favorites(path) VALUES (?1)"
        } else {
            "DELETE FROM favorites WHERE path=?1"
        };
        self.conn.execute(query, [path_to_db(path)])?;
        Ok(())
    }

    pub fn recent(&self) -> Result<Vec<PathBuf>> {
        let mut stmt = self.conn.prepare("SELECT path FROM recent ORDER BY id DESC")?;
        Ok(stmt
            .query_map([], |r| Ok(PathBuf::from(r.get::<_, String>(0)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn record_play(&mut self, path: &Path) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("INSERT OR REPLACE INTO recent(path) VALUES (?1)", [path_to_db(path)])?;
        tx.execute(
            "DELETE FROM recent WHERE id IN (SELECT id FROM recent ORDER BY id DESC LIMIT -1 OFFSET 200)",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path).with_context(|| format!("открытие базы {}", path.display()))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    pub fn roots(&self) -> Result<Vec<Root>> {
        let mut st = self.conn.prepare("SELECT id, path FROM roots ORDER BY path")?;
        let rows = st.query_map([], |r| {
            Ok(Root {
                id: r.get(0)?,
                path: PathBuf::from(r.get::<_, String>(1)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn add_root(&self, path: &Path) -> Result<Root> {
        let canon = std::fs::canonicalize(path).with_context(|| format!("папка недоступна: {}", path.display()))?;
        if !canon.is_dir() {
            anyhow::bail!("это не папка: {}", canon.display());
        }
        // Reject nested roots because they cause duplicate entries.
        for r in self.roots()? {
            if canon.starts_with(&r.path) || r.path.starts_with(&canon) {
                if canon == r.path {
                    return Ok(r);
                }
                anyhow::bail!("папка пересекается с уже добавленной: {}", r.path.display());
            }
        }
        self.conn
            .execute("INSERT INTO roots(path) VALUES (?1)", params![path_to_db(&canon)])?;
        Ok(Root {
            id: self.conn.last_insert_rowid(),
            path: canon,
        })
    }

    /// Removing a root also removes its tracks from the index (ON DELETE CASCADE).
    pub fn remove_root(&self, id: i64) -> Result<()> {
        self.conn.execute("PRAGMA foreign_keys = ON", [])?;
        self.conn
            .execute("DELETE FROM tracks WHERE root_id = ?1", params![id])?;
        self.conn.execute("DELETE FROM roots WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Locating the 257th row is enough; a full COUNT at startup is unnecessary.
    pub fn large_index(&self) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT EXISTS(SELECT 1 FROM tracks LIMIT 1 OFFSET 256)", [], |row| {
                row.get(0)
            })?)
    }

    pub fn tracks(&self) -> Result<Vec<Track>> {
        let mut st = self.conn.prepare(
            "SELECT id, root_id, path, title, artist, album, album_artist, disc, track_no, duration,
                    sample_rate, bits, channels, codec, rg_track, rg_album, rg_track_peak, rg_album_peak
             FROM tracks",
        )?;
        let rows = st.query_map([], |r| {
            Ok(Track {
                id: r.get(0)?,
                root_id: r.get(1)?,
                path: PathBuf::from(r.get::<_, String>(2)?),
                title: r.get(3)?,
                artist: r.get(4)?,
                album: r.get(5)?,
                album_artist: r.get(6)?,
                disc: r.get(7)?,
                track_no: r.get(8)?,
                duration: r.get(9)?,
                sample_rate: r.get(10)?,
                bits: r.get(11)?,
                channels: r.get(12)?,
                codec: r.get(13)?,
                rg_track_db: r.get(14)?,
                rg_album_db: r.get(15)?,
                rg_track_peak: r.get(16)?,
                rg_album_peak: r.get(17)?,
            })
        })?;
        let mut v = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        sort_tracks(&mut v);
        Ok(v)
    }

    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        let mut st = self
            .conn
            .prepare("SELECT id, name FROM playlists ORDER BY name COLLATE NOCASE")?;
        let rows = st.query_map([], |r| {
            Ok(Playlist {
                id: r.get(0)?,
                name: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn create_playlist(&self, name: &str) -> Result<i64> {
        let name = name.trim();
        anyhow::ensure!(!name.is_empty(), "пустое имя плейлиста");
        if let Some(id) = self
            .conn
            .query_row("SELECT id FROM playlists WHERE name = ?1", params![name], |r| r.get(0))
            .optional()?
        {
            return Ok(id);
        }
        self.conn
            .execute("INSERT INTO playlists(name) VALUES (?1)", params![name])?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn delete_playlist(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM playlist_items WHERE playlist_id = ?1", params![id])?;
        self.conn.execute("DELETE FROM playlists WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn playlist_items(&self, id: i64) -> Result<Vec<PathBuf>> {
        let mut st = self
            .conn
            .prepare("SELECT path FROM playlist_items WHERE playlist_id = ?1 ORDER BY pos")?;
        let rows = st.query_map(params![id], |r| Ok(PathBuf::from(r.get::<_, String>(0)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn set_playlist_items(&mut self, id: i64, items: &[PathBuf]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", params![id])?;
        for (i, p) in items.iter().enumerate() {
            tx.execute(
                "INSERT INTO playlist_items(playlist_id, pos, path) VALUES (?1, ?2, ?3)",
                params![id, i as i64, path_to_db(p)],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn append_to_playlist(&mut self, id: i64, items: &[PathBuf]) -> Result<()> {
        let mut all = self.playlist_items(id)?;
        all.extend_from_slice(items);
        self.set_playlist_items(id, &all)
    }
}

pub fn sort_tracks(v: &mut [Track]) {
    // Normalize case once per track while preserving disc and path ordering.
    v.sort_by_cached_key(|t| {
        (
            t.group_artist().to_lowercase(),
            t.album.to_lowercase(),
            t.disc,
            t.track_no,
            t.path.clone(),
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roots_and_playlists() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = Library::open(&dir.path().join("db.sqlite")).unwrap();
        let music = dir.path().join("Музыка с пробелом");
        std::fs::create_dir_all(music.join("вложенная")).unwrap();
        let r = lib.add_root(&music).unwrap();
        assert_eq!(lib.roots().unwrap().len(), 1);
        assert!(lib.add_root(&music.join("вложенная")).is_err());
        assert_eq!(lib.add_root(&music).unwrap().id, r.id);
        let pl = lib.create_playlist("Любимое").unwrap();
        lib.append_to_playlist(pl, &[PathBuf::from("/a/б.flac"), PathBuf::from("/c d/e.flac")])
            .unwrap();
        assert_eq!(lib.playlist_items(pl).unwrap().len(), 2);
        lib.remove_root(r.id).unwrap();
        assert!(lib.roots().unwrap().is_empty());
    }
}
