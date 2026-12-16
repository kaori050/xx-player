//! Local library search on an immutable snapshot rebuilt by the scanner.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use crate::app::{ItemKind, Nav, SearchHit};
use crate::config::LibraryFilter;
use crate::library::{Playlist, Track};

struct Fields {
    artist: String,
    album: String,
    title: String,
    file: String,
}

#[derive(Clone, Default)]
pub struct Index(Arc<[Fields]>);

impl Index {
    pub fn new(tracks: &[Track]) -> Self {
        Self(
            tracks
                .iter()
                .map(|t| Fields {
                    artist: t.group_artist().to_lowercase(),
                    album: t.album.to_lowercase(),
                    title: t.title.to_lowercase(),
                    file: t.path.file_name().unwrap_or_default().to_string_lossy().to_lowercase(),
                })
                .collect(),
        )
    }
}

pub struct Query {
    pub text: String,
    pub tracks: Arc<[Track]>,
    pub index: Index,
    pub playlists: Arc<[Playlist]>,
    pub filter: LibraryFilter,
    pub unknown_artist: &'static str,
    pub unknown_album: &'static str,
}

impl Query {
    fn artist<'a>(&self, track: &'a Track) -> &'a str {
        if track.group_artist().is_empty() {
            self.unknown_artist
        } else {
            track.group_artist()
        }
    }

    fn run(&self, cancelled: impl Fn() -> bool) -> Option<Vec<SearchHit>> {
        let query = self.text.as_str();
        let mut artists: Vec<&str> = Vec::new();
        let mut albums: Vec<(&str, &str)> = Vec::new();
        let unknown_artist = self.unknown_artist.to_lowercase();
        let unknown_album = self.unknown_album.to_lowercase();
        let tracks = || {
            self.tracks
                .iter()
                .zip(self.index.0.iter())
                .filter(|(t, _)| t.matches(self.filter))
        };
        for (i, (track, fields)) in tracks().enumerate() {
            if i.is_multiple_of(256) && cancelled() {
                return None;
            }
            if artists.len() == 20 && albums.len() == 30 {
                break;
            }
            let artist = self.artist(track);
            let artist_key = if fields.artist.is_empty() {
                &unknown_artist
            } else {
                &fields.artist
            };
            if artists.len() < 20 && artist_key.contains(query) && !artists.contains(&artist) {
                artists.push(artist);
            }
            let album_key = if fields.album.is_empty() {
                &unknown_album
            } else {
                &fields.album
            };
            if albums.len() < 30 && album_key.contains(query) {
                let album = if track.album.is_empty() {
                    self.unknown_album
                } else {
                    &track.album
                };
                if !albums.contains(&(artist, album)) {
                    albums.push((artist, album));
                }
            }
        }

        let mut hits = Vec::new();
        hits.extend(artists.into_iter().map(|artist| SearchHit {
            label: artist.into(),
            kind_label: "artist",
            kind: ItemKind::Open(Nav::Albums {
                artist: Some(artist.into()),
            }),
        }));
        hits.extend(albums.into_iter().map(|(artist, album)| SearchHit {
            label: format!("{album} — {artist}"),
            kind_label: "album",
            kind: ItemKind::Open(Nav::AlbumTracks {
                artist: artist.into(),
                album: album.into(),
            }),
        }));
        hits.extend(
            self.playlists
                .iter()
                .filter(|p| p.name.to_lowercase().contains(query))
                .map(|p| SearchHit {
                    label: p.name.clone(),
                    kind_label: "playlist",
                    kind: ItemKind::Open(Nav::PlaylistTracks {
                        id: p.id,
                        name: p.name.clone(),
                    }),
                }),
        );
        for (i, (track, fields)) in tracks().enumerate() {
            if i.is_multiple_of(256) && cancelled() {
                return None;
            }
            if hits.len() > 300 {
                break;
            }
            if fields.title.contains(query) || fields.file.contains(query) {
                hits.push(SearchHit {
                    label: format!("{} — {}", track.title, self.artist(track)),
                    kind_label: "track",
                    kind: ItemKind::Track(track.path.clone()),
                });
            }
        }
        Some(hits)
    }
}

pub struct Worker {
    jobs: Sender<(u64, Query)>,
    pub results: Receiver<(u64, Vec<SearchHit>)>,
    latest: Arc<AtomicU64>,
}

impl Worker {
    pub fn spawn() -> Self {
        let (jobs, requests) = mpsc::channel::<(u64, Query)>();
        let (publish, results) = mpsc::channel();
        let latest = Arc::new(AtomicU64::new(0));
        let active = latest.clone();
        std::thread::Builder::new()
            .name("xx-local-search".into())
            .spawn(move || {
                while let Ok(mut job) = requests.recv() {
                    while let Ok(newer) = requests.try_recv() {
                        job = newer;
                    }
                    let (id, query) = job;
                    let cancelled = || active.load(Ordering::Relaxed) != id;
                    if !cancelled()
                        && let Some(hits) = query.run(cancelled)
                        && !cancelled()
                        && publish.send((id, hits)).is_err()
                    {
                        break;
                    }
                }
            })
            .expect("start local search worker");
        Self { jobs, results, latest }
    }

    pub fn cancel(&self) {
        self.latest.fetch_add(1, Ordering::Relaxed);
    }

    pub fn submit(&self, query: Query) -> Option<u64> {
        let id = self.latest.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        self.jobs.send((id, query)).ok().map(|()| id)
    }
}
