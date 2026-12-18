//! Clickable regions from the last frame. An overlay replaces the list's hit map.
use std::collections::HashMap;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use ratatui::widgets::ListState;
use unicode_width::UnicodeWidthStr;

use super::keys;
use crate::app::{App, NarrowTab};
use crate::audio::{Command, PlayState};
use crate::config::OutputMode;
use crate::search::Tab;

pub(super) const VOLUME_POSITIONS: u16 = 101;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Panel {
    Library,
    Queue,
    AlbumTracks,
    Settings,
    Browse,
    Roots,
    Welcome,
    Search,
    Playlists,
    More,
    Covers,
    Flac,
    Outputs,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Row(Panel, usize),
    Arrow(usize, KeyCode),
    Band(usize),
    Tab(NarrowTab),
    FlacTab(Tab),
    Album(usize),
    Back,
    Previous,
    PlayPause,
    Next,
    Seek,
    Volume,
    VolumePicker,
    VolumeStep(i8),
    VolumeLabel,
    OutputPicker,
}

struct SliderDrag {
    target: Target,
    area: Rect,
    start: u16,
    pos: Position,
    track: Option<std::path::PathBuf>,
}

struct QueueDrag {
    from: usize,
    start: Position,
    destination: Option<usize>,
    moved: bool,
    double_click: bool,
}

fn fraction(area: Rect, column: u16) -> f64 {
    let last = area.width.saturating_sub(1).max(1);
    f64::from(column.saturating_sub(area.x).min(last)) / f64::from(last)
}

#[derive(Default)]
pub struct Mouse {
    pub(super) volume_picker: bool,
    pub(super) volume_scroll: Rect,
    areas: Vec<(Rect, Target)>,
    offsets: HashMap<Panel, usize>,
    scroll: Rect,
    queue_scroll: Rect,
    album_scroll: Rect,
    pub(super) split_queue: bool,
    pub(super) album_picker: bool,
    last: Option<(Target, Position, Instant)>,
    drag: Option<SliderDrag>,
    queue_drag: Option<QueueDrag>,
}

impl Mouse {
    pub fn clear(&mut self) {
        self.areas.clear();
        self.volume_scroll = Rect::default();
        self.scroll = Rect::default();
        self.queue_scroll = Rect::default();
        self.album_scroll = Rect::default();
        self.split_queue = false;
        self.album_picker = false;
    }

    pub fn cancel(&mut self) {
        self.last = None;
        self.drag = None;
        self.queue_drag = None;
    }

    pub(super) fn queue_destination(&self) -> Option<(usize, &'static str)> {
        let drag = self.queue_drag.as_ref()?;
        let destination = drag.destination?;
        Some((destination, if destination < drag.from { "↑ " } else { "↓ " }))
    }

    fn hit(&self, pos: Position) -> Option<(Rect, Target)> {
        self.areas.iter().rev().find(|(rect, _)| rect.contains(pos)).copied()
    }

    pub fn seek_preview(&self, track: Option<&std::path::Path>) -> Option<f64> {
        let drag = self.drag.as_ref()?;
        (drag.target == Target::Seek && drag.start != drag.pos.x && drag.track.as_deref() == track)
            .then(|| fraction(drag.area, drag.pos.x))
    }

    pub fn add(&mut self, rect: Rect, target: Target) {
        if !rect.is_empty() {
            self.areas.push((rect, target));
        }
    }

    pub fn tabs(&mut self, area: Rect, titles: &[&str], targets: &[Target]) {
        let mut x = area.x;
        for (title, &target) in titles.iter().zip(targets) {
            // Default Tabs padding of one cell and the │ separator.
            let width = title.width() as u16 + 2;
            self.add(Rect::new(x, area.y, width, 1).intersection(area), target);
            x = x.saturating_add(width + 1);
        }
    }

    // Keep visible rows stationary when the user clicks in the middle of a scrolled list.
    pub fn first(&mut self, panel: Panel, sel: usize, len: usize, height: usize) -> usize {
        let h = height.max(1);
        let offset = self.offsets.entry(panel).or_default();
        *offset = (*offset)
            .min(sel)
            .min(len.saturating_sub(h))
            .max((sel + 1).saturating_sub(h));
        *offset
    }

    pub fn state(&mut self, panel: Panel, sel: Option<usize>, len: usize, inner: Rect) -> ListState {
        self.scroll = inner;
        let offset = self.first(panel, sel.unwrap_or(0), len, inner.height as usize);
        ListState::default().with_offset(offset).with_selected(sel)
    }

    pub fn rows(&mut self, panel: Panel, inner: Rect, first: usize, len: usize) {
        match panel {
            Panel::Queue => self.queue_scroll = inner,
            Panel::AlbumTracks => self.album_scroll = inner,
            _ => self.scroll = inner,
        }
        for (i, rect) in inner.rows().enumerate().take(len.saturating_sub(first)) {
            self.add(rect, Target::Row(panel, first + i));
        }
    }
}

fn press(app: &mut App, code: KeyCode) {
    keys::handle_key(app, KeyEvent::new(code, KeyModifiers::NONE));
}

pub(super) fn volume_enabled(app: &App) -> bool {
    !app.volume_locked() && app.settings.output_mode == OutputMode::Dsp
}

pub(super) fn volume_thumb(volume: f32, width: u16) -> u16 {
    (volume.clamp(0.0, 1.0) * f32::from(width.saturating_sub(1))).round() as u16
}

fn adjust_slider(app: &mut App, target: Target, area: Rect, pos: Position) {
    match target {
        Target::Seek => {
            if let Some(duration) = app.seek_duration()
                && app.status.state != PlayState::Stopped
            {
                app.engine.send(Command::Seek(fraction(area, pos.x) * duration));
            }
        }
        Target::Volume if volume_enabled(app) => {
            let x = pos.x.saturating_sub(area.x).min(area.width - 1);
            let y = pos.y.saturating_sub(area.y).min(area.height - 1);
            let point = (y * area.width + x).min(VOLUME_POSITIONS - 1);
            app.set_volume(f32::from(point) / f32::from(VOLUME_POSITIONS - 1));
        }
        _ => {}
    }
}

fn queue_motion(app: &mut App, mut drag: QueueDrag, pos: Position, released: bool) -> bool {
    let target = match app.mouse.hit(pos) {
        Some((_, Target::Row(Panel::Queue, i))) => Some(i),
        _ => None,
    };
    let destination = target.filter(|&index| index != drag.from);
    let changed = drag.destination != destination;
    drag.moved |= target != Some(drag.from);
    if !released {
        drag.destination = destination;
        app.mouse.queue_drag = Some(drag);
        return changed;
    }
    if let Some(to) = destination {
        app.move_queue_entry(drag.from, to);
        return true;
    }
    if !drag.moved {
        if drag.double_click {
            press(app, KeyCode::Enter);
            return true;
        }
        app.mouse.last = Some((Target::Row(Panel::Queue, drag.from), drag.start, Instant::now()));
    }
    changed
}

pub fn handle(app: &mut App, event: MouseEvent) -> bool {
    use MouseEventKind::*;
    if app.hotkey_capture.is_some() || app.prompt.is_some() {
        app.mouse.cancel();
        return false;
    }
    let pos = Position::new(event.column, event.row);
    if matches!(event.kind, Drag(MouseButton::Left) | Up(MouseButton::Left)) {
        let released = matches!(event.kind, Up(_));
        if let Some(drag) = app.mouse.queue_drag.take() {
            return queue_motion(app, drag, pos, released);
        }
        let Some(mut drag) = app.mouse.drag.take() else {
            return false;
        };
        if !app.mouse.areas.contains(&(drag.area, drag.target))
            || (drag.target == Target::Seek && drag.track != app.status.path)
        {
            return false;
        }
        let is_volume = drag.target == Target::Volume;
        let moved = if is_volume {
            drag.pos != pos
        } else {
            drag.pos.x != pos.x
        };
        drag.pos = pos;
        // Preview seeking during a drag. Avoid repeatedly flushing the decoder and audio buffer.
        let seek = drag.target == Target::Seek && released && drag.start != pos.x;
        if seek || (is_volume && moved) {
            adjust_slider(app, drag.target, drag.area, pos);
        }
        if !released {
            app.mouse.drag = Some(drag);
        }
        return moved || seek;
    }
    let code = match event.kind {
        Down(MouseButton::Left) => None,
        ScrollUp => Some(KeyCode::Up),
        ScrollDown => Some(KeyCode::Down),
        _ => return false,
    };
    let last = app.mouse.last.take();
    app.mouse.drag = None;
    let cleared_preview = app
        .mouse
        .queue_drag
        .take()
        .is_some_and(|drag| drag.destination.is_some());
    if let Some(code) = code {
        if app.mouse.volume_scroll.contains(pos) && volume_enabled(app) {
            app.change_volume(if code == KeyCode::Up { 1 } else { -1 });
            return true;
        }
        if app.mouse.queue_scroll.contains(pos) {
            super::layouts::focus_queue(app);
            press(app, code);
            return true;
        }
        if app.mouse.album_scroll.contains(pos)
            && let Some(index) = super::layouts::selected_album(app)
        {
            super::layouts::open_album(app, index);
            press(app, code);
            return true;
        }
        if app.mouse.scroll.contains(pos) {
            if app.mouse.split_queue && app.level().nav == crate::app::Nav::Queue {
                keys::select_tab(app, NarrowTab::Library);
            }
            press(app, code);
            return true;
        }
        return cleared_preview;
    }
    let Some((area, target)) = app.mouse.hit(pos) else {
        if app.output_picker {
            app.close_output_picker();
            return true;
        }
        return std::mem::take(&mut app.mouse.volume_picker) || cleared_preview;
    };
    match target {
        Target::Previous => app.prev(),
        Target::PlayPause => app.toggle_pause(),
        Target::Next => app.next(),
        Target::OutputPicker => app.open_output_picker(),
        Target::VolumePicker => app.mouse.volume_picker = volume_enabled(app),
        Target::VolumeStep(step) if volume_enabled(app) => app.change_volume(i32::from(step)),
        Target::VolumeLabel | Target::VolumeStep(_) => return false,
        Target::Seek | Target::Volume => {
            app.mouse.drag = Some(SliderDrag {
                target,
                area,
                start: event.column,
                pos,
                track: app.status.path.clone(),
            });
            adjust_slider(app, target, area, pos);
        }
        Target::Row(panel, i) => {
            let double_click = last.is_some_and(|(prev, point, at)| {
                prev == target && point == pos && at.elapsed() <= Duration::from_millis(500)
            });
            match panel {
                Panel::Outputs => {
                    app.choose_output(i);
                    return true;
                }
                Panel::Library => {
                    if app.mouse.split_queue && app.level().nav == crate::app::Nav::Queue {
                        keys::select_tab(app, NarrowTab::Library);
                    }
                    app.levels.last_mut().unwrap().sel = i;
                }
                Panel::Queue => {
                    super::layouts::focus_queue(app);
                    app.levels.last_mut().unwrap().sel = i;
                    app.mouse.queue_drag = Some(QueueDrag {
                        from: i,
                        start: pos,
                        destination: None,
                        moved: false,
                        double_click,
                    });
                    return true;
                }
                Panel::AlbumTracks => {
                    let Some(index) = super::layouts::selected_album(app) else {
                        return false;
                    };
                    super::layouts::open_album(app, index);
                    app.levels.last_mut().unwrap().sel = i;
                }
                Panel::Settings => {
                    if app.settings_sel != i {
                        app.confirm_reset = false;
                    }
                    app.settings_sel = i;
                }
                Panel::Welcome => app.add_root_sel = i,
                Panel::Roots => app.roots_sel = i,
                Panel::Browse => {
                    if let Some(b) = &mut app.browse {
                        b.sel = i;
                    }
                }
                Panel::Search => {
                    if let Some(s) = &mut app.search {
                        s.sel = i;
                    }
                }
                Panel::Playlists => {
                    if let Some(p) = &mut app.picker {
                        p.sel = i;
                    }
                }
                Panel::More => app.more_menu = Some(i),
                Panel::Covers => app.cover_picker = Some(i),
                Panel::Flac => {
                    if let Some(p) = &mut app.flac {
                        p.highlight_best = false;
                        p.sel = Some(i);
                    }
                }
            }
            if double_click {
                press(app, KeyCode::Enter);
            } else {
                app.mouse.last = Some((target, pos, Instant::now()));
            }
        }
        Target::Arrow(i, code) => {
            app.settings_sel = i;
            app.confirm_reset = false;
            press(app, code);
        }
        Target::Band(i) => app.eq_sel = i,
        Target::Album(i) => super::layouts::open_album(app, i),
        Target::Tab(tab) => keys::select_tab(app, tab),
        Target::FlacTab(tab) => {
            if app.flac.as_ref().is_some_and(|p| p.tab != tab) {
                press(app, KeyCode::Tab);
            }
        }
        Target::Back => press(app, KeyCode::Esc),
    }
    true
}
