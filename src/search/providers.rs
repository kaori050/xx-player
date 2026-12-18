//! Source adapters. Parsing is separate from network access so adapters can be tested with fixtures.

use std::path::PathBuf;

use crate::net::musicbrainz::{self, MbRecording, MbRelease, MbReleaseDetail};
use crate::net::{self, Http, NetError, jamendo, url_encode};

use super::matching::{self, MatchInput};
use super::{Availability, Entry, Quality, ResultKind, SearchResult, Source};

pub const PAGE: u32 = 10;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    pub text: String,
    /// Parse from "Artist - Title" if the separator is present.
    pub artist: String,
    pub title: String,
}

impl Query {
    pub fn parse(text: &str) -> Self {
        let t = text.trim();
        for sep in [" — ", " – ", " - "] {
            if let Some((a, b)) = t.split_once(sep) {
                return Self {
                    text: t.into(),
                    artist: a.trim().into(),
                    title: b.trim().into(),
                };
            }
        }
        Self {
            text: t.into(),
            artist: String::new(),
            title: t.into(),
        }
    }

    fn input(&self) -> MatchInput<'_> {
        MatchInput {
            artist: &self.artist,
            title: &self.title,
            isrc: None,
            mbid: None,
        }
    }

    /// Match without an explicit artist: compare free text against "artist + title".
    pub fn score(&self, artist: &str, title: &str, isrcs: &[String]) -> u32 {
        if self.artist.is_empty() {
            let combined = format!("{artist} {title}");
            let s1 = matching::similarity(&self.text, title);
            let s2 = matching::similarity(&self.text, &combined);
            let qv = matching::versions(&self.text);
            let pen = if qv == matching::versions(title) { 0.0 } else { 0.2 };
            ((s1.max(s2) - pen).clamp(0.0, 1.0) * 99.0).round() as u32
        } else {
            matching::score(&self.input(), artist, title, isrcs, "")
        }
    }

    pub fn lucene_recording(&self) -> String {
        if self.artist.is_empty() {
            musicbrainz::lucene_escape(&self.text)
        } else {
            format!(
                "recording:\"{}\" AND artist:\"{}\"",
                musicbrainz::lucene_escape(&self.title),
                musicbrainz::lucene_escape(&self.artist)
            )
        }
    }

    pub fn lucene_release(&self) -> String {
        if self.artist.is_empty() {
            musicbrainz::lucene_escape(&self.text)
        } else {
            musicbrainz::album_query(&self.artist, &self.title)
        }
    }
}

// ------------------------------------------------------------------ library

#[derive(Debug, Clone, PartialEq)]
pub struct LocalTrack {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub codec: String,
    pub bits: u32,
    pub rate: u32,
    /// Values verified by the decoder (`library::verify`).
    pub verified: bool,
    pub upsampled: bool,
}

pub fn local(q: &Query, tracks: &[LocalTrack]) -> Vec<SearchResult> {
    let mut out: Vec<SearchResult> = tracks
        .iter()
        .filter_map(|t| {
            let m = q.score(&t.artist, &t.title, &[]).max(if q.artist.is_empty() {
                q.score(&t.artist, &t.album, &[])
            } else {
                0
            });
            (m >= 45).then(|| {
                let mut r = SearchResult::new(
                    Source::Local,
                    ResultKind::ConfirmedOffer,
                    Entry::Track,
                    &t.title,
                    &t.artist,
                );
                r.detail = t.album.clone();
                r.local_path = Some(t.path.clone());
                r.availability = Availability::Local;
                r.matched = m;
                r.versions = matching::versions(&t.title);
                // Format and bit depth come from the scanner (Lofty + Symphonia); Hi-Res requires verification.
                r.quality = Quality {
                    flac: Some(t.codec.eq_ignore_ascii_case("flac")),
                    bits: (t.bits > 0).then_some(t.bits),
                    rate: (t.rate > 0).then_some(t.rate),
                    confirmed: t.verified,
                    upsampled: t.upsampled,
                };
                if !t.verified {
                    r.kind = ResultKind::ReleaseLink;
                }
                r
            })
        })
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(r.matched));
    out
}

// ------------------------------------------------------------------ MusicBrainz

fn edition(r: &MbRelease) -> String {
    let mut parts = vec![];
    if !r.date.is_empty() {
        parts.push(r.date.clone());
    }
    if !r.country.is_empty() {
        parts.push(r.country.clone());
    }
    if !r.disambiguation.is_empty() {
        parts.push(r.disambiguation.clone());
    }
    if !r.formats.is_empty() {
        parts.push(r.formats.join("+"));
    }
    parts.join(" · ")
}

pub fn release_result(q: &Query, r: &MbRelease) -> SearchResult {
    let entry = if r.compilation {
        Entry::Compilation
    } else {
        Entry::Album
    };
    let mut x = SearchResult::new(Source::MusicBrainz, ResultKind::ReleaseLink, entry, &r.title, &r.artist);
    x.date = r.date.clone();
    x.country = r.country.clone();
    x.edition = edition(r);
    x.url = Some(musicbrainz::release_page(&r.id));
    x.release_mbid = Some(r.id.clone());
    x.matched = q.score(&r.artist, &r.title, &[]).max(if q.artist.is_empty() {
        0
    } else {
        matching::score(&q.input(), &r.artist, &r.title, &[], "")
    });
    x.versions = matching::versions(&format!("{} {}", r.title, r.disambiguation));
    x
}

/// Releases from recording search: albums and compilations containing the queried track.
pub fn releases_from_recordings(q: &Query, recs: &[MbRecording]) -> Vec<SearchResult> {
    let mut out = vec![];
    for rec in recs {
        let m = q.score(&rec.artist, &rec.title, &rec.isrcs);
        let artist_ok = q.artist.is_empty() || matching::artist_matches(&q.artist, &rec.artist);
        for rel in &rec.releases {
            let mut x = release_result(q, rel);
            x.matched = m;
            x.detail = format!("♪ {} — {}", rec.artist, rec.title);
            x.contains_query_track = artist_ok && m >= 70;
            x.isrcs = rec.isrcs.clone();
            x.versions = matching::versions(&format!("{} {}", rec.title, rec.disambiguation));
            out.push(x);
        }
    }
    out
}

pub fn recording_results(q: &Query, recs: &[MbRecording]) -> Vec<SearchResult> {
    recs.iter()
        .map(|rec| {
            let mut x = SearchResult::new(
                Source::MusicBrainz,
                ResultKind::ReleaseLink,
                Entry::Track,
                &rec.title,
                &rec.artist,
            );
            x.detail = rec.releases.first().map(|r| r.title.clone()).unwrap_or_default();
            x.edition = rec.disambiguation.clone();
            x.url = Some(musicbrainz::recording_page(&rec.id));
            x.isrcs = rec.isrcs.clone();
            x.matched = q.score(&rec.artist, &rec.title, &rec.isrcs);
            x.versions = matching::versions(&format!("{} {}", rec.title, rec.disambiguation));
            x
        })
        .collect()
}

fn source_for_url(url: &str) -> Source {
    let host = net::parse_https(url).map(|(h, _)| h).unwrap_or_default();
    if net::host_allowed(&host, &["qobuz.com", "www.qobuz.com"]) {
        Source::Qobuz
    } else if net::host_allowed(&host, &["bandcamp.com", "*.bandcamp.com"]) {
        Source::Bandcamp
    } else if net::host_allowed(&host, &["hdtracks.com", "www.hdtracks.com"]) {
        Source::HdTracks
    } else if net::host_allowed(&host, &["nativedsd.com", "www.nativedsd.com"]) {
        Source::NativeDsd
    } else if net::host_allowed(&host, &["jamendo.com", "*.jamendo.com"]) {
        Source::Jamendo
    } else {
        Source::MusicBrainz
    }
}

/// Store links from release URL relationships ("purchase for download", "free download").
/// These are reliable metadata relationships, but they do not specify format or quality.
pub fn release_links(q: &Query, d: &MbReleaseDetail) -> Vec<SearchResult> {
    let contains = d.tracks.iter().any(|t| {
        let s = q.score(&t.artist, &t.title, &t.isrcs);
        s >= 70 && (q.artist.is_empty() || matching::artist_matches(&q.artist, &t.artist))
    });
    d.urls
        .iter()
        .filter_map(|u| {
            let availability = match u.kind.as_str() {
                "purchase for download" => Availability::Purchase,
                "free download" => Availability::Free,
                _ => return None,
            };
            net::validate_browser_url(&u.url).ok()?;
            let entry = if d.release.compilation {
                Entry::Compilation
            } else {
                Entry::Album
            };
            let mut x = SearchResult::new(
                source_for_url(&u.url),
                ResultKind::ReleaseLink,
                entry,
                &d.release.title,
                &d.release.artist,
            );
            x.url = Some(u.url.clone());
            x.release_mbid = Some(d.release.id.clone());
            x.date = d.release.date.clone();
            x.country = d.release.country.clone();
            x.edition = edition(&d.release);
            x.availability = availability;
            x.contains_query_track = contains;
            x.matched = if contains {
                90
            } else {
                q.score(&d.release.artist, &d.release.title, &[])
            };
            x.detail = format!("{} (MusicBrainz)", u.kind);
            Some(x)
        })
        .collect()
}

pub fn mb_releases(http: &Http, q: &Query, page: u32) -> Result<Vec<SearchResult>, NetError> {
    let list = musicbrainz::search_releases(http, &q.lucene_release(), PAGE, page * PAGE)?;
    Ok(list.iter().map(|r| release_result(q, r)).collect())
}

pub fn mb_recordings(http: &Http, q: &Query, page: u32) -> Result<Vec<MbRecording>, NetError> {
    musicbrainz::search_recordings(http, &q.lucene_recording(), PAGE, page * PAGE)
}

// ------------------------------------------------------------------ Jamendo

/// Only tracks that allow downloads and have a nonempty HTTPS link (FLAC requested
/// with the documented `audiodlformat=flac` parameter). The API does not provide bit depth or sample rate.
pub fn jamendo_results(q: &Query, tracks: &[jamendo::JamendoTrack]) -> Vec<SearchResult> {
    tracks
        .iter()
        .filter(|t| {
            t.download_allowed && !t.download_url.is_empty() && net::validate_browser_url(&t.download_url).is_ok()
        })
        .map(|t| {
            let mut x = SearchResult::new(
                Source::Jamendo,
                ResultKind::ConfirmedOffer,
                Entry::Track,
                &t.title,
                &t.artist,
            );
            x.detail = t.album.clone();
            x.url = net::validate_browser_url(&t.share_url)
                .is_ok()
                .then(|| t.share_url.clone());
            x.download_url = Some(t.download_url.clone());
            x.availability = Availability::Free;
            x.quality = Quality {
                flac: Some(true),
                bits: None,
                rate: None,
                confirmed: true,
                upsampled: false,
            };
            x.matched = q.score(&t.artist, &t.title, &[]);
            x.license = t.license.clone();
            x
        })
        .collect()
}

pub fn jamendo(http: &Http, client_id: &str, q: &Query, page: u32) -> Result<Vec<SearchResult>, NetError> {
    let tracks = jamendo::search_flac(http, client_id, &q.text, PAGE, page * PAGE)?;
    Ok(jamendo_results(q, &tracks))
}

// ------------------------------------------------------------------ stores (open in browser)

pub struct Store {
    pub source: Source,
    /// Verified search URL template (`{q}` is the query). `None` means no verified template.
    pub search: fn(country: &str) -> Option<String>,
    /// Catalog page if parameterized search is unavailable.
    pub catalog: &'static str,
}

fn qobuz_search(country: &str) -> Option<String> {
    // Verified in a browser (2026-12-05): /fr-fr/ and /de-de/search?q=… return results.
    // Other storefronts are unverified; use the catalog and copy the query.
    match country {
        "FR" => Some("https://www.qobuz.com/fr-fr/search?q={q}".into()),
        "DE" => Some("https://www.qobuz.com/de-de/search?q={q}".into()),
        _ => None,
    }
}
fn bandcamp_search(_: &str) -> Option<String> {
    // Verified in a browser: bandcamp.com/search?q=… shows results after client verification.
    Some("https://bandcamp.com/search?q={q}".into())
}
fn nativedsd_search(_: &str) -> Option<String> {
    // Verified in a browser: Shopify search with type=product.
    Some("https://www.nativedsd.com/search?type=product&q={q}".into())
}
fn none_search(_: &str) -> Option<String> {
    None
}

pub const STORES: &[Store] = &[
    Store {
        source: Source::Qobuz,
        search: qobuz_search,
        catalog: "https://www.qobuz.com/",
    },
    Store {
        source: Source::Bandcamp,
        search: bandcamp_search,
        catalog: "https://bandcamp.com/",
    },
    // HDtracks is a JavaScript catalog; `/search?q=` returns 404.
    Store {
        source: Source::HdTracks,
        search: none_search,
        catalog: "https://www.hdtracks.com/",
    },
    // Without a query parameter, use the FLAC downloads section.
    Store {
        source: Source::NativeDsd,
        search: nativedsd_search,
        catalog: "https://www.nativedsd.com/collections/flac-downloads",
    },
];

pub fn store_link(store: &Store, q: &Query, country: &str) -> SearchResult {
    let mut x = SearchResult::new(
        store.source,
        ResultKind::ExternalSearch,
        Entry::Store,
        store.source.label(crate::i18n::Lang::En),
        "",
    );
    x.availability = Availability::External;
    match (store.search)(country) {
        Some(t) => {
            x.url = Some(t.replace("{q}", &url_encode(&q.text)));
            x.detail = format!("«{}»", q.text);
        }
        None => {
            x.url = Some(store.catalog.to_string());
            x.copy_query = true;
        }
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::fixture;
    use crate::search::{Filters, rank};

    #[test]
    fn query_parsing() {
        let q = Query::parse("Miles Davis - So What");
        assert_eq!((q.artist.as_str(), q.title.as_str()), ("Miles Davis", "So What"));
        assert!(q.lucene_recording().contains("artist:\"Miles Davis\""));
        let q = Query::parse("kind of blue");
        assert!(q.artist.is_empty());
    }

    #[test]
    fn compilation_containing_track_ranks_first() {
        let q = Query::parse("Miles Davis - So What");
        let recs = musicbrainz::parse_recording_search(&fixture("mb_recording_search.json"));
        let mut all = releases_from_recordings(&q, &recs);
        all.extend(recording_results(&q, &recs));
        let det = musicbrainz::parse_release_detail(&fixture("mb_release_detail_compilation.json"));
        let links = release_links(&q, &det);
        // Qobuz (purchase) and Bandcamp (free); streaming links and unrelated hosts are excluded.
        assert_eq!(links.len(), 2);
        assert!(links.iter().all(|l| l.contains_query_track));
        assert_eq!(links[0].source, Source::Qobuz);
        assert_eq!(links[0].availability, Availability::Purchase);
        assert_eq!(links[1].availability, Availability::Free);
        assert!(
            links.iter().all(|l| !l.quality.confirmed),
            "качество из отношений URL не указано"
        );
        all.extend(links);
        let ranked = rank(
            all,
            &Filters {
                country: String::new(),
                ..Default::default()
            },
            40,
        );
        assert!(ranked[0].entry != Entry::Track && ranked[0].contains_query_track);
        // A live version is not returned as a studio recording match.
        let live = ranked
            .iter()
            .find(|r| r.entry == Entry::Track && r.title.contains("Live"));
        let studio = ranked
            .iter()
            .find(|r| r.entry == Entry::Track && !r.title.contains("Live"))
            .unwrap();
        if let Some(l) = live {
            assert!(l.matched < studio.matched);
        }
    }

    #[test]
    fn wrong_artist_is_not_a_match() {
        let q = Query::parse("Someone Else - So What");
        let recs = musicbrainz::parse_recording_search(&fixture("mb_recording_search.json"));
        let rel = releases_from_recordings(&q, &recs);
        assert!(rel.iter().all(|r| !r.contains_query_track));
        let det = musicbrainz::parse_release_detail(&fixture("mb_release_detail_compilation.json"));
        assert!(release_links(&q, &det).iter().all(|l| !l.contains_query_track));
    }

    #[test]
    fn jamendo_missing_format_is_not_offered() {
        let q = Query::parse("test");
        let tracks = jamendo::parse_tracks(&fixture("jamendo_tracks.json"));
        let r = jamendo_results(&q, &tracks);
        assert_eq!(r.len(), 1, "только разрешённая загрузка с непустой ссылкой");
        assert!(r[0].quality.confirmed_flac() && r[0].quality.bits.is_none());
        assert_eq!(r[0].kind, ResultKind::ConfirmedOffer);
    }

    #[test]
    fn stores_never_guess_product_urls() {
        let q = Query::parse("Kind of Blue");
        for s in STORES {
            let l = store_link(s, &q, "FR");
            assert_eq!(l.kind, ResultKind::ExternalSearch);
            let url = l.url.unwrap();
            assert!(net::validate_browser_url(&url).is_ok(), "{url}");
            assert!(!url.contains("/album/"));
        }
        let qb = store_link(&STORES[0], &q, "FR");
        assert_eq!(
            qb.url.as_deref(),
            Some("https://www.qobuz.com/fr-fr/search?q=Kind%20of%20Blue")
        );
        let qgb = store_link(&STORES[0], &q, "GB");
        assert!(qgb.copy_query, "непроверенная витрина → каталог + копирование");
        assert!(
            store_link(&STORES[2], &q, "FR").copy_query,
            "HDtracks: поиска с параметром нет"
        );
        assert_eq!(
            store_link(&STORES[1], &q, "FR").url.as_deref(),
            Some("https://bandcamp.com/search?q=Kind%20of%20Blue")
        );
        assert_eq!(
            store_link(&STORES[3], &q, "FR").url.as_deref(),
            Some("https://www.nativedsd.com/search?type=product&q=Kind%20of%20Blue")
        );
        assert!(
            store_link(&STORES[0], &q, "DE")
                .url
                .unwrap()
                .starts_with("https://www.qobuz.com/de-de/search?q=")
        );
    }

    #[test]
    fn local_hires_requires_verification() {
        let t = LocalTrack {
            path: "/m/a.flac".into(),
            title: "So What".into(),
            artist: "Miles Davis".into(),
            album: "Kind of Blue".into(),
            codec: "FLAC".into(),
            bits: 24,
            rate: 192_000,
            verified: false,
            upsampled: false,
        };
        let r = local(&Query::parse("so what"), std::slice::from_ref(&t));
        assert_eq!(r.len(), 1);
        assert!(!r[0].quality.hires());
        let v = LocalTrack {
            verified: true,
            upsampled: true,
            ..t
        };
        let r = local(&Query::parse("so what"), &[v]);
        assert!(!r[0].quality.hires(), "апсемплинг не Hi-Res");
    }
}
