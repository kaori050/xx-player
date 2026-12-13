//! Проверка и копирование музыки, разбор и сохранение плейлистов вне потока интерфейса.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use anyhow::{Context, Result, anyhow};
use tempfile::NamedTempFile;

use super::{Library, m3u, verify};

pub enum Job {
    Audio { source: PathBuf, target: PathBuf },
    Playlist { path: PathBuf, db: PathBuf },
}

pub enum Outcome {
    Audio {
        dir: PathBuf,
        imported: Vec<(PathBuf, verify::VerifyReport)>,
        errors: Vec<String>,
    },
    Playlist {
        name: String,
        count: usize,
        missing: Vec<String>,
    },
}

pub struct Task {
    pub progress: Receiver<(usize, usize)>,
    thread: JoinHandle<Result<Outcome>>,
}

impl Task {
    pub fn start(job: Job) -> io::Result<Self> {
        let (tx, progress) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("xx-import".into())
            .spawn(move || match job {
                Job::Audio { source, target } => import_audio(&source, &target, tx),
                Job::Playlist { path, db } => {
                    let (paths, missing) = m3u::import(&path)?;
                    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                    let mut lib = Library::open(&db)?;
                    let id = lib.create_playlist(&name)?;
                    lib.set_playlist_items(id, &paths)?;
                    Ok(Outcome::Playlist {
                        name,
                        count: paths.len(),
                        missing,
                    })
                }
            })?;
        Ok(Self { progress, thread })
    }

    pub fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }

    pub fn finish(self) -> Result<Outcome> {
        // При выходе из плеера завершаем текущий файл и останавливаемся между файлами.
        drop(self.progress);
        self.thread
            .join()
            .map_err(|_| anyhow!("поток импорта завершился с ошибкой"))?
    }
}

fn import_audio(source: &Path, target: &Path, progress: Sender<(usize, usize)>) -> Result<Outcome> {
    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut sidecars = Vec::new();
    let folder = source.is_dir();
    let cue = source.extension().is_some_and(|e| e.eq_ignore_ascii_case("cue")) && !folder;
    let parent = if folder {
        source
    } else {
        source.parent().unwrap_or(Path::new("."))
    };
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let stem = |p: &Path| p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    let cue_stem = if cue {
        Some(super::cue::Sheet::read(source)?.file_stem())
    } else {
        None
    };
    if !folder && !cue {
        files.push(source.to_path_buf());
    }
    for entry in fs::read_dir(parent).with_context(|| parent.display().to_string())? {
        let path = match entry {
            Ok(entry) => entry.path(),
            Err(e) => {
                errors.push(e.to_string());
                continue;
            }
        };
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        if matches!(ext.as_str(), "lrc" | "cue") && path.is_file() {
            sidecars.push(path);
        } else if ((folder && matches!(ext.as_str(), "flac" | "wav" | "aiff" | "aif" | "m4a" | "alac"))
            || (cue && ext == "flac" && (Some(stem(&path)) == cue_stem || stem(&path) == stem(source))))
            && path.is_file()
        {
            files.push(path);
        }
    }
    if let Some(target) = cue_stem {
        let file = files
            .iter()
            .find(|p| stem(p) == target)
            .or_else(|| files.first())
            .context("FLAC для CUE не найден")?
            .clone();
        files = vec![file];
    }
    fs::create_dir_all(target).with_context(|| target.display().to_string())?;
    let dir = fs::canonicalize(target)?;
    let mut imported = Vec::new();
    for (index, path) in files.iter().enumerate() {
        if progress.send((index + 1, files.len())).is_err() {
            break;
        }
        let Some(name) = path.file_name() else {
            errors.push(path.display().to_string());
            continue;
        };
        let dest = dir.join(name);
        match copy_verified(path, &dest) {
            Ok(Some(report)) => imported.push((dest, report)),
            Ok(None) => {}
            Err(e) => errors.push(format!("{}: {e:#}", path.display())),
        }
    }
    // Разметка переносится только с успешно добавленной музыкой. Существующие файлы не заменяем.
    let added: std::collections::HashSet<_> = imported.iter().map(|(p, _)| stem(p)).collect();
    if !added.is_empty() {
        for path in sidecars {
            let key = stem(&path);
            let related = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("cue")) {
                super::cue::Sheet::read(&path)
                    .is_ok_and(|sheet| added.contains(&key) || added.contains(&sheet.file_stem()))
            } else {
                added.contains(&key)
                    || key
                        .rsplit_once('.')
                        .is_some_and(|(name, n)| n.parse::<u16>().is_ok() && added.contains(name))
            };
            if related && let Err(e) = copy_sidecar(&path, &dir) {
                errors.push(format!("{}: {e}", path.display()));
            }
        }
    }
    Ok(Outcome::Audio { dir, imported, errors })
}

fn copy_sidecar(source: &Path, dir: &Path) -> Result<()> {
    let dest = dir.join(source.file_name().context("нет имени файла")?);
    if dest.try_exists()? {
        return Ok(());
    }
    let mut temp = NamedTempFile::new_in(dir)?;
    use std::io::Read;
    let mut file = File::open(source)?.take(2 * 1024 * 1024 + 1);
    let n = io::copy(&mut file, temp.as_file_mut())?;
    anyhow::ensure!(n <= 2 * 1024 * 1024, "разметка больше 2 МиБ");
    temp.persist_noclobber(dest)?;
    Ok(())
}

fn copy_verified(source: &Path, dest: &Path) -> Result<Option<verify::VerifyReport>> {
    if dest.try_exists()? {
        return Ok(None);
    }
    let report = verify::verify(source)?;
    // Сканер видит аудиофайл только после полного копирования. Чужой файл не заменяем.
    let mut temp = NamedTempFile::new_in(dest.parent().context("нет папки назначения")?)?;
    io::copy(&mut File::open(source)?, temp.as_file_mut())?;
    match temp.persist_noclobber(dest) {
        Ok(_) => Ok(Some(report)),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => Ok(None),
        Err(e) => Err(e.error.into()),
    }
}
