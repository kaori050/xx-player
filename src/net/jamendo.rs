//! Jamendo API v3.0 (`/tracks`). Documented parameters: `client_id` (required),
//! `search`, `audiodlformat=flac`, `limit`, `offset`. Downloading is allowed only if
//! `audiodownload_allowed == true` and `audiodownload` is nonempty. The source is disabled without a key.

use std::time::Duration;

use serde_json::Value;

use super::{Http, NetError, url_encode};

pub const HOSTS: &[&str] = &["api.jamendo.com"];

#[derive(Debug, Clone, PartialEq)]
pub struct JamendoTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub share_url: String,
    /// Link to the file in the format requested with `audiodlformat`.
    pub download_url: String,
    pub download_allowed: bool,
    pub license: String,
}

pub fn client_id(settings_value: &str) -> Option<String> {
    let v = settings_value.trim();
    if !v.is_empty() {
        return Some(v.to_string());
    }
    std::env::var("JAMENDO_CLIENT_ID").ok().filter(|s| !s.trim().is_empty())
}

pub fn parse_tracks(v: &Value) -> Vec<JamendoTrack> {
    let s = |x: &Value, k: &str| x.get(k).and_then(|y| y.as_str()).unwrap_or("").to_string();
    v.get("results")
        .and_then(|r| r.as_array())
        .map(|a| {
            a.iter()
                .map(|t| JamendoTrack {
                    id: s(t, "id"),
                    title: s(t, "name"),
                    artist: s(t, "artist_name"),
                    album: s(t, "album_name"),
                    share_url: s(t, "shareurl"),
                    download_url: s(t, "audiodownload"),
                    download_allowed: t
                        .get("audiodownload_allowed")
                        .and_then(|b| b.as_bool())
                        .unwrap_or(false),
                    license: s(t, "license_ccurl"),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Check the API response for errors (`headers.status != "success"`).
pub fn api_error(v: &Value) -> Option<String> {
    let h = v.get("headers")?;
    if h.get("status").and_then(|s| s.as_str()) == Some("success") {
        None
    } else {
        Some(
            h.get("error_message")
                .and_then(|m| m.as_str())
                .unwrap_or("ошибка Jamendo")
                .to_string(),
        )
    }
}

pub fn search_flac(
    http: &Http,
    client_id: &str,
    query: &str,
    limit: u32,
    offset: u32,
) -> Result<Vec<JamendoTrack>, NetError> {
    let url = format!(
        "https://api.jamendo.com/v3.0/tracks/?client_id={}&format=json&audiodlformat=flac&search={}&limit={limit}&offset={offset}",
        url_encode(client_id),
        url_encode(query)
    );
    let v = http.get_json_cached(&url, HOSTS, Duration::from_secs(6 * 3600))?;
    if let Some(e) = api_error(&v) {
        return Err(NetError::Other(e));
    }
    Ok(parse_tracks(&v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::fixture;

    #[test]
    fn parses_download_permission() {
        let t = parse_tracks(&fixture("jamendo_tracks.json"));
        assert_eq!(t.len(), 3);
        assert!(t[0].download_allowed && t[0].download_url.starts_with("https://"));
        assert!(!t[1].download_allowed && t[1].download_url.is_empty());
        assert!(t[2].download_allowed && t[2].download_url.is_empty(), "формат не отдан");
        assert!(api_error(&fixture("jamendo_tracks.json")).is_none());
        assert!(
            api_error(&serde_json::json!({"headers":{"status":"failed","error_message":"bad client_id"}})).is_some()
        );
    }
}
