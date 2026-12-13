//! Импорт и экспорт M3U/M3U8 с относительными путями.

use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result};

const MAX_PLAYLIST_BYTES: u64 = 16 * 1024 * 1024;

/// Относительный путь от каталога `base` к `target` (оба абсолютные).
pub fn relative_path(base: &Path, target: &Path) -> Option<PathBuf> {
    let b: Vec<Component> = base.components().collect();
    let t: Vec<Component> = target.components().collect();
    // Разные диски/префиксы (Windows) — относительный путь невозможен.
    if b.first() != t.first() {
        return None;
    }
    let common = b.iter().zip(&t).take_while(|(x, y)| x == y).count();
    let mut out = PathBuf::new();
    for _ in common..b.len() {
        out.push("..");
    }
    for c in &t[common..] {
        out.push(c.as_os_str());
    }
    Some(out)
}

pub struct ExportItem<'a> {
    pub path: &'a Path,
    pub duration: f64,
    pub label: String,
}

/// Экспорт: `#EXTM3U` + `#EXTINF`, пути относительно файла плейлиста, разделитель `/`.
pub fn export(m3u_path: &Path, items: &[ExportItem]) -> Result<()> {
    let base = m3u_path.parent().unwrap_or(Path::new("."));
    // Папка должна существовать до канонизации, иначе базовый путь не совпадёт
    // с каноническими путями треков (например, /var → /private/var на macOS).
    fs::create_dir_all(base).with_context(|| format!("создание {}", base.display()))?;
    let base = fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
    let mut text = String::from("#EXTM3U\n");
    for it in items {
        if let Some(part) = super::cue::Segment::parse(it.path) {
            text.push_str(&format!("#XX-CUE:{}-{}\n", part.start, part.end.unwrap_or(0)));
        }
        let file = super::cue::source(it.path);
        let rel = relative_path(&base, file).unwrap_or_else(|| file.to_path_buf());
        let rel = rel.to_string_lossy().replace('\\', "/");
        text.push_str(&format!(
            "#EXTINF:{},{}\n{}\n",
            it.duration.round() as i64,
            it.label.replace('\n', " "),
            rel
        ));
    }
    crate::config::write_atomic(m3u_path, text.as_bytes())
}

/// Импорт: возвращает (существующие файлы, пропущенные строки).
pub fn import(m3u_path: &Path) -> Result<(Vec<PathBuf>, Vec<String>)> {
    let bytes = crate::file_io::read_limited(m3u_path, MAX_PLAYLIST_BYTES)
        .with_context(|| format!("чтение {}", m3u_path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    let base = m3u_path.parent().unwrap_or(Path::new("."));
    let mut ok = Vec::new();
    let mut missing = Vec::new();
    let mut segment = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(range) = line.strip_prefix("#XX-CUE:") {
            segment = super::cue::Segment::from_range(range);
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let part = segment.take();
        let Some(full) = playlist_path(base, line) else {
            missing.push(line.to_string());
            continue;
        };
        match (fs::canonicalize(&full), part) {
            (Ok(c), Some(segment)) if c.is_file() && c.extension().is_some_and(|e| e.eq_ignore_ascii_case("flac")) => {
                ok.push(segment.key(&c))
            }
            (Ok(c), _) if c.is_file() => ok.push(c),
            _ => missing.push(line.to_string()),
        }
    }
    Ok((ok, missing))
}

/// Validate paths lexically before any operation that could touch a network share.
fn playlist_path(base: &Path, line: &str) -> Option<PathBuf> {
    if line.chars().any(char::is_control) {
        return None;
    }
    let path = line.replace('\\', "/");
    let local = if let Some(rest) = path.strip_prefix("file://") {
        if !rest.starts_with('/') {
            return None; // An authority in a file URI is a host, not a local path.
        }
        #[cfg(windows)]
        {
            // A local Windows file URI normally has a leading slash before the drive.
            let bytes = rest.as_bytes();
            if matches!(bytes, [b'/', letter, b':', b'/', ..] if letter.is_ascii_alphabetic()) {
                &rest[1..]
            } else {
                rest
            }
        }
        #[cfg(not(windows))]
        rest
    } else if path.contains("://") {
        return None;
    } else {
        path.as_str()
    };

    let path = PathBuf::from(local.replace('/', std::path::MAIN_SEPARATOR_STR));
    if !is_local_path(&path) {
        return None;
    }
    let full = if path.is_absolute() { path } else { base.join(path) };
    is_local_path(&full).then_some(full)
}

#[cfg(windows)]
fn is_local_path(path: &Path) -> bool {
    use std::path::Prefix;
    match path.components().next() {
        Some(Component::Prefix(p)) => {
            matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) && path.is_absolute()
        }
        // Also reject doubled leading separators on incomplete UNC paths.
        _ => !path.as_os_str().to_string_lossy().starts_with(r"\\"),
    }
}

#[cfg(not(windows))]
fn is_local_path(path: &Path) -> bool {
    !path.as_os_str().to_string_lossy().starts_with("//")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_only_resolves_local_paths() {
        let base = Path::new("library");
        for line in [
            "//example.invalid/share/song.flac",
            r"\\example.invalid\share\song.flac",
            "file://example.invalid/share/song.flac",
            "https://example.invalid/song.flac",
        ] {
            assert!(playlist_path(base, line).is_none(), "{line}");
        }
        assert_eq!(playlist_path(base, "../song.flac"), Some(base.join("../song.flac")));
        #[cfg(windows)]
        {
            assert!(playlist_path(base, r"\\?\UNC\example.invalid\share\song.flac").is_none());
            assert!(playlist_path(base, r"\\.\NamedPipe\example").is_none());
            assert!(playlist_path(Path::new(r"\\example.invalid\share"), "song.flac").is_none());
            assert_eq!(
                playlist_path(base, "file:///C:/music/song.flac"),
                Some(PathBuf::from(r"C:\music\song.flac"))
            );
            assert_eq!(
                playlist_path(base, r"\\?\C:\music\song.flac"),
                Some(PathBuf::from(r"\\?\C:\music\song.flac"))
            );
        }
    }

    #[test]
    fn oversized_playlist_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("large.m3u8");
        fs::File::create(&path)
            .unwrap()
            .set_len(MAX_PLAYLIST_BYTES + 1)
            .unwrap();
        assert!(format!("{:#}", import(&path).unwrap_err()).contains("file exceeds"));
    }

    #[test]
    fn relative_paths() {
        let r = relative_path(Path::new("/a/b/lists"), Path::new("/a/b/music/x y/т.flac")).unwrap();
        assert_eq!(r, PathBuf::from("../music/x y/т.flac"));
        let r = relative_path(Path::new("/a"), Path::new("/a/f.flac")).unwrap();
        assert_eq!(r, PathBuf::from("f.flac"));
    }

    #[test]
    fn roundtrip_with_unicode_and_spaces() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let a = root.join("Музыка/Альбом 1/01 Первый.flac");
        let b = root.join("Музыка/Альбом 2/02 second track.wav");
        for p in [&a, &b] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"x").unwrap();
        }
        let list = root.join("Новая папка/Плейлисты/мой список.m3u8");
        export(
            &list,
            &[
                ExportItem {
                    path: &a,
                    duration: 61.4,
                    label: "A — Первый".into(),
                },
                ExportItem {
                    path: &b,
                    duration: 5.0,
                    label: "B — second".into(),
                },
            ],
        )
        .unwrap();
        let text = fs::read_to_string(&list).unwrap();
        assert!(text.contains("../../Музыка/Альбом 1/01 Первый.flac"), "{text}");
        assert!(!text.contains(root.to_string_lossy().as_ref()));
        let (ok, missing) = import(&list).unwrap();
        assert_eq!(ok, vec![a, b]);
        assert!(missing.is_empty());
        fs::write(&list, "#EXTM3U\nнет такого.flac\n").unwrap();
        let (ok, missing) = import(&list).unwrap();
        assert!(ok.is_empty());
        assert_eq!(missing.len(), 1);
    }
}
