//! Сохранение и восстановление сессии: очередь, текущий трек, позиция, режимы.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    pub fn next(self) -> Self {
        match self {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Session {
    pub queue: Vec<PathBuf>,
    pub current: Option<usize>,
    pub position_secs: f64,
    pub shuffle: bool,
    pub repeat: Repeat,
}

impl Session {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .map(|mut s: Session| {
                if s.current.is_some_and(|c| c >= s.queue.len()) {
                    s.current = None;
                }
                s
            })
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        crate::config::write_atomic(path, toml::to_string_pretty(self)?.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_with_utf8_paths() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("session.toml");
        let s = Session {
            queue: vec![
                PathBuf::from("/Музыка/Альбом с пробелом/01 трек.flac"),
                PathBuf::from("/b/c.wav"),
            ],
            current: Some(1),
            position_secs: 42.5,
            shuffle: true,
            repeat: Repeat::One,
        };
        s.save(&p).unwrap();
        assert_eq!(Session::load(&p), s);
    }

    #[test]
    fn invalid_index_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("session.toml");
        std::fs::write(&p, "queue = []\ncurrent = 5\n").unwrap();
        assert_eq!(Session::load(&p).current, None);
    }
}
