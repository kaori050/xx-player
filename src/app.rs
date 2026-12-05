//! Состояние приложения и логика (очередь, навигация, команды движку).
//! Отрисовка — в `ui::draw`, разбор клавиш — в `ui::keys`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use anyhow::Result;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use ringbuf::HeapCons;
use ringbuf::traits::{Consumer, Observer};

use crate::audio::dsp::Shared;
use crate::audio::eq::{self, EQ_PRESETS};
use crate::audio::output::{self, DeviceEntry};
use crate::audio::{Command, EngineEvent, EngineHandle, PlayState, Status};
use crate::config::{LibraryFilter, OutputMode, Paths, ReplayGainMode, Settings, StartupMode};
use crate::cover::{CoverCommand, CoverJob, CoverResult, CoverService};
use crate::i18n::{Lang, tr};
use crate::library::scan::{ScanEvent, ScanJob, Scanner};
use crate::library::{Library, Playlist, Root, Track, m3u};
use crate::session::{Repeat, Session};
use crate::ui::art::Art;
use crate::ui::input::TextInput;
use crate::visual::Analyzer;

pub fn expand_tilde(s: &str) -> String {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('~')
        && let Some(home) = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf())
    {
        return format!("{}{}", home.display(), rest);
    }
    s.to_string()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Screen {
    /// Добавление папки с музыкой (первый запуск или из настроек).
    AddRoot {
        first_run: bool,
    },
    Browse,
    Main,
    Roots,
    Settings,
    Eq,
    Help,
    Mini,
    Demo,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Nav {
    Home,
    Artists,
    Albums { artist: Option<String> },
    AlbumTracks { artist: String, album: String },
    AllTracks,
    Playlists,
    PlaylistTracks { id: i64, name: String },
    Queue,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ItemKind {
    Open(Nav),
    Track(PathBuf),
    QueueEntry(usize),
    PlaylistEntry { id: i64, index: usize, path: PathBuf },
    NewPlaylist,
    ImportM3u,
    Roots,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub label: String,
    pub detail: String,
    pub kind: ItemKind,
}

#[derive(Debug, Clone)]
pub struct Level {
    pub nav: Nav,
    pub sel: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PromptKind {
    AddRootPath,
    CreateFolder,
    NewPlaylist { add: Vec<PathBuf> },
    ExportM3u { id: i64 },
    ImportM3u,
    SavePreset,
    ImportDir,
    CoverFile,
    ImportFile,
    Contact,
    JamendoKey,
}

pub struct Prompt {
    pub kind: PromptKind,
    pub title: String,
    pub input: TextInput,
}

pub struct Picker {
    pub paths: Vec<PathBuf>,
    pub sel: usize,
}

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub label: String,
    pub kind_label: &'static str,
    pub kind: ItemKind,
}

pub struct Search {
    pub input: TextInput,
    pub hits: Vec<SearchHit>,
    pub sel: usize,
}

pub struct BrowseState {
    pub dir: PathBuf,
    pub entries: Vec<PathBuf>,
    pub sel: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NarrowTab {
    Library,
    Info,
    Queue,
}

pub struct App {
    pub paths: Paths,
    pub settings: Settings,
    pub lib: Library,
    pub tracks: Vec<Track>,
    pub by_path: HashMap<PathBuf, usize>,
    pub playlists: Vec<Playlist>,
    pub roots: Vec<Root>,

    pub queue: Vec<PathBuf>,
    pub current: Option<usize>,
    pub shuffle: bool,
    pub repeat: Repeat,
    history: Vec<usize>,

    pub engine: EngineHandle,
    pub shared: Arc<Shared>,
    pub status: Status,
    pub scanner: Scanner,
    pub scan_progress: Option<String>,
    /// Задания сканеру, на которые ещё не пришёл `Idle`.
    pub scan_jobs: usize,
    watcher: Option<RecommendedWatcher>,
    fs_rx: Receiver<notify::Result<notify::Event>>,
    rescan_due: Option<Instant>,
    dirty_roots: HashSet<i64>,

    pub covers: CoverService,
    pub cover: Option<CoverResult>,
    cover_for: Option<PathBuf>,
    cover_gen: u64,
    pub art: Art,
    /// Требуется полная очистка терминала (смена экрана/оформления — убрать графику).
    pub needs_clear: bool,
    pub keymap: crate::ui::hotkeys::Keymap,
    pub more_menu: Option<usize>,
    pub cover_picker: Option<usize>,
    pub hotkey_capture: Option<crate::ui::hotkeys::Action>,
    pub confirm_reset: bool,
    pub flac: Option<crate::ui::flac::FlacPanel>,
    /// Результаты проверки файлов декодером (импорт).
    pub verified: HashMap<PathBuf, crate::library::verify::VerifyReport>,
    pub analyzer: Analyzer,
    analysis: Option<HeapCons<f32>>,
    analysis_tmp: Vec<f32>,
    pub analysis_active: bool,
    last_visual: Instant,

    pub screen: Screen,
    pub return_screen: Screen,
    pub levels: Vec<Level>,
    pub narrow_tab: NarrowTab,
    pub search: Option<Search>,
    pub prompt: Option<Prompt>,
    pub picker: Option<Picker>,
    pub browse: Option<BrowseState>,
    pub add_root_sel: usize,
    pub roots_sel: usize,
    pub settings_sel: usize,
    pub eq_sel: usize,
    pub devices: Vec<DeviceEntry>,
    pub device_sel: usize,

    pub messages: VecDeque<(Instant, String)>,
    pub log: VecDeque<String>,
    pub quit: bool,
    pub demo_t0: Instant,
    rng: u64,

    pub rg_applied_db: f32,
    pub auto_preamp_db: f32,
    pub total_gain_db: f32,
    pub clip_until: Option<Instant>,
    last_clip_count: u64,
    pub meter_pre: f32,
    pub meter_post: f32,
    pub meter_l: f32,
    pub meter_r: f32,
    pub truecolor: bool,
    last_session_save: Instant,
    items_cache: Option<(u64, Nav, Vec<Item>)>,
    pub generation: u64,
}

impl App {
    pub fn new(paths: Paths, start_mini: bool, start_demo: bool) -> Result<Self> {
        paths.ensure()?;
        let (settings, settings_err) = Settings::load(&paths.settings_file());
        let lib = Library::open(&paths.library_db())?;
        let shared = Arc::new(Shared::default());
        let engine = EngineHandle::spawn(shared.clone(), settings.device.clone());
        let scanner = Scanner::spawn(paths.library_db());
        let (fs_tx, fs_rx) = mpsc::channel();
        let watcher = notify::recommended_watcher(fs_tx).ok();
        let session = Session::load(&paths.session_file());
        let data_dir = paths.data_dir.clone();
        let cache_limit = settings.covers.cache_limit_mb as u64 * 1024 * 1024;
        let (keymap, key_warnings) = crate::ui::hotkeys::Keymap::from_settings(&settings.hotkeys);
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15)
            | 1;

        let mut app = Self {
            paths,
            settings,
            lib,
            tracks: Vec::new(),
            by_path: HashMap::new(),
            playlists: Vec::new(),
            roots: Vec::new(),
            queue: session.queue.clone(),
            current: session.current,
            shuffle: session.shuffle,
            repeat: session.repeat,
            history: Vec::new(),
            engine,
            shared,
            status: Status::default(),
            scanner,
            scan_progress: None,
            scan_jobs: 0,
            watcher,
            fs_rx,
            rescan_due: None,
            dirty_roots: HashSet::new(),
            covers: CoverService::spawn(&data_dir, cache_limit),
            cover: None,
            cover_for: None,
            cover_gen: 0,
            art: Art::default(),
            needs_clear: false,
            keymap,
            more_menu: None,
            cover_picker: None,
            hotkey_capture: None,
            confirm_reset: false,
            flac: None,
            verified: HashMap::new(),
            analyzer: Analyzer::new(),
            analysis: None,
            analysis_tmp: vec![0.0; 1 << 15],
            analysis_active: false,
            last_visual: Instant::now(),
            screen: Screen::Main,
            return_screen: Screen::Main,
            levels: vec![Level { nav: Nav::Home, sel: 0 }],
            narrow_tab: NarrowTab::Library,
            search: None,
            prompt: None,
            picker: None,
            browse: None,
            add_root_sel: 0,
            roots_sel: 0,
            settings_sel: 0,
            eq_sel: 5,
            devices: Vec::new(),
            device_sel: 0,
            messages: VecDeque::new(),
            log: VecDeque::new(),
            quit: false,
            demo_t0: Instant::now(),
            rng: seed,
            rg_applied_db: 0.0,
            auto_preamp_db: 0.0,
            total_gain_db: 0.0,
            clip_until: None,
            last_clip_count: 0,
            meter_pre: 0.0,
            meter_post: 0.0,
            meter_l: 0.0,
            meter_r: 0.0,
            truecolor: crate::ui::theme::detect_truecolor(),
            last_session_save: Instant::now(),
            items_cache: None,
            generation: 1,
        };
        if let Some(e) = settings_err {
            app.notify(format!("{}: {e}", app.t("settings_error")));
        }
        if !key_warnings.is_empty() {
            app.notify(format!("{}: {}", app.t("key_conflict"), key_warnings.join(", ")));
        }
        app.reload_library()?;
        app.apply_audio_settings();
        app.watch_roots();

        if app.roots.is_empty() {
            app.screen = Screen::AddRoot { first_run: true };
        } else {
            // Проверить изменения, произошедшие пока плеер был закрыт.
            let roots = app.roots.clone();
            app.send_scan(roots);
            if start_mini || app.settings.startup_mode == StartupMode::Mini {
                app.screen = Screen::Mini;
            }
        }
        // Восстановление: текущий трек загружается на паузе с сохранённой позиции.
        if let Some(i) = app.current
            && let Some(p) = app.queue.get(i).cloned()
        {
            if p.exists() {
                app.engine.send(Command::Load {
                    path: p,
                    start_secs: session.position_secs,
                    paused: true,
                });
            } else {
                app.notify(format!("{}: {}", app.t("file_missing"), p.display()));
            }
        }
        if start_demo {
            app.enter_demo();
        }
        Ok(app)
    }

    pub fn t(&self, key: &str) -> &'static str {
        tr(self.settings.language, key)
    }

    pub fn notify(&mut self, msg: impl Into<String>) {
        let m = msg.into();
        self.log.push_back(m.clone());
        while self.log.len() > 200 {
            self.log.pop_front();
        }
        self.messages.push_back((Instant::now(), m));
        while self.messages.len() > 5 {
            self.messages.pop_front();
        }
    }

    pub fn current_message(&self) -> Option<&str> {
        self.messages
            .back()
            .filter(|(t, _)| t.elapsed() < Duration::from_secs(7))
            .map(|(_, m)| m.as_str())
    }

    fn rand(&mut self) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    // ------------------------------------------------------------------ библиотека

    pub fn reload_library(&mut self) -> Result<()> {
        self.tracks = self.lib.tracks()?;
        self.by_path = self
            .tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.path.clone(), i))
            .collect();
        self.playlists = self.lib.playlists()?;
        self.roots = self.lib.roots()?;
        self.bump();
        Ok(())
    }

    pub fn bump(&mut self) {
        self.generation += 1;
        self.items_cache = None;
    }

    pub fn track(&self, p: &Path) -> Option<&Track> {
        self.by_path.get(p).map(|&i| &self.tracks[i])
    }

    pub fn watch_roots(&mut self) {
        let roots: Vec<PathBuf> = self.roots.iter().map(|r| r.path.clone()).collect();
        let auto = self.settings.library.auto_scan;
        if let Some(w) = &mut self.watcher {
            for r in roots {
                if !auto {
                    let _ = w.unwatch(&r);
                    continue;
                }
                if let Err(e) = w.watch(&r, RecursiveMode::Recursive) {
                    self.log.push_back(format!("watch {}: {e}", r.display()));
                }
            }
        }
    }

    pub fn add_root(&mut self, path: &Path) {
        match self.lib.add_root(path) {
            Ok(root) => {
                if let Some(w) = &mut self.watcher {
                    let _ = w.watch(&root.path, RecursiveMode::Recursive);
                }
                self.send_scan(vec![root.clone()]);
                self.notify(format!("{}: {}", self.t("root_added"), root.path.display()));
                let _ = self.reload_library();
                self.screen = Screen::Main;
                self.levels = vec![Level { nav: Nav::Home, sel: 0 }];
            }
            Err(e) => self.notify(format!("{e:#}")),
        }
    }

    pub fn remove_root(&mut self, idx: usize) {
        let Some(root) = self.roots.get(idx).cloned() else {
            return;
        };
        if let Some(w) = &mut self.watcher {
            let _ = w.unwatch(&root.path);
        }
        match self.lib.remove_root(root.id) {
            Ok(()) => {
                self.notify(format!("{}: {}", self.t("root_removed"), root.path.display()));
                let _ = self.reload_library();
                self.roots_sel = self.roots_sel.min(self.roots.len().saturating_sub(1));
            }
            Err(e) => self.notify(format!("{e:#}")),
        }
    }

    pub fn send_scan(&mut self, roots: Vec<Root>) {
        if self.scanner.tx.send(ScanJob::Roots(roots)).is_ok() {
            self.scan_jobs += 1;
        }
    }

    pub fn scanning(&self) -> bool {
        self.scan_jobs > 0 || self.scan_progress.is_some()
    }

    pub fn rescan_all(&mut self) {
        self.send_scan(self.roots.clone());
        self.notify(self.t("rescan_started"));
    }

    pub fn create_folder_root(&mut self, raw: &str) {
        let p = PathBuf::from(expand_tilde(raw));
        if p.as_os_str().is_empty() {
            return;
        }
        match std::fs::create_dir_all(&p) {
            Ok(()) => {
                self.notify(format!("{}: {}", self.t("folder_created"), p.display()));
                self.add_root(&p);
            }
            Err(e) => self.notify(format!("{}: {e}", p.display())),
        }
    }

    pub fn default_music_dir() -> PathBuf {
        directories::UserDirs::new()
            .and_then(|u| u.audio_dir().map(|p| p.to_path_buf()))
            .or_else(|| directories::BaseDirs::new().map(|b| b.home_dir().join("Music")))
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub fn open_browser(&mut self, dir: PathBuf) {
        let dir = if dir.is_dir() { dir } else { Self::default_music_dir() };
        let dir = if dir.is_dir() {
            dir
        } else {
            directories::BaseDirs::new()
                .map(|b| b.home_dir().to_path_buf())
                .unwrap_or_else(|| PathBuf::from("/"))
        };
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .filter(|p| {
                        !p.file_name()
                            .map(|n| n.to_string_lossy().starts_with('.'))
                            .unwrap_or(true)
                    })
                    .collect()
            })
            .unwrap_or_default();
        entries.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
        self.browse = Some(BrowseState { dir, entries, sel: 0 });
        self.screen = Screen::Browse;
    }

    // ------------------------------------------------------------------ навигация

    pub fn level(&self) -> &Level {
        self.levels.last().expect("стек навигации не пуст")
    }

    fn filtered(&self) -> impl Iterator<Item = &Track> {
        let f = self.settings.filter;
        self.tracks.iter().filter(move |t| t.matches(f))
    }

    pub fn unknown_artist(&self) -> String {
        self.t("unknown_artist").to_string()
    }

    fn artist_of(&self, t: &Track) -> String {
        let a = t.group_artist();
        if a.is_empty() {
            self.unknown_artist()
        } else {
            a.to_string()
        }
    }

    fn album_of(&self, t: &Track) -> String {
        if t.album.is_empty() {
            self.t("unknown_album").to_string()
        } else {
            t.album.clone()
        }
    }

    pub fn items(&mut self) -> Vec<Item> {
        let nav = self.level().nav.clone();
        if let Some((g, n, items)) = &self.items_cache
            && *g == self.generation
            && *n == nav
        {
            return items.clone();
        }
        let items = self.build_items(&nav);
        self.items_cache = Some((self.generation, nav, items.clone()));
        items
    }

    fn track_item(&self, t: &Track, label: String) -> Item {
        Item {
            label,
            detail: format!("{}  {}", t.quality_label(), fmt_time(t.duration)),
            kind: ItemKind::Track(t.path.clone()),
        }
    }

    fn build_items(&self, nav: &Nav) -> Vec<Item> {
        match nav {
            Nav::Home => {
                let n = self.filtered().count();
                let artists: HashSet<String> = self.filtered().map(|t| self.artist_of(t)).collect();
                let albums: HashSet<(String, String)> =
                    self.filtered().map(|t| (self.artist_of(t), self.album_of(t))).collect();
                vec![
                    Item {
                        label: self.t("artists").into(),
                        detail: artists.len().to_string(),
                        kind: ItemKind::Open(Nav::Artists),
                    },
                    Item {
                        label: self.t("albums").into(),
                        detail: albums.len().to_string(),
                        kind: ItemKind::Open(Nav::Albums { artist: None }),
                    },
                    Item {
                        label: self.t("all_tracks").into(),
                        detail: n.to_string(),
                        kind: ItemKind::Open(Nav::AllTracks),
                    },
                    Item {
                        label: self.t("playlists").into(),
                        detail: self.playlists.len().to_string(),
                        kind: ItemKind::Open(Nav::Playlists),
                    },
                    Item {
                        label: self.t("queue").into(),
                        detail: self.queue.len().to_string(),
                        kind: ItemKind::Open(Nav::Queue),
                    },
                    Item {
                        label: self.t("music_folders").into(),
                        detail: self.roots.len().to_string(),
                        kind: ItemKind::Roots,
                    },
                ]
            }
            Nav::Artists => {
                let mut counts: HashMap<String, usize> = HashMap::new();
                for t in self.filtered() {
                    *counts.entry(self.artist_of(t)).or_default() += 1;
                }
                let mut v: Vec<_> = counts.into_iter().collect();
                v.sort_by_key(|(a, _)| a.to_lowercase());
                v.into_iter()
                    .map(|(a, n)| Item {
                        label: a.clone(),
                        detail: n.to_string(),
                        kind: ItemKind::Open(Nav::Albums { artist: Some(a) }),
                    })
                    .collect()
            }
            Nav::Albums { artist } => {
                let mut seen: Vec<(String, String, usize, bool)> = Vec::new();
                let mut idx: HashMap<(String, String), usize> = HashMap::new();
                for t in self.filtered() {
                    let a = self.artist_of(t);
                    if artist.as_ref().is_some_and(|x| *x != a) {
                        continue;
                    }
                    let key = (a.clone(), self.album_of(t));
                    let i = *idx.entry(key.clone()).or_insert_with(|| {
                        seen.push((key.0.clone(), key.1.clone(), 0, true));
                        seen.len() - 1
                    });
                    seen[i].2 += 1;
                    seen[i].3 &= t.is_hires();
                }
                seen.into_iter()
                    .map(|(a, al, n, hi)| Item {
                        label: if artist.is_some() {
                            al.clone()
                        } else {
                            format!("{al} — {a}")
                        },
                        detail: format!("{}{n}", if hi { "Hi-Res · " } else { "" }),
                        kind: ItemKind::Open(Nav::AlbumTracks { artist: a, album: al }),
                    })
                    .collect()
            }
            Nav::AlbumTracks { artist, album } => {
                let tracks: Vec<&Track> = self
                    .filtered()
                    .filter(|t| self.artist_of(t) == *artist && self.album_of(t) == *album)
                    .collect();
                let multi_disc = tracks.iter().any(|t| t.disc > 1);
                tracks
                    .iter()
                    .map(|t| {
                        let no = if t.track_no > 0 {
                            format!("{:02}", t.track_no)
                        } else {
                            "--".into()
                        };
                        let label = if multi_disc {
                            format!("{} {} · {no}  {}", self.t("disc"), t.disc, t.title)
                        } else {
                            format!("{no}  {}", t.title)
                        };
                        self.track_item(t, label)
                    })
                    .collect()
            }
            Nav::AllTracks => self
                .filtered()
                .map(|t| self.track_item(t, format!("{} — {}", t.title, self.artist_of(t))))
                .collect(),
            Nav::Playlists => {
                let mut v: Vec<Item> = self
                    .playlists
                    .iter()
                    .map(|p| Item {
                        label: p.name.clone(),
                        detail: String::new(),
                        kind: ItemKind::Open(Nav::PlaylistTracks {
                            id: p.id,
                            name: p.name.clone(),
                        }),
                    })
                    .collect();
                v.push(Item {
                    label: format!("+ {}", self.t("new_playlist")),
                    detail: String::new(),
                    kind: ItemKind::NewPlaylist,
                });
                v.push(Item {
                    label: format!("⇩ {}", self.t("import_m3u")),
                    detail: String::new(),
                    kind: ItemKind::ImportM3u,
                });
                v
            }
            Nav::PlaylistTracks { id, .. } => {
                let paths = self.lib.playlist_items(*id).unwrap_or_default();
                paths
                    .into_iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let (label, detail) = match self.track(&p) {
                            Some(t) => (format!("{} — {}", t.title, self.artist_of(t)), t.quality_label()),
                            None => (
                                p.file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default(),
                                self.t("not_indexed").into(),
                            ),
                        };
                        Item {
                            label,
                            detail,
                            kind: ItemKind::PlaylistEntry {
                                id: *id,
                                index: i,
                                path: p,
                            },
                        }
                    })
                    .collect()
            }
            Nav::Queue => self
                .queue
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let mark = if Some(i) == self.current { "▶ " } else { "  " };
                    let (label, detail) = match self.track(p) {
                        Some(t) => (
                            format!("{mark}{} — {}", t.title, self.artist_of(t)),
                            fmt_time(t.duration),
                        ),
                        None => (
                            format!(
                                "{mark}{}",
                                p.file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default()
                            ),
                            String::new(),
                        ),
                    };
                    Item {
                        label,
                        detail,
                        kind: ItemKind::QueueEntry(i),
                    }
                })
                .collect(),
        }
    }

    pub fn nav_title(&self, nav: &Nav) -> String {
        match nav {
            Nav::Home => self.t("library").into(),
            Nav::Artists => self.t("artists").into(),
            Nav::Albums { artist: None } => self.t("albums").into(),
            Nav::Albums { artist: Some(a) } => a.clone(),
            Nav::AlbumTracks { album, .. } => album.clone(),
            Nav::AllTracks => self.t("all_tracks").into(),
            Nav::Playlists => self.t("playlists").into(),
            Nav::PlaylistTracks { name, .. } => name.clone(),
            Nav::Queue => self.t("queue").into(),
        }
    }

    pub fn push_nav(&mut self, nav: Nav) {
        self.levels.push(Level { nav, sel: 0 });
    }

    pub fn pop_nav(&mut self) {
        if self.levels.len() > 1 {
            self.levels.pop();
        }
    }

    pub fn move_sel(&mut self, delta: isize) {
        let n = self.items().len();
        let l = self.levels.last_mut().unwrap();
        if n == 0 {
            l.sel = 0;
            return;
        }
        l.sel = (l.sel as isize + delta).clamp(0, n as isize - 1) as usize;
    }

    pub fn selected_item(&mut self) -> Option<Item> {
        let items = self.items();
        let sel = self.level().sel.min(items.len().saturating_sub(1));
        items.get(sel).cloned()
    }

    /// Треки, которые представляет элемент (группа целиком или один трек).
    pub fn item_tracks(&self, item: &Item) -> Vec<PathBuf> {
        match &item.kind {
            ItemKind::Track(p) | ItemKind::PlaylistEntry { path: p, .. } => vec![p.clone()],
            ItemKind::QueueEntry(i) => self.queue.get(*i).cloned().into_iter().collect(),
            ItemKind::Open(nav) => self
                .build_items(nav)
                .iter()
                .flat_map(|it| match &it.kind {
                    ItemKind::Open(_) => self.item_tracks(it),
                    ItemKind::Track(p) | ItemKind::PlaylistEntry { path: p, .. } => vec![p.clone()],
                    ItemKind::QueueEntry(i) => self.queue.get(*i).cloned().into_iter().collect(),
                    _ => vec![],
                })
                .collect(),
            _ => vec![],
        }
    }

    pub fn activate(&mut self, item: Item) {
        match item.kind.clone() {
            ItemKind::Open(nav) => self.push_nav(nav),
            ItemKind::Track(p) | ItemKind::PlaylistEntry { path: p, .. } => {
                // Очередь = текущий список, старт с выбранного трека.
                let items = self.items();
                let list: Vec<PathBuf> = items
                    .iter()
                    .filter_map(|it| match &it.kind {
                        ItemKind::Track(p) | ItemKind::PlaylistEntry { path: p, .. } => Some(p.clone()),
                        _ => None,
                    })
                    .collect();
                let idx = list.iter().position(|x| *x == p).unwrap_or(0);
                self.queue = if list.is_empty() { vec![p] } else { list };
                self.history.clear();
                self.play_index(idx);
                self.bump();
            }
            ItemKind::QueueEntry(i) => self.play_index(i),
            ItemKind::NewPlaylist => self.open_prompt(PromptKind::NewPlaylist { add: vec![] }, ""),
            ItemKind::ImportM3u => {
                let def = Self::default_music_dir().join("playlist.m3u8");
                self.open_prompt(PromptKind::ImportM3u, &def.to_string_lossy());
            }
            ItemKind::Roots => {
                self.screen = Screen::Roots;
            }
        }
    }

    // ------------------------------------------------------------------ поиск

    pub fn open_search(&mut self) {
        self.search = Some(Search {
            input: TextInput::default(),
            hits: Vec::new(),
            sel: 0,
        });
    }

    pub fn update_search(&mut self) {
        let Some(s) = &self.search else { return };
        let q = s.input.text.trim().to_lowercase();
        let mut hits = Vec::new();
        if !q.is_empty() {
            let mut artists: Vec<String> = Vec::new();
            let mut albums: Vec<(String, String)> = Vec::new();
            for t in self.filtered() {
                let a = self.artist_of(t);
                if a.to_lowercase().contains(&q) && !artists.contains(&a) {
                    artists.push(a.clone());
                }
                let al = self.album_of(t);
                if al.to_lowercase().contains(&q) && !albums.iter().any(|(x, y)| *x == a && *y == al) {
                    albums.push((a.clone(), al));
                }
            }
            for a in artists.into_iter().take(20) {
                hits.push(SearchHit {
                    label: a.clone(),
                    kind_label: "artist",
                    kind: ItemKind::Open(Nav::Albums { artist: Some(a) }),
                });
            }
            for (a, al) in albums.into_iter().take(30) {
                hits.push(SearchHit {
                    label: format!("{al} — {a}"),
                    kind_label: "album",
                    kind: ItemKind::Open(Nav::AlbumTracks { artist: a, album: al }),
                });
            }
            for p in &self.playlists {
                if p.name.to_lowercase().contains(&q) {
                    hits.push(SearchHit {
                        label: p.name.clone(),
                        kind_label: "playlist",
                        kind: ItemKind::Open(Nav::PlaylistTracks {
                            id: p.id,
                            name: p.name.clone(),
                        }),
                    });
                }
            }
            for t in self.filtered() {
                if hits.len() > 300 {
                    break;
                }
                let file = t
                    .path
                    .file_name()
                    .map(|f| f.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                if t.title.to_lowercase().contains(&q) || file.contains(&q) {
                    hits.push(SearchHit {
                        label: format!("{} — {}", t.title, self.artist_of(t)),
                        kind_label: "track",
                        kind: ItemKind::Track(t.path.clone()),
                    });
                }
            }
        }
        if let Some(s) = &mut self.search {
            s.hits = hits;
            s.sel = s.sel.min(s.hits.len().saturating_sub(1));
        }
    }

    pub fn activate_search_hit(&mut self, add_only: bool) {
        let Some(s) = self.search.take() else { return };
        let Some(hit) = s.hits.get(s.sel).cloned() else { return };
        match hit.kind {
            ItemKind::Track(p) => {
                if add_only {
                    self.enqueue(vec![p]);
                } else {
                    self.queue = vec![p];
                    self.history.clear();
                    self.play_index(0);
                    self.bump();
                }
            }
            ItemKind::Open(nav) => {
                self.screen = Screen::Main;
                self.levels.truncate(1);
                self.push_nav(nav);
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------ очередь и транспорт

    pub fn enqueue(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let n = paths.len();
        self.queue.extend(paths);
        self.bump();
        self.notify(format!("{}: {n}", self.t("added_to_queue")));
    }

    pub fn play_index(&mut self, i: usize) {
        let Some(p) = self.queue.get(i).cloned() else { return };
        if let Some(c) = self.current
            && c != i
        {
            self.history.push(c);
        }
        self.current = Some(i);
        self.update_gain_for(Some(&p));
        self.engine.send(Command::Load {
            path: p,
            start_secs: 0.0,
            paused: false,
        });
        self.bump();
        self.save_session();
    }

    fn next_index(&mut self, auto: bool) -> Option<usize> {
        let n = self.queue.len();
        if n == 0 {
            return None;
        }
        if auto && self.repeat == Repeat::One {
            return self.current;
        }
        let cur = self.current;
        if self.shuffle && n > 1 {
            loop {
                let r = (self.rand() % n as u64) as usize;
                if Some(r) != cur {
                    return Some(r);
                }
            }
        }
        match cur {
            None => Some(0),
            Some(c) if c + 1 < n => Some(c + 1),
            Some(_) if self.repeat == Repeat::All || !auto => {
                if self.repeat == Repeat::All {
                    Some(0)
                } else {
                    None
                }
            }
            Some(_) => None,
        }
    }

    pub fn next(&mut self) {
        match self.next_index(false) {
            Some(i) => self.play_index(i),
            None => self.notify(self.t("queue_end")),
        }
    }

    pub fn prev(&mut self) {
        if self.engine.position() > 3.0 {
            self.engine.send(Command::Seek(0.0));
            return;
        }
        let target = if self.shuffle {
            self.history.pop()
        } else {
            match self.current {
                Some(c) if c > 0 => Some(c - 1),
                Some(_) if self.repeat == Repeat::All && !self.queue.is_empty() => Some(self.queue.len() - 1),
                _ => None,
            }
        };
        if let Some(i) = target {
            let saved = self.history.clone();
            self.play_index(i);
            if self.shuffle {
                self.history = saved;
            }
        } else {
            self.engine.send(Command::Seek(0.0));
        }
    }

    fn on_track_ended(&mut self, path: PathBuf) {
        let cur_path = self.current.and_then(|c| self.queue.get(c)).cloned();
        if cur_path.as_ref() != Some(&path) {
            return;
        }
        match self.next_index(true) {
            Some(i) => {
                if Some(i) == self.current {
                    self.update_gain_for(Some(&path));
                    self.engine.send(Command::Load {
                        path,
                        start_secs: 0.0,
                        paused: false,
                    });
                } else {
                    self.play_index(i);
                }
            }
            None => {
                self.engine.send(Command::Stop);
                self.notify(self.t("queue_end"));
            }
        }
    }

    pub fn remove_queue_entry(&mut self, i: usize) {
        if i >= self.queue.len() {
            return;
        }
        self.queue.remove(i);
        self.history.retain(|h| *h != i);
        for h in &mut self.history {
            if *h > i {
                *h -= 1;
            }
        }
        match self.current {
            Some(c) if c == i => {
                self.current = None;
                self.engine.send(Command::Stop);
            }
            Some(c) if c > i => self.current = Some(c - 1),
            _ => {}
        }
        self.bump();
    }

    pub fn toggle_pause(&mut self) {
        if self.status.state == PlayState::Stopped {
            if let Some(i) = self.current.or(if self.queue.is_empty() { None } else { Some(0) }) {
                self.play_index(i);
            }
        } else {
            self.engine.send(Command::TogglePause);
        }
    }

    pub fn change_volume(&mut self, d: f32) {
        self.settings.volume = ((self.settings.volume + d) * 100.0).round().clamp(0.0, 100.0) / 100.0;
        self.shared.volume.store(self.settings.volume);
        if self.settings.output_mode == OutputMode::Direct {
            self.notify(self.t("direct_volume_note"));
        }
    }

    // ------------------------------------------------------------------ звук и DSP

    pub fn apply_audio_settings(&mut self) {
        let s = &self.settings;
        self.shared.volume.store(s.volume);
        self.shared
            .direct
            .store(s.output_mode == OutputMode::Direct, Ordering::Relaxed);
        self.shared.limiter.store(s.limiter, Ordering::Relaxed);
        self.shared.eq.set(s.eq.enabled, &s.eq.gains_db);
        let p = self.current.and_then(|c| self.queue.get(c)).cloned();
        self.update_gain_for(p.as_deref());
    }

    pub fn dsp_rate(&self) -> u32 {
        match self.shared.out_rate.load(Ordering::Relaxed) {
            0 => 48_000,
            r => r,
        }
    }

    /// ReplayGain + ручное предусиление + автопредусиление → `pre_gain_db`.
    pub fn update_gain_for(&mut self, path: Option<&Path>) {
        let rg = match (self.settings.replaygain, path.and_then(|p| self.track(p))) {
            (ReplayGainMode::Off, _) | (_, None) => 0.0,
            (mode, Some(t)) => {
                let (g, peak) = match mode {
                    ReplayGainMode::Album => (t.rg_album_db.or(t.rg_track_db), t.rg_album_peak.or(t.rg_track_peak)),
                    _ => (t.rg_track_db.or(t.rg_album_db), t.rg_track_peak.or(t.rg_album_peak)),
                };
                let g = g.unwrap_or(0.0);
                // Защита от клиппинга по пику из тегов.
                match peak {
                    Some(pk) if pk > 0.0 => g.min(-20.0 * pk.log10()),
                    _ => g,
                }
            }
        };
        let eqs = &self.settings.eq;
        let auto = if eqs.enabled && eqs.auto_preamp {
            eq::auto_preamp_db(&eqs.gains_db, self.dsp_rate())
        } else {
            0.0
        };
        let manual = if eqs.enabled { eqs.preamp_db } else { 0.0 };
        self.rg_applied_db = rg;
        self.auto_preamp_db = auto;
        self.total_gain_db = rg + manual + auto;
        self.shared.pre_gain_db.store(self.total_gain_db);
    }

    pub fn eq_changed(&mut self) {
        self.shared.eq.set(self.settings.eq.enabled, &self.settings.eq.gains_db);
        let p = self.current.and_then(|c| self.queue.get(c)).cloned();
        self.update_gain_for(p.as_deref());
    }

    pub fn eq_adjust(&mut self, band: usize, delta: f32) {
        let g = &mut self.settings.eq.gains_db[band];
        *g = eq::quantize_gain(*g + delta);
        self.settings.eq.preset = "custom".into();
        self.eq_changed();
    }

    pub fn preset_names(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = EQ_PRESETS
            .iter()
            .map(|p| (p.id.to_string(), self.preset_label(p.id)))
            .collect();
        for u in &self.settings.eq.user_presets {
            v.push((format!("user:{}", u.name), format!("★ {}", u.name)));
        }
        v
    }

    pub fn preset_label(&self, id: &str) -> String {
        if let Some(name) = id.strip_prefix("user:") {
            return format!("★ {name}");
        }
        if id == "custom" {
            return self.t("preset_custom").into();
        }
        tr(self.settings.language, &format!("preset_{id}")).to_string()
    }

    pub fn apply_preset(&mut self, id: &str) {
        let gains = if let Some(name) = id.strip_prefix("user:") {
            self.settings
                .eq
                .user_presets
                .iter()
                .find(|u| u.name == name)
                .map(|u| u.gains_db)
        } else {
            EQ_PRESETS.iter().find(|p| p.id == id).map(|p| p.gains_db)
        };
        if let Some(g) = gains {
            self.settings.eq.gains_db = g;
            self.settings.eq.preset = id.to_string();
            self.eq_changed();
        }
    }

    pub fn cycle_preset(&mut self, dir: isize) {
        let names = self.preset_names();
        let cur = names.iter().position(|(id, _)| *id == self.settings.eq.preset);
        let n = names.len() as isize;
        let next = match cur {
            Some(i) => (i as isize + dir).rem_euclid(n),
            None => 0,
        } as usize;
        let id = names[next].0.clone();
        self.apply_preset(&id);
    }

    pub fn save_user_preset(&mut self, name: &str) {
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        let gains = self.settings.eq.gains_db;
        if let Some(u) = self.settings.eq.user_presets.iter_mut().find(|u| u.name == name) {
            u.gains_db = gains;
        } else {
            self.settings.eq.user_presets.push(crate::config::UserPreset {
                name: name.clone(),
                gains_db: gains,
            });
        }
        self.settings.eq.preset = format!("user:{name}");
        self.save_settings();
        self.notify(format!("{}: {name}", self.t("preset_saved")));
    }

    pub fn delete_user_preset(&mut self) {
        if let Some(name) = self.settings.eq.preset.strip_prefix("user:").map(|s| s.to_string()) {
            self.settings.eq.user_presets.retain(|u| u.name != name);
            self.settings.eq.preset = "custom".into();
            self.save_settings();
            self.notify(format!("{}: {name}", self.t("preset_deleted")));
        }
    }

    pub fn refresh_devices(&mut self) {
        self.devices = output::list_devices();
        self.device_sel = match &self.settings.device {
            None => 0,
            Some(id) => self
                .devices
                .iter()
                .position(|d| d.id == *id)
                .map(|i| i + 1)
                .unwrap_or(0),
        };
    }

    pub fn select_device(&mut self, idx: usize) {
        let dev = if idx == 0 {
            None
        } else {
            self.devices.get(idx - 1).map(|d| d.id.clone())
        };
        self.settings.device = dev.clone();
        self.engine.send(Command::SetDevice(dev));
        self.save_settings();
    }

    // ------------------------------------------------------------------ экраны

    pub fn enter_demo(&mut self) {
        if self.screen != Screen::Demo {
            self.return_screen = self.screen.clone();
        }
        self.demo_t0 = Instant::now();
        self.screen = Screen::Demo;
    }

    pub fn leave_overlay_screen(&mut self) {
        let back = std::mem::replace(&mut self.return_screen, Screen::Main);
        self.screen = if back == Screen::Demo { Screen::Main } else { back };
    }

    pub fn open_screen(&mut self, s: Screen) {
        if matches!(self.screen, Screen::Main | Screen::Mini) {
            self.return_screen = self.screen.clone();
        }
        if s == Screen::Settings {
            self.refresh_devices();
        }
        self.screen = s;
    }

    pub fn open_prompt(&mut self, kind: PromptKind, initial: &str) {
        let title = match &kind {
            PromptKind::AddRootPath => self.t("prompt_root_path"),
            PromptKind::CreateFolder => self.t("prompt_create_folder"),
            PromptKind::NewPlaylist { .. } => self.t("prompt_playlist_name"),
            PromptKind::ExportM3u { .. } => self.t("prompt_export_path"),
            PromptKind::ImportM3u => self.t("prompt_import_path"),
            PromptKind::SavePreset => self.t("prompt_preset_name"),
            PromptKind::ImportDir => self.t("set_import_dir"),
            PromptKind::CoverFile => self.t("more_cover_file"),
            PromptKind::ImportFile => self.t("more_import_file"),
            PromptKind::Contact => self.t("set_contact"),
            PromptKind::JamendoKey => self.t("set_jamendo_key"),
        }
        .to_string();
        self.prompt = Some(Prompt {
            kind,
            title,
            input: TextInput::new(initial),
        });
    }

    pub fn submit_prompt(&mut self) {
        let Some(p) = self.prompt.take() else { return };
        let text = p.input.text.clone();
        match p.kind {
            PromptKind::AddRootPath => {
                let path = PathBuf::from(expand_tilde(&text));
                if path.is_dir() {
                    self.add_root(&path);
                } else {
                    self.notify(format!("{}: {}", self.t("not_a_folder"), path.display()));
                }
            }
            PromptKind::CreateFolder => self.create_folder_root(&text),
            PromptKind::NewPlaylist { add } => match self.lib.create_playlist(&text) {
                Ok(id) => {
                    if !add.is_empty() {
                        let _ = self.lib.append_to_playlist(id, &add);
                    }
                    let _ = self.reload_library();
                    self.notify(format!("{}: {}", self.t("playlist_saved"), text.trim()));
                }
                Err(e) => self.notify(format!("{e:#}")),
            },
            PromptKind::ExportM3u { id } => {
                let path = PathBuf::from(expand_tilde(&text));
                let items = self.lib.playlist_items(id).unwrap_or_default();
                let export: Vec<m3u::ExportItem> = items
                    .iter()
                    .map(|p| {
                        let t = self.track(p);
                        m3u::ExportItem {
                            path: p,
                            duration: t.map(|t| t.duration).unwrap_or(0.0),
                            label: t.map(|t| format!("{} - {}", t.artist, t.title)).unwrap_or_default(),
                        }
                    })
                    .collect();
                match m3u::export(&path, &export) {
                    Ok(()) => self.notify(format!("{}: {}", self.t("exported"), path.display())),
                    Err(e) => self.notify(format!("{e:#}")),
                }
            }
            PromptKind::ImportDir => {
                let t = text.trim();
                self.settings.library.import_dir = (!t.is_empty()).then(|| PathBuf::from(expand_tilde(t)));
                self.save_settings();
            }
            PromptKind::CoverFile => {
                let path = PathBuf::from(expand_tilde(text.trim()));
                if path.is_file() {
                    self.choose_cover_file(path);
                } else {
                    self.notify(format!("{}: {}", self.t("file_missing"), path.display()));
                }
            }
            PromptKind::ImportFile => {
                let path = PathBuf::from(expand_tilde(text.trim()));
                if path.is_dir() {
                    self.import_from_dir(&path);
                } else {
                    self.import_file(&path);
                }
            }
            PromptKind::Contact => {
                // Контакт идёт только в User-Agent; управляющие символы отбрасываются.
                self.settings.network.contact = text
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect::<String>()
                    .trim()
                    .to_string();
                self.save_settings();
            }
            PromptKind::JamendoKey => {
                let k = text.trim();
                if k.chars().all(|c| c.is_ascii_alphanumeric()) {
                    self.settings.network.jamendo_client_id = k.to_string();
                    self.save_settings();
                    self.notify(if k.is_empty() {
                        self.t("not_set")
                    } else {
                        self.t("key_set")
                    });
                } else {
                    self.notify(self.t("key_invalid"));
                }
            }
            PromptKind::ImportM3u => {
                let path = PathBuf::from(expand_tilde(&text));
                match m3u::import(&path) {
                    Ok((ok, missing)) => {
                        let name = path
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "M3U".into());
                        match self
                            .lib
                            .create_playlist(&name)
                            .and_then(|id| self.lib.set_playlist_items(id, &ok))
                        {
                            Ok(()) => {
                                let _ = self.reload_library();
                                self.notify(format!(
                                    "{}: {name} ({}, {} {})",
                                    self.t("imported"),
                                    ok.len(),
                                    self.t("missing"),
                                    missing.len()
                                ));
                                for m in missing {
                                    self.log.push_back(format!("M3U: {} {m}", self.t("missing")));
                                }
                            }
                            Err(e) => self.notify(format!("{e:#}")),
                        }
                    }
                    Err(e) => self.notify(format!("{e:#}")),
                }
            }
            PromptKind::SavePreset => self.save_user_preset(&text),
        }
    }

    pub fn add_to_playlist(&mut self, playlist_idx: usize, paths: Vec<PathBuf>) {
        if let Some(pl) = self.playlists.get(playlist_idx).cloned() {
            match self.lib.append_to_playlist(pl.id, &paths) {
                Ok(()) => {
                    self.bump();
                    self.notify(format!(
                        "{} «{}»: {}",
                        self.t("added_to_playlist"),
                        pl.name,
                        paths.len()
                    ));
                }
                Err(e) => self.notify(format!("{e:#}")),
            }
        }
    }

    pub fn remove_playlist_entry(&mut self, id: i64, index: usize) {
        let mut items = self.lib.playlist_items(id).unwrap_or_default();
        if index < items.len() {
            items.remove(index);
            let _ = self.lib.set_playlist_items(id, &items);
            self.bump();
        }
    }

    pub fn delete_playlist(&mut self, id: i64) {
        if self.lib.delete_playlist(id).is_ok() {
            let _ = self.reload_library();
        }
    }

    // ------------------------------------------------------------------ сохранение

    pub fn save_settings(&mut self) {
        if let Err(e) = self.settings.save(&self.paths.settings_file()) {
            self.notify(format!("settings: {e:#}"));
        }
    }

    pub fn session(&self) -> Session {
        Session {
            queue: self.queue.clone(),
            current: self.current,
            position_secs: if self.status.state == PlayState::Stopped {
                0.0
            } else {
                self.engine.position()
            },
            shuffle: self.shuffle,
            repeat: self.repeat,
        }
    }

    pub fn save_session(&mut self) {
        self.last_session_save = Instant::now();
        let _ = self.session().save(&self.paths.session_file());
    }

    pub fn shutdown(&mut self) {
        self.save_session();
        self.save_settings();
        self.engine.send(Command::Pause);
    }

    // ------------------------------------------------------------------ периодические задачи

    pub fn tick(&mut self) {
        self.status = self.engine.status();

        while let Ok(ev) = self.engine.events.try_recv() {
            match ev {
                EngineEvent::Started(p) => {
                    self.analyzer.clear();
                    self.update_gain_for(Some(&p));
                }
                EngineEvent::Ended(p) => self.on_track_ended(p),
                EngineEvent::Error { path, message } => {
                    let name = path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    self.notify(format!("{} {name}: {message}", self.t("playback_error")));
                }
                EngineEvent::AnalysisRing(c) => {
                    self.analysis = Some(c);
                    // Частота DSP могла измениться — пересчитать автопредусиление.
                    let p = self.current.and_then(|c| self.queue.get(c)).cloned();
                    self.update_gain_for(p.as_deref());
                }
                EngineEvent::Notice(m) => self.notify(m),
            }
        }

        while let Ok(ev) = self.scanner.events.try_recv() {
            match ev {
                ScanEvent::Progress { root, done, total } => {
                    self.scan_progress = Some(format!(
                        "{} {}: {done}/{total}",
                        self.t("scanning"),
                        root.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    ));
                }
                ScanEvent::Finished(r) => {
                    let _ = self.reload_library();
                    if r.added + r.updated + r.removed > 0 || !r.skipped.is_empty() {
                        self.notify(format!(
                            "{} {}: +{} ~{} −{}, {} {}",
                            self.t("scan_done"),
                            r.root.display(),
                            r.added,
                            r.updated,
                            r.removed,
                            self.t("skipped"),
                            r.skipped.len()
                        ));
                    }
                    for s in r.skipped {
                        self.log.push_back(s);
                    }
                }
                ScanEvent::Error(e) => self.notify(e),
                ScanEvent::Idle => {
                    self.scan_progress = None;
                    self.scan_jobs = self.scan_jobs.saturating_sub(1);
                }
            }
        }

        // Изменения файлов → отложенное инкрементальное пересканирование.
        while let Ok(ev) = self.fs_rx.try_recv() {
            if let Ok(ev) = ev {
                for p in ev.paths {
                    if let Some(r) = self.roots.iter().find(|r| p.starts_with(&r.path)) {
                        self.dirty_roots.insert(r.id);
                    }
                }
                self.rescan_due = Some(Instant::now() + Duration::from_secs(2));
            }
        }
        if self.rescan_due.is_some_and(|t| Instant::now() >= t) {
            self.rescan_due = None;
            let roots: Vec<Root> = self
                .roots
                .iter()
                .filter(|r| self.dirty_roots.contains(&r.id))
                .cloned()
                .collect();
            self.dirty_roots.clear();
            if !roots.is_empty() {
                self.send_scan(roots);
            }
        }

        // Копия PCM для анализатора.
        let mut got = 0;
        if let Some(c) = &mut self.analysis {
            while c.occupied_len() > 0 {
                let n = c.pop_slice(&mut self.analysis_tmp);
                if n == 0 {
                    break;
                }
                got += n;
                self.analyzer.push(&self.analysis_tmp[..n]);
            }
        }
        self.analysis_active = got > 0 && self.status.state == PlayState::Playing;

        // Метры и индикатор клиппинга.
        let pre = self.shared.peak_pre.take();
        let post = self.shared.peak_post.take();
        self.meter_pre = pre.max(self.meter_pre * 0.85);
        self.meter_post = post.max(self.meter_post * 0.85);
        let (l, r) = (self.shared.peak_l.take(), self.shared.peak_r.take());
        self.meter_l = l.max(self.meter_l * 0.8);
        self.meter_r = r.max(self.meter_r * 0.8);
        let clips = self.shared.clip_events.load(Ordering::Relaxed);
        if clips != self.last_clip_count {
            self.last_clip_count = clips;
            self.clip_until = Some(Instant::now() + Duration::from_millis(1500));
        }

        self.tick_covers();
        self.tick_flac();

        if self.last_session_save.elapsed() > Duration::from_secs(15) {
            self.save_session();
        }
    }

    /// Обновить столбцы визуализатора не чаще заданной частоты кадров.
    pub fn visual_due(&mut self) -> Option<f32> {
        let fps = self.settings.visual.fps.max(1);
        let dt = self.last_visual.elapsed();
        if dt >= Duration::from_secs_f32(1.0 / fps as f32) {
            self.last_visual = Instant::now();
            Some(dt.as_secs_f32().min(0.25))
        } else {
            None
        }
    }

    pub fn update_visual(&mut self) {
        if let Some(dt) = self.visual_due() {
            let rate = self.dsp_rate();
            let bands = self.settings.visual.bands;
            let rm = self.settings.visual.reduce_motion;
            let active = self.analysis_active;
            self.analyzer.update(rate, bands, dt, active, rm);
        }
    }

    pub fn cycle_filter(&mut self) {
        self.settings.filter = match self.settings.filter {
            LibraryFilter::All => LibraryFilter::Flac,
            LibraryFilter::Flac => LibraryFilter::HiRes,
            LibraryFilter::HiRes => LibraryFilter::All,
        };
        self.bump();
        for l in &mut self.levels {
            l.sel = 0;
        }
        self.save_settings();
    }

    pub fn set_language(&mut self, l: Lang) {
        self.settings.language = l;
        self.bump();
    }

    // ------------------------------------------------------------------ оформление, клавиши, сброс

    pub fn cycle_color(&mut self) {
        use crate::config::ColorScheme::*;
        self.settings.appearance.color = match self.settings.appearance.color {
            Cyan => Green,
            Green => Black,
            Black => Cyan,
        };
        self.needs_clear = true;
        self.save_settings();
    }

    pub fn cycle_layout(&mut self) {
        use crate::config::LayoutStyle::*;
        self.settings.appearance.layout = match self.settings.appearance.layout {
            Vinyl => Hifi,
            Hifi => Minimal,
            Minimal => Vinyl,
        };
        self.needs_clear = true;
        self.save_settings();
    }

    pub fn save_keymap(&mut self) {
        self.settings.hotkeys = self.keymap.to_settings();
        self.save_settings();
    }

    /// Сброс всех настроек (медиатека, плейлисты и папки не затрагиваются).
    pub fn reset_settings(&mut self) {
        let lang = self.settings.language;
        self.settings = crate::config::Settings {
            language: lang,
            ..Default::default()
        };
        self.keymap = crate::ui::hotkeys::Keymap::from_settings(&self.settings.hotkeys).0;
        self.apply_audio_settings();
        self.eq_changed();
        self.watch_roots();
        self.needs_clear = true;
        self.save_settings();
        self.notify(self.t("settings_reset_done"));
    }

    pub fn open_cover_picker(&mut self) {
        self.more_menu = None;
        if self.cover_album_key().is_none() {
            self.notify(self.t("nothing_playing"));
            return;
        }
        self.cover_picker = Some(0);
    }

    // ------------------------------------------------------------------ импорт

    pub fn downloads_dir() -> Option<PathBuf> {
        directories::UserDirs::new().and_then(|u| u.download_dir().map(|p| p.to_path_buf()))
    }

    /// Папка импорта: из настроек, иначе `<первая папка медиатеки>/Imported`.
    pub fn import_dir(&self) -> Option<PathBuf> {
        self.settings
            .library
            .import_dir
            .clone()
            .or_else(|| self.roots.first().map(|r| r.path.join("Imported")))
    }

    /// Скопировать скачанный файл в папку импорта (исходник не меняется), проверить декодером
    /// и пересканировать. Hi-Res отмечается только по результату проверки.
    pub fn import_file(&mut self, src: &Path) {
        let Some(dir) = self.import_dir() else {
            self.notify(self.t("import_no_dir"));
            return;
        };
        let report = match crate::library::verify::verify(src) {
            Ok(r) => r,
            Err(e) => {
                self.notify(format!("{}: {e:#}", self.t("import_failed")));
                return;
            }
        };
        let Some(name) = src.file_name() else { return };
        let dst = dir.join(name);
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| {
            if dst.exists() {
                Ok(())
            } else {
                std::fs::copy(src, &dst).map(|_| ())
            }
        }) {
            self.notify(format!("{}: {e}", self.t("import_failed")));
            return;
        }
        self.notify(format!(
            "{}: {} — {}",
            self.t("imported"),
            name.to_string_lossy(),
            report.summary()
        ));
        self.verified.insert(dst.clone(), report);
        self.rescan_import_dir();
    }

    /// Импорт всех аудиофайлов из папки загрузок, которых ещё нет в папке импорта.
    pub fn import_from_dir(&mut self, dir: &Path) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let target = self.import_dir();
        let mut n = 0;
        for e in rd.flatten() {
            let p = e.path();
            let ext = p
                .extension()
                .map(|x| x.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if !matches!(ext.as_str(), "flac" | "wav" | "aiff" | "aif" | "m4a" | "alac") {
                continue;
            }
            if let (Some(t), Some(name)) = (&target, p.file_name())
                && t.join(name).exists()
            {
                continue;
            }
            self.import_file(&p);
            n += 1;
        }
        if n == 0 {
            self.notify(self.t("import_nothing_new"));
        }
    }

    /// Повторно просканировать папку импорта (добавив её в медиатеку при необходимости).
    pub fn rescan_import_dir(&mut self) {
        let Some(dir) = self.import_dir() else {
            self.notify(self.t("import_no_dir"));
            return;
        };
        let _ = std::fs::create_dir_all(&dir);
        let root = self.roots.iter().find(|r| dir.starts_with(&r.path)).cloned();
        let root = match root {
            Some(r) => r,
            None => match self.lib.add_root(&dir) {
                Ok(r) => {
                    let _ = self.reload_library();
                    self.watch_roots();
                    r
                }
                Err(e) => {
                    self.notify(format!("{e:#}"));
                    return;
                }
            },
        };
        self.send_scan(vec![root]);
        self.notify(format!("{}: {}", self.t("rescan_started"), dir.display()));
    }

    // ------------------------------------------------------------------ обложки

    /// Трек, для которого показывается обложка: играющий, иначе выбранный в списке.
    pub fn cover_track(&mut self) -> Option<PathBuf> {
        if let Some(p) = &self.status.path {
            return Some(p.clone());
        }
        match self.selected_item().map(|i| i.kind) {
            Some(crate::app::ItemKind::Track(p)) => Some(p),
            _ => None,
        }
    }

    pub fn request_cover(&mut self, force: bool) {
        let Some(path) = self.cover_track() else {
            if self.cover_for.take().is_some() {
                self.cover = None;
                self.art.set_cover(None, 0);
            }
            return;
        };
        if !force && self.cover_for.as_ref() == Some(&path) {
            return;
        }
        let (artist, album) = self
            .track(&path)
            .map(|t| (t.group_artist().to_string(), t.album.clone()))
            .unwrap_or_default();
        self.cover_gen += 1;
        self.cover_for = Some(path.clone());
        self.covers.request(CoverJob {
            track: path,
            artist,
            album,
            generation: self.cover_gen,
            online: self.settings.network.enabled && self.settings.covers.online,
            contact: self.settings.network.contact.clone(),
        });
    }

    fn tick_covers(&mut self) {
        self.request_cover(false);
        while let Ok(r) = self.covers.results.try_recv() {
            // Ответ для другого трека (пользователь переключился) — игнорировать.
            if r.generation != self.cover_gen {
                continue;
            }
            if let Some(m) = &r.message {
                self.log.push_back(format!("{}: {m}", self.t("cover")));
            }
            self.art.set_cover(r.image.clone(), r.generation);
            self.cover = Some(r);
        }
    }

    pub fn cover_album_key(&self) -> Option<String> {
        let p = self.cover_for.as_ref()?;
        let t = self.track(p)?;
        Some(crate::cover::album_key(t.group_artist(), &t.album))
    }

    pub fn choose_cover_release(&mut self, mbid: String) {
        if let Some(k) = self.cover_album_key() {
            self.covers.send(CoverCommand::ChooseRelease { album_key: k, mbid });
            self.request_cover(true);
        }
    }

    pub fn choose_cover_file(&mut self, path: PathBuf) {
        if let Some(k) = self.cover_album_key() {
            self.covers.send(CoverCommand::ChooseFile { album_key: k, path });
            self.request_cover(true);
        }
    }

    pub fn choose_cover_placeholder(&mut self) {
        if let Some(k) = self.cover_album_key() {
            self.covers.send(CoverCommand::ChoosePlaceholder { album_key: k });
            self.request_cover(true);
        }
    }

    pub fn clear_cover_cache(&mut self) {
        self.covers.send(CoverCommand::ClearCache);
        self.notify(self.t("cover_cache_cleared"));
    }

    pub fn current_track(&self) -> Option<&Track> {
        self.status.path.as_ref().and_then(|p| self.track(p))
    }

    pub fn eq_disabled_reason(&self, band: usize) -> Option<String> {
        let fs = self.dsp_rate();
        if eq::band_active(band, fs) {
            None
        } else {
            Some(format!(
                "{} ({} {} Hz)",
                self.t("band_off_nyquist"),
                self.t("nyquist"),
                fs / 2
            ))
        }
    }
}

pub fn fmt_time(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "--:--".into();
    }
    let s = secs as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}
