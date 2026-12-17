use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use super::draw::{block, draw_library, draw_navigation, truncate};
use super::mouse::Target;
use super::theme::th;
use crate::app::{App, ItemKind, Level, NarrowTab, Nav, fmt_time};
use crate::audio::PlayState;
use crate::config::LayoutStyle;

pub(super) fn focus_queue(app: &mut App) {
    if app.level().nav != Nav::Queue {
        super::keys::select_tab(app, NarrowTab::Queue);
        app.levels.last_mut().unwrap().sel = app.current.unwrap_or_default();
    }
}

pub(super) fn queue(f: &mut Frame, app: &mut App, area: Rect) {
    app.mouse.split_queue = true;
    let columns = Layout::horizontal([Constraint::Percentage(44), Constraint::Percentage(56)]).split(area);
    let depth = app.levels.len();
    let active = app.level().nav == Nav::Queue;
    let library_depth = if active { depth.saturating_sub(1).max(1) } else { depth };
    let library = app.levels[library_depth - 1].clone();
    let queue = Level {
        nav: Nav::Queue,
        sel: if active {
            app.level().sel
        } else {
            app.current.unwrap_or_default()
        },
    };
    draw_navigation(f, app, columns[0], &library, library_depth, !active);
    draw_navigation(f, app, columns[1], &queue, depth, active);
}

pub(super) fn album_nav(app: &App) -> bool {
    app.settings.appearance.layout == LayoutStyle::AlbumBrowser
        && matches!(app.level().nav, Nav::Albums { .. } | Nav::AlbumTracks { .. })
}

fn album_level(app: &App) -> Level {
    match &app.level().nav {
        Nav::Albums { .. } => app.level().clone(),
        Nav::AlbumTracks { artist, .. } => app
            .levels
            .iter()
            .rev()
            .nth(1)
            .filter(|level| matches!(level.nav, Nav::Albums { .. }))
            .cloned()
            .unwrap_or_else(|| Level {
                nav: Nav::Albums {
                    artist: Some(artist.clone()),
                },
                sel: 0,
            }),
        _ => Level {
            nav: Nav::Albums { artist: None },
            sel: 0,
        },
    }
}

pub(super) fn selected_album(app: &mut App) -> Option<usize> {
    let level = album_level(app);
    let items = app.items_for(&level.nav);
    let matches_current =
        |item: &crate::app::Item| matches!(&item.kind, ItemKind::Open(nav) if *nav == app.level().nav);
    if matches!(app.level().nav, Nav::AlbumTracks { .. })
        && !items.get(level.sel).is_some_and(matches_current)
        && let Some(index) = items.iter().position(matches_current)
    {
        return Some(index);
    }
    (!items.is_empty()).then_some(level.sel.min(items.len().saturating_sub(1)))
}

pub(super) fn open_album(app: &mut App, index: usize) {
    let level = album_level(app);
    let items = app.items_for(&level.nav);
    let Some(ItemKind::Open(nav)) = items.get(index).map(|item| &item.kind) else {
        return;
    };
    if app.level().nav == *nav {
        return;
    }
    if matches!(app.level().nav, Nav::AlbumTracks { .. }) {
        app.pop_nav();
    }
    if app.level().nav != level.nav {
        app.push_nav(level.nav);
    }
    app.levels.last_mut().unwrap().sel = index;
    app.push_nav(nav.clone());
    app.narrow_tab = NarrowTab::Library;
}

pub(super) fn step_album(app: &mut App, step: isize) {
    let level = album_level(app);
    let count = app.items_for(&level.nav).len();
    let Some(index) = selected_album(app) else { return };
    let next = index.saturating_add_signed(step).min(count - 1);
    if matches!(app.level().nav, Nav::Albums { .. }) {
        app.levels.last_mut().unwrap().sel = next;
    } else {
        open_album(app, next);
    }
}

pub(super) fn albums(f: &mut Frame, app: &mut App, area: Rect) {
    if area.height < 7 && album_nav(app) {
        draw_library(f, app, area);
        return;
    }
    let parent = album_level(app);
    let items = app.items_for(&parent.nav);
    let Some(selected) = selected_album(app) else {
        f.render_widget(Paragraph::new(app.t("empty_list")).block(block(app.t("albums"))), area);
        return;
    };
    let active = matches!(app.level().nav, Nav::AlbumTracks { .. });
    app.mouse.album_picker = true;
    let rows = Layout::vertical([Constraint::Length(4), Constraint::Min(0)]).split(area);
    let title = format!("{} · {} / {}", app.t("albums"), selected + 1, items.len());
    let frame = block(&title);
    let inner = frame.inner(rows[0]);
    f.render_widget(frame, rows[0]);
    let count = if inner.width >= 42 { items.len().min(3) } else { 1 };
    let start = selected.saturating_sub(count / 2).min(items.len() - count);
    let cells = Layout::horizontal((0..count).map(|_| Constraint::Ratio(1, count as u32))).split(inner);
    let t = th();
    for (i, &cell) in cells.iter().enumerate() {
        let index = start + i;
        let item = &items[index];
        let selected = index == selected;
        let text = format!("{}{}", if selected { "› " } else { "  " }, item.label);
        let name = truncate(&text, cell.width.saturating_sub(1) as usize);
        let detail = truncate(&format!("  {}", item.detail), cell.width.saturating_sub(1) as usize);
        let style = if selected { t.sel() } else { t.base() };
        f.render_widget(
            Paragraph::new(vec![Line::raw(name), Line::raw(detail)]).style(style),
            cell,
        );
        app.mouse.add(cell, Target::Album(index));
    }
    if let ItemKind::Open(nav) = &items[selected].kind {
        let level = if active && app.level().nav == *nav {
            app.level().clone()
        } else {
            Level {
                nav: nav.clone(),
                sel: 0,
            }
        };
        draw_navigation(f, app, rows[1], &level, 0, active && app.level().nav == *nav);
    }
}

pub(super) fn deck(f: &mut Frame, app: &mut App, area: Rect) -> bool {
    let rows = Layout::vertical([Constraint::Percentage(52), Constraint::Percentage(48)]).split(area);
    let columns = Layout::horizontal([Constraint::Percentage(62), Constraint::Percentage(38)]).split(rows[1]);
    let shown = waveform(f, app, rows[0]);
    draw_library(f, app, columns[0]);
    let next = app.next_queued_title().unwrap_or_else(|| app.t("empty_list").into());
    f.render_widget(Paragraph::new(next).block(block(app.t("wave_next"))), columns[1]);
    shown
}

pub(super) fn waveform(f: &mut Frame, app: &mut App, area: Rect) -> bool {
    let title = app
        .current_track()
        .map(|track| {
            if track.artist.is_empty() {
                track.title.clone()
            } else {
                format!("{} — {}", track.title, track.artist)
            }
        })
        .or_else(|| {
            app.status
                .path
                .as_ref()?
                .file_stem()
                .map(|name| name.to_string_lossy().into_owned())
        });
    let heading = title.as_deref().unwrap_or_else(|| app.t("layout_waveform_deck"));
    let frame = block(&truncate(heading, area.width.saturating_sub(4) as usize));
    let inner = frame.inner(area);
    f.render_widget(frame, area);
    if inner.is_empty() {
        return title.is_some();
    }
    app.waveform_visible = inner.height >= 2 && inner.width > 1;
    let data = app.waveform.result_for(app.status.path.as_deref());
    let rows = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(inner);
    let graph = rows[0];
    let duration = app.seek_duration();
    let position = app
        .mouse
        .seek_preview(app.status.path.as_deref())
        .and_then(|ratio| duration.map(|d| d * ratio))
        .unwrap_or_else(|| app.engine.position());
    let t = th();
    if let Some(Ok(wave)) = data {
        let columns = graph.width as usize;
        let cursor = (position / duration.unwrap_or(wave.duration)).clamp(0.0, 1.0);
        let cursor = (cursor * f64::from(graph.width.saturating_sub(1))).round() as u16;
        let middle = graph.height.saturating_sub(1) / 2;
        for x in 0..graph.width {
            let start = x as usize * wave.peaks.len() / columns;
            let end = ((x as usize + 1) * wave.peaks.len()).div_ceil(columns);
            let peak = wave.peaks[start..end].iter().copied().max().unwrap_or_default();
            let height = (f32::from(peak) / 255.0 * f32::from(middle)).round() as u16;
            for y in 0..graph.height {
                let (glyph, color) = if x == cursor {
                    ("│", t.fg)
                } else if peak > 0 && y.abs_diff(middle) <= height {
                    ("┃", if x < cursor { t.accent } else { t.dim })
                } else if y == middle {
                    ("·", t.dim)
                } else {
                    continue;
                };
                if let Some(cell) = f.buffer_mut().cell_mut((graph.x + x, graph.y + y)) {
                    cell.set_symbol(glyph).set_fg(color);
                }
            }
        }
    } else {
        let message = match data {
            Some(Err(error)) => error.to_string(),
            _ if app.status.path.is_some() => app.t("view_analyzing").to_owned(),
            _ => app.t("nothing_playing").to_owned(),
        };
        f.render_widget(Paragraph::new(message).alignment(Alignment::Center), graph);
    }
    if let Some(duration) = duration {
        let elapsed = fmt_time(position);
        let end = fmt_time(duration);
        if elapsed.width() + end.width() < rows[1].width as usize {
            let blanks = rows[1].width as usize - elapsed.width() - end.width();
            let times = Line::from(Span::styled(
                format!("{elapsed}{}{end}", " ".repeat(blanks)),
                Style::default().fg(t.dim),
            ));
            f.render_widget(Paragraph::new(times), rows[1]);
        }
        if graph.width > 1 && app.status.state != PlayState::Stopped {
            app.mouse.add(graph, Target::Seek);
        }
    }
    title.is_some()
}
