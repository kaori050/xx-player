//! MusicBrainz Web Service v2 (JSON). Limit: one request per second with an informative User-Agent;
//! exceeding it returns 503. Parsing is separate from network access so fixtures can be tested.

use std::time::Duration;

use serde_json::Value;

use super::{Http, NetError, url_encode};

pub const HOSTS: &[&str] = &["musicbrainz.org"];
const BASE: &str = "https://musicbrainz.org/ws/2";
const SEARCH_TTL: Duration = Duration::from_secs(24 * 3600);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MbRelease {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub date: String,
    pub country: String,
    pub score: u32,
    pub release_group: String,
    pub compilation: bool,
    pub formats: Vec<String>,
    pub track_count: u32,
    pub disambiguation: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MbRecording {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub length_ms: Option<u64>,
    pub disambiguation: String,
    pub isrcs: Vec<String>,
    pub score: u32,
    pub releases: Vec<MbRelease>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MbUrlRel {
    /// MusicBrainz relationship type: "purchase for download", "free download", "streaming"…
    pub kind: String,
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MbTrack {
    pub position: String,
    pub title: String,
    pub artist: String,
    pub recording_id: String,
    pub isrcs: Vec<String>,
    pub length_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MbReleaseDetail {
    pub release: MbRelease,
    pub urls: Vec<MbUrlRel>,
    pub tracks: Vec<MbTrack>,
}

/// Escape Lucene special characters.
pub fn lucene_escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if "+-&|!(){}[]^\"~*?:\\/".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

pub fn artist_credit(v: &Value) -> String {
    v.get("artist-credit")
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .map(|c| {
                    let name = c.get("name").and_then(|n| n.as_str()).unwrap_or_else(|| {
                        c.get("artist")
                            .and_then(|x| x.get("name"))
                            .and_then(|n| n.as_str())
                            .unwrap_or("")
                    });
                    format!("{name}{}", c.get("joinphrase").and_then(|j| j.as_str()).unwrap_or(""))
                })
                .collect::<String>()
        })
        .unwrap_or_default()
}

pub fn parse_release(v: &Value) -> MbRelease {
    let rg = v.get("release-group");
    let compilation = rg
        .and_then(|g| g.get("secondary-types"))
        .and_then(|t| t.as_array())
        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("Compilation")))
        || artist_credit(v).eq_ignore_ascii_case("Various Artists");
    let media = v.get("media").and_then(|m| m.as_array());
    MbRelease {
        id: s(v, "id"),
        title: s(v, "title"),
        artist: artist_credit(v),
        date: s(v, "date"),
        country: s(v, "country"),
        score: v.get("score").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
        release_group: rg.map(|g| s(g, "id")).unwrap_or_default(),
        compilation,
        formats: media
            .map(|m| {
                m.iter()
                    .filter_map(|x| x.get("format").and_then(|f| f.as_str()).map(String::from))
                    .collect()
            })
            .unwrap_or_default(),
        track_count: v
            .get("track-count")
            .and_then(|x| x.as_u64())
            .or_else(|| {
                media.map(|m| {
                    m.iter()
                        .filter_map(|x| x.get("track-count").and_then(|c| c.as_u64()))
                        .sum()
                })
            })
            .unwrap_or(0) as u32,
        disambiguation: s(v, "disambiguation"),
    }
}

pub fn parse_release_search(v: &Value) -> Vec<MbRelease> {
    v.get("releases")
        .and_then(|r| r.as_array())
        .map(|a| a.iter().map(parse_release).collect())
        .unwrap_or_default()
}

pub fn parse_recording_search(v: &Value) -> Vec<MbRecording> {
    v.get("recordings")
        .and_then(|r| r.as_array())
        .map(|a| {
            a.iter()
                .map(|r| MbRecording {
                    id: s(r, "id"),
                    title: s(r, "title"),
                    artist: artist_credit(r),
                    length_ms: r.get("length").and_then(|x| x.as_u64()),
                    disambiguation: s(r, "disambiguation"),
                    isrcs: r
                        .get("isrcs")
                        .and_then(|i| i.as_array())
                        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                        .unwrap_or_default(),
                    score: r.get("score").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
                    releases: r
                        .get("releases")
                        .and_then(|x| x.as_array())
                        .map(|a| a.iter().map(parse_release).collect())
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_release_detail(v: &Value) -> MbReleaseDetail {
    let release = parse_release(v);
    let urls = v
        .get("relations")
        .and_then(|r| r.as_array())
        .map(|a| {
            a.iter()
                .filter(|r| r.get("target-type").and_then(|t| t.as_str()) == Some("url"))
                .filter_map(|r| {
                    let url = r.get("url")?.get("resource")?.as_str()?.to_string();
                    Some(MbUrlRel {
                        kind: s(r, "type"),
                        url,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let mut tracks = Vec::new();
    if let Some(media) = v.get("media").and_then(|m| m.as_array()) {
        for m in media {
            let disc = m.get("position").and_then(|p| p.as_u64()).unwrap_or(1);
            for t in m.get("tracks").and_then(|t| t.as_array()).into_iter().flatten() {
                let rec = t.get("recording");
                let artist = {
                    let a = artist_credit(t);
                    if a.is_empty() {
                        rec.map(artist_credit).unwrap_or_default()
                    } else {
                        a
                    }
                };
                tracks.push(MbTrack {
                    position: format!("{disc}.{}", s(t, "number")),
                    title: s(t, "title"),
                    artist: if artist.is_empty() {
                        release.artist.clone()
                    } else {
                        artist
                    },
                    recording_id: rec.map(|r| s(r, "id")).unwrap_or_default(),
                    isrcs: rec
                        .and_then(|r| r.get("isrcs"))
                        .and_then(|i| i.as_array())
                        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                        .unwrap_or_default(),
                    length_ms: t.get("length").and_then(|x| x.as_u64()),
                });
            }
        }
    }
    MbReleaseDetail { release, urls, tracks }
}

pub fn release_page(mbid: &str) -> String {
    format!("https://musicbrainz.org/release/{mbid}")
}

pub fn recording_page(mbid: &str) -> String {
    format!("https://musicbrainz.org/recording/{mbid}")
}

pub fn is_mbid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                *c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

pub fn search_releases(http: &Http, query: &str, limit: u32, offset: u32) -> Result<Vec<MbRelease>, NetError> {
    let url = format!(
        "{BASE}/release?query={}&fmt=json&limit={limit}&offset={offset}",
        url_encode(query)
    );
    Ok(parse_release_search(&http.get_json_cached(&url, HOSTS, SEARCH_TTL)?))
}

pub fn search_recordings(http: &Http, query: &str, limit: u32, offset: u32) -> Result<Vec<MbRecording>, NetError> {
    let url = format!(
        "{BASE}/recording?query={}&fmt=json&limit={limit}&offset={offset}",
        url_encode(query)
    );
    Ok(parse_recording_search(&http.get_json_cached(&url, HOSTS, SEARCH_TTL)?))
}

pub fn release_detail(http: &Http, mbid: &str) -> Result<MbReleaseDetail, NetError> {
    if !is_mbid(mbid) {
        return Err(NetError::Other("неверный MBID".into()));
    }
    let url = format!("{BASE}/release/{mbid}?inc=url-rels+recordings+artist-credits+isrcs+release-groups&fmt=json");
    Ok(parse_release_detail(&http.get_json_cached(
        &url,
        HOSTS,
        SEARCH_TTL * 7,
    )?))
}

/// An "album + artist" query to find a cover art release.
pub fn album_query(artist: &str, album: &str) -> String {
    format!(
        "release:\"{}\" AND artist:\"{}\"",
        lucene_escape(album),
        lucene_escape(artist)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::fixture;

    #[test]
    fn parses_release_search() {
        let r = parse_release_search(&fixture("mb_release_search.json"));
        assert_eq!(r.len(), 3);
        assert_eq!(r[0].title, "Kind of Blue");
        assert_eq!(r[0].artist, "Miles Davis");
        assert_eq!(r[0].country, "FR");
        assert!(!r[0].compilation);
        assert!(r[2].compilation);
        assert_eq!(r[0].formats, vec!["Digital Media"]);
    }

    #[test]
    fn parses_recording_search_with_isrc() {
        let r = parse_recording_search(&fixture("mb_recording_search.json"));
        assert_eq!(r[0].title, "So What");
        assert_eq!(r[0].isrcs, vec!["USSM15900113"]);
        assert_eq!(r[0].releases.len(), 2);
        assert!(r[1].disambiguation.contains("live"));
    }

    #[test]
    fn parses_release_detail_urls_and_tracks() {
        let d = parse_release_detail(&fixture("mb_release_detail_compilation.json"));
        assert!(d.release.compilation);
        assert_eq!(d.urls.len(), 3);
        assert!(
            d.urls
                .iter()
                .any(|u| u.kind == "purchase for download" && u.url.contains("qobuz.com"))
        );
        assert!(d.urls.iter().any(|u| u.kind == "free download"));
        assert_eq!(d.tracks.len(), 3);
        assert_eq!(d.tracks[1].artist, "Miles Davis");
        assert_eq!(d.tracks[1].isrcs, vec!["USSM15900113"]);
    }

    #[test]
    fn escaping_and_ids() {
        assert_eq!(lucene_escape("AC/DC: Live!"), "AC\\/DC\\: Live\\!");
        assert!(is_mbid("0383dadf-2a4e-4d10-a46a-e9e041da8eb3"));
        assert!(!is_mbid("../../etc"));
    }
}
