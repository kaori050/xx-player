//! Локальные синхронизированные тексты LRC. Время хранится в миллисекундах.
use std::path::Path;

#[derive(Default)]
pub struct Lyrics {
    pub lines: Vec<(i64, String)>,
}

fn millis(stamp: &str) -> Option<i64> {
    let (minutes, rest) = stamp.split_once(':')?;
    let (seconds, fraction) = rest.split_once('.').unwrap_or((rest, ""));
    let m: u32 = minutes.parse().ok()?;
    let s: u32 = seconds.parse().ok()?;
    if s >= 60 || fraction.len() > 3 || !fraction.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let ms = fraction.parse::<i64>().unwrap_or(0) * 10i64.pow(3 - fraction.len() as u32);
    Some(m as i64 * 60000 + s as i64 * 1000 + ms)
}

impl Lyrics {
    pub fn load(path: &Path, track_no: u32) -> Self {
        let file = super::cue::source(path);
        let mut offset = 0i64;
        if let Some(part) = super::cue::Segment::parse(path) {
            for ext in ["lrc", "LRC"] {
                if let Ok(text) = super::sidecar_text(&file.with_extension(format!("{track_no:02}.{ext}"))) {
                    return Self::parse(&text, 0);
                }
            }
            offset = part.start as i64 * 1000 / 75;
        }
        for ext in ["lrc", "LRC"] {
            if let Ok(text) = super::sidecar_text(&file.with_extension(ext)) {
                return Self::parse(&text, offset);
            }
        }
        Self::default()
    }

    fn parse(text: &str, track_start: i64) -> Self {
        let mut offset = 0i32;
        let mut lines = Vec::new();
        for line in text.lines() {
            let mut rest = line.trim();
            let mut times = Vec::new();
            while let Some((tag, tail)) = rest.strip_prefix('[').and_then(|s| s.split_once(']')) {
                if let Some(ms) = millis(tag) {
                    times.push(ms);
                } else if let Some((name, value)) = tag.split_once(':')
                    && name.eq_ignore_ascii_case("offset")
                {
                    offset = value.trim().parse().unwrap_or(0);
                } else {
                    break;
                }
                rest = tail.trim_start();
            }
            let line = rest.chars().take(1024).collect::<String>();
            for t in times {
                lines.push((t, line.clone()));
                if lines.len() >= 20000 {
                    break;
                }
            }
            if lines.len() >= 20000 {
                break;
            }
        }
        lines.sort_by_key(|(t, _)| *t);
        for (t, _) in &mut lines {
            *t -= track_start + offset as i64;
        }
        Self { lines }
    }

    pub fn active(&self, seconds: f64) -> Option<usize> {
        self.lines
            .partition_point(|(ms, _)| *ms <= (seconds * 1000.0).round() as i64)
            .checked_sub(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_repeat_offset_and_seek() {
        let l = Lyrics::parse(
            "[ar:test]\n[00:03.125][00:05] chorus\n[00:01.5] Привет\n[offset:+100]",
            0,
        );
        assert_eq!(l.active(1.39), None);
        assert_eq!(l.active(3.025), Some(1));
        assert_eq!(l.active(5.0), Some(2));
        assert_eq!(l.active(1.4), Some(0));
        assert_eq!(l.lines[0].1, "Привет");
    }
}
