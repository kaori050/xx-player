//! Области кликов последнего кадра. Окно поверх списка заменяет его карту.
use std::collections::HashMap;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use ratatui::widgets::ListState;
use unicode_width::UnicodeWidthStr;

use super::keys;
use crate::app::{App, NarrowTab};
use crate::search::Tab;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Panel {
    Library,
    Settings,
    Browse,
    Roots,
    Welcome,
    Search,
    Playlists,
    More,
    Covers,
    Flac,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Row(Panel, usize),
    Arrow(usize, KeyCode),
    Band(usize),
    Tab(NarrowTab),
    FlacTab(Tab),
    Back,
}

#[derive(Default)]
pub struct Mouse {
    areas: Vec<(Rect, Target)>,
    offsets: HashMap<Panel, usize>,
    scroll: Rect,
    last: Option<(Target, Position, Instant)>,
}

impl Mouse {
    pub fn clear(&mut self) {
        self.areas.clear();
        self.scroll = Rect::default();
    }

    pub fn cancel(&mut self) {
        self.last = None;
    }

    pub fn add(&mut self, rect: Rect, target: Target) {
        if !rect.is_empty() {
            self.areas.push((rect, target));
        }
    }

    pub fn tabs(&mut self, area: Rect, titles: &[&str], targets: &[Target]) {
        let mut x = area.x;
        for (title, &target) in titles.iter().zip(targets) {
            // Стандартные поля Tabs по одной ячейке и разделитель │.
            let width = title.width() as u16 + 2;
            self.add(Rect::new(x, area.y, width, 1).intersection(area), target);
            x = x.saturating_add(width + 1);
        }
    }

    // Не сдвигаем видимые строки при клике по середине прокрученного списка.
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
        self.scroll = inner;
        for (i, rect) in inner.rows().enumerate().take(len.saturating_sub(first)) {
            self.add(rect, Target::Row(panel, first + i));
        }
    }
}

fn press(app: &mut App, code: KeyCode) {
    keys::handle_key(app, KeyEvent::new(code, KeyModifiers::NONE));
}

pub fn handle(app: &mut App, event: MouseEvent) -> bool {
    use MouseEventKind::*;
    if app.hotkey_capture.is_some() || app.prompt.is_some() {
        return false;
    }
    let code = match event.kind {
        Down(MouseButton::Left) => None,
        ScrollUp => Some(KeyCode::Up),
        ScrollDown => Some(KeyCode::Down),
        _ => return false,
    };
    let pos = Position::new(event.column, event.row);
    let last = app.mouse.last.take();
    if let Some(code) = code {
        if app.mouse.scroll.contains(pos) {
            press(app, code);
            return true;
        }
        return false;
    }
    let Some(&(_, target)) = app.mouse.areas.iter().rev().find(|(rect, _)| rect.contains(pos)) else {
        return false;
    };
    match target {
        Target::Row(panel, i) => {
            match panel {
                Panel::Library => app.levels.last_mut().unwrap().sel = i,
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
            if last.is_some_and(|(prev, point, at)| {
                prev == target && point == pos && at.elapsed() <= Duration::from_millis(500)
            }) {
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
