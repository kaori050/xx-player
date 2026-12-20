//! Application state and logic (queue, navigation, engine commands).
//! Rendering lives in `ui::draw`; keyboard handling lives in `ui::keys`.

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
use crate::config::{LayoutStyle, LibraryFilter, OutputMode, Paths, ReplayGainMode, Settings, StartupMode};
use crate::cover::{CoverCommand, CoverJob, CoverResult, CoverService};
use crate::i18n::{Lang, tr};
use crate::library::scan::{ScanEvent, ScanJob, Scanner, TrackIndex};
use crate::library::{Library, Playlist, Root, Track, import, m3u};
use crate::search::local;
use crate::session::{Playback, Repeat, Store};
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
    Diagnostics,
    Lyrics,
    Visualizer,
    /// Add a music folder (on first launch or from Settings).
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
    Favorites,
    Recent,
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
    Sleep,
    AddRootPath,
    CreateFolder,
    NewPlaylist { add: Vec<PathBuf> },
    ExportM3u { id: i64 },
    ImportM3u,
    SavePreset,
    ImportAutoEq,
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
    pub pending: Option<u64>,
    pub submit: Option<bool>,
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
    pub tracks: Arc<[Track]>,
    pub by_path: HashMap<PathBuf, usize>,
    counts: (usize, usize, usize),
    pub playlists: Arc<[Playlist]>,
    pub roots: Vec<Root>,

    pub queue: Vec<PathBuf>,
    pub current: Option<usize>,
    planned_next: Option<usize>,
    pub shuffle: bool,
    pub repeat: Repeat,
    history: Vec<usize>,
    pub favorites: HashSet<PathBuf>,
    recent: Vec<PathBuf>,
    pub lyrics: crate::library::lyrics::Lyrics,
    lyrics_for: Option<PathBuf>,
    pub sleep_until: Option<Instant>,
    pub sleep_remaining: Option<u64>,

    pub engine: EngineHandle,
    pub shared: Arc<Shared>,
    pub status: Status,
    pub diagnostics: crate::ui::diagnostics::Diagnostics,
    pub scanner: Scanner,
    pub scan_progress: Option<String>,
    /// Number of requests the scanner has not yet acknowledged with `BatchFinished`.
    pub scan_jobs: usize,
    import_task: Option<import::Task>,
    pub import_progress: Option<String>,
    watcher: Option<RecommendedWatcher>,
    fs_rx: Receiver<notify::Result<notify::Event>>,
    rescan_due: Option<Instant>,
    dirty_roots: HashSet<i64>,

    pub covers: CoverService,
    pub cover: Option<CoverResult>,
    cover_for: Option<PathBuf>,
    cover_gen: u64,
    pub art: Art,
    pub cassette: crate::ui::cassette::Cassette,
    /// A full terminal clear is required to remove graphics after a screen or layout change.
    pub needs_clear: bool,
    pub keymap: crate::ui::hotkeys::Keymap,
    pub more_menu: Option<usize>,
    pub cover_picker: Option<usize>,
    pub hotkey_capture: Option<crate::ui::hotkeys::Action>,
    pub confirm_reset: bool,
    pub flac: Option<crate::ui::flac::FlacPanel>,
    /// Decoder-based file verification results (import).
    pub verified: HashMap<PathBuf, crate::library::verify::VerifyReport>,
    pub analyzer: Analyzer,
    pub visual_view: crate::ui::visualizer::View,
    pub spectrogram: crate::visual::TrackAnalysis<crate::visual::Spectrogram>,
    pub waveform: crate::visual::TrackAnalysis<crate::visual::TrackWaveform>,
    pub waveform_visible: bool,
    analysis: Option<HeapCons<f32>>,
    analysis_tmp: Vec<f32>,
    pub analysis_active: bool,
    last_visual: Instant,

    pub screen: Screen,
    pub mouse: crate::ui::mouse::Mouse,
    pub return_screen: Screen,
    pub levels: Vec<Level>,
    pub narrow_tab: NarrowTab,
    pub search: Option<Search>,
    search_index: local::Index,
    search_worker: local::Worker,
    pub prompt: Option<Prompt>,
    pub picker: Option<Picker>,
    pub browse: Option<BrowseState>,
    pub add_root_sel: usize,
    pub roots_sel: usize,
    pub settings_sel: usize,
    pub eq_sel: usize,
    pub eq_field: usize,
    pub devices: Vec<DeviceEntry>,
    pub device_sel: usize,
    pub output_picker: bool,
    system_output: Option<String>,
    last_output_check: Instant,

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
    session_store: Store,
    queue_dirty: bool,
    pub session_dirty: bool,
    last_position: f64,
    items_cache: [Option<(Nav, Arc<[Item]>)>; 2],
}

impl App {
    pub fn new(paths: Paths, start_mini: bool, start_demo: bool) -> Result<Self> {
        paths.ensure()?;
        let (mut settings, settings_err) = Settings::load(&paths.settings_file());
        let system_output = if settings.device.is_none() {
            output::default_output_id()
        } else {
            None
        };
        let endpoint = settings.device.clone().or_else(|| system_output.clone());
        if let Some(id) = &endpoint {
            settings.activate_output_profile(id, settings.device.is_none());
        }
        let lib = Library::open(&paths.library_db())?;
        let shared = Arc::new(Shared::default());
        let engine = EngineHandle::spawn(shared.clone(), endpoint.or_else(|| Some(output::NONE_ID.into())));
        if settings.prefer_exclusive() {
            engine.send(Command::SetExclusive(true));
        }
        #[cfg(windows)]
        if settings.bit_perfect {
            engine.send(Command::SetBitPerfect(true));
        }
        #[cfg(windows)]
        if settings.dsd_dop {
            engine.send(Command::SetDop(true));
        }
        let roots = lib.roots()?;
        let background_index = !roots.is_empty() && lib.large_index()?;
        let scanner = Scanner::spawn(paths.library_db(), background_index);
        let (fs_tx, fs_rx) = mpsc::channel();
        let watcher = notify::recommended_watcher(fs_tx).ok();
        let (session, session_store, queue_dirty) = Store::open(paths.session_file());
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
            favorites: lib.favorites()?,
            recent: lib.recent()?,
            playlists: lib.playlists()?.into(),
            lyrics: Default::default(),
            lyrics_for: None,
            sleep_until: None,
            sleep_remaining: None,
            lib,
            tracks: Arc::default(),
            by_path: HashMap::new(),
            counts: (0, 0, 0),
            roots,
            queue: session.queue,
            current: session.current,
            planned_next: None,
            shuffle: session.shuffle,
            repeat: session.repeat,
            history: Vec::new(),
            engine,
            shared,
            status: Status::default(),
            diagnostics: Default::default(),
            scanner,
            scan_progress: None,
            scan_jobs: 0,
            import_task: None,
            import_progress: None,
            watcher,
            fs_rx,
            rescan_due: None,
            dirty_roots: HashSet::new(),
            covers: CoverService::spawn(&data_dir, cache_limit),
            cover: None,
            cover_for: None,
            cover_gen: 0,
            art: Art::default(),
            cassette: crate::ui::cassette::Cassette::default(),
            needs_clear: false,
            keymap,
            more_menu: None,
            cover_picker: None,
            hotkey_capture: None,
            confirm_reset: false,
            flac: None,
            verified: HashMap::new(),
            analyzer: Analyzer::new(),
            visual_view: Default::default(),
            spectrogram: Default::default(),
            waveform: Default::default(),
            waveform_visible: false,
            analysis: None,
            analysis_tmp: vec![0.0; 1 << 15],
            analysis_active: false,
            last_visual: Instant::now(),
            screen: Screen::Main,
            mouse: Default::default(),
            return_screen: Screen::Main,
            levels: vec![Level { nav: Nav::Home, sel: 0 }],
            narrow_tab: NarrowTab::Library,
            search: None,
            search_index: Default::default(),
            search_worker: local::Worker::spawn(),
            prompt: None,
            picker: None,
            browse: None,
            add_root_sel: 0,
            roots_sel: 0,
            settings_sel: 0,
            eq_sel: 5,
            eq_field: 0,
            devices: Vec::new(),
            device_sel: 0,
            output_picker: false,
            system_output,
            last_output_check: Instant::now(),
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
            session_store,
            queue_dirty,
            session_dirty: false,
            last_position: 0.0,
            items_cache: Default::default(),
        };
        if app.settings.appearance.layout == LayoutStyle::AlbumBrowser {
            app.push_nav(Nav::Albums { artist: None });
        }
        if let Some(e) = settings_err {
            app.notify(format!("{}: {e}", app.t("settings_error")));
        }
        if !key_warnings.is_empty() {
            app.notify(format!("{}: {}", app.t("key_conflict"), key_warnings.join(", ")));
        }
        if !background_index && !app.roots.is_empty() {
            app.apply_index(TrackIndex::read(&app.lib)?);
        }
        app.apply_audio_settings();
        app.watch_roots();

        if app.roots.is_empty() {
            app.screen = Screen::AddRoot { first_run: true };
        } else {
            // Check for changes that occurred while the player was closed.
            let roots = app.roots.clone();
            app.send_scan(roots);
            if start_mini || app.settings.startup_mode == StartupMode::Mini {
                app.screen = Screen::Mini;
            }
        }
        // Restore the current track paused at its saved position.
        if let Some(i) = app.current
            && let Some(p) = app.queue.get(i).cloned()
        {
            if crate::library::cue::source(&p).exists() {
                app.engine.send(Command::Load {
                    path: p,
                    start_secs: session.position_secs,
                    paused: true,
                });
                app.plan_next();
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

    fn log_message(&mut self, message: String) {
        self.log.push_back(message);
        while self.log.len() > 200 {
            self.log.pop_front();
        }
    }

    pub fn notify(&mut self, msg: impl Into<String>) {
        let m = msg.into();
        self.log_message(m.clone());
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

    // ------------------------------------------------------------------ library

    fn apply_index(&mut self, index: TrackIndex) {
        // The user may have removed the folder while the scanner was building the index.
        if index.roots.iter().any(|r| !self.roots.contains(r)) {
            return;
        }
        self.tracks = index.tracks;
        self.search_index = index.search;
        self.mouse.cancel();
        self.by_path = index.by_path;
        self.counts = index.counts;
        self.bump();
        self.update_search();
        self.lyrics_for = None;
        let path = self.current.and_then(|i| self.queue.get(i)).cloned();
        self.update_gain_for(path.as_deref());
        self.request_cover(true);
    }

    fn refresh_playlists(&mut self) {
        match self.lib.playlists() {
            Ok(playlists) => {
                self.playlists = playlists.into();
                self.bump();
            }
            Err(e) => self.notify(e.to_string()),
        }
    }

    pub fn bump(&mut self) {
        self.items_cache = Default::default();
    }

    fn invalidate_items(&mut self, matches: impl Fn(&Nav) -> bool) {
        for entry in &mut self.items_cache {
            if entry.as_ref().is_some_and(|(nav, _)| matches(nav)) {
                *entry = None;
            }
        }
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
                if !self.roots.contains(&root) {
                    self.roots.push(root);
                    self.roots.sort_by(|a, b| a.path.cmp(&b.path));
                    self.bump();
                }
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
                self.roots.remove(idx);
                match TrackIndex::read(&self.lib) {
                    Ok(index) => self.apply_index(index),
                    Err(e) => self.notify(e.to_string()),
                }
                self.roots_sel = self.roots_sel.min(self.roots.len().saturating_sub(1));
            }
            Err(e) => self.notify(format!("{e:#}")),
        }
    }

    pub fn send_scan(&mut self, roots: Vec<Root>) -> bool {
        if self.scanner.tx.send(ScanJob::Roots(roots)).is_ok() {
            self.scan_jobs += 1;
            true
        } else {
            false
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

    // ------------------------------------------------------------------ navigation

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

    pub fn items(&mut self) -> Arc<[Item]> {
        let nav = self.level().nav.clone();
        self.items_for(&nav)
    }

    pub fn items_for(&mut self, nav: &Nav) -> Arc<[Item]> {
        if let Some(i) = self
            .items_cache
            .iter()
            .position(|entry| entry.as_ref().is_some_and(|(n, _)| n == nav))
        {
            self.items_cache.swap(0, i);
            let (_, items) = self.items_cache[0].as_ref().unwrap();
            return items.clone();
        }
        let items: Arc<[Item]> = self.build_items(nav).into();
        self.items_cache[1] = self.items_cache[0].take();
        self.items_cache[0] = Some((nav.clone(), items.clone()));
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
                let (n, artists, albums) = if self.settings.filter == LibraryFilter::All {
                    self.counts
                } else {
                    TrackIndex::counts(self.filtered())
                };
                vec![
                    Item {
                        label: self.t("artists").into(),
                        detail: artists.to_string(),
                        kind: ItemKind::Open(Nav::Artists),
                    },
                    Item {
                        label: self.t("albums").into(),
                        detail: albums.to_string(),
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
                    Item {
                        label: format!("★ {}", self.t("favorites")),
                        detail: self
                            .favorites
                            .iter()
                            .filter(|p| self.track(p).is_some())
                            .count()
                            .to_string(),
                        kind: ItemKind::Open(Nav::Favorites),
                    },
                    Item {
                        label: self.t("recent").into(),
                        detail: self
                            .recent
                            .iter()
                            .filter(|p| self.track(p).is_some())
                            .count()
                            .to_string(),
                        kind: ItemKind::Open(Nav::Recent),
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
            Nav::Favorites => self
                .tracks
                .iter()
                .filter(|t| self.favorites.contains(&t.path))
                .map(|t| self.track_item(t, format!("{} — {}", t.title, self.artist_of(t))))
                .collect(),
            Nav::Recent => self
                .recent
                .iter()
                .filter_map(|p| self.track(p))
                .map(|t| self.track_item(t, format!("{} — {}", t.title, self.artist_of(t))))
                .collect(),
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
                    let (label, detail) = match self.track(p) {
                        Some(t) => (format!("{} — {}", t.title, self.artist_of(t)), fmt_time(t.duration)),
                        None => (
                            p.file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default(),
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
            Nav::Favorites => self.t("favorites").into(),
            Nav::Recent => self.t("recent").into(),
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

    /// Tracks represented by the item (an entire group or a single track).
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
                // Use the current list as the queue, starting with the selected track.
                let items = self.items();
                let list: Vec<PathBuf> = items
                    .iter()
                    .filter_map(|it| match &it.kind {
                        ItemKind::Track(p) | ItemKind::PlaylistEntry { path: p, .. } => Some(p.clone()),
                        _ => None,
                    })
                    .collect();
                let idx = list.iter().position(|x| *x == p).unwrap_or(0);
                self.play_queue(if list.is_empty() { vec![p] } else { list }, idx);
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

    // ------------------------------------------------------------------ search

    pub fn open_search(&mut self) {
        self.search = Some(Search {
            input: TextInput::default(),
            hits: Vec::new(),
            sel: 0,
            pending: None,
            submit: None,
        });
    }

    pub fn close_search(&mut self) {
        self.search = None;
        self.search_worker.cancel();
    }

    pub fn update_search(&mut self) {
        let Some(s) = &self.search else { return };
        let text = s.input.text.trim().to_lowercase();
        let pending = if text.is_empty() {
            self.search_worker.cancel();
            None
        } else {
            self.search_worker.submit(local::Query {
                text,
                tracks: self.tracks.clone(),
                index: self.search_index.clone(),
                playlists: self.playlists.clone(),
                filter: self.settings.filter,
                unknown_artist: self.t("unknown_artist"),
                unknown_album: self.t("unknown_album"),
            })
        };
        let s = self.search.as_mut().unwrap();
        s.pending = pending;
        s.hits.clear();
        if pending.is_none() {
            s.sel = 0;
        }
    }

    fn tick_search(&mut self) -> bool {
        let mut changed = false;
        while let Ok((id, hits)) = self.search_worker.results.try_recv() {
            if let Some(s) = self.search.as_mut().filter(|s| s.pending == Some(id)) {
                s.pending = None;
                s.hits = hits;
                s.sel = s.sel.min(s.hits.len().saturating_sub(1));
                changed = true;
                if let Some(add_only) = s.submit.take() {
                    self.activate_search_hit(add_only);
                }
            }
        }
        changed
    }

    pub fn activate_search_hit(&mut self, add_only: bool) {
        let Some(s) = self.search.as_mut() else { return };
        if s.pending.is_some() {
            s.submit = Some(add_only);
            return;
        }
        let hit = s.hits.get(s.sel).cloned();
        if add_only {
            if let Some(SearchHit {
                kind: ItemKind::Track(path),
                ..
            }) = hit
            {
                self.enqueue(vec![path]);
            }
            return;
        }
        self.close_search();
        let Some(hit) = hit else { return };
        match hit.kind {
            ItemKind::Track(p) => {
                self.play_queue(vec![p], 0);
            }
            ItemKind::Open(nav) => {
                self.screen = Screen::Main;
                self.levels.truncate(1);
                self.push_nav(nav);
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------ queue and transport

    fn queue_changed(&mut self) {
        self.queue_dirty = true;
        self.session_dirty = true;
        self.invalidate_items(|nav| matches!(nav, Nav::Home | Nav::Queue));
    }

    pub fn play_queue(&mut self, queue: Vec<PathBuf>, index: usize) {
        if self.queue != queue {
            self.queue = queue;
            self.queue_changed();
        }
        self.current = None;
        self.history.clear();
        self.play_index(index);
    }

    pub fn clear_queue(&mut self) {
        self.queue.clear();
        self.current = None;
        self.history.clear();
        self.queue_changed();
        self.plan_next();
        self.engine.send(Command::Stop);
    }

    pub fn enqueue(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let n = paths.len();
        self.queue.extend(paths);
        self.plan_next();
        self.queue_changed();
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
        self.plan_next();
        self.save_session_at(0.0);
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

    /// In shuffle mode, choose the next index once, before decoding begins.
    pub fn plan_next(&mut self) {
        self.planned_next = self.current.and_then(|_| self.next_index(true));
        self.send_plan();
    }

    fn send_plan(&self) {
        self.update_next_gain();
        let next = self.planned_next.and_then(|i| self.queue.get(i)).cloned();
        self.engine.send(Command::Prepare(next));
    }

    pub fn next(&mut self) {
        let planned = self.planned_next.filter(|_| self.repeat != Repeat::One);
        match planned.or_else(|| self.next_index(false)) {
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

    fn on_advanced(&mut self, from: PathBuf, path: PathBuf) {
        let Some(current) = self.current else { return };
        if self.queue.get(current) != Some(&from) {
            return;
        }
        let Some(index) = self.planned_next.filter(|&i| self.queue.get(i) == Some(&path)) else {
            // The queue changed while the audio device was switching.
            self.on_track_ended(from);
            return;
        };
        if current != index {
            self.history.push(current);
        }
        self.current = Some(index);
        self.status = self.engine.status();
        self.update_gain_for(Some(&path));
        self.plan_next();
        self.save_session();
    }

    fn on_track_ended(&mut self, path: PathBuf) {
        let cur_path = self.current.and_then(|c| self.queue.get(c)).cloned();
        if cur_path.as_ref() != Some(&path) {
            return;
        }
        match self.planned_next.or_else(|| self.next_index(true)) {
            Some(i) => self.play_index(i),
            None => {
                self.engine.send(Command::Stop);
                self.notify(self.t("queue_end"));
            }
        }
    }

    pub fn move_queue_entry(&mut self, from: usize, to: usize) {
        if from == to || from.max(to) >= self.queue.len() {
            return;
        }
        if from < to {
            self.queue[from..=to].rotate_left(1);
        } else {
            self.queue[to..=from].rotate_right(1);
        }
        // Remap occurrences by index so duplicate paths keep their identity.
        let remap = |index: usize| match index {
            i if i == from => to,
            i if from < i && i <= to => i - 1,
            i if to <= i && i < from => i + 1,
            i => i,
        };
        self.current = self.current.map(remap);
        for index in &mut self.history {
            *index = remap(*index);
        }
        if self.shuffle {
            self.planned_next = self.planned_next.map(remap);
            self.send_plan();
        } else {
            self.plan_next();
        }
        if let Some(level) = self.levels.last_mut().filter(|level| level.nav == Nav::Queue) {
            level.sel = to;
        }
        self.queue_changed();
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
        self.plan_next();
        self.queue_changed();
    }

    pub fn toggle_favorite(&mut self) {
        let selected = if self.screen == Screen::Main && self.narrow_tab != NarrowTab::Info {
            match self.selected_item().map(|it| it.kind) {
                Some(ItemKind::Track(p) | ItemKind::PlaylistEntry { path: p, .. }) => Some(p),
                Some(ItemKind::QueueEntry(i)) => self.queue.get(i).cloned(),
                _ => None,
            }
        } else {
            None
        };
        let Some(path) = selected.or_else(|| self.status.path.clone()) else {
            self.notify(self.t("nothing_playing"));
            return;
        };
        let add = !self.favorites.contains(&path);
        if let Err(e) = self.lib.set_favorite(&path, add) {
            self.notify(e.to_string());
            return;
        }
        if add {
            self.favorites.insert(path);
        } else {
            self.favorites.remove(&path);
        }
        self.invalidate_items(|nav| matches!(nav, Nav::Home | Nav::Favorites));
        if self.level().nav == Nav::Favorites {
            self.move_sel(0);
        }
        self.notify(self.t(if add { "favorite_added" } else { "favorite_removed" }));
    }

    pub fn open_lyrics(&mut self) {
        self.lyrics_for = None;
        self.lyrics = Default::default();
        self.open_screen(Screen::Lyrics);
        self.refresh_lyrics();
    }

    fn refresh_lyrics(&mut self) {
        let shown = self.screen == Screen::Lyrics
            || (self.screen == Screen::Main
                && self.settings.appearance.layout == crate::config::LayoutStyle::LyricsFocus);
        if !shown || self.lyrics_for == self.status.path {
            return;
        }
        self.lyrics_for.clone_from(&self.status.path);
        self.lyrics = self
            .status
            .path
            .as_deref()
            .map(|path| crate::library::lyrics::Lyrics::load(path, self.track(path).map_or(0, |t| t.track_no)))
            .unwrap_or_default();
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

    pub fn change_volume(&mut self, points: i32) {
        self.set_volume(self.settings.volume + points as f32 / 100.0);
    }

    pub fn set_volume(&mut self, volume: f32) {
        if self.volume_locked() {
            self.notify(self.t("bit_perfect_volume"));
            return;
        }
        self.settings.volume = (volume * 100.0).round().clamp(0.0, 100.0) / 100.0;
        self.shared.volume.store(self.settings.volume);
        if self.settings.output_mode == OutputMode::Direct {
            self.notify(self.t("direct_volume_note"));
        }
    }

    pub fn volume_locked(&self) -> bool {
        self.settings.bit_perfect || self.dop_active()
    }

    pub fn dop_active(&self) -> bool {
        self.settings.dsd_dop && self.status.source.as_ref().is_some_and(|s| s.dsd_rate.is_some())
    }

    // ------------------------------------------------------------------ audio and DSP

    pub fn apply_audio_settings(&mut self) {
        let s = &self.settings;
        self.shared.volume.store(s.volume);
        self.shared
            .direct
            .store(s.output_mode == OutputMode::Direct, Ordering::Relaxed);
        self.shared.limiter.store(s.limiter, Ordering::Relaxed);
        self.shared
            .crossfeed
            .store([0.0, 0.12, 0.21, 0.32][s.crossfeed.min(3) as usize]);
        self.publish_eq();
        let p = self.current.and_then(|c| self.queue.get(c)).cloned();
        self.update_gain_for(p.as_deref());
    }

    pub fn dsp_rate(&self) -> u32 {
        match self.shared.out_rate.load(Ordering::Relaxed) {
            0 => 48_000,
            r => r,
        }
    }

    fn replay_gain(&self, path: Option<&Path>) -> f32 {
        match (self.settings.replaygain, path.and_then(|p| self.track(p))) {
            (ReplayGainMode::Off, _) | (_, None) => 0.0,
            (mode, Some(t)) => {
                let (g, peak) = match mode {
                    ReplayGainMode::Album => (t.rg_album_db.or(t.rg_track_db), t.rg_album_peak.or(t.rg_track_peak)),
                    _ => (t.rg_track_db.or(t.rg_album_db), t.rg_track_peak.or(t.rg_album_peak)),
                };
                let g = g.unwrap_or(0.0);
                // Prevent clipping using the peak value from the tags.
                match peak {
                    Some(pk) if pk > 0.0 => g.min(-20.0 * pk.log10()),
                    _ => g,
                }
            }
        }
    }

    fn update_next_gain(&self) {
        let next = self.planned_next.and_then(|i| self.queue.get(i)).map(PathBuf::as_path);
        self.shared
            .next_gain_db
            .store(self.total_gain_db - self.rg_applied_db + self.replay_gain(next));
    }

    /// ReplayGain + manual preamp + automatic preamp → `pre_gain_db`.
    pub fn update_gain_for(&mut self, path: Option<&Path>) {
        let rg = self.replay_gain(path);
        let eqs = &self.settings.eq;
        let auto = if eqs.enabled && eqs.auto_preamp {
            if eqs.parametric {
                eq::parametric_preamp_db(&eqs.filters, self.dsp_rate())
            } else {
                eq::auto_preamp_db(&eqs.gains_db, self.dsp_rate())
            }
        } else {
            0.0
        };
        let manual = if !eqs.enabled {
            0.0
        } else if eqs.parametric {
            eqs.parametric_preamp
        } else {
            eqs.preamp_db
        };
        let auto = if eqs.parametric && eqs.auto_preamp {
            (auto - manual).min(0.0)
        } else {
            auto
        };
        self.rg_applied_db = rg;
        self.auto_preamp_db = auto;
        self.total_gain_db = rg + manual + auto;
        self.shared.pre_gain_db.store(self.total_gain_db);
        self.update_next_gain();
    }

    pub fn eq_changed(&mut self) {
        self.publish_eq();
        let p = self.current.and_then(|c| self.queue.get(c)).cloned();
        self.update_gain_for(p.as_deref());
    }

    fn publish_eq(&self) {
        let settings = &self.settings.eq;
        let filters = if settings.parametric {
            settings.filters
        } else {
            eq::graphic_filters(&settings.gains_db)
        };
        self.shared.eq.set_filters(settings.enabled, &filters);
    }

    pub fn load_autoeq(&mut self, name: &str, text: &str) -> anyhow::Result<()> {
        let (filters, preamp) = crate::audio::autoeq::parse(text)?;
        let settings = &mut self.settings.eq;
        settings.enabled = true;
        settings.parametric = true;
        settings.filters = filters;
        settings.parametric_preamp = preamp;
        settings.headphone_profile = Some(name.to_string());
        self.eq_changed();
        self.save_settings();
        Ok(())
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

    pub fn open_output_picker(&mut self) {
        self.refresh_devices();
        self.output_picker = true;
        self.needs_clear = true;
    }

    pub fn close_output_picker(&mut self) {
        self.output_picker = false;
        self.needs_clear = true;
        self.mouse.clear();
    }

    pub fn choose_output(&mut self, idx: usize) {
        if idx > 0
            && !self
                .devices
                .get(idx - 1)
                .is_some_and(|device| output::output_is_available(&device.id))
        {
            self.refresh_devices();
            return;
        }
        self.select_device(idx);
        self.close_output_picker();
    }

    pub fn select_device(&mut self, idx: usize) {
        let dev = if idx == 0 {
            None
        } else {
            let Some(device) = self.devices.get(idx - 1) else {
                return;
            };
            Some(device.id.clone())
        };
        if dev.is_none() {
            self.system_output = output::default_output_id();
            self.last_output_check = Instant::now();
        }
        let endpoint = dev.as_ref().or(self.system_output.as_ref());
        if let Some(id) = endpoint {
            self.settings.activate_output_profile(id, dev.is_none());
        }
        self.settings.device = dev;
        self.device_sel = idx;
        self.apply_selected_output(false);
        self.save_settings();
    }

    fn apply_selected_output(&mut self, pause_on_loss: bool) {
        let device = self.settings.device.clone().or_else(|| self.system_output.clone());
        let pause_on_loss = pause_on_loss || device.is_none();
        let revision = self
            .shared
            .output_revision
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        self.apply_audio_settings();
        self.engine.send(Command::SetDevice {
            device: device.or_else(|| Some(output::NONE_ID.into())),
            revision,
            pause_on_loss,
        });
    }

    fn poll_system_output(&mut self) -> bool {
        if self.settings.device.is_some() || self.last_output_check.elapsed() < Duration::from_millis(750) {
            return false;
        }
        self.last_output_check = Instant::now();
        if output::backend_for(None) != output::Backend::Cpal {
            return false;
        }
        let endpoint = output::default_output_id();
        if endpoint == self.system_output {
            return false;
        }
        let previous_available = self.system_output.as_deref().is_none_or(output::output_is_available);
        self.follow_system_output(endpoint, previous_available);
        true
    }

    pub(crate) fn follow_system_output(&mut self, endpoint: Option<String>, previous_available: bool) {
        if self.settings.device.is_some() || endpoint == self.system_output {
            return;
        }
        let pause_on_loss = !previous_available;
        if let Some(id) = &endpoint {
            self.settings.activate_output_profile(id, true);
        }
        self.system_output = endpoint;
        self.last_output_check = Instant::now();
        self.apply_selected_output(pause_on_loss);
        self.save_settings();
    }

    // ------------------------------------------------------------------ screens

    pub fn enter_demo(&mut self) {
        if self.screen != Screen::Demo {
            self.return_screen = self.screen.clone();
        }
        self.demo_t0 = Instant::now();
        self.screen = Screen::Demo;
    }

    pub fn leave_overlay_screen(&mut self) {
        if self.screen == Screen::Visualizer {
            self.spectrogram = Default::default();
        }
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
        if s == Screen::Diagnostics {
            self.diagnostics.open();
        }
        self.screen = s;
    }

    pub fn open_prompt(&mut self, kind: PromptKind, initial: &str) {
        let title = match &kind {
            PromptKind::Sleep => self.t("sleep_prompt"),
            PromptKind::AddRootPath => self.t("prompt_root_path"),
            PromptKind::CreateFolder => self.t("prompt_create_folder"),
            PromptKind::NewPlaylist { .. } => self.t("prompt_playlist_name"),
            PromptKind::ExportM3u { .. } => self.t("prompt_export_path"),
            PromptKind::ImportM3u => self.t("prompt_import_path"),
            PromptKind::SavePreset => self.t("prompt_preset_name"),
            PromptKind::ImportAutoEq => self.t("eq_import"),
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
            PromptKind::Sleep => match text.trim().parse::<u64>() {
                Ok(0) => {
                    self.sleep_until = None;
                    self.sleep_remaining = None;
                    self.notify(self.t("sleep_cancelled"));
                }
                Ok(minutes @ 1..=1440) => {
                    self.sleep_until = Some(Instant::now() + Duration::from_secs(minutes * 60));
                    self.sleep_remaining = Some(minutes * 60);
                    self.notify(format!("{} · {}", self.t("sleep"), fmt_time((minutes * 60) as f64)));
                }
                _ => self.notify(self.t("sleep_prompt")),
            },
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
                    self.refresh_playlists();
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
                let Some(target) = self.import_dir() else {
                    self.notify(self.t("import_no_dir"));
                    return;
                };
                self.start_import(import::Job::Audio {
                    source: PathBuf::from(expand_tilde(text.trim())),
                    target,
                });
            }
            PromptKind::Contact => {
                // Contact information goes only into the User-Agent; control characters are discarded.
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
            PromptKind::ImportM3u => self.start_import(import::Job::Playlist {
                path: PathBuf::from(expand_tilde(&text)),
                db: self.paths.library_db(),
            }),
            PromptKind::SavePreset => self.save_user_preset(&text),
            PromptKind::ImportAutoEq => {
                let path = PathBuf::from(expand_tilde(text.trim()));
                let name = path.file_stem().unwrap_or_default().to_string_lossy();
                let result = (|| {
                    let bytes = crate::file_io::read_limited(&path, 64 * 1024)?;
                    self.load_autoeq(&name, std::str::from_utf8(&bytes)?)
                })();
                if let Err(err) = result {
                    self.notify(format!("AutoEQ: {err}"));
                }
            }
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
            self.refresh_playlists();
        }
    }

    // ------------------------------------------------------------------ persistence

    pub fn save_settings(&mut self) {
        if let Err(e) = self.settings.save(&self.paths.settings_file()) {
            self.notify(format!("settings: {e:#}"));
        }
    }

    pub fn save_session(&mut self) {
        let current = self.current.and_then(|index| self.queue.get(index));
        let position = if self.status.state != PlayState::Stopped && self.status.path.as_ref() == current {
            self.engine.position()
        } else {
            0.0
        };
        self.save_session_at(position);
    }

    fn save_session_at(&mut self, position_secs: f64) {
        self.last_session_save = Instant::now();
        let queue = self.queue_dirty.then(|| self.queue.clone());
        let saved = self.session_store.save(
            queue,
            Playback {
                current: self.current,
                position_secs,
                shuffle: self.shuffle,
                repeat: self.repeat,
            },
        );
        self.queue_dirty &= !saved;
        self.session_dirty = !saved;
    }

    pub fn shutdown(&mut self) {
        self.engine.send(Command::Pause);
        self.finish_import();
        self.save_session();
        self.session_store.finish();
        self.save_settings();
    }

    // ------------------------------------------------------------------ periodic tasks

    /// Process background events. Returns true when the screen needs refreshing.
    pub fn tick(&mut self) -> bool {
        let status = self.engine.status();
        let mut changed = self.status != status;
        let spectrogram =
            self.screen == Screen::Visualizer && self.visual_view == crate::ui::visualizer::View::Spectrogram;
        let waveform = self.screen == Screen::Main
            && self.waveform_visible
            && self.settings.appearance.layout == LayoutStyle::WaveformDeck;
        changed |= self
            .spectrogram
            .update(status.path.as_deref().filter(|_| spectrogram), || {
                crate::visual::analyze_track
            });
        let data_dir = &self.paths.data_dir;
        changed |= self.waveform.update(status.path.as_deref().filter(|_| waveform), || {
            let cache = data_dir.join("waveforms.bin");
            move |path: &Path, cancel: &std::sync::atomic::AtomicBool| {
                crate::visual::waveform_cache::analyze(&cache, path, cancel)
            }
        });
        changed |= self.diagnostics.tick(self.screen == Screen::Diagnostics);
        self.status = status;
        let position = self.engine.position();
        if self.last_position != position {
            if self.screen == Screen::Lyrics {
                changed |= self.last_position.floor() != position.floor()
                    || self.lyrics.active(self.last_position) != self.lyrics.active(position);
            }
            self.last_position = position;
            self.session_dirty = true;
            changed |= self.status.state != PlayState::Playing;
        }
        if !self.messages.is_empty() && self.current_message().is_none() {
            self.messages.clear();
            changed = true;
        }

        let mut output_lost = false;
        while let Ok(ev) = self.engine.events.try_recv() {
            changed = true;
            match ev {
                EngineEvent::Started(p) => {
                    self.analyzer.clear();
                    if self.current.and_then(|i| self.queue.get(i)) == Some(&p) {
                        self.update_gain_for(Some(&p));
                        self.send_plan();
                    }
                }
                EngineEvent::Advanced { from, path } => self.on_advanced(from, path),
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
                    // The DSP sample rate may have changed; recalculate automatic preamp gain.
                    let p = self.current.and_then(|c| self.queue.get(c)).cloned();
                    self.update_gain_for(p.as_deref());
                }
                EngineEvent::PlaybackBuffer(buffer) => self.diagnostics.buffer = buffer,
                EngineEvent::OutputLost { path, position } => {
                    output_lost = true;
                    if self.current.and_then(|index| self.queue.get(index)) == Some(&path) {
                        self.save_session_at(position);
                        self.notify(self.t("output_disconnected"));
                    }
                }
                #[cfg(windows)]
                EngineEvent::Notice(m) => self.notify(m),
            }
        }
        let output_changed = self.poll_system_output();
        changed |= output_changed;
        if self.output_picker && (output_changed || output_lost) {
            self.refresh_devices();
        }

        self.refresh_lyrics();
        if self.status.state == PlayState::Playing
            && self.recent.first() != self.status.path.as_ref()
            && let Some(path) = self.status.path.clone()
            && self.engine.position() > 0.0
        {
            self.recent.retain(|p| p != &path);
            self.recent.insert(0, path.clone());
            self.recent.truncate(200);
            if let Err(e) = self.lib.record_play(&path) {
                self.notify(e.to_string());
            }
            self.invalidate_items(|nav| matches!(nav, Nav::Home | Nav::Recent));
            changed = true;
        }
        if let Some(until) = self.sleep_until {
            let secs = until.saturating_duration_since(Instant::now()).as_secs_f64().ceil() as u64;
            changed |= self.sleep_remaining != Some(secs);
            self.sleep_remaining = (secs > 0).then_some(secs);
            if secs == 0 {
                self.sleep_until = None;
                self.engine.send(Command::Pause);
                self.notify(self.t("sleep_done"));
            }
        }

        while let Ok(ev) = self.scanner.events.try_recv() {
            changed = true;
            match ev {
                ScanEvent::Index(index) => self.apply_index(index),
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
                ScanEvent::Error(e) => {
                    if self.import_task.is_none() {
                        self.import_progress = None;
                    }
                    self.notify(e);
                }
                ScanEvent::BatchFinished(count) => {
                    self.scan_progress = None;
                    self.scan_jobs = self.scan_jobs.saturating_sub(count);
                    // The import summary remains visible after the indexing notification.
                    if self.scan_jobs == 0
                        && self.import_task.is_none()
                        && let Some(message) = self.import_progress.take()
                    {
                        self.notify(message);
                    }
                }
            }
        }

        // File changes trigger a deferred incremental rescan.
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
        changed |= self.tick_import();
        if self.import_task.is_none() && self.rescan_due.is_some_and(|t| Instant::now() >= t) {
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
                changed = true;
            }
        }

        // PCM copy for the analyzer.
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
        // The spectrum must decay even when the visualizer is hidden.
        if self.status.state != PlayState::Playing && self.analyzer.peaks().iter().any(|&p| p > 0.0) {
            self.update_visual();
        }

        // Meters and clipping indicator.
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
            changed = true;
        } else if self.clip_until.is_some_and(|t| Instant::now() >= t) {
            self.clip_until = None;
            changed = true;
        }

        changed |= self.tick_covers();
        changed |= self.tick_search();
        changed |= self.tick_flac();
        changed |= self.art.poll_vinyl();

        while let Ok(error) = self.session_store.errors.try_recv() {
            self.session_dirty = true;
            self.log_message(format!("session: {error}"));
        }
        if self.session_dirty && self.last_session_save.elapsed() > Duration::from_secs(15) {
            self.save_session();
        }
        changed
    }

    pub fn effective_fps(&self) -> u32 {
        let visual = &self.settings.visual;
        if visual.fps != 0 {
            return visual.fps.clamp(5, 60);
        }
        if self.screen == Screen::Main && self.settings.appearance.layout == LayoutStyle::Cassette {
            return 30;
        }
        if !visual.reduce_motion
            && (self.screen == Screen::Demo
                || (self.status.state == PlayState::Playing
                    && matches!(
                        self.screen,
                        Screen::Main | Screen::Mini | Screen::Eq | Screen::Visualizer
                    )
                    && self.search.is_none()
                    && self.prompt.is_none()
                    && self.flac.is_none()
                    && self.more_menu.is_none()
                    && self.picker.is_none()
                    && self.cover_picker.is_none()))
        {
            60
        } else {
            30
        }
    }

    /// Update visualizer bars no more often than the configured frame rate.
    pub fn visual_due(&mut self) -> Option<f32> {
        let fps = self.effective_fps();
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
        self.needs_clear = true;
        self.bump();
        self.update_search();
    }

    // ------------------------------------------------------------------ appearance, keys, reset

    pub fn cycle_layout(&mut self) {
        self.set_layout(self.settings.appearance.layout.next());
        self.save_settings();
    }

    pub fn set_layout(&mut self, layout: LayoutStyle) {
        self.settings.appearance.layout = layout;
        self.cassette.invalidate();
        self.needs_clear = true;
        if layout == LayoutStyle::AlbumBrowser
            && !matches!(self.level().nav, Nav::Albums { .. } | Nav::AlbumTracks { .. })
        {
            self.push_nav(Nav::Albums { artist: None });
            self.narrow_tab = NarrowTab::Library;
        }
    }

    pub fn next_queued_title(&self) -> Option<String> {
        let path = self.queue.get(self.planned_next?)?;
        Some(self.track(path).map_or_else(
            || path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            |track| track.title.clone(),
        ))
    }

    pub fn seek_duration(&self) -> Option<f64> {
        self.status.duration.filter(|d| d.is_finite() && *d > 0.0).or_else(|| {
            self.waveform
                .result_for(self.status.path.as_deref())?
                .as_ref()
                .ok()
                .map(|wave| wave.duration)
        })
    }

    pub fn save_keymap(&mut self) {
        self.settings.hotkeys = self.keymap.to_settings();
        self.save_settings();
    }

    /// Reset all settings while preserving the library, playlists, and folders.
    pub fn reset_settings(&mut self) {
        if self.settings.prefer_exclusive() {
            self.engine.send(Command::SetExclusive(false));
        }
        #[cfg(windows)]
        if self.settings.bit_perfect {
            self.engine.send(Command::SetBitPerfect(false));
        }
        #[cfg(windows)]
        if self.settings.dsd_dop {
            self.engine.send(Command::SetDop(false));
        }
        let lang = self.settings.language;
        self.settings = Settings::default();
        self.settings.language = lang;
        self.device_sel = 0;
        self.system_output = output::default_output_id();
        if let Some(id) = &self.system_output {
            self.settings.activate_output_profile(id, true);
        }
        self.last_output_check = Instant::now();
        self.keymap = crate::ui::hotkeys::Keymap::from_settings(&self.settings.hotkeys).0;
        self.apply_selected_output(false);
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

    // ------------------------------------------------------------------ import

    pub fn downloads_dir() -> Option<PathBuf> {
        directories::UserDirs::new().and_then(|u| u.download_dir().map(|p| p.to_path_buf()))
    }

    /// Import folder: use the setting, otherwise `<first library folder>/Imported`.
    pub fn import_dir(&self) -> Option<PathBuf> {
        self.settings
            .library
            .import_dir
            .clone()
            .or_else(|| self.roots.first().map(|r| r.path.join("Imported")))
    }

    fn start_import(&mut self, job: import::Job) {
        if self.import_progress.is_some() {
            self.notify(self.t("import_busy"));
            return;
        }
        match import::Task::start(job) {
            Ok(task) => {
                self.messages.clear();
                self.import_task = Some(task);
                self.import_progress = Some(self.t("importing").into());
            }
            Err(e) => self.notify(format!("{}: {e}", self.t("import_failed"))),
        }
    }

    fn tick_import(&mut self) -> bool {
        let Some(task) = &self.import_task else { return false };
        if task.is_finished() {
            self.finish_import();
            return true;
        }
        if let Some((index, total)) = task.progress.try_iter().last() {
            self.import_progress = Some(format!("{} {index}/{total}", self.t("importing")));
            return true;
        }
        false
    }

    fn finish_import(&mut self) {
        let Some(task) = self.import_task.take() else { return };
        self.import_progress = None;
        if let Err(e) = task.finish().and_then(|result| self.apply_import(result)) {
            self.notify(format!("{}: {e:#}", self.t("import_failed")));
        }
    }

    fn apply_import(&mut self, result: import::Outcome) -> Result<()> {
        match result {
            import::Outcome::Audio { dir, imported, errors } => {
                let count = imported.len();
                let message = match (imported.as_slice(), errors.as_slice()) {
                    ([], []) => self.t("import_nothing_new").into(),
                    ([], [error]) => format!("{}: {error}", self.t("import_failed")),
                    ([(path, report)], []) => {
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        format!(
                            "{}: {name} — {}",
                            self.t("imported"),
                            report.summary(self.settings.language)
                        )
                    }
                    (_, []) => format!("{}: {count}", self.t("imported")),
                    (_, errors) => {
                        for error in errors {
                            self.log_message(format!("{}: {error}", self.t("import_failed")));
                        }
                        format!(
                            "{}: {count} · {}: {}",
                            self.t("imported"),
                            self.t("import_errors"),
                            errors.len()
                        )
                    }
                };
                if count > 0 {
                    self.verified.extend(imported);
                    self.scan_import_dir(&dir)?;
                    self.import_progress = Some(message);
                } else {
                    self.notify(message);
                }
            }
            import::Outcome::Playlist { name, count, missing } => {
                self.playlists = self.lib.playlists()?.into();
                self.bump();
                self.update_search();
                let message = format!(
                    "{}: {name} ({count}, {} {})",
                    self.t("imported"),
                    self.t("missing"),
                    missing.len()
                );
                for path in missing {
                    self.log_message(format!("M3U: {} {path}", self.t("missing")));
                }
                self.notify(message);
            }
        }
        Ok(())
    }

    fn scan_import_dir(&mut self, dir: &Path) -> Result<()> {
        let root = match self.roots.iter().find(|r| dir.starts_with(&r.path)) {
            Some(root) => root.clone(),
            None => {
                let root = self.lib.add_root(dir)?;
                self.roots = self.lib.roots()?;
                self.watch_roots();
                root
            }
        };
        // A single scan of the entire batch covers the watcher events generated by copying.
        self.dirty_roots.remove(&root.id);
        anyhow::ensure!(self.send_scan(vec![root]), "сканер медиатеки недоступен");
        Ok(())
    }

    pub fn rescan_import_dir(&mut self) {
        let Some(dir) = self.import_dir() else {
            self.notify(self.t("import_no_dir"));
            return;
        };
        let result = std::fs::create_dir_all(&dir)
            .and_then(|_| std::fs::canonicalize(&dir))
            .map_err(anyhow::Error::from)
            .and_then(|path| self.scan_import_dir(&path));
        match result {
            Ok(()) => self.notify(format!("{}: {}", self.t("rescan_started"), dir.display())),
            Err(e) => self.notify(format!("{e:#}")),
        }
    }

    // ------------------------------------------------------------------ cover art

    /// Track whose cover is displayed: currently playing, or the selected list item.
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
                self.cover_gen += 1;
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
            track: crate::library::cue::source(&path).to_path_buf(),
            artist,
            album,
            generation: self.cover_gen,
            online: self.settings.network.enabled && self.settings.covers.online,
            contact: self.settings.network.contact.clone(),
        });
    }

    fn tick_covers(&mut self) -> bool {
        let mut changed = false;
        self.request_cover(false);
        while let Ok(r) = self.covers.results.try_recv() {
            // Ignore responses for a different track after the user has switched tracks.
            if r.generation != self.cover_gen {
                continue;
            }
            if let Some(m) = &r.message {
                self.log.push_back(format!("{}: {m}", self.t("cover")));
            }
            if self.cover_picker.is_some() {
                self.mouse.cancel();
            }
            self.art.set_cover(r.image.clone(), r.generation);
            self.cover = Some(r);
            changed = true;
        }
        changed
    }

    pub fn cassette_cover(&self) -> Option<(u64, &image::RgbaImage)> {
        let result = self.cover.as_ref()?;
        if result.generation != self.cover_gen {
            return None;
        }
        Some((result.generation, result.image.as_deref()?))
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
