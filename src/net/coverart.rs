//! Cover Art Archive: лицевая обложка релиза. Запрос идёт на coverartarchive.org,
//! редирект (307) — на archive.org; оба хоста проверяются.

use super::{Http, NetError, musicbrainz::is_mbid};

pub const HOSTS: &[&str] = &["coverartarchive.org", "archive.org", "*.archive.org"];
/// Лимит размера файла обложки.
pub const MAX_BYTES: u64 = 8 * 1024 * 1024;

pub fn front_url(release_mbid: &str) -> String {
    format!("https://coverartarchive.org/release/{release_mbid}/front-500")
}

pub fn fetch_front(http: &Http, release_mbid: &str) -> Result<Vec<u8>, NetError> {
    if !is_mbid(release_mbid) {
        return Err(NetError::Other("неверный MBID".into()));
    }
    Ok(http.get(&front_url(release_mbid), HOSTS, MAX_BYTES)?.body)
}
