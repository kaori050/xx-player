//! Сохранение и восстановление сессии: очередь, текущий трек, позиция, режимы.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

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
    #[cfg(test)]
    pub fn load(path: &Path) -> Self {
        Self::read(path).0
    }

    fn read(path: &Path) -> (Self, Option<String>) {
        let Some(Snapshot { queue_id, mut session }) = read_toml(path) else {
            return (Self::default(), None);
        };
        if let Some(id) = &queue_id
            && let Some(checkpoint) = read_toml::<Checkpoint>(&position_path(path))
            && &checkpoint.queue_id == id
        {
            session.current = checkpoint.playback.current;
            session.position_secs = checkpoint.playback.position_secs;
            session.shuffle = checkpoint.playback.shuffle;
            session.repeat = checkpoint.playback.repeat;
        }
        if session.current.is_some_and(|index| index >= session.queue.len()) {
            session.current = None;
        }
        (session, queue_id)
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Playback {
    pub current: Option<usize>,
    pub position_secs: f64,
    pub shuffle: bool,
    pub repeat: Repeat,
}

#[derive(Deserialize)]
struct Snapshot {
    #[serde(default)]
    queue_id: Option<String>,
    #[serde(flatten)]
    session: Session,
}

#[derive(Serialize)]
struct QueueFile<'a> {
    queue_id: &'a str,
    queue: &'a [PathBuf],
    #[serde(flatten)]
    playback: Playback,
}

#[derive(Serialize, Deserialize)]
struct Checkpoint {
    queue_id: String,
    #[serde(flatten)]
    playback: Playback,
}

fn position_path(path: &Path) -> PathBuf {
    path.with_extension("position.toml")
}

fn read_toml<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    toml::from_str(&text).ok()
}

fn write_toml(path: &Path, value: &impl Serialize) -> Result<()> {
    crate::config::write_atomic(path, toml::to_string(value)?.as_bytes())
}

struct Save {
    queue: Option<Vec<PathBuf>>,
    playback: Playback,
}

pub struct Store {
    requests: Option<Sender<Save>>,
    pub errors: Receiver<String>,
    writer: Option<JoinHandle<()>>,
}

impl Store {
    pub fn open(path: PathBuf) -> (Session, Self, bool) {
        let (session, mut queue_id) = Session::read(&path);
        let needs_queue = queue_id.is_none();
        let (requests, jobs) = mpsc::channel::<Save>();
        let (report, errors) = mpsc::channel();
        let writer = thread::Builder::new()
            .name("xx-session".into())
            .spawn(move || {
                let position = position_path(&path);
                let mut queue = None;
                while let Ok(job) = jobs.recv() {
                    let mut playback = job.playback;
                    for job in std::iter::once(job).chain(jobs.try_iter()) {
                        if job.queue.is_some() {
                            queue = job.queue;
                        }
                        playback = job.playback;
                    }
                    let result = if let Some(entries) = &queue {
                        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
                        let id = format!("{}-{}", std::process::id(), now.as_nanos());
                        // This snapshot also contains a position. A checkpoint from an older queue
                        // is ignored even if the player exits between the two files being updated.
                        write_toml(
                            &path,
                            &QueueFile {
                                queue_id: &id,
                                queue: entries,
                                playback,
                            },
                        )
                        .map(|()| {
                            queue_id = Some(id);
                            queue = None;
                        })
                    } else if let Some(id) = &queue_id {
                        write_toml(
                            &position,
                            &Checkpoint {
                                queue_id: id.clone(),
                                playback,
                            },
                        )
                    } else {
                        continue;
                    };
                    if let Err(error) = result {
                        let _ = report.send(format!("{error:#}"));
                    }
                }
            })
            .expect("start session writer");
        (
            session,
            Self {
                requests: Some(requests),
                errors,
                writer: Some(writer),
            },
            needs_queue,
        )
    }

    pub fn save(&self, queue: Option<Vec<PathBuf>>, playback: Playback) -> bool {
        self.requests
            .as_ref()
            .is_some_and(|requests| requests.send(Save { queue, playback }).is_ok())
    }

    pub fn finish(&mut self) {
        self.requests.take();
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.finish();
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
        let (_, mut store, needs_queue) = Store::open(p.clone());
        assert!(needs_queue);
        store.save(
            Some(s.queue.clone()),
            Playback {
                current: s.current,
                position_secs: s.position_secs,
                shuffle: s.shuffle,
                repeat: s.repeat,
            },
        );
        store.finish();
        assert_eq!(Session::load(&p), s);
    }

    #[test]
    fn invalid_index_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("session.toml");
        std::fs::write(&p, "queue = []\ncurrent = 5\n").unwrap();
        assert_eq!(Session::load(&p).current, None);
    }

    #[test]
    fn checkpoints_leave_the_queue_file_alone_and_are_scoped_to_its_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        std::fs::write(&path, "queue = ['old.flac']\ncurrent = 0\nposition_secs = 7.0\n").unwrap();
        let (legacy, mut store, needs_queue) = Store::open(path.clone());
        assert!(needs_queue);
        assert_eq!(legacy.position_secs, 7.0);
        let mut playback = Playback {
            current: Some(0),
            position_secs: 7.0,
            shuffle: false,
            repeat: Repeat::Off,
        };
        assert!(store.save(Some(legacy.queue), playback));
        store.finish();
        let snapshot = std::fs::read(&path).unwrap();

        let (_, mut store, needs_queue) = Store::open(path.clone());
        assert!(!needs_queue);
        playback.position_secs = 12.5;
        assert!(store.save(None, playback));
        store.finish();
        assert_eq!(std::fs::read(&path).unwrap(), snapshot);
        assert_eq!(Session::load(&path).position_secs, 12.5);

        let (_, mut store, _) = Store::open(path.clone());
        playback.position_secs = 0.0;
        assert!(store.save(Some(vec![PathBuf::from("new.flac")]), playback));
        store.finish();
        let loaded = Session::load(&path);
        assert_eq!(loaded.queue, [PathBuf::from("new.flac")]);
        assert_eq!(loaded.position_secs, 0.0);
        assert_eq!(loaded.current, Some(0));
    }
}
