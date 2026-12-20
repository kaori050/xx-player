//! Handle keys by screen. Text fields (search, path input, name input) receive
//! keys first so hotkeys do not interfere with ordinary typing.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::app::{App, ItemKind, NarrowTab, Nav, PromptKind, Screen};
use crate::audio::Command;
use crate::audio::eq::{BAND_COUNT, GAIN_STEP_DB};
use crate::config::{
    CassetteMotion, ColorScheme, ControlAlignment, ImageMode, LayoutStyle, LibraryFilter, OutputMode, ReplayGainMode,
    StartupMode, VinylMotion,
};
use crate::i18n::Lang;
use crate::ui::hotkeys::{ACTIONS, Action, BindError, KeySpec, command_key};
use crate::ui::input::InputResult;

pub const SEEK_STEP: f64 = 5.0;

/// Settings screen sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Library,
    Sound,
    Appearance,
    Visualizer,
    Covers,
    Online,
    Controls,
}

impl Section {
    pub fn key(self) -> &'static str {
        match self {
            Section::Library => "sec_library",
            Section::Sound => "sec_sound",
            Section::Appearance => "sec_appearance",
            Section::Visualizer => "sec_visualizer",
            Section::Covers => "sec_covers",
            Section::Online => "sec_online",
            Section::Controls => "sec_controls",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    MusicBrainz,
    Qobuz,
    Bandcamp,
    HdTracks,
    NativeDsd,
    Jamendo,
}

/// Settings screen items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingItem {
    // Library
    Folders,
    ImportDir,
    AutoScan,
    Rescan,
    ImportM3u,
    Filter,
    // Audio
    Volume,
    Device,
    WasapiExclusive,
    #[cfg(windows)]
    BitPerfect,
    #[cfg(windows)]
    DsdDop,
    Mode,
    ReplayGain,
    Limiter,
    Crossfeed,
    AutoPreamp,
    EqScreen,
    Sleep,
    // Appearance
    Color,
    Layout,
    PlaybackAlignment,
    VolumeAlignment,
    Images,
    VinylMotion,
    CassetteMotion,
    Language,
    Startup,
    // Visualizer
    Bands,
    Fps,
    ReduceMotion,
    Demo,
    // Cover art
    CoversOnline,
    CoverChoose,
    CoverFile,
    CoverPlaceholder,
    CacheLimit,
    CacheClear,
    // Online search
    Network,
    Contact,
    Country,
    OnlyConfirmed,
    ProviderToggle(Provider),
    JamendoKey,
    // Controls
    Hotkey(Action),
    ResetHotkeys,
    ResetAll,
}

pub const SECTIONS: &[(Section, &[SettingItem])] = &[
    (
        Section::Library,
        &[
            SettingItem::Folders,
            SettingItem::ImportDir,
            SettingItem::AutoScan,
            SettingItem::Rescan,
            SettingItem::ImportM3u,
            SettingItem::Filter,
        ],
    ),
    (
        Section::Sound,
        &[
            SettingItem::Volume,
            SettingItem::Device,
            SettingItem::WasapiExclusive,
            #[cfg(windows)]
            SettingItem::BitPerfect,
            #[cfg(windows)]
            SettingItem::DsdDop,
            SettingItem::Mode,
            SettingItem::ReplayGain,
            SettingItem::Limiter,
            SettingItem::Crossfeed,
            SettingItem::AutoPreamp,
            SettingItem::EqScreen,
            SettingItem::Sleep,
        ],
    ),
    (
        Section::Appearance,
        &[
            SettingItem::Color,
            SettingItem::Layout,
            SettingItem::PlaybackAlignment,
            SettingItem::VolumeAlignment,
            SettingItem::Images,
            SettingItem::VinylMotion,
            SettingItem::CassetteMotion,
            SettingItem::Language,
            SettingItem::Startup,
        ],
    ),
    (
        Section::Visualizer,
        &[
            SettingItem::Bands,
            SettingItem::Fps,
            SettingItem::ReduceMotion,
            SettingItem::Demo,
        ],
    ),
    (
        Section::Covers,
        &[
            SettingItem::CoversOnline,
            SettingItem::CoverChoose,
            SettingItem::CoverFile,
            SettingItem::CoverPlaceholder,
            SettingItem::CacheLimit,
            SettingItem::CacheClear,
        ],
    ),
    (
        Section::Online,
        &[
            SettingItem::Network,
            SettingItem::Contact,
            SettingItem::Country,
            SettingItem::OnlyConfirmed,
            SettingItem::ProviderToggle(Provider::MusicBrainz),
            SettingItem::ProviderToggle(Provider::Qobuz),
            SettingItem::ProviderToggle(Provider::Bandcamp),
            SettingItem::ProviderToggle(Provider::HdTracks),
            SettingItem::ProviderToggle(Provider::NativeDsd),
            SettingItem::ProviderToggle(Provider::Jamendo),
            SettingItem::JamendoKey,
        ],
    ),
];

/// Settings screen row: section heading or item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Header(Section),
    Item(SettingItem),
}

pub fn settings_rows() -> Vec<Row> {
    let mut rows = Vec::new();
    for (sec, items) in SECTIONS {
        rows.push(Row::Header(*sec));
        rows.extend(items.iter().map(|i| Row::Item(*i)));
    }
    rows.push(Row::Header(Section::Controls));
    rows.extend(ACTIONS.iter().map(|a| Row::Item(SettingItem::Hotkey(*a))));
    rows.push(Row::Item(SettingItem::ResetHotkeys));
    rows.push(Row::Item(SettingItem::ResetAll));
    rows
}

pub fn settings_items() -> Vec<SettingItem> {
    settings_rows()
        .into_iter()
        .filter_map(|r| match r {
            Row::Item(i) => Some(i),
            Row::Header(_) => None,
        })
        .collect()
}

/// Store countries (Qobuz uses country-specific storefronts).
pub const COUNTRIES: &[&str] = &[
    "FR", "DE", "GB", "IT", "ES", "NL", "BE", "CH", "AT", "US", "CA", "AU", "JP",
];

fn is_char(k: &KeyEvent, c: char) -> bool {
    command_key(*k).code == KeyCode::Char(c)
}

pub fn handle_key(app: &mut App, k: KeyEvent) {
    if k.kind == KeyEventKind::Release {
        return;
    }
    app.mouse.cancel();
    app.mouse.clear();
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    let k = if ctrl { command_key(k) } else { k };
    if ctrl && matches!(k.code, KeyCode::Char('c')) && app.hotkey_capture.is_none() {
        app.quit = true;
        return;
    }
    if app.output_picker {
        match k.code {
            KeyCode::Up => app.device_sel = app.device_sel.saturating_sub(1),
            KeyCode::Down => app.device_sel = (app.device_sel + 1).min(app.devices.len()),
            KeyCode::Home => app.device_sel = 0,
            KeyCode::End => app.device_sel = app.devices.len(),
            KeyCode::F(5) => app.refresh_devices(),
            KeyCode::Enter => app.choose_output(app.device_sel),
            KeyCode::Esc => app.close_output_picker(),
            _ => {}
        }
        return;
    }
    if app.mouse.volume_picker {
        match (k.code, app.keymap.action_for(&k)) {
            (KeyCode::Left | KeyCode::Down, _) | (_, Some(Action::VolumeDown)) => {
                app.change_volume(-1);
                return;
            }
            (KeyCode::Right | KeyCode::Up, _) | (_, Some(Action::VolumeUp)) => {
                app.change_volume(1);
                return;
            }
            (KeyCode::Esc | KeyCode::Enter, _) => {
                app.mouse.volume_picker = false;
                return;
            }
            _ => app.mouse.volume_picker = false,
        }
    }

    // 1. Modal text fields.
    if app.prompt.is_some() {
        handle_prompt(app, k);
        return;
    }
    if app.search.is_some() {
        handle_search(app, k);
        return;
    }
    if app.picker.is_some() {
        handle_picker(app, k);
        return;
    }
    if app.flac.is_some() {
        crate::ui::flac::handle_key(app, k);
        return;
    }
    if app.more_menu.is_some() {
        handle_more(app, k);
        return;
    }
    if app.cover_picker.is_some() {
        handle_cover_picker(app, k);
        return;
    }

    match app.screen.clone() {
        Screen::AddRoot { first_run } => handle_add_root(app, k, first_run),
        Screen::Browse => handle_browse(app, k),
        Screen::Main => handle_main(app, k),
        Screen::Visualizer => {
            let action = app.keymap.action_for(&k);
            if matches!(k.code, KeyCode::Esc | KeyCode::Backspace) || action == Some(Action::Visualizer) {
                app.leave_overlay_screen();
            } else if !action.is_some_and(|action| handle_transport(app, action))
                && matches!(k.code, KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab)
            {
                app.visual_view
                    .cycle(matches!(k.code, KeyCode::Left | KeyCode::BackTab));
            }
        }
        Screen::Lyrics | Screen::Diagnostics => {
            let action = app.keymap.action_for(&k);
            let toggle = if app.screen == Screen::Diagnostics {
                Action::Diagnostics
            } else {
                Action::Lyrics
            };
            if matches!(k.code, KeyCode::Esc | KeyCode::Backspace) || action == Some(toggle) {
                app.leave_overlay_screen();
            } else if let Some(a) = action
                && !handle_transport(app, a)
            {
                match a {
                    Action::Favorite
                    | Action::Sleep
                    | Action::Quit
                    | Action::CycleColor
                    | Action::Repeat
                    | Action::Shuffle => {
                        handle_global(app, a);
                    }
                    _ => {}
                }
            }
        }
        Screen::Roots => handle_roots(app, k),
        Screen::Settings => handle_settings(app, k),
        Screen::Eq => handle_eq(app, k),
        Screen::Help => {
            if matches!(k.code, KeyCode::Esc | KeyCode::Enter)
                || is_char(&k, '?')
                || is_char(&k, 'q')
                || app.keymap.action_for(&k) == Some(Action::Help)
            {
                app.leave_overlay_screen();
            }
        }
        Screen::Mini => handle_mini(app, k),
        Screen::Demo => {
            // Any exit key returns to the previous screen without interrupting playback.
            if matches!(k.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Backspace)
                || is_char(&k, 'q')
                || is_char(&k, 'd')
            {
                app.leave_overlay_screen();
            }
        }
    }
}

/// Actions shared by the main screen, mini mode, and EQ.
fn handle_transport(app: &mut App, act: Action) -> bool {
    match act {
        Action::PlayPause => app.toggle_pause(),
        Action::SeekBack => app.engine.send(Command::SeekBy(-SEEK_STEP)),
        Action::SeekForward => app.engine.send(Command::SeekBy(SEEK_STEP)),
        Action::VolumeUp => app.change_volume(1),
        Action::VolumeDown => app.change_volume(-1),
        Action::Next => app.next(),
        Action::Prev => app.prev(),
        _ => return false,
    }
    true
}

/// Global actions (main screen and mini mode).
fn handle_global(app: &mut App, act: Action) -> bool {
    match act {
        Action::Quit => app.quit = true,
        Action::Settings => app.open_screen(Screen::Settings),
        Action::Eq => app.open_screen(Screen::Eq),
        Action::Help => app.open_screen(Screen::Help),
        Action::Repeat => {
            app.repeat = app.repeat.next();
            app.plan_next();
            app.session_dirty = true;
        }
        Action::Shuffle => {
            app.shuffle = !app.shuffle;
            app.plan_next();
            app.session_dirty = true;
        }
        Action::FlacSearch => app.open_flac_search(),
        Action::Favorite => app.toggle_favorite(),
        Action::Lyrics => app.open_lyrics(),
        Action::Diagnostics => app.open_screen(Screen::Diagnostics),
        Action::Visualizer => app.open_screen(Screen::Visualizer),
        Action::Sleep => app.open_prompt(PromptKind::Sleep, ""),
        Action::More => app.more_menu = Some(0),
        Action::CycleColor => {
            change_setting(app, SettingItem::Color, 1, false);
            app.save_settings();
        }
        Action::CycleLayout => app.cycle_layout(),
        _ => return false,
    }
    true
}

fn handle_main(app: &mut App, k: KeyEvent) {
    let shift = k.modifiers.contains(KeyModifiers::SHIFT);
    if let Some(act) = app.keymap.action_for(&k) {
        if handle_transport(app, act) || handle_global(app, act) {
            return;
        }
        match act {
            Action::Mini => {
                app.screen = Screen::Mini;
                return;
            }
            Action::Search => return app.open_search(),
            Action::Rescan => return app.rescan_all(),
            Action::Filter => return app.cycle_filter(),
            Action::AddQueue => {
                if let Some(it) = app.selected_item() {
                    let paths = app.item_tracks(&it);
                    app.enqueue(paths);
                }
                return;
            }
            Action::AddPlaylist => {
                if let Some(it) = app.selected_item() {
                    let paths = app.item_tracks(&it);
                    if !paths.is_empty() {
                        app.picker = Some(crate::app::Picker { paths, sel: 0 });
                    }
                }
                return;
            }
            Action::Delete => {
                if let Some(it) = app.selected_item() {
                    match it.kind {
                        ItemKind::QueueEntry(i) => app.remove_queue_entry(i),
                        ItemKind::PlaylistEntry { id, index, .. } => app.remove_playlist_entry(id, index),
                        ItemKind::Open(Nav::PlaylistTracks { id, .. }) => app.delete_playlist(id),
                        _ => {}
                    }
                    app.move_sel(0);
                }
                return;
            }
            Action::Export => {
                let nav = app.level().nav.clone();
                let target = match (&nav, app.selected_item().map(|i| i.kind)) {
                    (Nav::PlaylistTracks { id, name }, _) => Some((*id, name.clone())),
                    (_, Some(ItemKind::Open(Nav::PlaylistTracks { id, name }))) => Some((id, name)),
                    _ => None,
                };
                if let Some((id, name)) = target {
                    let def = App::default_music_dir().join(format!("{name}.m3u8"));
                    app.open_prompt(PromptKind::ExportM3u { id }, &def.to_string_lossy());
                }
                return;
            }
            Action::ClearQueue => return app.clear_queue(),
            _ => {}
        }
    }
    match k.code {
        KeyCode::Left | KeyCode::Right if !shift && app.mouse.album_picker && super::layouts::album_nav(app) => {
            super::layouts::step_album(app, if k.code == KeyCode::Left { -1 } else { 1 });
        }
        KeyCode::Up | KeyCode::Down if shift && app.level().nav == Nav::Queue => {
            let from = app.level().sel;
            let to = if k.code == KeyCode::Up {
                from.saturating_sub(1)
            } else {
                from.saturating_add(1)
            };
            app.move_queue_entry(from, to);
        }
        KeyCode::Up => app.move_sel(-1),
        KeyCode::Down => app.move_sel(1),
        KeyCode::PageUp => app.move_sel(-10),
        KeyCode::PageDown => app.move_sel(10),
        KeyCode::Home => app.move_sel(-1_000_000),
        KeyCode::End => app.move_sel(1_000_000),
        KeyCode::Enter => {
            if app.narrow_tab == NarrowTab::Info {
                app.narrow_tab = NarrowTab::Library;
            }
            if let Some(it) = app.selected_item() {
                app.activate(it);
            }
        }
        KeyCode::Right if !shift => {
            if let Some(it) = app.selected_item()
                && matches!(it.kind, ItemKind::Open(_))
            {
                app.activate(it);
            }
        }
        KeyCode::Left | KeyCode::Backspace | KeyCode::Esc if !shift => app.pop_nav(),
        KeyCode::Tab => {
            if app.mouse.split_queue {
                if app.level().nav == Nav::Queue {
                    select_tab(app, NarrowTab::Library);
                } else {
                    super::layouts::focus_queue(app);
                }
                return;
            }
            let tab = match app.narrow_tab {
                NarrowTab::Library => NarrowTab::Info,
                NarrowTab::Info => NarrowTab::Queue,
                NarrowTab::Queue => NarrowTab::Library,
            };
            select_tab(app, tab);
        }
        _ => {}
    }
}

pub(super) fn select_tab(app: &mut App, tab: NarrowTab) {
    app.narrow_tab = tab;
    if tab == NarrowTab::Queue && app.level().nav != Nav::Queue {
        app.push_nav(Nav::Queue);
    } else if tab == NarrowTab::Library && app.level().nav == Nav::Queue {
        app.pop_nav();
    }
}

fn handle_mini(app: &mut App, k: KeyEvent) {
    if k.code == KeyCode::Esc {
        app.screen = Screen::Main;
        return;
    }
    if let Some(act) = app.keymap.action_for(&k) {
        if act == Action::Mini {
            app.screen = Screen::Main;
        } else if !handle_transport(app, act) {
            handle_global(app, act);
        }
    }
}

/// More menu (M) items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoreItem {
    FlacSearch,
    Favorite,
    Lyrics,
    Sleep,
    CoverChoose,
    CoverFile,
    CoverPlaceholder,
    ImportFile,
    RescanImport,
    Diagnostics,
    Visualizer,
    Settings,
}

pub const MORE_ITEMS: &[MoreItem] = &[
    MoreItem::FlacSearch,
    MoreItem::Favorite,
    MoreItem::Lyrics,
    MoreItem::Sleep,
    MoreItem::CoverChoose,
    MoreItem::CoverFile,
    MoreItem::CoverPlaceholder,
    MoreItem::ImportFile,
    MoreItem::RescanImport,
    MoreItem::Diagnostics,
    MoreItem::Settings,
    MoreItem::Visualizer,
];

fn handle_more(app: &mut App, k: KeyEvent) {
    let Some(sel) = app.more_menu else { return };
    let n = MORE_ITEMS.len();
    match k.code {
        KeyCode::Esc | KeyCode::Left | KeyCode::Backspace => app.more_menu = None,
        KeyCode::Up => app.more_menu = Some(sel.saturating_sub(1)),
        KeyCode::Down => app.more_menu = Some((sel + 1).min(n - 1)),
        KeyCode::Enter | KeyCode::Right => {
            app.more_menu = None;
            run_more(app, MORE_ITEMS[sel]);
        }
        _ => {
            if app.keymap.action_for(&k) == Some(Action::More) {
                app.more_menu = None;
            }
        }
    }
}

pub fn run_more(app: &mut App, item: MoreItem) {
    match item {
        MoreItem::FlacSearch => app.open_flac_search(),
        MoreItem::Favorite => app.toggle_favorite(),
        MoreItem::Lyrics => app.open_lyrics(),
        MoreItem::Sleep => app.open_prompt(PromptKind::Sleep, ""),
        MoreItem::CoverChoose => app.open_cover_picker(),
        MoreItem::CoverFile => app.open_prompt(PromptKind::CoverFile, ""),
        MoreItem::CoverPlaceholder => app.choose_cover_placeholder(),
        MoreItem::ImportFile => {
            let def = App::downloads_dir()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            app.open_prompt(PromptKind::ImportFile, &def);
        }
        MoreItem::RescanImport => app.rescan_import_dir(),
        MoreItem::Diagnostics => app.open_screen(Screen::Diagnostics),
        MoreItem::Visualizer => app.open_screen(Screen::Visualizer),
        MoreItem::Settings => app.open_screen(Screen::Settings),
    }
}

fn handle_cover_picker(app: &mut App, k: KeyEvent) {
    let Some(sel) = app.cover_picker else { return };
    let n = app.cover.as_ref().map(|c| c.candidates.len()).unwrap_or(0) + 1; // + "No cover"
    match k.code {
        KeyCode::Esc => app.cover_picker = None,
        KeyCode::Up => app.cover_picker = Some(sel.saturating_sub(1)),
        KeyCode::Down => app.cover_picker = Some((sel + 1).min(n - 1)),
        KeyCode::Enter => {
            app.cover_picker = None;
            let cand = app.cover.as_ref().and_then(|c| c.candidates.get(sel).cloned());
            match cand {
                Some(c) => app.choose_cover_release(c.mbid),
                None => app.choose_cover_placeholder(),
            }
        }
        _ => {}
    }
}

fn handle_prompt(app: &mut App, k: KeyEvent) {
    let Some(p) = &mut app.prompt else { return };
    let is_path = matches!(
        p.kind,
        PromptKind::AddRootPath
            | PromptKind::CreateFolder
            | PromptKind::ExportM3u { .. }
            | PromptKind::ImportM3u
            | PromptKind::ImportDir
            | PromptKind::CoverFile
            | PromptKind::ImportAutoEq
            | PromptKind::ImportFile
    );
    match p.input.handle(k) {
        InputResult::Submit => app.submit_prompt(),
        InputResult::Cancel => app.prompt = None,
        InputResult::Other(k) if k.code == KeyCode::Tab && is_path => p.input.complete_dir(),
        _ => {}
    }
}

fn handle_search(app: &mut App, k: KeyEvent) {
    let Some(s) = &mut app.search else { return };
    match s.input.handle(k) {
        InputResult::Changed => {
            s.submit = None;
            s.sel = 0;
            app.update_search();
        }
        InputResult::Submit => app.activate_search_hit(false),
        InputResult::Cancel => app.close_search(),
        InputResult::Other(k) => match k.code {
            KeyCode::Up => s.sel = s.sel.saturating_sub(1),
            KeyCode::Down => s.sel = (s.sel + 1).min(s.hits.len().saturating_sub(1)),
            KeyCode::PageUp => s.sel = s.sel.saturating_sub(10),
            KeyCode::PageDown => s.sel = (s.sel + 10).min(s.hits.len().saturating_sub(1)),
            // Tab adds the found track to the queue without interrupting search.
            KeyCode::Tab => app.activate_search_hit(true),
            _ => {}
        },
        InputResult::Unchanged => {}
    }
}

fn handle_picker(app: &mut App, k: KeyEvent) {
    let Some(p) = &mut app.picker else { return };
    let n = app.playlists.len() + 1; // + "New playlist…"
    match k.code {
        KeyCode::Esc => app.picker = None,
        KeyCode::Up => p.sel = p.sel.saturating_sub(1),
        KeyCode::Down => p.sel = (p.sel + 1).min(n - 1),
        KeyCode::Enter => {
            let p = app.picker.take().unwrap();
            if p.sel < app.playlists.len() {
                app.add_to_playlist(p.sel, p.paths);
            } else {
                app.open_prompt(PromptKind::NewPlaylist { add: p.paths }, "");
            }
        }
        _ => {}
    }
}

pub const ADD_ROOT_OPTIONS: usize = 4;

fn handle_add_root(app: &mut App, k: KeyEvent, first_run: bool) {
    match k.code {
        KeyCode::Up => app.add_root_sel = app.add_root_sel.saturating_sub(1),
        KeyCode::Down => app.add_root_sel = (app.add_root_sel + 1).min(ADD_ROOT_OPTIONS - 1),
        KeyCode::Char('1') => choose_add_root(app, 0, first_run),
        KeyCode::Char('2') => choose_add_root(app, 1, first_run),
        KeyCode::Char('3') => choose_add_root(app, 2, first_run),
        KeyCode::Enter => choose_add_root(app, app.add_root_sel, first_run),
        KeyCode::Esc => app.screen = if first_run { Screen::Main } else { Screen::Roots },
        _ if is_char(&k, 'q') && first_run => app.quit = true,
        _ if is_char(&k, 'd') => app.enter_demo(),
        _ => {}
    }
}

fn choose_add_root(app: &mut App, opt: usize, first_run: bool) {
    let def = App::default_music_dir();
    match opt {
        0 => app.open_prompt(PromptKind::AddRootPath, &def.to_string_lossy()),
        1 => app.open_browser(def),
        2 => app.open_prompt(PromptKind::CreateFolder, &def.join("XX Player").to_string_lossy()),
        _ => app.screen = if first_run { Screen::Main } else { Screen::Roots },
    }
}

fn handle_browse(app: &mut App, k: KeyEvent) {
    let Some(b) = &mut app.browse else {
        app.screen = Screen::Main;
        return;
    };
    // Item 0 is "Select this folder", item 1 is "..", followed by subdirectories.
    let n = b.entries.len() + 2;
    match k.code {
        KeyCode::Up => b.sel = b.sel.saturating_sub(1),
        KeyCode::Down => b.sel = (b.sel + 1).min(n - 1),
        KeyCode::PageUp => b.sel = b.sel.saturating_sub(10),
        KeyCode::PageDown => b.sel = (b.sel + 10).min(n - 1),
        KeyCode::Esc => {
            app.browse = None;
            app.screen = if app.roots.is_empty() {
                Screen::AddRoot { first_run: true }
            } else {
                Screen::Roots
            };
        }
        KeyCode::Backspace | KeyCode::Left => {
            if let Some(parent) = b.dir.parent().map(|p| p.to_path_buf()) {
                app.open_browser(parent);
            }
        }
        KeyCode::Enter | KeyCode::Right => {
            let sel = b.sel;
            let dir = b.dir.clone();
            if sel == 0 {
                app.browse = None;
                app.add_root(&dir);
            } else if sel == 1 {
                if let Some(parent) = dir.parent().map(|p| p.to_path_buf()) {
                    app.open_browser(parent);
                }
            } else if let Some(d) = b.entries.get(sel - 2).cloned() {
                app.open_browser(d);
            }
        }
        _ => {}
    }
}

fn handle_roots(app: &mut App, k: KeyEvent) {
    let n = app.roots.len();
    match k.code {
        KeyCode::Up => app.roots_sel = app.roots_sel.saturating_sub(1),
        KeyCode::Down => app.roots_sel = (app.roots_sel + 1).min(n.saturating_sub(1)),
        KeyCode::Esc | KeyCode::Backspace => app.screen = Screen::Main,
        KeyCode::F(5) => app.rescan_all(),
        _ if is_char(&k, 'a') => {
            app.add_root_sel = 0;
            app.screen = Screen::AddRoot { first_run: false };
        }
        _ if is_char(&k, 'd') => {
            let sel = app.roots_sel;
            app.remove_root(sel);
        }
        _ if is_char(&k, 'r') => {
            if let Some(r) = app.roots.get(app.roots_sel).cloned() {
                app.send_scan(vec![r]);
                app.notify(app.t("rescan_started"));
            }
        }
        _ if is_char(&k, 'q') => app.screen = Screen::Main,
        _ => {}
    }
}

fn handle_settings(app: &mut App, k: KeyEvent) {
    // New hotkey capture mode.
    if let Some(act) = app.hotkey_capture {
        match k.code {
            KeyCode::Esc => app.hotkey_capture = None,
            KeyCode::Backspace => {
                app.hotkey_capture = None;
                let def = KeySpec::parse(act.default_spec()).unwrap();
                match app.keymap.bind_spec(act, def) {
                    Ok(()) => app.save_keymap(),
                    Err(e) => app.notify(bind_error(app, e)),
                }
            }
            _ => {
                let spec = KeySpec::from_event(&k);
                match app.keymap.bind_spec(act, spec) {
                    Ok(()) => {
                        app.hotkey_capture = None;
                        app.save_keymap();
                        app.notify(format!("{}: {}", app.t(&format!("act_{}", act.id())), spec.format()));
                    }
                    // On a conflict, remain in capture mode and show the reason.
                    Err(e) => app.notify(bind_error(app, e)),
                }
            }
        }
        return;
    }
    let items = settings_items();
    let n = items.len();
    let sel = app.settings_sel.min(n - 1);
    let item = items[sel];
    if item != SettingItem::ResetAll {
        app.confirm_reset = false;
    }
    match k.code {
        KeyCode::Up => app.settings_sel = sel.saturating_sub(1),
        KeyCode::Down => app.settings_sel = (sel + 1).min(n - 1),
        KeyCode::Home => app.settings_sel = 0,
        KeyCode::End => app.settings_sel = n - 1,
        // PgUp/PgDn jump to the beginning of the previous or next section.
        KeyCode::PageDown | KeyCode::PageUp => {
            let rows = settings_rows();
            let pos_of = |i: usize| {
                let mut c = 0;
                for (ri, r) in rows.iter().enumerate() {
                    if let Row::Item(_) = r {
                        if c == i {
                            return ri;
                        }
                        c += 1;
                    }
                }
                0
            };
            let cur = pos_of(sel);
            let headers: Vec<usize> = rows
                .iter()
                .enumerate()
                .filter(|(_, r)| matches!(r, Row::Header(_)))
                .map(|(i, _)| i)
                .collect();
            let target = if k.code == KeyCode::PageDown {
                headers.iter().find(|h| **h > cur).copied()
            } else {
                headers.iter().rev().find(|h| **h + 1 < cur).copied().or(Some(0))
            };
            if let Some(h) = target {
                let idx = rows[..h].iter().filter(|r| matches!(r, Row::Item(_))).count();
                app.settings_sel = idx.min(n - 1);
            }
        }
        KeyCode::Esc => {
            app.save_settings();
            app.leave_overlay_screen();
        }
        KeyCode::Left | KeyCode::Right | KeyCode::Enter | KeyCode::Char(' ') => {
            let d = if k.code == KeyCode::Left { -1 } else { 1 };
            change_setting(app, item, d, k.code == KeyCode::Enter);
            app.save_settings();
        }
        _ if is_char(&k, 'q') || app.keymap.action_for(&k) == Some(Action::Settings) => {
            app.save_settings();
            app.leave_overlay_screen();
        }
        _ => {}
    }
}

fn bind_error(app: &App, e: BindError) -> String {
    match e {
        BindError::Invalid => app.t("key_invalid").into(),
        BindError::Reserved => app.t("key_reserved").into(),
        BindError::Conflict(other) => format!("{}: {}", app.t("key_conflict"), app.t(&format!("act_{}", other.id()))),
    }
}

fn cycle<T: Copy + PartialEq>(all: &[T], cur: T, d: i32) -> T {
    let i = all.iter().position(|x| *x == cur).unwrap_or(0) as i32;
    all[(i + d).rem_euclid(all.len() as i32) as usize]
}

fn change_setting(app: &mut App, item: SettingItem, d: i32, enter: bool) {
    let s = &mut app.settings;
    match item {
        SettingItem::Language => {
            let l = cycle(Lang::ALL, s.language, d);
            app.set_language(l);
        }
        SettingItem::Volume => app.change_volume(d),
        SettingItem::Sleep => {
            if enter {
                app.open_prompt(PromptKind::Sleep, "");
            }
        }
        #[cfg(windows)]
        SettingItem::BitPerfect => {
            if !enter {
                app.notify(app.t("note_bit_perfect"));
                return;
            }
            s.bit_perfect = !s.bit_perfect;
            app.engine.send(Command::SetBitPerfect(s.bit_perfect));
            if s.bit_perfect {
                app.notify(app.t("bit_perfect_volume"));
            }
        }
        #[cfg(windows)]
        SettingItem::DsdDop => {
            if enter {
                s.dsd_dop = !s.dsd_dop;
                app.engine.send(Command::SetDop(s.dsd_dop));
            }
        }
        #[cfg(windows)]
        SettingItem::WasapiExclusive | SettingItem::Mode if s.bit_perfect => app.notify(app.t("bit_perfect_lock")),
        SettingItem::Device => {
            let n = app.devices.len() + 1;
            if enter {
                let idx = app.device_sel;
                app.select_device(idx);
            } else {
                app.device_sel = (app.device_sel as i32 + d).rem_euclid(n as i32) as usize;
            }
        }
        SettingItem::WasapiExclusive => {
            app.engine.send(Command::SetExclusive(s.toggle_exclusive()));
        }
        SettingItem::Mode => {
            s.output_mode = if s.output_mode == OutputMode::Dsp {
                OutputMode::Direct
            } else {
                OutputMode::Dsp
            };
            app.apply_audio_settings();
        }
        SettingItem::ReplayGain => {
            s.replaygain = cycle(
                &[ReplayGainMode::Off, ReplayGainMode::Track, ReplayGainMode::Album],
                s.replaygain,
                d,
            );
            app.apply_audio_settings();
        }
        SettingItem::Limiter => {
            s.limiter = !s.limiter;
            app.apply_audio_settings();
        }
        SettingItem::AutoPreamp => {
            s.eq.auto_preamp = !s.eq.auto_preamp;
            app.eq_changed();
        }
        SettingItem::Crossfeed => {
            s.crossfeed = cycle(&[0, 1, 2, 3], s.crossfeed, d);
            app.apply_audio_settings();
        }
        SettingItem::EqScreen => {
            if enter {
                app.return_screen = Screen::Settings;
                app.screen = Screen::Eq;
            }
        }
        SettingItem::Filter => {
            s.filter = cycle(
                &[LibraryFilter::All, LibraryFilter::Flac, LibraryFilter::HiRes],
                s.filter,
                d,
            );
            app.bump();
        }
        SettingItem::AutoScan => {
            s.library.auto_scan = !s.library.auto_scan;
            app.watch_roots();
        }
        SettingItem::ImportDir => {
            if enter {
                let cur = app
                    .import_dir()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                app.open_prompt(PromptKind::ImportDir, &cur);
            }
        }
        SettingItem::Color => {
            s.appearance.color = cycle(ColorScheme::ALL, s.appearance.color, d);
            app.needs_clear = true;
        }
        SettingItem::Layout => {
            let layout = cycle(LayoutStyle::ALL, s.appearance.layout, d);
            app.set_layout(layout);
        }
        SettingItem::PlaybackAlignment => {
            s.appearance.playback_alignment = cycle(ControlAlignment::ALL, s.appearance.playback_alignment, d);
        }
        SettingItem::VolumeAlignment => {
            s.appearance.volume_alignment = cycle(ControlAlignment::ALL, s.appearance.volume_alignment, d);
        }
        SettingItem::Images => {
            s.appearance.images = cycle(
                &[
                    ImageMode::Auto,
                    ImageMode::Kitty,
                    ImageMode::Sixel,
                    ImageMode::Iterm2,
                    ImageMode::Halfblocks,
                    ImageMode::Text,
                    ImageMode::Off,
                ],
                s.appearance.images,
                d,
            );
            app.needs_clear = true;
        }
        SettingItem::VinylMotion => {
            s.appearance.vinyl_motion = cycle(
                &[VinylMotion::Auto, VinylMotion::Frames, VinylMotion::Static],
                s.appearance.vinyl_motion,
                d,
            );
            app.needs_clear = true;
        }
        SettingItem::CassetteMotion => {
            s.appearance.cassette_motion = cycle(
                &[CassetteMotion::Off, CassetteMotion::Reduced, CassetteMotion::Full],
                s.appearance.cassette_motion,
                d,
            );
        }
        SettingItem::Bands => s.visual.bands = (s.visual.bands as i32 + 4 * d).clamp(8, 64) as usize,
        SettingItem::Fps => s.visual.fps = cycle(&[0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55, 60], s.visual.fps, d),
        SettingItem::ReduceMotion => {
            s.visual.reduce_motion = !s.visual.reduce_motion;
            app.needs_clear = true;
        }
        SettingItem::Startup => {
            s.startup_mode = if s.startup_mode == StartupMode::Normal {
                StartupMode::Mini
            } else {
                StartupMode::Normal
            }
        }
        SettingItem::Folders => {
            if enter {
                app.screen = Screen::Roots;
            }
        }
        SettingItem::Rescan => {
            if enter {
                app.rescan_all();
            }
        }
        SettingItem::ImportM3u => {
            if enter {
                let def = App::default_music_dir().join("playlist.m3u8");
                app.open_prompt(PromptKind::ImportM3u, &def.to_string_lossy());
            }
        }
        SettingItem::Demo => {
            if enter {
                // Return from demo mode to the settings screen.
                app.return_screen = Screen::Settings;
                app.demo_t0 = std::time::Instant::now();
                app.screen = Screen::Demo;
            }
        }
        SettingItem::CoversOnline => {
            s.covers.online = !s.covers.online;
            app.request_cover(true);
        }
        SettingItem::CoverChoose => {
            if enter {
                app.open_cover_picker();
            }
        }
        SettingItem::CoverFile => {
            if enter {
                app.open_prompt(PromptKind::CoverFile, "");
            }
        }
        SettingItem::CoverPlaceholder => {
            if enter {
                app.choose_cover_placeholder();
            }
        }
        SettingItem::CacheLimit => {
            const STEPS: &[u32] = &[10, 50, 100, 200, 500, 1000, 2000, 5000];
            let i = STEPS.iter().position(|x| *x >= s.covers.cache_limit_mb).unwrap_or(3) as i32;
            s.covers.cache_limit_mb = STEPS[(i + d).clamp(0, STEPS.len() as i32 - 1) as usize];
            let l = s.covers.cache_limit_mb as u64 * 1024 * 1024;
            app.covers.send(crate::cover::CoverCommand::SetCacheLimit(l));
        }
        SettingItem::CacheClear => {
            if enter {
                app.clear_cover_cache();
            }
        }
        SettingItem::Network => {
            s.network.enabled = !s.network.enabled;
            app.request_cover(true);
        }
        SettingItem::Contact => {
            if enter {
                let cur = s.network.contact.clone();
                app.open_prompt(PromptKind::Contact, &cur);
            }
        }
        SettingItem::Country => {
            let cur = COUNTRIES
                .iter()
                .position(|c| *c == s.network.country)
                .map(|i| COUNTRIES[i])
                .unwrap_or("FR");
            s.network.country = cycle(COUNTRIES, cur, d).to_string();
        }
        SettingItem::OnlyConfirmed => s.network.only_confirmed_flac = !s.network.only_confirmed_flac,
        SettingItem::ProviderToggle(p) => {
            let t = &mut s.network.providers;
            let f = match p {
                Provider::MusicBrainz => &mut t.musicbrainz,
                Provider::Qobuz => &mut t.qobuz,
                Provider::Bandcamp => &mut t.bandcamp,
                Provider::HdTracks => &mut t.hdtracks,
                Provider::NativeDsd => &mut t.nativedsd,
                Provider::Jamendo => &mut t.jamendo,
            };
            *f = !*f;
        }
        SettingItem::JamendoKey => {
            if enter {
                app.open_prompt(PromptKind::JamendoKey, "");
            }
        }
        SettingItem::Hotkey(a) => {
            if enter {
                app.hotkey_capture = Some(a);
            }
        }
        SettingItem::ResetHotkeys => {
            if enter {
                app.settings.hotkeys.clear();
                app.keymap = crate::ui::hotkeys::Keymap::from_settings(&app.settings.hotkeys).0;
                app.notify(app.t("hotkeys_reset"));
            }
        }
        SettingItem::ResetAll => {
            if enter {
                if app.confirm_reset {
                    app.confirm_reset = false;
                    app.reset_settings();
                } else {
                    app.confirm_reset = true;
                    app.notify(app.t("reset_confirm"));
                }
            }
        }
    }
}

fn handle_eq(app: &mut App, k: KeyEvent) {
    // EQ arrows and letter shortcuts take priority; transport uses only Space, N/P, and +/-.
    if let Some(act) = app.keymap.action_for(&k)
        && matches!(
            act,
            Action::PlayPause
                | Action::VolumeUp
                | Action::VolumeDown
                | Action::SeekBack
                | Action::SeekForward
                | Action::Next
                | Action::Prev
        )
        && handle_transport(app, act)
    {
        return;
    }
    let shift = k.modifiers.contains(KeyModifiers::SHIFT);
    let b = app.eq_sel;
    if k.code == KeyCode::F(6) {
        app.settings.eq.parametric = !app.settings.eq.parametric;
        app.eq_changed();
        app.save_settings();
        return;
    }
    if k.code == KeyCode::F(7) {
        let profiles = crate::audio::autoeq::PROFILES;
        let index = profiles
            .iter()
            .position(|(name, _)| Some(*name) == app.settings.eq.headphone_profile.as_deref());
        let (name, text) = profiles[index.map_or(0, |i| (i + 1) % profiles.len())];
        if let Err(err) = app.load_autoeq(name, text) {
            app.notify(format!("AutoEQ: {err}"));
        }
        return;
    }
    if app.settings.eq.parametric && handle_parametric_eq(app, k) {
        return;
    }
    match command_key(k).code {
        KeyCode::Esc => {
            app.save_settings();
            app.leave_overlay_screen();
        }
        KeyCode::Left if !shift => app.eq_sel = app.eq_sel.saturating_sub(1),
        KeyCode::Right if !shift => app.eq_sel = (app.eq_sel + 1).min(BAND_COUNT - 1),
        KeyCode::Up => app.eq_adjust(b, GAIN_STEP_DB),
        KeyCode::Down => app.eq_adjust(b, -GAIN_STEP_DB),
        KeyCode::PageUp => app.eq_adjust(b, 3.0),
        KeyCode::PageDown => app.eq_adjust(b, -3.0),
        KeyCode::Char('0') => {
            app.settings.eq.gains_db[b] = 0.0;
            app.settings.eq.preset = "custom".into();
            app.eq_changed();
        }
        KeyCode::Char('[') => {
            app.settings.eq.preamp_db = (app.settings.eq.preamp_db - 0.5).max(-24.0);
            app.eq_changed();
        }
        KeyCode::Char(']') => {
            app.settings.eq.preamp_db = (app.settings.eq.preamp_db + 0.5).min(12.0);
            app.eq_changed();
        }
        KeyCode::Char('<') | KeyCode::Char(',') => app.cycle_preset(-1),
        KeyCode::Char('>') | KeyCode::Char('.') => app.cycle_preset(1),
        _ if is_char(&k, 'e') || is_char(&k, 'q') => {
            app.save_settings();
            app.leave_overlay_screen();
        }
        _ if is_char(&k, 'b') => {
            app.settings.eq.enabled = !app.settings.eq.enabled;
            app.eq_changed();
        }
        _ if is_char(&k, 'r') => app.apply_preset("flat"),
        _ if is_char(&k, 'a') => {
            app.settings.eq.auto_preamp = !app.settings.eq.auto_preamp;
            app.eq_changed();
        }
        _ if is_char(&k, 'w') => app.open_prompt(PromptKind::SavePreset, ""),
        _ if is_char(&k, 'x') => app.delete_user_preset(),
        _ if is_char(&k, 'm') && app.settings.bit_perfect => app.notify(app.t("bit_perfect_lock")),
        _ if is_char(&k, 'm') => {
            app.settings.output_mode = if app.settings.output_mode == OutputMode::Dsp {
                OutputMode::Direct
            } else {
                OutputMode::Dsp
            };
            app.apply_audio_settings();
        }
        _ if is_char(&k, 'l') => {
            app.settings.limiter = !app.settings.limiter;
            app.apply_audio_settings();
        }
        _ => {}
    }
}

fn handle_parametric_eq(app: &mut App, k: KeyEvent) -> bool {
    use crate::audio::eq::FilterKind;
    let code = command_key(k).code;
    match code {
        KeyCode::Tab | KeyCode::BackTab => {
            let step = if code == KeyCode::BackTab { 3 } else { 1 };
            app.eq_field = (app.eq_field + step) % 4;
        }
        KeyCode::Left => app.eq_sel = app.eq_sel.saturating_sub(1),
        KeyCode::Right => app.eq_sel = (app.eq_sel + 1).min(BAND_COUNT - 1),
        KeyCode::Char('i') => app.open_prompt(PromptKind::ImportAutoEq, ""),
        KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown | KeyCode::Char('0') => {
            let step: i32 = match code {
                KeyCode::Up => 1,
                KeyCode::Down => -1,
                KeyCode::PageUp => 6,
                KeyCode::PageDown => -6,
                _ => 0,
            };
            let filter = &mut app.settings.eq.filters[app.eq_sel];
            if step == 0 {
                filter.gain = 0.0;
            } else {
                match app.eq_field {
                    0 => {
                        filter.kind = cycle(
                            &[FilterKind::Peak, FilterKind::LowShelf, FilterKind::HighShelf],
                            filter.kind,
                            step.signum(),
                        )
                    }
                    1 => filter.hz = (filter.hz * 2.0_f32.powf(step as f32 / 12.0)).round(),
                    2 => filter.gain += step as f32 * GAIN_STEP_DB,
                    _ => filter.q = (filter.q + step as f32 * 0.1).max(0.1),
                }
            }
            filter.sanitize();
            app.settings.eq.headphone_profile = None;
            app.eq_changed();
        }
        KeyCode::Char('[' | ']') => {
            let step = if code == KeyCode::Char('[') { -0.5 } else { 0.5 };
            let eq = &mut app.settings.eq;
            eq.parametric_preamp = (eq.parametric_preamp + step).clamp(-24.0, 12.0);
            app.eq_changed();
        }
        KeyCode::Char('r') => {
            let eq = &mut app.settings.eq;
            eq.filters = crate::audio::eq::graphic_filters(&[0.0; BAND_COUNT]);
            eq.parametric_preamp = 0.0;
            eq.headphone_profile = None;
            app.eq_changed();
        }
        KeyCode::Char('w' | 'x' | ',' | '.' | '<' | '>') => {}
        _ => return false,
    }
    true
}
