//! Network layer: HTTPS only, host validation on every redirect, timeouts, response size
//! limit, per-host rate limiting, and on-disk JSON cache. Called only from background threads.

pub mod coverart;
pub mod jamendo;
pub mod musicbrainz;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Result, anyhow, bail};

pub const APP_NAME: &str = "XXPlayer";
const MAX_JSON_BYTES: u64 = 4 * 1024 * 1024;
/// Default contact when the user has not supplied one (MusicBrainz requests a contact in the User-Agent).
pub const DEFAULT_CONTACT: &str = "https://musicbrainz.org/doc/XX_Player_local_build";

pub fn user_agent(contact: &str) -> String {
    let c = contact.trim();
    let c = if c.is_empty() { DEFAULT_CONTACT } else { c };
    // The header must not contain control characters.
    let c: String = c.chars().filter(|ch| !ch.is_control()).take(120).collect();
    format!("{APP_NAME}/{} ( {c} )", env!("CARGO_PKG_VERSION"))
}

/// Allowed hosts for application requests and opening in the browser.
pub fn host_allowed(host: &str, allow: &[&str]) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    allow.iter().any(|a| {
        if let Some(suffix) = a.strip_prefix("*.") {
            host == suffix || host.ends_with(&format!(".{suffix}"))
        } else {
            host == *a
        }
    })
}

/// Parse `https://host[:port]/...` without external dependencies.
pub fn parse_https(url: &str) -> Result<(String, String)> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| anyhow!("разрешён только HTTPS: {url}"))?;
    if url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\\' | '"'))
    {
        bail!("недопустимые символы в адресе");
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.contains('@') {
        bail!("адрес с учётными данными запрещён");
    }
    let host = match authority.split_once(':') {
        Some((host, port)) => {
            anyhow::ensure!(
                port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok_and(|p| p != 0),
                "недопустимый порт"
            );
            host
        }
        None => authority,
    }
    .to_ascii_lowercase();
    if host.is_empty() {
        bail!("пустой хост");
    }
    anyhow::ensure!(
        host.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')),
        "недопустимый хост"
    );
    Ok((host, rest[end..].to_string()))
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn resolve_location(base: &str, loc: &str) -> String {
    if loc.starts_with("https://") || loc.starts_with("http://") {
        return loc.to_string();
    }
    if let Some(rest) = loc.strip_prefix("//") {
        return format!("https://{rest}");
    }
    let (host, _) = parse_https(base).unwrap_or_default();
    if loc.starts_with('/') {
        format!("https://{host}{loc}")
    } else {
        format!("https://{host}/{loc}")
    }
}

#[derive(Debug)]
pub enum NetError {
    #[allow(dead_code)]
    Offline,
    Timeout,
    RateLimited,
    NotFound,
    Status(u16),
    Other(String),
}

impl std::fmt::Display for NetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NetError::Offline => write!(f, "сеть отключена"),
            NetError::Timeout => write!(f, "таймаут"),
            NetError::RateLimited => write!(f, "превышен лимит запросов (503)"),
            NetError::NotFound => write!(f, "не найдено (404)"),
            NetError::Status(s) => write!(f, "HTTP {s}"),
            NetError::Other(e) => write!(f, "{e}"),
        }
    }
}
impl std::error::Error for NetError {}

/// Minimum interval between requests to the same host.
#[derive(Default)]
pub struct RateLimiter {
    last: Mutex<HashMap<String, Instant>>,
}

impl RateLimiter {
    pub fn wait(&self, host: &str, interval: Duration) {
        loop {
            let sleep = {
                let mut m = self.last.lock().unwrap();
                let now = Instant::now();
                match m.get(host) {
                    Some(t) if now.duration_since(*t) < interval => interval - now.duration_since(*t),
                    _ => {
                        m.insert(host.to_string(), now);
                        return;
                    }
                }
            };
            std::thread::sleep(sleep);
        }
    }
}

/// Process-wide limiter: cover art and search together stay within host limits.
pub fn global_limiter() -> Arc<RateLimiter> {
    static G: std::sync::OnceLock<Arc<RateLimiter>> = std::sync::OnceLock::new();
    G.get_or_init(|| Arc::new(RateLimiter::default())).clone()
}

/// Per-host interval: MusicBrainz allows no more than one request per second (with headroom).
pub fn host_interval(host: &str) -> Duration {
    match host {
        "musicbrainz.org" => Duration::from_millis(1100),
        "coverartarchive.org" => Duration::from_millis(500),
        _ => Duration::from_millis(300),
    }
}

/// FNV-1a: stable cache key across Rust versions.
pub fn fnv64(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[derive(Clone)]
pub struct Http {
    agent: ureq::Agent,
    pub limiter: Arc<RateLimiter>,
    cache_dir: Option<PathBuf>,
    #[allow(dead_code)]
    pub timeout: Duration,
}

#[allow(dead_code)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
    pub final_url: String,
}

impl Http {
    pub fn new(contact: &str, cache_dir: Option<PathBuf>, timeout: Duration) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .user_agent(user_agent(contact))
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            agent,
            limiter: global_limiter(),
            cache_dir,
            timeout,
        }
    }

    /// GET with manual redirects: validate each URL against the allowed host list.
    pub fn get(&self, url: &str, allow: &[&str], max_bytes: u64) -> std::result::Result<Response, NetError> {
        let mut url = url.to_string();
        let mut retried = false;
        for _ in 0..7 {
            let (host, _) = parse_https(&url).map_err(|e| NetError::Other(e.to_string()))?;
            if !host_allowed(&host, allow) {
                return Err(NetError::Other(format!("хост не разрешён: {host}")));
            }
            self.limiter.wait(&host, host_interval(&host));
            let resp = self
                .agent
                .get(&url)
                .header("Accept", "application/json, image/*;q=0.9, */*;q=0.5")
                .call();
            let mut resp = match resp {
                Ok(r) => r,
                Err(ureq::Error::Timeout(_)) => return Err(NetError::Timeout),
                Err(e) => {
                    let msg = e.to_string();
                    if msg.to_lowercase().contains("timed out") || msg.to_lowercase().contains("timeout") {
                        return Err(NetError::Timeout);
                    }
                    return Err(NetError::Other(msg));
                }
            };
            let status = resp.status().as_u16();
            if (300..400).contains(&status) {
                let loc = resp
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| NetError::Other("редирект без Location".into()))?;
                url = resolve_location(&url, loc);
                continue;
            }
            match status {
                404 => return Err(NetError::NotFound),
                // Server overloaded or rate-limited: retry once after a pause, then return an error.
                503 | 429 if !retried => {
                    retried = true;
                    std::thread::sleep(Duration::from_millis(2000));
                    continue;
                }
                503 | 429 => return Err(NetError::RateLimited),
                200..=299 => {}
                s => return Err(NetError::Status(s)),
            }
            let body = resp
                .body_mut()
                .with_config()
                .limit(max_bytes)
                .read_to_vec()
                .map_err(|e| {
                    let m = e.to_string();
                    if m.contains("limit") || m.contains("Limit") {
                        NetError::Other(format!("ответ больше {} КБ", max_bytes / 1024))
                    } else if m.to_lowercase().contains("time") {
                        NetError::Timeout
                    } else {
                        NetError::Other(m)
                    }
                })?;
            return Ok(Response {
                status,
                body,
                final_url: url,
            });
        }
        Err(NetError::Other("слишком много редиректов".into()))
    }

    /// JSON with a disk cache (TTL).
    pub fn get_json_cached(
        &self,
        url: &str,
        allow: &[&str],
        ttl: Duration,
    ) -> std::result::Result<serde_json::Value, NetError> {
        let key = format!("{:016x}.json", fnv64(url));
        if let Some(dir) = &self.cache_dir {
            let p = dir.join(&key);
            if let Ok(md) = std::fs::metadata(&p) {
                let fresh = md
                    .modified()
                    .ok()
                    .and_then(|m| SystemTime::now().duration_since(m).ok())
                    .is_some_and(|age| age < ttl);
                if fresh
                    && let Ok(b) = crate::file_io::read_limited(&p, MAX_JSON_BYTES)
                    && let Ok(v) = serde_json::from_slice::<serde_json::Value>(&b)
                {
                    return Ok(v);
                }
            }
        }
        let resp = self.get(url, allow, MAX_JSON_BYTES)?;
        let v: serde_json::Value =
            serde_json::from_slice(&resp.body).map_err(|e| NetError::Other(format!("неверный JSON: {e}")))?;
        // MusicBrainz reports errors in the `error` field (including "server is busy"); do not cache them.
        if let Some(e) = v.get("error").and_then(|e| e.as_str()) {
            return Err(NetError::Other(e.to_string()));
        }
        if let Some(dir) = &self.cache_dir {
            let _ = std::fs::create_dir_all(dir);
            let _ = crate::config::write_atomic(&dir.join(&key), &resp.body);
        }
        Ok(v)
    }
}

/// Hosts allowed to open in the browser.
pub const BROWSER_HOSTS: &[&str] = &[
    "musicbrainz.org",
    "coverartarchive.org",
    "www.qobuz.com",
    "qobuz.com",
    "bandcamp.com",
    "*.bandcamp.com",
    "www.hdtracks.com",
    "hdtracks.com",
    "www.nativedsd.com",
    "nativedsd.com",
    "www.jamendo.com",
    "*.jamendo.com",
];

pub fn validate_browser_url(url: &str) -> Result<()> {
    let (host, _) = parse_https(url)?;
    if !host_allowed(&host, BROWSER_HOSTS) {
        bail!("адрес вне списка доверенных сайтов: {host}");
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// Tests do not launch the browser; validated URLs are recorded here.
    pub static OPENED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Open a validated HTTPS URL with the system's registered handler.
pub fn open_in_browser(url: &str) -> Result<()> {
    validate_browser_url(url)?;
    #[cfg(test)]
    {
        OPENED.with(|o| o.borrow_mut().push(url.to_string()));
        Ok(())
    }
    #[cfg(not(test))]
    spawn_browser(url)
}

#[cfg(all(not(test), windows))]
fn spawn_browser(url: &str) -> Result<()> {
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{PCWSTR, w};

    let url: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: COM is initialized on this thread. Only a successful initialization
    // is balanced below. The URL buffer is NUL-terminated and lives through the call.
    let result = unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let result = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(url.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        if init.is_ok() {
            CoUninitialize();
        }
        result.0 as isize
    };
    anyhow::ensure!(result > 32, "не удалось открыть браузер (ShellExecuteW: {result})");
    Ok(())
}

#[cfg(all(not(test), unix))]
fn spawn_browser(url: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    let opener = "/usr/bin/open";
    #[cfg(not(target_os = "macos"))]
    let opener = "xdg-open";
    std::process::Command::new(opener)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| anyhow!("не удалось открыть браузер: {e}"))?;
    Ok(())
}

/// Copy to the clipboard; fall back to OSC 52 (the terminal copies the text) on failure.
pub fn copy_to_clipboard(text: &str) -> Result<&'static str> {
    if let Ok(mut cb) = arboard::Clipboard::new()
        && cb.set_text(text.to_string()).is_ok()
    {
        return Ok("clipboard");
    }
    use std::io::Write;
    let b64 = base64_encode(text.as_bytes());
    let mut out = std::io::stdout();
    write!(out, "\x1b]52;c;{b64}\x07")?;
    out.flush()?;
    Ok("osc52")
}

fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub fn dir_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| {
                    let p = e.path();
                    if p.is_dir() {
                        dir_size(&p)
                    } else {
                        e.metadata().map(|m| m.len()).unwrap_or(0)
                    }
                })
                .sum()
        })
        .unwrap_or(0)
}

/// Remove the oldest files until the directory is within its size limit.
pub fn trim_dir(dir: &Path, limit: u64) {
    let mut files: Vec<(SystemTime, u64, PathBuf)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| {
                    let m = e.metadata().ok()?;
                    m.is_file()
                        .then(|| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), e.path()))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort_by_key(|f| f.0);
    for (_, len, p) in files {
        if total <= limit {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            total -= len;
        }
    }
}

/// Read a JSON fixture (adapter tests).
#[cfg(test)]
pub fn fixture(name: &str) -> serde_json::Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
    let mut s = String::new();
    std::io::Read::read_to_string(
        &mut std::fs::File::open(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())),
        &mut s,
    )
    .unwrap();
    serde_json::from_str(&s).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_and_hosts() {
        assert!(parse_https("http://example.com").is_err());
        assert!(parse_https("https://user:pw@www.qobuz.com/x").is_err());
        assert!(parse_https("https://www.qobuz.com/a b").is_err());
        assert!(parse_https("https://www.qobuz.com:abc/").is_err());
        assert!(parse_https(r"https://www.qobuz.com/a\b").is_err());
        assert!(parse_https("https://www.qobuz.com/a\"b").is_err());
        assert_eq!(
            parse_https("https://WWW.Qobuz.com:443/fr-fr?q=1").unwrap().0,
            "www.qobuz.com"
        );
        assert!(validate_browser_url("https://artist.bandcamp.com/album/x").is_ok());
        assert!(validate_browser_url("https://bandcamp.com.evil.example/").is_err());
        assert!(validate_browser_url("https://evilbandcamp.com/").is_err());
        assert!(validate_browser_url("javascript:alert(1)").is_err());
        assert!(validate_browser_url("https://www.qobuz.com/fr-fr/search?q=a%20b").is_ok());
    }

    #[test]
    fn user_agent_format() {
        let ua = user_agent("me@example.org");
        assert!(
            ua.starts_with("XXPlayer/") && ua.ends_with("( me@example.org )"),
            "{ua}"
        );
        assert!(user_agent("").contains(DEFAULT_CONTACT));
        assert!(!user_agent("a\r\nX-Evil: 1").contains('\n'));
    }

    #[test]
    fn encode_and_base64() {
        assert_eq!(url_encode("Ля & B/c"), "%D0%9B%D1%8F%20%26%20B%2Fc");
        assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
    }

    #[test]
    fn rate_limiter_spaces_requests() {
        let l = RateLimiter::default();
        let t0 = Instant::now();
        for _ in 0..3 {
            l.wait("h", Duration::from_millis(100));
        }
        assert!(t0.elapsed() >= Duration::from_millis(195));
    }

    #[test]
    fn timeout_against_silent_server() {
        // A local server accepts the connection and remains silent; the request must time out.
        // Real requests require HTTPS, so test the timeout at the agent level here without https_only.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let _conns: Vec<_> = listener.incoming().take(1).collect();
            std::thread::sleep(Duration::from_secs(5));
        });
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_millis(400)))
            .build()
            .into();
        let t0 = Instant::now();
        let r = agent.get(&format!("http://{addr}/")).call();
        assert!(r.is_err());
        assert!(t0.elapsed() < Duration::from_secs(3));
    }
}
