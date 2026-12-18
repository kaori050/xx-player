//! Matching: Unicode normalization (NFKD, remove diacritics, case-fold), track versions
//! (live, remix, remaster…), title and artist comparison, ISRC/MBID.

use std::collections::BTreeSet;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Normalized string for comparison.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.nfkd() {
        if is_combining_mark(c) {
            continue;
        }
        let c = match c {
            '&' => {
                out.push_str(" and ");
                continue;
            }
            '’' | '\'' | '`' | '´' => continue,
            // Letters that NFKD does not decompose.
            'æ' | 'Æ' | 'œ' | 'Œ' | 'ß' | 'þ' | 'Þ' => {
                out.push_str(match c {
                    'æ' | 'Æ' => "ae",
                    'œ' | 'Œ' => "oe",
                    'ß' => "ss",
                    _ => "th",
                });
                continue;
            }
            'ø' | 'Ø' => 'o',
            'đ' | 'Đ' => 'd',
            'ł' | 'Ł' => 'l',
            c if c.is_alphanumeric() => c,
            _ => ' ',
        };
        for l in c.to_lowercase() {
            out.push(l);
        }
    }
    let words: Vec<&str> = out.split_whitespace().collect();
    // A leading article does not affect matching ("The Beatles" ≈ "Beatles").
    let words: Vec<&str> = if words.len() > 1 && matches!(words[0], "the" | "a" | "an" | "les" | "la" | "le") {
        words[1..].to_vec()
    } else {
        words
    };
    words.join(" ")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Version {
    Live,
    Remix,
    Remaster,
    Acoustic,
    Demo,
    Edit,
    Instrumental,
    Mono,
}

impl Version {
    pub fn label(self) -> &'static str {
        match self {
            Version::Live => "live",
            Version::Remix => "remix",
            Version::Remaster => "remaster",
            Version::Acoustic => "acoustic",
            Version::Demo => "demo",
            Version::Edit => "edit",
            Version::Instrumental => "instrumental",
            Version::Mono => "mono",
        }
    }
}

/// Version indicators in the title and disambiguation.
pub fn versions(text: &str) -> BTreeSet<Version> {
    let n = normalize(text);
    let mut v = BTreeSet::new();
    for w in n.split_whitespace() {
        match w {
            "live" | "concert" | "en public" => {
                v.insert(Version::Live);
            }
            "remix" | "remixed" | "mix" if !n.contains("mixed by") => {
                v.insert(Version::Remix);
            }
            "remaster" | "remastered" | "remasterisé" | "remasterise" => {
                v.insert(Version::Remaster);
            }
            "acoustic" | "unplugged" => {
                v.insert(Version::Acoustic);
            }
            "demo" => {
                v.insert(Version::Demo);
            }
            "edit" => {
                v.insert(Version::Edit);
            }
            "instrumental" => {
                v.insert(Version::Instrumental);
            }
            "mono" => {
                v.insert(Version::Mono);
            }
            _ => {}
        }
    }
    v
}

/// Title without parenthesized version information: "So What (Live)" → "so what".
pub fn base_title(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    // «Title - Remastered 2009» → «Title»
    let cut = out.find(" - ").map(|i| &out[..i]).unwrap_or(&out);
    let n = normalize(cut);
    if n.is_empty() { normalize(s) } else { n }
}

fn tokens(s: &str) -> BTreeSet<String> {
    normalize(s).split_whitespace().map(String::from).collect()
}

/// String similarity from 0 to 1 (exact match = 1; otherwise the proportion of shared words).
pub fn similarity(a: &str, b: &str) -> f32 {
    let (na, nb) = (normalize(a), normalize(b));
    if na.is_empty() || nb.is_empty() {
        return 0.0;
    }
    if na == nb {
        return 1.0;
    }
    let (ta, tb) = (tokens(a), tokens(b));
    let common = ta.intersection(&tb).count() as f32;
    let union = ta.union(&tb).count() as f32;
    common / union
}

/// Artist match: exact match or one of the contributors ("A & B", "A feat. B").
pub fn artist_matches(query_artist: &str, credit: &str) -> bool {
    let q = normalize(query_artist);
    let c = normalize(credit);
    if q.is_empty() || c.is_empty() {
        return false;
    }
    if q == c {
        return true;
    }
    let parts: Vec<String> = c
        .split(" and ")
        .flat_map(|p| p.split(" feat "))
        .flat_map(|p| p.split(" featuring "))
        .flat_map(|p| p.split(" with "))
        .map(|p| p.trim().to_string())
        .collect();
    parts.contains(&q)
}

#[derive(Debug, Clone, Default)]
pub struct MatchInput<'a> {
    pub artist: &'a str,
    pub title: &'a str,
    pub isrc: Option<&'a str>,
    pub mbid: Option<&'a str>,
}

/// Candidate match score against the query: 0..100.
pub fn score(q: &MatchInput, artist: &str, title: &str, cand_isrcs: &[String], cand_mbid: &str) -> u32 {
    if let Some(i) = q.isrc
        && cand_isrcs.iter().any(|x| x.eq_ignore_ascii_case(i))
    {
        return 100;
    }
    if let Some(m) = q.mbid
        && !m.is_empty()
        && m == cand_mbid
    {
        return 100;
    }
    let a = if q.artist.is_empty() {
        0.5
    } else if artist_matches(q.artist, artist) {
        1.0
    } else {
        similarity(q.artist, artist) * 0.6
    };
    let t = if base_title(q.title) == base_title(title) {
        1.0
    } else {
        similarity(&base_title(q.title), &base_title(title)) * 0.8
    };
    // Version: "So What (Live)" must not match the studio recording exactly.
    let (qv, cv) = (versions(q.title), versions(title));
    let version_penalty = if qv == cv { 0.0 } else { 0.25 };
    (((a * 0.45 + t * 0.55) - version_penalty).clamp(0.0, 1.0) * 99.0).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization() {
        assert_eq!(normalize("Beyoncé"), "beyonce");
        assert_eq!(normalize("Sigur Rós — Ágætis byrjun"), "sigur ros agaetis byrjun");
        assert_eq!(normalize("The Beatles"), "beatles");
        assert_eq!(normalize("Simon & Garfunkel"), "simon and garfunkel");
        assert_eq!(normalize("ＡＢＣ"), "abc"); // full-width characters
        assert_eq!(normalize("Don’t Stop"), "dont stop");
        assert_eq!(normalize("Ёжик в тумане"), "ежик в тумане");
    }

    #[test]
    fn versions_detected() {
        assert!(versions("So What (Live at Newport)").contains(&Version::Live));
        assert!(versions("Song - 2011 Remastered Version").contains(&Version::Remaster));
        assert!(versions("Track (Extended Remix)").contains(&Version::Remix));
        assert!(versions("So What").is_empty());
        assert_eq!(base_title("So What (Live)"), "so what");
        assert_eq!(base_title("Help! - Remastered 2009"), "help");
    }

    #[test]
    fn scoring() {
        let q = MatchInput {
            artist: "Miles Davis",
            title: "So What",
            ..Default::default()
        };
        assert!(score(&q, "Miles Davis", "So What", &[], "") >= 95);
        let live = score(&q, "Miles Davis", "So What (Live)", &[], "");
        assert!(live < 80, "{live}");
        let wrong = score(&q, "Miles Davies Tribute Band", "So What", &[], "");
        assert!(wrong < 75, "{wrong}");
        assert!(artist_matches("John Coltrane", "Miles Davis & John Coltrane"));
        let qi = MatchInput {
            isrc: Some("USSM15900113"),
            ..Default::default()
        };
        assert_eq!(score(&qi, "x", "y", &["USSM15900113".into()], ""), 100);
    }
}
