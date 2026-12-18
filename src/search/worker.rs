//! Background search. Each source runs in its own thread with an HTTP timeout so a failure or
//! slow response from one source does not delay the others. Results from an outdated generation
//! (the user continued typing) are neither sent nor used to replace newer results.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use crate::config::NetworkSettings;
use crate::net::{Http, NetError, jamendo, musicbrainz};

use super::providers::{self, LocalTrack, Query};
use super::{SearchResult, Source, Tab};

pub const TIMEOUT: Duration = Duration::from_secs(8);

pub struct Job {
    pub generation: u64,
    pub query: Query,
    pub tab: Tab,
    pub page: u32,
    pub network: NetworkSettings,
    pub local: Arc<Vec<LocalTrack>>,
}

#[derive(Debug)]
pub enum Update {
    Results {
        generation: u64,
        source: Source,
        results: Vec<SearchResult>,
    },
    /// Store links (no network access).
    Stores {
        generation: u64,
        results: Vec<SearchResult>,
    },
    Failed {
        generation: u64,
        source: Source,
        error: String,
        offline: bool,
    },
    /// Tracklist and store links for the selected release.
    Detail {
        generation: u64,
        mbid: String,
        tracks: Vec<musicbrainz::MbTrack>,
        links: Vec<SearchResult>,
    },
    DetailFailed {
        generation: u64,
        mbid: String,
        error: String,
    },
}

pub fn is_offline(e: &NetError) -> bool {
    match e {
        NetError::Offline => true,
        NetError::Other(m) => {
            let m = m.to_lowercase();
            [
                "dns",
                "resolve",
                "connection refused",
                "network is unreachable",
                "no route",
                "failed to lookup",
                "connect",
            ]
            .iter()
            .any(|k| m.contains(k))
        }
        _ => false,
    }
}

/// Network operations for sources (replaced in tests to simulate timeouts, errors, and fixtures).
pub trait Net: Send + Sync {
    fn recordings(&self, q: &Query, page: u32) -> Result<Vec<musicbrainz::MbRecording>, NetError>;
    fn releases(&self, q: &Query, page: u32) -> Result<Vec<SearchResult>, NetError>;
    fn jamendo(&self, client_id: &str, q: &Query, page: u32) -> Result<Vec<SearchResult>, NetError>;
    fn detail(&self, mbid: &str) -> Result<musicbrainz::MbReleaseDetail, NetError>;
}

impl Net for Http {
    fn recordings(&self, q: &Query, page: u32) -> Result<Vec<musicbrainz::MbRecording>, NetError> {
        providers::mb_recordings(self, q, page)
    }
    fn releases(&self, q: &Query, page: u32) -> Result<Vec<SearchResult>, NetError> {
        providers::mb_releases(self, q, page)
    }
    fn jamendo(&self, client_id: &str, q: &Query, page: u32) -> Result<Vec<SearchResult>, NetError> {
        providers::jamendo(self, client_id, q, page)
    }
    fn detail(&self, mbid: &str) -> Result<musicbrainz::MbReleaseDetail, NetError> {
        musicbrainz::release_detail(self, mbid)
    }
}

pub struct SearchWorker {
    tx: Sender<Update>,
    pub rx: Receiver<Update>,
    pub latest: Arc<AtomicU64>,
    cache_dir: Option<PathBuf>,
    http: Option<(String, Arc<dyn Net>)>,
    /// Substitute the network layer for tests.
    pub net_override: Option<Arc<dyn Net>>,
}

impl SearchWorker {
    pub fn new(cache_dir: Option<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            latest: Arc::new(AtomicU64::new(0)),
            cache_dir,
            http: None,
            net_override: None,
        }
    }

    fn http(&mut self, contact: &str) -> Arc<dyn Net> {
        if let Some(h) = &self.net_override {
            return h.clone();
        }
        if self.http.as_ref().is_none_or(|(c, _)| c != contact) {
            self.http = Some((
                contact.to_string(),
                Arc::new(Http::new(contact, self.cache_dir.clone(), TIMEOUT)),
            ));
        }
        self.http.as_ref().unwrap().1.clone()
    }

    /// Start a search, returning the sources from which responses are expected.
    pub fn start(&mut self, job: Job) -> Vec<Source> {
        let g = job.generation;
        self.latest.store(g, Ordering::SeqCst);
        let q = job.query.clone();
        let mut pending = vec![];

        // Always include the library (it works offline too).
        {
            let tx = self.tx.clone();
            let latest = self.latest.clone();
            let local = job.local.clone();
            let q = q.clone();
            let page = job.page;
            let tab = job.tab;
            pending.push(Source::Local);
            std::thread::spawn(move || {
                let all = providers::local(&q, &local);
                // Local results are tracks; show them only on the first page of the releases tab.
                let results: Vec<SearchResult> = if tab == Tab::Tracks || page == 0 {
                    all.into_iter()
                        .skip((page * providers::PAGE) as usize * (tab == Tab::Tracks) as usize)
                        .take(providers::PAGE as usize)
                        .collect()
                } else {
                    vec![]
                };
                if latest.load(Ordering::SeqCst) == g {
                    let _ = tx.send(Update::Results {
                        generation: g,
                        source: Source::Local,
                        results,
                    });
                }
            });
        }

        // Store links are offline, shown only on the first page of the releases tab.
        if job.tab == Tab::Releases && job.page == 0 && !q.text.is_empty() {
            let t = &job.network.providers;
            let results: Vec<SearchResult> = providers::STORES
                .iter()
                .filter(|s| match s.source {
                    Source::Qobuz => t.qobuz,
                    Source::Bandcamp => t.bandcamp,
                    Source::HdTracks => t.hdtracks,
                    Source::NativeDsd => t.nativedsd,
                    _ => false,
                })
                .map(|s| providers::store_link(s, &q, &job.network.country))
                .collect();
            let _ = self.tx.send(Update::Stores { generation: g, results });
        }

        if !job.network.enabled || q.text.chars().count() < 2 {
            return pending;
        }
        let http = self.http(&job.network.contact);

        if job.network.providers.musicbrainz {
            pending.push(Source::MusicBrainz);
            let (tx, latest, http, q, tab, page) = (
                self.tx.clone(),
                self.latest.clone(),
                http.clone(),
                q.clone(),
                job.tab,
                job.page,
            );
            std::thread::spawn(move || {
                let stale = || latest.load(Ordering::SeqCst) != g;
                let send_err = |e: NetError| {
                    if !stale() {
                        let _ = tx.send(Update::Failed {
                            generation: g,
                            source: Source::MusicBrainz,
                            offline: is_offline(&e),
                            error: e.to_string(),
                        });
                    }
                };
                // Recordings are needed in both tabs (releases containing the track).
                let recs = match http.recordings(&q, page) {
                    Ok(r) => r,
                    Err(e) => return send_err(e),
                };
                if stale() {
                    return;
                }
                let mut results = match tab {
                    Tab::Tracks => providers::recording_results(&q, &recs),
                    Tab::Releases => providers::releases_from_recordings(&q, &recs),
                };
                if tab == Tab::Releases {
                    let _ = tx.send(Update::Results {
                        generation: g,
                        source: Source::MusicBrainz,
                        results: results.clone(),
                    });
                    match http.releases(&q, page) {
                        Ok(r) => results.extend(r),
                        Err(e) => return send_err(e),
                    }
                }
                if !stale() {
                    let _ = tx.send(Update::Results {
                        generation: g,
                        source: Source::MusicBrainz,
                        results,
                    });
                }
            });
        }

        if job.network.providers.jamendo
            && let Some(id) = jamendo::client_id(&job.network.jamendo_client_id)
            && job.tab == Tab::Tracks
        {
            pending.push(Source::Jamendo);
            let (tx, latest, http, q, page) = (self.tx.clone(), self.latest.clone(), http.clone(), q.clone(), job.page);
            std::thread::spawn(move || {
                let r = http.jamendo(&id, &q, page);
                if latest.load(Ordering::SeqCst) != g {
                    return;
                }
                let _ = tx.send(match r {
                    Ok(results) => Update::Results {
                        generation: g,
                        source: Source::Jamendo,
                        results,
                    },
                    Err(e) => Update::Failed {
                        generation: g,
                        source: Source::Jamendo,
                        offline: is_offline(&e),
                        error: e.to_string(),
                    },
                });
            });
        }
        pending
    }

    /// Tracklist and release URL relationships (the "open release tracks" action).
    pub fn detail(&mut self, generation: u64, mbid: String, q: Query, network: &NetworkSettings) {
        if !network.enabled {
            let _ = self.tx.send(Update::DetailFailed {
                generation,
                mbid,
                error: "сеть отключена".into(),
            });
            return;
        }
        let http = self.http(&network.contact);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(match http.detail(&mbid) {
                Ok(d) => Update::Detail {
                    generation,
                    links: providers::release_links(&q, &d),
                    tracks: d.tracks,
                    mbid,
                },
                Err(e) => Update::DetailFailed {
                    generation,
                    mbid,
                    error: e.to_string(),
                },
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn job(g: u64, text: &str, network: bool) -> Job {
        let mut n = NetworkSettings {
            enabled: network,
            ..Default::default()
        };
        n.providers.jamendo = false;
        Job {
            generation: g,
            query: Query::parse(text),
            tab: Tab::Releases,
            page: 0,
            network: n,
            local: Arc::new(vec![LocalTrack {
                path: "/m/so_what.flac".into(),
                title: "So What".into(),
                artist: "Miles Davis".into(),
                album: "Kind of Blue".into(),
                codec: "FLAC".into(),
                bits: 16,
                rate: 44_100,
                verified: false,
                upsampled: false,
            }]),
        }
    }

    #[test]
    fn offline_mode_keeps_local_and_store_links() {
        let mut w = SearchWorker::new(None);
        let pending = w.start(job(1, "Miles Davis - So What", false));
        assert_eq!(pending, vec![Source::Local]);
        let mut sources = vec![];
        while let Ok(u) = w.rx.recv_timeout(Duration::from_millis(500)) {
            match u {
                Update::Results { source, results, .. } => sources.push((source, results.len())),
                Update::Stores { results, .. } => sources.push((Source::Qobuz, results.len())),
                _ => {}
            }
        }
        assert!(sources.contains(&(Source::Local, 1)));
        assert!(sources.iter().any(|(s, n)| *s == Source::Qobuz && *n == 4));
    }

    /// Slow source: the "network" times out after 400 ms; Jamendo returns a format error.
    struct SlowNet;
    impl Net for SlowNet {
        fn recordings(&self, _: &Query, _: u32) -> Result<Vec<musicbrainz::MbRecording>, NetError> {
            std::thread::sleep(Duration::from_millis(400));
            Err(NetError::Timeout)
        }
        fn releases(&self, _: &Query, _: u32) -> Result<Vec<SearchResult>, NetError> {
            Err(NetError::Timeout)
        }
        fn jamendo(&self, _: &str, _: &Query, _: u32) -> Result<Vec<SearchResult>, NetError> {
            Err(NetError::Other("неверный JSON".into()))
        }
        fn detail(&self, _: &str) -> Result<musicbrainz::MbReleaseDetail, NetError> {
            Ok(musicbrainz::parse_release_detail(&crate::net::fixture(
                "mb_release_detail_compilation.json",
            )))
        }
    }

    #[test]
    fn slow_source_times_out_and_is_isolated() {
        let mut w = SearchWorker::new(None);
        w.net_override = Some(Arc::new(SlowNet));
        let mut j = job(7, "Miles Davis - So What", true);
        j.tab = Tab::Tracks;
        j.network.providers.jamendo = true;
        j.network.jamendo_client_id = "test".into();
        let t0 = Instant::now();
        let pending = w.start(j);
        assert_eq!(pending, vec![Source::Local, Source::MusicBrainz, Source::Jamendo]);
        let (mut local_at, mut mb_err, mut jam_err) = (None, None, None);
        while let Ok(u) = w.rx.recv_timeout(Duration::from_secs(3)) {
            match u {
                Update::Results {
                    source: Source::Local, ..
                } => local_at = Some(t0.elapsed()),
                Update::Failed {
                    source: Source::MusicBrainz,
                    error,
                    ..
                } => mb_err = Some(error),
                Update::Failed {
                    source: Source::Jamendo,
                    error,
                    ..
                } => jam_err = Some(error),
                _ => {}
            }
            if local_at.is_some() && mb_err.is_some() && jam_err.is_some() {
                break;
            }
        }
        assert!(local_at.unwrap() < Duration::from_millis(300), "медиатека не ждёт сеть");
        assert_eq!(mb_err.as_deref(), Some("таймаут"));
        assert!(jam_err.is_some());
    }

    /// No network: connection refused. Mark the source offline while the library responds;
    /// overload (503) is a separate error rather than an offline status.
    struct RefusedNet(String);
    impl Net for RefusedNet {
        fn recordings(&self, _: &Query, _: u32) -> Result<Vec<musicbrainz::MbRecording>, NetError> {
            Err(NetError::Other(self.0.clone()))
        }
        fn releases(&self, _: &Query, _: u32) -> Result<Vec<SearchResult>, NetError> {
            Err(NetError::Other(self.0.clone()))
        }
        fn jamendo(&self, _: &str, _: &Query, _: u32) -> Result<Vec<SearchResult>, NetError> {
            Err(NetError::RateLimited)
        }
        fn detail(&self, _: &str) -> Result<musicbrainz::MbReleaseDetail, NetError> {
            Err(NetError::NotFound)
        }
    }

    #[test]
    fn connection_refused_is_offline_and_other_sources_survive() {
        // Actual ureq connection-refused error (closed local port).
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        // Windows retries SYN packets on a closed port for about 2 seconds, so allow extra timeout headroom.
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        let msg = agent
            .get(&format!("http://127.0.0.1:{port}/"))
            .call()
            .unwrap_err()
            .to_string();
        assert!(is_offline(&NetError::Other(msg.clone())), "{msg}");
        assert!(!is_offline(&NetError::RateLimited));
        assert!(!is_offline(&NetError::Status(500)));

        let mut w = SearchWorker::new(None);
        w.net_override = Some(Arc::new(RefusedNet(msg)));
        let mut j = job(3, "Miles Davis - So What", true);
        j.tab = Tab::Tracks; // Jamendo returns tracks
        j.network.providers.jamendo = true;
        j.network.jamendo_client_id = "test".into();
        w.start(j);
        let (mut local, mut mb_offline, mut jam) = (false, None, None);
        while let Ok(u) = w.rx.recv_timeout(Duration::from_secs(2)) {
            match u {
                Update::Results {
                    source: Source::Local, ..
                } => local = true,
                Update::Failed {
                    source: Source::MusicBrainz,
                    offline,
                    ..
                } => mb_offline = Some(offline),
                Update::Failed {
                    source: Source::Jamendo,
                    error,
                    offline,
                    ..
                } => jam = Some((error, offline)),
                _ => {}
            }
        }
        assert!(local, "медиатека отвечает без сети");
        assert_eq!(mb_offline, Some(true));
        let (e, off) = jam.unwrap();
        assert!(e.contains("503") && !off, "{e}");
    }

    #[test]
    fn release_detail_gives_store_links() {
        let mut w = SearchWorker::new(None);
        w.net_override = Some(Arc::new(SlowNet));
        let n = NetworkSettings {
            enabled: true,
            ..Default::default()
        };
        w.detail(
            3,
            "33333333-3333-4333-8333-333333333333".into(),
            Query::parse("Miles Davis - So What"),
            &n,
        );
        match w.rx.recv_timeout(Duration::from_secs(2)).unwrap() {
            Update::Detail { tracks, links, .. } => {
                assert_eq!(tracks.len(), 3);
                assert_eq!(links.len(), 2);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn stale_generation_is_dropped() {
        let mut w = SearchWorker::new(None);
        w.start(job(1, "Miles", false));
        w.start(job(2, "Miles Davis", false));
        let mut gens = vec![];
        while let Ok(u) = w.rx.recv_timeout(Duration::from_millis(300)) {
            if let Update::Results {
                generation,
                source: Source::Local,
                ..
            } = u
            {
                gens.push(generation);
            }
        }
        // The first generation may have been sent before the second started, but the latest response is from the second.
        assert_eq!(gens.last(), Some(&2));
    }
}

#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn live_musicbrainz_and_caa() {
        use crate::net::{Http, coverart};
        use crate::search::providers::*;
        let http = Http::new("", None, std::time::Duration::from_secs(15));
        let q = Query::parse("Miles Davis - So What");
        let recs = mb_recordings(&http, &q, 0).unwrap();
        println!("recordings: {}", recs.len());
        let rel = releases_from_recordings(&q, &recs);
        let hit = rel.iter().filter(|r| r.contains_query_track).count();
        println!("releases containing track: {hit}/{}", rel.len());
        let albums = mb_releases(&http, &Query::parse("Miles Davis - Kind of Blue"), 0).unwrap();
        println!(
            "album search top: {} — {} [{}] {}",
            albums[0].artist, albums[0].title, albums[0].edition, albums[0].matched
        );
        let mut got = false;
        for a in albums.iter().take(5) {
            if let Ok(b) = coverart::fetch_front(&http, a.release_mbid.as_ref().unwrap()) {
                let img = crate::cover::decode_limited(&b).unwrap();
                println!(
                    "CAA front {}: {} bytes, {}x{}",
                    a.release_mbid.as_ref().unwrap(),
                    b.len(),
                    img.width(),
                    img.height()
                );
                got = true;
                break;
            }
        }
        assert!(got && hit > 0);
        let d = crate::net::musicbrainz::release_detail(&http, albums[0].release_mbid.as_ref().unwrap()).unwrap();
        println!(
            "detail tracks {}, url rels {:?}",
            d.tracks.len(),
            d.urls.iter().map(|u| &u.kind).collect::<Vec<_>>()
        );
    }
}
