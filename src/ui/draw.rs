//! Rendering for all screens (Ratatui).

use std::time::Instant;

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::symbols::Marker;
use ratatui::text::{Line, Span};
use ratatui::widgets::canvas::{Canvas, Line as CLine, Points};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, Gauge, HighlightSpacing, List, ListItem, ListState, Paragraph, Tabs, Widget,
    Wrap,
};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, Level, NarrowTab, Nav, Screen, fmt_time};
use crate::audio::PlayState;
use crate::audio::eq::{self, BAND_COUNT, BAND_HZ, GAIN_MAX_DB};
use crate::config::{
    CassetteMotion, ColorScheme, ControlAlignment, ImageMode, LayoutStyle, LibraryFilter, OutputMode, ReplayGainMode,
    StartupMode, VinylMotion,
};
use crate::session::Repeat;
use crate::ui::art::{self, Backend};
use crate::ui::keys::{
    ADD_ROOT_OPTIONS, MORE_ITEMS, MoreItem, Provider, Row, SettingItem, settings_items, settings_rows,
};
use crate::ui::mouse::{Panel, Target, VOLUME_POSITIONS};
use crate::ui::theme::{self, Theme, th};
use crate::visual;

pub const NARROW_WIDTH: u16 = 80;

pub(super) fn block(title: &str) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(th().dim))
        .title(Span::styled(
            format!(" {title} "),
            Style::default().fg(th().accent).bold(),
        ))
}

pub fn truncate(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if s.width() <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if w + cw + 1 > max {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push('…');
    out
}

// Pad by terminal columns, since CJK characters usually occupy two cells.
fn padded(text: &str, width: usize) -> String {
    let mut out = truncate(text, width);
    out.push_str(&" ".repeat(width.saturating_sub(out.width())));
    out
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

pub fn draw(f: &mut Frame, app: &mut App) {
    app.mouse.clear();
    app.waveform_visible = false;
    let area = f.area();
    let t = Theme::new(app.settings.appearance.color, app.truecolor);
    theme::set(t);
    f.render_widget(Block::default().style(t.base()), area);
    match app.screen.clone() {
        Screen::Mini => draw_mini(f, app, area, false),
        Screen::Demo => draw_mini(f, app, area, true),
        Screen::AddRoot { first_run } => draw_add_root(f, app, area, first_run),
        Screen::Browse => draw_browse(f, app, area),
        Screen::Roots => draw_roots(f, app, area),
        Screen::Settings => draw_settings(f, app, area),
        Screen::Eq => draw_eq(f, app, area),
        Screen::Help => draw_help(f, app, area),
        Screen::Diagnostics => draw_diagnostics(f, app, area),
        Screen::Visualizer => super::visualizer::draw(f, app, area),
        Screen::Main => draw_main(f, app, area),
        Screen::Lyrics => draw_lyrics(f, app, area),
    }
    if app.mouse.volume_picker {
        draw_volume_picker(f, app, area);
    }
    if app.output_picker {
        app.mouse.clear();
        draw_output_picker(f, app, area);
    }
    if app.search.is_some() {
        app.mouse.clear();
        draw_search(f, app, area);
    }
    if app.picker.is_some() {
        app.mouse.clear();
        draw_picker(f, app, area);
    }
    if app.more_menu.is_some() {
        app.mouse.clear();
        draw_more(f, app, area);
    }
    if app.cover_picker.is_some() {
        app.mouse.clear();
        draw_cover_picker(f, app, area);
    }
    if app.flac.is_some() {
        app.mouse.clear();
        crate::ui::flac::draw(f, app, area);
    }
    if app.prompt.is_some() {
        app.mouse.clear();
        draw_prompt(f, app, area);
    }
}

// ---------------------------------------------------------------- main screen

fn draw_main(f: &mut Frame, app: &mut App, area: Rect) {
    if area.height < 10 || area.width < 30 {
        draw_mini(f, app, area, false);
        return;
    }
    let narrow = area.width < NARROW_WIDTH;
    let rows = Layout::vertical([Constraint::Min(5), Constraint::Length(5), Constraint::Length(1)]).split(area);
    let title_visible = if narrow {
        let parts = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).split(rows[0]);
        let titles = [app.t("tab_library"), app.t("tab_info"), app.t("tab_queue")];
        app.mouse.tabs(
            parts[0],
            &titles,
            &[
                Target::Tab(NarrowTab::Library),
                Target::Tab(NarrowTab::Info),
                Target::Tab(NarrowTab::Queue),
            ],
        );
        let sel = match app.narrow_tab {
            NarrowTab::Library => 0,
            NarrowTab::Info => 1,
            NarrowTab::Queue => 2,
        };
        f.render_widget(
            Tabs::new(titles.iter().map(|t| Line::from(*t)))
                .select(sel)
                .highlight_style(th().badge())
                .divider("│"),
            parts[0],
        );
        match app.narrow_tab {
            NarrowTab::Info => draw_info(f, app, parts[1]),
            NarrowTab::Library if super::layouts::album_nav(app) => {
                super::layouts::albums(f, app, parts[1]);
                false
            }
            _ => {
                draw_library(f, app, parts[1]);
                false
            }
        }
    } else if app.settings.appearance.layout == LayoutStyle::QueueFocus {
        super::layouts::queue(f, app, rows[0]);
        false
    } else if super::layouts::album_nav(app) {
        super::layouts::albums(f, app, rows[0]);
        false
    } else if app.settings.appearance.layout == LayoutStyle::WaveformDeck && rows[0].height >= 9 {
        super::layouts::deck(f, app, rows[0])
    } else {
        let split = if app.settings.appearance.layout == LayoutStyle::Cassette {
            44
        } else {
            56
        };
        let cols =
            Layout::horizontal([Constraint::Percentage(split), Constraint::Percentage(100 - split)]).split(rows[0]);
        draw_library(f, app, cols[0]);
        draw_info(f, app, cols[1])
    };
    draw_transport(f, app, rows[1], !title_visible);
    draw_status(f, app, rows[2]);
}

fn filter_label(app: &App) -> &'static str {
    match app.settings.filter {
        LibraryFilter::All => app.t("filter_all"),
        LibraryFilter::Flac => "FLAC",
        LibraryFilter::HiRes => "Hi-Res",
    }
}

pub(super) fn draw_library(f: &mut Frame, app: &mut App, area: Rect) {
    let level = app.level().clone();
    draw_navigation(f, app, area, &level, app.levels.len(), true);
}

pub(super) fn draw_navigation(f: &mut Frame, app: &mut App, area: Rect, level: &Level, depth: usize, active: bool) {
    let crumbs: Vec<String> = app.levels.iter().take(depth).map(|l| app.nav_title(&l.nav)).collect();
    let heading = if depth == 0 || matches!(level.nav, Nav::Queue | Nav::AlbumTracks { .. }) {
        app.nav_title(&level.nav)
    } else {
        crumbs.join(" › ")
    };
    let title = format!(
        "{} · {}",
        truncate(&heading, area.width.saturating_sub(16) as usize),
        if level.nav == Nav::Queue {
            app.queue.len().to_string()
        } else {
            filter_label(app).into()
        }
    );
    let items = app.items_for(&level.nav);
    let panel = if level.nav == Nav::Queue {
        Panel::Queue
    } else if !active && matches!(level.nav, Nav::AlbumTracks { .. }) {
        Panel::AlbumTracks
    } else {
        Panel::Library
    };
    let destination = (panel == Panel::Queue).then(|| app.mouse.queue_destination()).flatten();
    let sel = level.sel.min(items.len().saturating_sub(1));
    let rows = area.height.saturating_sub(2) as usize;
    let first = app.mouse.first(panel, sel, items.len(), rows);
    let inner_w = area.width.saturating_sub(4) as usize;
    let list_items: Vec<ListItem> = if items.is_empty() {
        let msg = if panel == Panel::Queue {
            app.t("empty_list")
        } else if app.tracks.is_empty() && app.roots.is_empty() {
            app.t("empty_library_hint")
        } else if app.tracks.is_empty() && app.scanning() {
            app.t("scanning_hint")
        } else if app.tracks.is_empty() {
            app.t("no_audio_hint")
        } else {
            app.t("empty_list")
        };
        vec![ListItem::new(Line::from(Span::styled(
            msg,
            Style::default().fg(th().dim),
        )))]
    } else {
        items[first..]
            .iter()
            .take(rows)
            .enumerate()
            .map(|(row, it)| {
                let marker = destination
                    .filter(|(index, _)| *index == first + row)
                    .map(|(_, marker)| marker);
                let dw = it.detail.width();
                let lw = inner_w.saturating_sub(dw + 2);
                let path = match &it.kind {
                    crate::app::ItemKind::Track(p) | crate::app::ItemKind::PlaylistEntry { path: p, .. } => Some(p),
                    crate::app::ItemKind::QueueEntry(i) => app.queue.get(*i),
                    _ => None,
                };
                let favorite = if path.is_some_and(|p| app.favorites.contains(p)) {
                    "★ "
                } else {
                    ""
                };
                let queue_marker = match it.kind {
                    crate::app::ItemKind::QueueEntry(i) if app.current == Some(i) => "▶ ",
                    crate::app::ItemKind::QueueEntry(_) => "  ",
                    _ => "",
                };
                let label = if marker.is_some() || !favorite.is_empty() || !queue_marker.is_empty() {
                    truncate(
                        &format!("{}{favorite}{queue_marker}{}", marker.unwrap_or_default(), it.label),
                        lw,
                    )
                } else {
                    truncate(&it.label, lw)
                };
                let pad = inner_w.saturating_sub(label.width() + dw);
                let playing = match &it.kind {
                    crate::app::ItemKind::Track(p) => app.status.path.as_ref() == Some(p),
                    crate::app::ItemKind::QueueEntry(i) => app.current == Some(*i),
                    _ => false,
                };
                let style = if playing {
                    Style::default().fg(th().accent).bold()
                } else {
                    Style::default()
                };
                let item = ListItem::new(Line::from(vec![
                    Span::styled(label, style),
                    Span::raw(" ".repeat(pad)),
                    Span::styled(it.detail.clone(), Style::default().fg(th().dim)),
                ]));
                if marker.is_some() { item.style(th().sel()) } else { item }
            })
            .collect()
    };
    let mut list_items = list_items;
    if app.tracks.is_empty() && !items.is_empty() && level.nav == Nav::Home {
        // A hint below the menu items; it cannot be selected because move_sel is bounded by the item count.
        let hint = if app.roots.is_empty() {
            app.t("empty_library_hint")
        } else if app.scanning() {
            app.t("scanning_hint")
        } else {
            app.t("no_audio_hint")
        };
        list_items.push(ListItem::new(""));
        list_items.push(ListItem::new(Line::from(Span::styled(
            hint,
            Style::default().fg(th().warn),
        ))));
    }
    let mut state = ListState::default().with_selected(active.then_some(sel - first));
    let list = List::new(list_items)
        .block(block(&title))
        .highlight_style(th().sel())
        .highlight_symbol("› ");
    f.render_stateful_widget(list, area, &mut state);
    app.mouse.rows(panel, inside(area), first + state.offset(), items.len());
    if active && depth > 1 {
        app.mouse.add(Rect::new(area.x, area.y, area.width, 1), Target::Back);
    }
}

fn inside(area: Rect) -> Rect {
    area.inner(ratatui::layout::Margin::new(1, 1))
}

fn info_track(app: &mut App) -> (Option<crate::library::Track>, bool) {
    let track = app.current_track().cloned();
    let playing = track.is_some();
    let t = track.or_else(|| match app.selected_item().map(|i| i.kind) {
        Some(crate::app::ItemKind::Track(p)) => app.track(&p).cloned(),
        _ => None,
    });
    (t, playing)
}

fn track_lines(app: &App, t: &crate::library::Track, playing: bool) -> Vec<Line<'static>> {
    let th = th();
    let kv = |k: &str, v: String| {
        Line::from(vec![
            Span::styled(format!("{k}: "), Style::default().fg(th.dim)),
            Span::styled(v, Style::default().fg(th.fg)),
        ])
    };
    let mut lines = vec![
        Line::from(Span::styled(t.title.clone(), Style::default().fg(th.fg).bold())),
        kv(app.t("artist"), t.artist.clone()),
        kv(app.t("album"), t.album.clone()),
        kv(app.t("disc_track"), format!("{} / {}", t.disc, t.track_no)),
        kv(
            app.t("file"),
            format!(
                "{} · {} {} · {} Hz · {} {}",
                t.codec,
                t.bits,
                app.t("bit"),
                t.sample_rate,
                t.channels,
                app.t("ch")
            ),
        ),
    ];
    if t.is_hires() {
        lines.push(Line::from(Span::styled("Hi-Res", Style::default().fg(th.warn).bold())));
    }
    if let (Some(src), true) = (&app.status.source, playing) {
        lines.push(kv(
            app.t("decoder"),
            format!(
                "{} {}",
                src.sample_format,
                src.bits_per_sample.map(|b| format!("{b} bit")).unwrap_or_default()
            ),
        ));
    }
    if let Some(c) = &app.cover {
        let src = match c.source {
            crate::cover::CoverSource::Manual => app.t("cover_src_manual"),
            crate::cover::CoverSource::Tag => app.t("cover_src_tag"),
            crate::cover::CoverSource::Folder => app.t("cover_src_folder"),
            crate::cover::CoverSource::Cache => app.t("cover_src_cache"),
            crate::cover::CoverSource::Online => "Cover Art Archive",
            crate::cover::CoverSource::None => {
                if c.candidates.len() > 1 {
                    app.t("cover_src_ambiguous")
                } else {
                    app.t("cover_src_none")
                }
            }
        };
        lines.push(Line::from(Span::styled(
            format!("{}: {src}", app.t("cover")),
            Style::default().fg(th.dim),
        )));
    }
    lines
}

fn backend(app: &App) -> Backend {
    let backend = art::choose_backend(app.settings.appearance.images, app.art.detected());
    if app.output_picker && matches!(backend, Backend::Graphics(_)) {
        return Backend::Halfblocks;
    }
    backend
}

/// Returns whether this panel displayed the current track title.
fn draw_info(f: &mut Frame, app: &mut App, area: Rect) -> bool {
    match app.settings.appearance.layout {
        LayoutStyle::Vinyl => draw_info_vinyl(f, app, area),
        LayoutStyle::Hifi => draw_info_hifi(f, app, area),
        LayoutStyle::Minimal => draw_info_minimal(f, app, area),
        LayoutStyle::LyricsFocus => draw_lyrics_focus(f, app, area),
        LayoutStyle::QueueFocus => draw_info_minimal(f, app, area),
        LayoutStyle::AlbumBrowser => {
            super::layouts::albums(f, app, area);
            false
        }
        LayoutStyle::WaveformDeck => super::layouts::waveform(f, app, area),
        LayoutStyle::Cassette => super::cassette::draw(f, app, area),
    }
}

pub(super) fn spectrum(f: &mut Frame, app: &mut App, area: Rect) {
    if area.height >= 2 {
        app.update_visual();
        let bars = app.analyzer.bars.clone();
        SpectrumWidget {
            bars: &bars,
            peaks: None,
        }
        .render(area, f.buffer_mut());
    }
}

/// Vinyl: a spinning record with track details below.
fn draw_info_vinyl(f: &mut Frame, app: &mut App, area: Rect) -> bool {
    let b = block(app.t("layout_vinyl"));
    let inner = b.inner(area);
    f.render_widget(b, area);
    if inner.height < 3 {
        return false;
    }
    let (track, playing) = info_track(app);
    let text_h = 8u16.min(inner.height / 2);
    let spec_h = if inner.height > 26 { 4 } else { 0 };
    let parts = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(text_h),
        Constraint::Length(spec_h),
    ])
    .split(inner);
    let be = backend(app);
    let animated = art::vinyl_animated(
        app.settings.appearance.vinyl_motion,
        be,
        app.settings.visual.reduce_motion,
    );
    let is_playing = app.status.state == PlayState::Playing;
    let label = track
        .as_ref()
        .map(|t| t.album.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "XX".into());
    let t = th();
    app.art.render_vinyl(
        f,
        parts[0],
        be,
        animated,
        is_playing,
        &t,
        &truncate(&label, parts[0].width.saturating_sub(6) as usize),
    );
    match &track {
        Some(tr) => f.render_widget(
            Paragraph::new(track_lines(app, tr, playing)).wrap(Wrap { trim: true }),
            parts[1],
        ),
        None => f.render_widget(
            Paragraph::new(app.t("nothing_playing"))
                .style(Style::default().fg(t.dim))
                .alignment(Alignment::Center),
            parts[1],
        ),
    }
    spectrum(f, app, parts[2]);
    playing && !parts[1].is_empty()
}

/// Minimal: a static square cover without a decorative border, with text below.
fn draw_info_minimal(f: &mut Frame, app: &mut App, area: Rect) -> bool {
    let (track, playing) = info_track(app);
    let inner = Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(2),
        ..area
    };
    let parts = Layout::vertical([Constraint::Min(3), Constraint::Length(1), Constraint::Length(3)]).split(inner);
    let be = backend(app);
    let t = th();
    let rm = app.settings.visual.reduce_motion;
    let ph = app.t("no_cover");
    app.art.render_cover(f, parts[0], be, &t, rm, ph);
    if let Some(tr) = &track {
        let lines = vec![
            Line::from(Span::styled(tr.title.clone(), Style::default().fg(t.fg).bold())).centered(),
            Line::from(Span::styled(
                format!(
                    "{} — {}",
                    if tr.artist.is_empty() {
                        app.unknown_artist()
                    } else {
                        tr.artist.clone()
                    },
                    tr.album
                ),
                Style::default().fg(t.dim),
            ))
            .centered(),
            Line::from(Span::styled(
                format!("{} {}/{}", tr.codec, tr.bits, tr.sample_rate as f32 / 1000.0),
                Style::default().fg(t.dim),
            ))
            .centered(),
        ];
        f.render_widget(Paragraph::new(lines), parts[2]);
    } else {
        f.render_widget(
            Paragraph::new(Line::from(app.t("nothing_playing")).centered()).style(Style::default().fg(t.dim)),
            parts[2],
        );
    }
    playing && !parts[2].is_empty()
}

// 3×3 segmented digits (original design for the 90s Hi-Fi layout).
const SEG: [[&str; 3]; 10] = [
    ["┏━┓", "┃ ┃", "┗━┛"],
    ["  ┓", "  ┃", "  ┻"],
    ["╺━┓", "┏━┛", "┗━╸"],
    ["╺━┓", " ━┫", "╺━┛"],
    ["╻ ╻", "┗━┫", "  ╹"],
    ["┏━╸", "┗━┓", "╺━┛"],
    ["┏━╸", "┣━┓", "┗━┛"],
    ["╺━┓", "  ┃", "  ╹"],
    ["┏━┓", "┣━┫", "┗━┛"],
    ["┏━┓", "┗━┫", "╺━┛"],
];

/// Segmented MM:SS timer: unlit segments form dim figure eights, like an LCD.
pub fn draw_segment_time(buf: &mut Buffer, x: u16, y: u16, text: &str, lit: Style, unlit: Style) -> u16 {
    let mut cx = x;
    for ch in text.chars() {
        if ch == ':' {
            for (r, s) in ["  ", "▪ ", "▪ "].iter().enumerate() {
                buf.set_string(cx, y + r as u16, s, lit);
            }
            cx += 2;
            continue;
        }
        let Some(d) = ch.to_digit(10) else { continue };
        for r in 0..3 {
            buf.set_string(cx, y + r as u16, SEG[8][r], unlit);
            for (i, c) in SEG[d as usize][r].chars().enumerate() {
                if c != ' ' {
                    buf.set_string(cx + i as u16, y + r as u16, c.to_string(), lit);
                }
            }
        }
        cx += 4;
    }
    cx - x
}

fn vu_line(label: &str, peak: f32, width: u16, t: &Theme) -> Line<'static> {
    let db = if peak <= 1e-6 { -60.0 } else { 20.0 * peak.log10() };
    let w = (width as usize).saturating_sub(12).max(8);
    // Scale from −40 to +3 dB; the 0 dB mark is at 40/43 of the width.
    let frac = ((db + 40.0) / 43.0).clamp(0.0, 1.0);
    let n = (frac * w as f32).round() as usize;
    let zero = (40.0 / 43.0 * w as f32) as usize;
    let mut spans = vec![Span::styled(format!("{label} "), Style::default().fg(t.dim))];
    for i in 0..w {
        let c = if i >= zero {
            t.err
        } else if i + w / 6 >= zero {
            t.warn
        } else {
            t.accent
        };
        let (sym, st) = if i < n {
            ("▮", Style::default().fg(c))
        } else {
            ("▯", Style::default().fg(t.faint))
        };
        spans.push(Span::styled(sym, st));
    }
    spans.push(Span::styled(
        if db <= -59.0 {
            "   -∞".to_string()
        } else {
            format!(" {db:>+4.0}")
        },
        Style::default().fg(t.dim),
    ));
    Line::from(spans)
}

/// 90s Hi-Fi: monospaced display, segmented timer, and L/R VU meters.
fn draw_info_hifi(f: &mut Frame, app: &mut App, area: Rect) -> bool {
    let t = th();
    let b = block("XX-90 DIGITAL").border_type(BorderType::Double);
    let inner = b.inner(area);
    f.render_widget(b, area);
    if inner.height < 6 || inner.width < 24 {
        let (track, playing) = info_track(app);
        let s = track.map(|t| t.title).unwrap_or_default();
        f.render_widget(Paragraph::new(truncate(&s, inner.width as usize)), inner);
        return playing && !inner.is_empty();
    }
    let (track, playing) = info_track(app);
    let show_cover = inner.width >= 56 && inner.height >= 14;
    let cols = if show_cover {
        Layout::horizontal([Constraint::Length(inner.height.min(16) * 2), Constraint::Min(20)]).split(inner)
    } else {
        Layout::horizontal([Constraint::Length(0), Constraint::Min(20)]).split(inner)
    };
    if show_cover {
        let be = backend(app);
        let rm = app.settings.visual.reduce_motion;
        let ph = app.t("no_cover");
        let ca = Rect {
            height: cols[0].width / 2,
            ..cols[0]
        };
        app.art.render_cover(f, ca, be, &t, rm, ph);
    }
    let d = cols[1];
    let disp = Rect {
        x: d.x + 1,
        width: d.width.saturating_sub(1),
        ..d
    };
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(3),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
    ])
    .split(disp);
    let lcd = Style::default().fg(t.accent).bg(t.panel);
    let w = disp.width as usize;
    // Display status line.
    let state = match app.status.state {
        PlayState::Playing => "PLAY",
        PlayState::Paused => "PAUSE",
        PlayState::Stopped => "STOP",
    };
    let tn = track
        .as_ref()
        .map(|t| format!("TRK {:02}", t.track_no))
        .unwrap_or_else(|| "TRK --".into());
    let mode = if app.dop_active() {
        "DoP"
    } else if app.settings.bit_perfect {
        "BIT-PERFECT"
    } else if app.settings.output_mode == OutputMode::Direct {
        "DIRECT"
    } else {
        "DSP"
    };
    let head = format!(
        " {state:<6}{tn}  {mode}{}",
        if app.settings.eq.enabled && mode == "DSP" {
            "  EQ"
        } else {
            ""
        }
    );
    f.render_widget(Paragraph::new(format!("{head:<w$}")).style(lcd), rows[0]);
    // Segmented timer.
    f.render_widget(Block::default().style(Style::default().bg(t.panel)), rows[1]);
    let pos = app.engine.position();
    let secs = if pos.is_finite() { pos.max(0.0) as u64 } else { 0 };
    let time = format!("{:02}:{:02}", (secs / 60).min(99), secs % 60);
    let tw = draw_segment_time(
        f.buffer_mut(),
        rows[1].x + 1,
        rows[1].y,
        &time,
        lcd.bold(),
        Style::default().fg(t.faint).bg(t.panel),
    );
    let dur = app.status.duration.unwrap_or(0.0);
    let rest = format!("/ {}", fmt_time(dur));
    if (tw as usize + rest.len() + 3) < w {
        f.buffer_mut().set_string(
            rows[1].x + tw + 2,
            rows[1].y + 2,
            &rest,
            Style::default().fg(t.dim).bg(t.panel),
        );
    }
    // Monospaced uppercase scrolling text.
    let title = track
        .as_ref()
        .map(|tr| {
            format!(
                "{} — {}",
                if tr.artist.is_empty() {
                    app.unknown_artist()
                } else {
                    tr.artist.clone()
                },
                tr.title
            )
        })
        .unwrap_or_else(|| app.t("nothing_playing").to_string())
        .to_uppercase();
    f.render_widget(
        Paragraph::new(format!(" {:<w$}", truncate(&title, w.saturating_sub(2)))).style(lcd),
        rows[2],
    );
    let fmt = track
        .as_ref()
        .map(|tr| {
            format!(
                " {} {}BIT {:.1}KHZ {}CH",
                tr.codec.to_uppercase(),
                tr.bits,
                tr.sample_rate as f32 / 1000.0,
                tr.channels
            )
        })
        .unwrap_or_default();
    f.render_widget(
        Paragraph::new(format!("{fmt:<w$}")).style(Style::default().fg(t.dim).bg(t.panel)),
        rows[3],
    );
    f.render_widget(Paragraph::new(vu_line("L", app.meter_l, disp.width, &t)), rows[5]);
    f.render_widget(Paragraph::new(vu_line("R", app.meter_r, disp.width, &t)), rows[6]);
    spectrum(f, app, rows[7]);
    playing && rows[2].width > 2 && rows[2].height != 0
}

fn state_icon(s: PlayState) -> &'static str {
    match s {
        PlayState::Playing => "▶",
        PlayState::Paused => "⏸",
        PlayState::Stopped => "■",
    }
}

pub fn source_line(app: &App) -> String {
    match &app.status.source {
        Some(s) => {
            // Some decoders (ALAC) do not report bit depth; use file metadata instead.
            let bits = s
                .bits_per_sample
                .or_else(|| app.current_track().map(|t| t.bits).filter(|b| *b > 0))
                .map(|b| format!("{b} {} · ", app.t("bit")))
                .unwrap_or_default();
            format!(
                "{} {}{} Hz · {} {}",
                s.codec,
                bits,
                s.dsd_rate.unwrap_or(s.sample_rate),
                s.channels,
                app.t("ch")
            )
        }
        None => "—".into(),
    }
}

pub fn output_line(app: &App) -> String {
    match &app.status.output {
        Some(o) => {
            use crate::audio::output::Access;
            let mode = match o.access {
                #[cfg(windows)]
                Access::Exclusive if o.sample_format.starts_with("DoP ") => "Exclusive · ",
                #[cfg(windows)]
                Access::Exclusive if o.exact_bits.is_some() => "Bit-perfect · Exclusive · ",
                Access::Exclusive => "Exclusive · ",
                #[cfg(all(windows, feature = "asio"))]
                Access::Asio => "ASIO · ",
                Access::Shared => "Shared · ",
                Access::Other => "",
            };
            let rs = match o.resampled_from {
                Some(from) => format!(" · {} {from}→{}", app.t("resampler"), o.sample_rate),
                None => String::new(),
            };
            format!(
                "{mode}{} Hz · {} · {} {} · {}{rs}",
                o.sample_rate,
                o.sample_format,
                o.channels,
                app.t("ch"),
                o.device_name
            )
        }
        None => app.t("no_output").into(),
    }
}

fn take_columns(row: &mut Rect, width: u16) -> Rect {
    let width = row.width.min(width);
    let area = Rect::new(row.x, row.y, width, row.height);
    row.x += width;
    row.width -= width;
    area
}

// Produce hit areas from the same terminal columns that are actually drawn.
fn control(f: &mut Frame, row: &mut Rect, text: &str, style: Style) -> Rect {
    let area = take_columns(row, text.width() as u16);
    if !area.is_empty() {
        f.buffer_mut()
            .set_stringn(area.x, area.y, text, area.width as usize, style);
    }
    area
}

fn align_controls(row: Rect, width: u16, position: ControlAlignment) -> Rect {
    let space = row.width - width;
    let offset = match position {
        ControlAlignment::Left => 0,
        ControlAlignment::Center => space / 2,
        ControlAlignment::Right => space,
    };
    Rect::new(row.x + offset, row.y, width, row.height)
}

fn place_controls(
    row: Rect,
    playback_width: u16,
    volume_width: u16,
    playback: ControlAlignment,
    volume: ControlAlignment,
) -> (Rect, Rect) {
    if volume_width == 0 {
        return (align_controls(row, playback_width, playback), Rect::default());
    }
    if playback == volume {
        let mut group = align_controls(row, playback_width + 1 + volume_width, playback);
        let buttons = take_columns(&mut group, playback_width);
        take_columns(&mut group, 1);
        return (buttons, group);
    }

    let buttons = align_controls(row, playback_width, playback);
    let volume_controls = align_controls(row, volume_width, volume);
    let playback_first = playback < volume;
    let (mut first, mut second) = if playback_first {
        (buttons, volume_controls)
    } else {
        (volume_controls, buttons)
    };
    // Move a centered group just enough to fit next to an edge-aligned group.
    first.x = first.x.min(row.right() - first.width - second.width - 1);
    second.x = second.x.max(first.right() + 1);
    if playback_first {
        (first, second)
    } else {
        (second, first)
    }
}

fn volume_picker_area(area: Rect) -> Option<Rect> {
    let width = area.width.saturating_sub(2).min(VOLUME_POSITIONS);
    if width == 0 {
        return None;
    }
    let height = VOLUME_POSITIONS.div_ceil(width) + 2;
    (height <= area.height).then(|| centered(area, width + 2, height))
}

fn draw_volume_picker(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(area) = volume_picker_area(area).filter(|_| super::mouse::volume_enabled(app)) else {
        app.mouse.volume_picker = false;
        app.mouse.cancel();
        return;
    };
    app.mouse.clear();
    let t = th();
    let volume = super::mouse::volume_thumb(app.settings.volume, VOLUME_POSITIONS);
    let panel = block(&format!("{} · {volume}%", app.t("set_volume")))
        .title_bottom(Line::from(" Esc ").right_aligned())
        .style(t.base());
    let track = panel.inner(area);
    f.render_widget(Clear, area);
    f.render_widget(panel, area);
    app.mouse.volume_scroll = area;
    app.mouse.add(track, Target::Volume);
    for point in 0..VOLUME_POSITIONS {
        let x = track.x + point % track.width;
        let y = track.y + point / track.width;
        let cell = &mut f.buffer_mut()[(x, y)];
        match point.cmp(&volume) {
            std::cmp::Ordering::Less => cell.set_symbol("━").set_fg(t.accent),
            std::cmp::Ordering::Equal => cell.set_symbol("●").set_fg(t.fg),
            std::cmp::Ordering::Greater => cell.set_symbol("─").set_fg(t.dim),
        };
    }
}

fn draw_controls(f: &mut Frame, app: &mut App, row: Rect, title: Option<&str>) {
    if row.is_empty() {
        return;
    }
    let t = th();
    let accent = Style::default().fg(t.accent);
    let button_style = accent.bg(t.panel).bold();
    let play = "[  ▶  ]";
    let toggle = if app.status.state == PlayState::Playing {
        "[ || ]"
    } else {
        play
    };
    // Reserve the same columns in both states so the neighboring controls stay put.
    let toggle_padding = (play.width() - toggle.width()) as u16;
    let buttons = [
        ("[|◁]", Target::Previous),
        (toggle, Target::PlayPause),
        ("[▷|]", Target::Next),
    ];
    let button_width =
        (buttons.iter().map(|(text, _)| text.width() as u16 + 1).sum::<u16>() - 1 + toggle_padding).min(row.width);
    let available = row.width.saturating_sub(button_width + 1) as usize;

    // Keep the buttons and percentage visible when a narrow window cannot fit a slider.
    let volume = super::mouse::volume_enabled(app);
    let label = if available >= 33 {
        format!("{} ", app.t("vol"))
    } else {
        String::new()
    };
    let (minus, plus) = if available < 10 { ("−", "+") } else { ("[−]", "[+]") };
    let percent_width = if available >= minus.width() + plus.width() + 4 {
        4
    } else {
        0
    };
    let volume_labels = label.width() + minus.width() + plus.width() + percent_width;
    let slider = match available {
        60.. => 21,
        42.. => 11,
        33.. if title.is_none() => 11,
        _ => 0,
    };
    let volume_label = if volume_picker_area(f.area()).is_some() {
        Target::VolumePicker
    } else {
        Target::VolumeLabel
    };
    let mode = if app.dop_active() {
        "DoP"
    } else if app.settings.bit_perfect {
        "Bit-perfect"
    } else if app.settings.output_mode == OutputMode::Direct {
        "Direct"
    } else if app.settings.eq.enabled {
        "DSP EQ"
    } else {
        "DSP"
    };
    let vol_width = if volume { volume_labels + slider } else { mode.width() }.min(available) as u16;

    let draw_volume = |f: &mut Frame, app: &mut App, mut area: Rect| {
        if !volume {
            control(f, &mut area, mode, accent);
            return;
        }
        app.mouse.volume_scroll = area;
        app.mouse.add(control(f, &mut area, &label, accent), volume_label);
        app.mouse
            .add(control(f, &mut area, minus, button_style), Target::VolumeStep(-1));
        if slider > 0 {
            let index = usize::from(super::mouse::volume_thumb(app.settings.volume, slider as u16));
            let mut track = take_columns(&mut area, slider as u16);
            app.mouse.add(track, volume_label);
            control(f, &mut track, &"━".repeat(index), accent);
            control(f, &mut track, "●", Style::default().fg(t.fg).bold());
            control(
                f,
                &mut track,
                &"─".repeat(slider - 1 - index),
                Style::default().fg(t.dim),
            );
        }
        app.mouse
            .add(control(f, &mut area, plus, button_style), Target::VolumeStep(1));
        if percent_width != 0 {
            let percent = format!("{:>3}%", (app.settings.volume * 100.0).round());
            app.mouse.add(control(f, &mut area, &percent, accent), volume_label);
        }
    };

    let appearance = &app.settings.appearance;
    let (buttons_area, volume_area) = place_controls(
        row,
        button_width,
        vol_width,
        appearance.playback_alignment,
        appearance.volume_alignment,
    );
    let mut button_row = buttons_area;
    for (text, target) in buttons {
        if button_row.width < text.width() as u16 {
            break;
        }
        let style = if target == Target::PlayPause {
            t.badge()
        } else {
            button_style
        };
        app.mouse.add(control(f, &mut button_row, text, style), target);
        if target == Target::PlayPause {
            take_columns(&mut button_row, toggle_padding);
        }
        take_columns(&mut button_row, 1);
    }
    if !volume_area.is_empty() {
        draw_volume(f, app, volume_area);
    }

    // Use the largest space between or outside the control groups for the track title and status.
    let mut groups = [buttons_area, volume_area];
    groups.sort_unstable_by_key(|group| group.x);
    let mut end = row.x;
    let mut free = Rect::new(row.x, row.y, 0, row.height);
    for group in groups.into_iter().filter(|group| !group.is_empty()) {
        let gap = group.x.saturating_sub(end);
        if gap > free.width {
            free = Rect::new(end, row.y, gap, row.height);
        }
        end = group.right();
    }
    if row.right() - end > free.width {
        free = Rect::new(end, row.y, row.right() - end, row.height);
    }
    let mut row = free.inner(ratatui::layout::Margin::new(1, 0));
    let repeat = match app.repeat {
        Repeat::Off => "⟳ off",
        Repeat::All => "⟳ all",
        Repeat::One => "⟳ one",
    };
    let mut badges = format!("{}{repeat}", if app.shuffle { "⇄ shuffle  " } else { "" });
    if volume {
        badges.push_str("  ");
        badges.push_str(mode);
    }
    let min_title = if title.is_some() { 14 } else { 0 };
    if row.width as usize >= badges.width() + min_title {
        row.width -= badges.width() as u16;
        let mut right = Rect::new(row.right(), row.y, badges.width() as u16, 1);
        control(f, &mut right, &badges, accent);
        row.width = row.width.saturating_sub(1);
    }
    if let Some(title) = title {
        let text = format!("{} {title}", state_icon(app.status.state));
        let text = truncate(&text, row.width as usize);
        control(f, &mut row, &text, t.base().bold());
    }
}

fn draw_progress(f: &mut Frame, app: &mut App, area: Rect) {
    if area.is_empty() {
        return;
    }
    let dur = app.seek_duration().unwrap_or_default();
    let preview = app.mouse.seek_preview(app.status.path.as_deref());
    let pos = preview.map_or_else(|| app.engine.position(), |ratio| dur * ratio);
    let ratio = if dur > 0.0 { (pos / dur).clamp(0.0, 1.0) } else { 0.0 };
    let clip = app.clip_until.is_some_and(|t| Instant::now() < t);
    let label = format!(
        "{} / {}{}",
        fmt_time(pos),
        fmt_time(dur),
        if clip { "  CLIP" } else { "" }
    );
    f.render_widget(
        Gauge::default()
            .ratio(ratio)
            .label(truncate(&label, area.width as usize))
            .gauge_style(
                Style::default()
                    .fg(if clip { Color::Red } else { th().accent })
                    .bg(th().faint),
            ),
        area,
    );
    if dur > 0.0 && area.width > 1 && app.status.state != PlayState::Stopped {
        app.mouse.add(area, Target::Seek);
    }
}

fn transport_title(app: &App) -> String {
    let title = match app.current_track() {
        Some(t) => format!(
            "{} — {}",
            t.title,
            if t.artist.is_empty() {
                app.unknown_artist()
            } else {
                t.artist.clone()
            }
        ),
        None => app
            .status
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| app.t("nothing_playing").into()),
    };
    if app.status.path.as_ref().is_some_and(|p| app.favorites.contains(p)) {
        format!("★ {title}")
    } else {
        title
    }
}

pub(super) fn draw_transport(f: &mut Frame, app: &mut App, area: Rect, show_title: bool) {
    let title = show_title.then(|| transport_title(app));
    // In a narrow panel the title fits better in the top border.
    let narrow = area.width < 43;
    let b = if let Some(title) = title.as_deref().filter(|_| narrow) {
        let header = format!("{} {title}", state_icon(app.status.state));
        block(&truncate(&header, area.width.saturating_sub(4) as usize))
    } else {
        block(app.t("transport"))
    };
    let inner = b.inner(area);
    f.render_widget(b, area);
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Length(1), Constraint::Length(1)]).split(inner);
    draw_controls(f, app, rows[0], title.as_deref().filter(|_| !narrow));
    draw_progress(f, app, rows[1]);
    draw_output_control(f, app, rows[2], true);
}

fn draw_output_control(f: &mut Frame, app: &mut App, mut row: Rect, show_source: bool) {
    let dim = Style::default().fg(th().dim);
    if show_source && row.width >= 32 {
        let source = format!("{} {}", app.t("src"), source_line(app));
        let prefix = format!("{}  │  ", truncate(&source, (row.width / 2 - 5) as usize));
        control(f, &mut row, &prefix, dim);
    }
    let mut output = row;
    let label = format!("{} ▾ ", app.t("out"));
    control(f, &mut row, &label, Style::default().fg(th().accent).bold());
    let mut detail = output_line(app);
    if show_source
        && !app.settings.bit_perfect
        && app.settings.replaygain != ReplayGainMode::Off
        && app.settings.output_mode == OutputMode::Dsp
    {
        detail.push_str(&format!("  │  RG {:+.1} dB", app.rg_applied_db));
    }
    let detail = truncate(&detail, row.width as usize);
    control(f, &mut row, &detail, dim);
    output.width -= row.width;
    app.mouse.add(output, Target::OutputPicker);
}

fn draw_output_picker(f: &mut Frame, app: &mut App, area: Rect) {
    if area.height < 3 || area.width < 5 {
        app.close_output_picker();
        return;
    }
    let count = app.devices.len() + 1;
    let summaries = if area.height >= 5 { 2 } else { 0 };
    let height = (count + 2 + usize::from(summaries)).min(area.height as usize) as u16;
    let rect = centered(area, 76, height);
    let panel = block(app.t("set_device"))
        .title_bottom(Line::from(" ↑↓ · Enter · F5 · Esc ").right_aligned())
        .style(th().base());
    let mut list = panel.inner(rect);
    f.render_widget(Clear, rect);
    f.render_widget(panel, rect);

    if summaries > 0 {
        let active = app
            .status
            .output
            .as_ref()
            .map_or(app.t("no_output"), |o| &o.device_name);
        let profile = app.settings.loaded_profile_device().map_or("—", |id| {
            app.devices.iter().find(|d| d.id == id).map_or(id, |d| &d.name)
        });
        let text = [
            format!("{} · {active}", app.t("output_active")),
            format!("{} · {profile}", app.t("output_profile")),
        ];
        for (row, line) in list.rows().zip(text) {
            f.render_widget(
                Paragraph::new(truncate(&line, row.width as usize)).style(Style::default().fg(th().accent)),
                row,
            );
        }
        list.y += summaries;
        list.height -= summaries;
    }

    let item = |name: &str, chosen: bool| {
        let mark = if chosen { "✓ " } else { "  " };
        ListItem::new(format!(
            "{mark}{}",
            truncate(name, list.width.saturating_sub(4) as usize)
        ))
    };
    let items = std::iter::once(item(app.t("default_device"), app.settings.device.is_none())).chain(
        app.devices
            .iter()
            .map(|d| item(&d.name, app.settings.device.as_ref() == Some(&d.id))),
    );
    let mut state = app.mouse.state(Panel::Outputs, Some(app.device_sel), count, list);
    f.render_stateful_widget(
        List::new(items)
            .highlight_style(th().sel())
            .highlight_spacing(HighlightSpacing::Always)
            .highlight_symbol("› "),
        list,
        &mut state,
    );
    app.mouse.rows(Panel::Outputs, list, state.offset(), count);
}

fn draw_lyrics(f: &mut Frame, app: &mut App, area: Rect) {
    let rows = Layout::vertical([Constraint::Min(3), Constraint::Length(5), Constraint::Length(1)]).split(area);
    let title = app
        .current_track()
        .map(|t| format!("{} · {}", t.artist, t.title))
        .unwrap_or_default();
    let b = block(&format!("{}   {}   · Esc", app.t("act_lyrics"), title));
    let inner = b.inner(rows[0]);
    f.render_widget(b, rows[0]);
    draw_lyrics_lines(f, app, inner);
    draw_transport(f, app, rows[1], true);
    draw_status(f, app, rows[2]);
}

fn draw_lyrics_focus(f: &mut Frame, app: &App, area: Rect) -> bool {
    let panel = block(app.t("layout_lyrics_focus"));
    let inner = panel.inner(area);
    f.render_widget(panel, area);
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).split(inner);
    let track = app.current_track();
    let title = match track {
        Some(track) if !track.artist.is_empty() => format!("{} · {}", track.artist, track.title),
        Some(track) => track.title.clone(),
        None => app.t("nothing_playing").into(),
    };
    f.render_widget(
        Paragraph::new(truncate(&title, rows[0].width as usize))
            .centered()
            .style(Style::default().fg(th().fg).bold()),
        rows[0],
    );
    draw_lyrics_lines(f, app, rows[1]);
    track.is_some() && !rows[0].is_empty()
}

fn draw_lyrics_lines(f: &mut Frame, app: &App, inner: Rect) {
    let lines = &app.lyrics.lines;
    if lines.is_empty() {
        let hint = if app.status.path.is_some() {
            app.t("lyrics_missing")
        } else {
            app.t("nothing_playing")
        };
        f.render_widget(
            Paragraph::new(hint)
                .centered()
                .wrap(Wrap { trim: true })
                .style(Style::default().fg(th().dim)),
            inner,
        );
    } else {
        let active = app.lyrics.active(app.engine.position());
        let center = inner.height as isize / 2;
        let focus = active.map_or(-1, |i| i as isize);
        let visible: Vec<Line> = (0..inner.height)
            .map(|row| {
                let index = focus + row as isize - center;
                let Some((_, text)) = lines.get(index as usize) else {
                    return Line::default();
                };
                let style = if index == focus {
                    Style::default().fg(th().accent).bold()
                } else if (index - focus).abs() <= 2 {
                    Style::default().fg(th().fg)
                } else {
                    Style::default().fg(th().dim)
                };
                Line::styled(truncate(text, inner.width as usize), style).centered()
            })
            .collect();
        f.render_widget(Paragraph::new(visible), inner);
    }
}

fn draw_status(f: &mut Frame, app: &App, area: Rect) {
    let text = if let Some(m) = app.current_message() {
        Span::styled(m, Style::default().fg(th().warn))
    } else if let Some(p) = app.import_progress.as_deref().or(app.scan_progress.as_deref()) {
        Span::styled(p, Style::default().fg(th().accent))
    } else if app.screen == Screen::Main && app.level().nav == Nav::Queue {
        Span::styled(app.t("hint_queue_reorder"), Style::default().fg(th().dim))
    } else {
        Span::styled(app.t("hint_main"), Style::default().fg(th().dim))
    };
    let mut spans = Vec::new();
    if let Some(seconds) = app.sleep_remaining {
        spans.push(Span::styled(
            format!("◷ {}  ", fmt_time(seconds as f64)),
            Style::default().fg(th().accent).bold(),
        ));
    }
    spans.push(text);
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

// ---------------------------------------------------------------- cover art and spectrum

pub struct SpectrumWidget<'a> {
    pub bars: &'a [f32],
    pub peaks: Option<&'a [f32]>,
}

const EIGHTHS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

fn bar_color(level: f32) -> Color {
    if level > 0.85 {
        Color::Red
    } else if level > 0.65 {
        Color::Yellow
    } else {
        Color::Green
    }
}

impl Widget for SpectrumWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let n = self.bars.len();
        if n == 0 || area.width == 0 || area.height == 0 {
            return;
        }
        let bw = (area.width as usize / n).max(1);
        let gap = if bw >= 3 { 1 } else { 0 };
        let total = (bw * n).min(area.width as usize);
        let x0 = area.x + ((area.width as usize - total) / 2) as u16;
        let h = area.height as f32;
        for (i, &v) in self.bars.iter().enumerate() {
            let x = x0 as usize + i * bw;
            if x + bw - gap > (area.x + area.width) as usize {
                break;
            }
            let units = (v.clamp(0.0, 1.0) * h * 8.0).round() as i32;
            for row in 0..area.height {
                let y = area.y + area.height - 1 - row;
                let rem = units - row as i32 * 8;
                let sym = EIGHTHS[rem.clamp(0, 8) as usize];
                let level = (row as f32 + 1.0) / h;
                for dx in 0..(bw - gap) {
                    if let Some(cell) = buf.cell_mut(((x + dx) as u16, y)) {
                        cell.set_symbol(sym).set_fg(bar_color(level));
                    }
                }
            }
            if let Some(peaks) = self.peaks {
                let p = peaks.get(i).copied().unwrap_or(0.0);
                let row = ((p * h).ceil() as u16).clamp(1, area.height) - 1;
                let y = area.y + area.height - 1 - row;
                if p > 0.02 {
                    for dx in 0..(bw - gap) {
                        if let Some(cell) = buf.cell_mut(((x + dx) as u16, y))
                            && cell.symbol() == " "
                        {
                            cell.set_symbol("▔").set_fg(Color::Gray);
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- compact and demo modes

fn draw_mini(f: &mut Frame, app: &mut App, area: Rect, demo: bool) {
    let t = app.demo_t0.elapsed().as_secs_f64();
    let bars: Vec<f32> = if demo {
        visual::demo_bars(
            t,
            app.settings.visual.bands.min(area.width as usize / 2).max(4),
            app.settings.visual.reduce_motion,
        )
    } else {
        app.update_visual();
        app.analyzer.bars.clone()
    };
    let peaks = app.analyzer.peaks().to_vec();
    let title = if demo {
        app.t("demo_title").to_string()
    } else {
        app.current_track()
            .map(|t| t.title.clone())
            .or_else(|| {
                app.status
                    .path
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .map(|s| s.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| app.t("nothing_playing").into())
    };
    // Text fallback for very small windows.
    if area.width < 24 || area.height < 5 {
        if !demo && area.width >= 20 && area.height >= 2 {
            draw_progress(f, app, Rect::new(area.x, area.y, area.width, 1));
            draw_controls(f, app, Rect::new(area.x, area.y + 1, area.width, 1), Some(&title));
            return;
        }
        let line = if demo {
            format!("[{}] {}", app.t("demo_short"), truncate(&title, area.width as usize))
        } else {
            let timer = app
                .sleep_remaining
                .map(|s| format!("◷ {} · ", fmt_time(s as f64)))
                .unwrap_or_default();
            format!(
                "{timer}{} {} / {} {title}",
                state_icon(app.status.state),
                fmt_time(app.engine.position()),
                fmt_time(app.status.duration.unwrap_or(0.0))
            )
        };
        let lines: Vec<Line> = vec![Line::from(truncate(&line, area.width as usize))];
        f.render_widget(Paragraph::new(lines), area);
        return;
    }
    let b = if demo {
        block(app.t("demo_short")).border_style(Style::default().fg(Color::Magenta))
    } else {
        block("XX Player")
    };
    let inner = b.inner(area);
    f.render_widget(b, area);
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(if demo { 0 } else { 1 }),
        Constraint::Length(u16::from(!demo && inner.height >= 4)),
    ])
    .split(inner);
    let w = inner.width as usize;
    let title_style = if demo {
        Style::default().fg(Color::Magenta).bold()
    } else {
        Style::default().bold()
    };
    if demo {
        f.render_widget(Paragraph::new(Span::styled(truncate(&title, w), title_style)), rows[0]);
        f.render_widget(
            Paragraph::new(Span::styled(
                truncate(app.t("demo_note"), w),
                Style::default().fg(th().dim),
            )),
            rows[1],
        );
    } else {
        let timer = app
            .sleep_remaining
            .map(|s| format!("◷ {} · ", fmt_time(s as f64)))
            .unwrap_or_default();
        let title = format!("{timer}{} {title}", state_icon(app.status.state));
        f.render_widget(Paragraph::new(Span::styled(truncate(&title, w), title_style)), rows[0]);
        draw_progress(f, app, rows[1]);
        draw_controls(f, app, rows[3], None);
        draw_output_control(f, app, rows[4], false);
    }
    SpectrumWidget {
        bars: &bars,
        peaks: if demo { None } else { Some(&peaks) },
    }
    .render(rows[2], f.buffer_mut());
}

// ---------------------------------------------------------------- EQ

fn draw_eq(f: &mut Frame, app: &mut App, area: Rect) {
    if app.settings.eq.parametric {
        draw_parametric_eq(f, app, area);
        return;
    }
    let fs = app.dsp_rate();
    let eqs = app.settings.eq.clone();
    let direct = app.settings.bit_perfect || app.settings.output_mode == OutputMode::Direct;
    let title = format!(
        "{} — {}{}",
        app.t("equalizer"),
        app.preset_label(&eqs.preset),
        if !eqs.enabled {
            format!(" [{}]", app.t("bypass"))
        } else {
            String::new()
        }
    );
    let b = block(&title);
    let inner = b.inner(area);
    f.render_widget(b, area);
    if inner.height < 8 || inner.width < 40 {
        f.render_widget(Paragraph::new(app.t("too_small")).wrap(Wrap { trim: true }), inner);
        return;
    }
    let curve_h = if inner.height > 26 {
        8
    } else if inner.height > 20 {
        5
    } else {
        0
    };
    let rows = Layout::vertical([
        Constraint::Min(6),
        Constraint::Length(curve_h),
        Constraint::Length(4),
        Constraint::Length(2),
    ])
    .split(inner);

    // Band sliders.
    let sliders = rows[0];
    let col_w = (sliders.width / BAND_COUNT as u16).max(4);
    let bar_rows = sliders.height.saturating_sub(2);
    let mid = bar_rows / 2;
    for i in 0..BAND_COUNT {
        let x = sliders.x + i as u16 * col_w;
        if x + col_w > sliders.x + sliders.width + 1 {
            break;
        }
        let active = eq::band_active(i, fs);
        app.mouse.add(
            Rect::new(x, sliders.y, col_w, sliders.height).intersection(sliders),
            Target::Band(i),
        );
        let g = eqs.gains_db[i];
        let sel = i == app.eq_sel;
        let color = if !active || !eqs.enabled || direct {
            th().dim
        } else if sel {
            th().accent
        } else {
            Color::Green
        };
        let units = ((g.abs() / GAIN_MAX_DB) * mid as f32).round() as u16;
        let cx = x + col_w / 2;
        for r in 0..bar_rows {
            let y = sliders.y + r;
            let filled = if g >= 0.0 {
                r < mid && r >= mid - units.min(mid)
            } else {
                r > mid && r <= mid + units.min(bar_rows - mid - 1)
            };
            let sym = if r == mid {
                "─"
            } else if filled {
                "█"
            } else {
                "│"
            };
            let style = if filled || r == mid {
                Style::default().fg(color)
            } else {
                Style::default().fg(th().faint)
            };
            if let Some(c) = f.buffer_mut().cell_mut((cx, y)) {
                c.set_symbol(sym).set_style(style);
            }
        }
        let val = if active { format!("{:+.1}", g) } else { "—".into() };
        let hz = if BAND_HZ[i] >= 1000 {
            format!("{}k", BAND_HZ[i] / 1000)
        } else {
            BAND_HZ[i].to_string()
        };
        let st = if sel { th().badge() } else { Style::default().fg(color) };
        let vx = cx.saturating_sub(val.width() as u16 / 2);
        f.buffer_mut().set_string(vx, sliders.y + bar_rows, &val, st);
        let hx = cx.saturating_sub(hz.width() as u16 / 2);
        f.buffer_mut().set_string(
            hx,
            sliders.y + bar_rows + 1,
            &hz,
            Style::default().fg(if active { Color::Gray } else { th().dim }),
        );
    }

    // Frequency response curve.
    if curve_h > 0 {
        let gains = eqs.gains_db;
        let hi = (fs as f64 * 0.49).min(20_000.0);
        let pts: Vec<(f64, f64)> = (0..200)
            .map(|k| {
                let fr = 20.0 * (hi / 20.0f64).powf(k as f64 / 199.0);
                let db = if eqs.enabled {
                    eq::cascade_response_db(&gains, fs, fr)
                } else {
                    0.0
                };
                (fr.log10(), db.clamp(-15.0, 15.0))
            })
            .collect();
        let canvas = Canvas::default()
            .block(
                Block::default()
                    .borders(Borders::TOP)
                    .title(Span::styled(app.t("curve"), Style::default().fg(th().dim))),
            )
            .marker(Marker::Braille)
            .x_bounds([20f64.log10(), 20_000f64.log10()])
            .y_bounds([-15.0, 15.0])
            .paint(move |ctx| {
                ctx.draw(&CLine {
                    x1: 20f64.log10(),
                    y1: 0.0,
                    x2: 20_000f64.log10(),
                    y2: 0.0,
                    color: th().faint,
                });
                ctx.draw(&Points {
                    coords: &pts,
                    color: th().accent,
                });
            });
        f.render_widget(canvas, rows[1]);
    }

    // Preamp, meters, clipping.
    let clip = app.clip_until.is_some_and(|t| Instant::now() < t);
    let lim = app.shared.limiter_gr_db.load();
    let info = vec![
        Line::from(vec![
            Span::styled(format!("{}: ", app.t("preamp")), Style::default().fg(th().dim)),
            Span::raw(format!("{:+.1} dB", eqs.preamp_db)),
            Span::styled(format!("   {}: ", app.t("auto_preamp")), Style::default().fg(th().dim)),
            Span::raw(if eqs.auto_preamp {
                format!("{:+.1} dB", app.auto_preamp_db)
            } else {
                app.t("off").into()
            }),
            Span::styled("   RG: ", Style::default().fg(th().dim)),
            Span::raw(format!("{:+.1} dB", app.rg_applied_db)),
            Span::styled(format!("   {}: ", app.t("total_gain")), Style::default().fg(th().dim)),
            Span::styled(
                if app.settings.bit_perfect {
                    "Bit-perfect".into()
                } else if direct {
                    app.t("bypassed_direct").to_string()
                } else {
                    format!("{:+.1} dB", app.total_gain_db)
                },
                Style::default().bold(),
            ),
        ]),
        meter_line(app.t("meter_pre"), app.meter_pre, inner.width),
        meter_line(app.t("meter_post"), app.meter_post, inner.width),
        Line::from(vec![
            if clip {
                Span::styled(" CLIP ", Style::default().fg(Color::White).bg(Color::Red).bold())
            } else {
                Span::styled(" clip ", Style::default().fg(th().dim))
            },
            Span::raw("  "),
            Span::styled(
                if app.settings.limiter && !direct {
                    format!("{}: −{:.1} dB", app.t("limiter"), lim)
                } else {
                    format!("{}: {}", app.t("limiter"), app.t("off"))
                },
                Style::default().fg(if lim > 0.1 { Color::Yellow } else { th().dim }),
            ),
            Span::raw("  "),
            Span::styled(format!("DSP {} Hz", fs), Style::default().fg(th().dim)),
            Span::raw("  "),
            Span::styled(
                if app.settings.bit_perfect {
                    format!("EQ: {}", app.t("off"))
                } else if direct {
                    app.t("direct_eq_note").to_string()
                } else {
                    app.eq_disabled_reason(app.eq_sel).unwrap_or_default()
                },
                Style::default().fg(th().warn),
            ),
        ]),
    ];
    f.render_widget(Paragraph::new(info), rows[2]);
    f.render_widget(
        Paragraph::new(format!(
            "{} · F6 {} · F7 AutoEQ",
            app.t("hint_eq"),
            app.t("parametric_eq")
        ))
        .style(Style::default().fg(th().dim))
        .wrap(Wrap { trim: true }),
        rows[3],
    );
}

fn meter_line(label: &str, peak: f32, width: u16) -> Line<'static> {
    let db = if peak <= 1e-6 { -90.0 } else { 20.0 * peak.log10() };
    let w = (width as usize).saturating_sub(24).max(10);
    let frac = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    let n = (frac * w as f32).round() as usize;
    let color = if db > -0.1 {
        Color::Red
    } else if db > -6.0 {
        Color::Yellow
    } else {
        Color::Green
    };
    Line::from(vec![
        Span::styled(padded(label, 8), Style::default().fg(th().dim)),
        Span::styled("■".repeat(n), Style::default().fg(color)),
        Span::styled("·".repeat(w - n), Style::default().fg(th().faint)),
        Span::raw(if db < -89.0 {
            "   -∞ dB".to_string()
        } else {
            format!(" {db:>5.1} dB")
        }),
    ])
}

// ---------------------------------------------------------------- settings and other screens

fn setting_value(app: &App, item: SettingItem) -> String {
    let s = &app.settings;
    let on_off = |b: bool| if b { app.t("on") } else { app.t("off") }.to_string();
    let enter = "Enter →".to_string();
    match item {
        SettingItem::Language => s.language.name().into(),
        SettingItem::Volume | SettingItem::Mode if s.bit_perfect => "Bit-perfect".into(),
        SettingItem::Volume => format!("{:.0}%", s.volume * 100.0),
        SettingItem::Sleep => {
            app.sleep_remaining
                .map(|v| fmt_time(v as f64))
                .unwrap_or_else(|| app.t("off").into())
                + " · Enter"
        }
        #[cfg(windows)]
        SettingItem::BitPerfect => format!("{} · Enter", on_off(s.bit_perfect)),
        #[cfg(windows)]
        SettingItem::DsdDop => format!("{} · Enter", on_off(s.dsd_dop)),
        SettingItem::WasapiExclusive => if s.bit_perfect || s.prefer_exclusive() {
            "Exclusive"
        } else {
            "Shared"
        }
        .into(),
        SettingItem::Device => {
            let name = if app.device_sel == 0 {
                app.t("default_device").to_string()
            } else {
                app.devices
                    .get(app.device_sel - 1)
                    .map(|d| d.name.clone())
                    .unwrap_or_default()
            };
            let cur = match &s.device {
                None => app.t("default_device").to_string(),
                Some(id) => app
                    .devices
                    .iter()
                    .find(|d| d.id == *id)
                    .map(|d| d.name.clone())
                    .unwrap_or(id.clone()),
            };
            if name == cur {
                name
            } else {
                format!("{name}  ({}: {cur}, Enter)", app.t("current"))
            }
        }
        SettingItem::Mode => match s.output_mode {
            OutputMode::Dsp => "DSP".into(),
            OutputMode::Direct => "Direct".into(),
        },
        SettingItem::ReplayGain => match s.replaygain {
            ReplayGainMode::Off => app.t("off").into(),
            ReplayGainMode::Track => format!("{} ({:+.1} dB)", app.t("rg_track"), app.rg_applied_db),
            ReplayGainMode::Album => format!("{} ({:+.1} dB)", app.t("rg_album"), app.rg_applied_db),
        },
        SettingItem::Limiter => on_off(s.limiter),
        SettingItem::Crossfeed => app
            .t(["off", "crossfeed_light", "crossfeed_medium", "crossfeed_strong"][s.crossfeed.min(3) as usize])
            .into(),
        SettingItem::AutoPreamp => on_off(s.eq.auto_preamp),
        SettingItem::Filter => filter_label(app).into(),
        SettingItem::AutoScan => on_off(s.library.auto_scan),
        SettingItem::ImportDir => app
            .import_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| app.t("not_set").into()),
        SettingItem::Color => app
            .t(match s.appearance.color {
                ColorScheme::Cyan => "color_cyan",
                ColorScheme::Green => "color_green",
                ColorScheme::Black => "color_black",
                ColorScheme::Pink => "color_pink",
                ColorScheme::Red => "color_red",
                ColorScheme::Purple => "color_purple",
                ColorScheme::ElectricBlue => "color_electric_blue",
                ColorScheme::Mint => "color_mint",
                ColorScheme::Amber => "color_amber",
                ColorScheme::Tangerine => "color_tangerine",
                ColorScheme::Lime => "color_lime",
            })
            .into(),
        SettingItem::Layout => app.t(s.appearance.layout.label_key()).into(),
        SettingItem::PlaybackAlignment | SettingItem::VolumeAlignment => {
            let alignment = if item == SettingItem::PlaybackAlignment {
                s.appearance.playback_alignment
            } else {
                s.appearance.volume_alignment
            };
            app.t(match alignment {
                ControlAlignment::Left => "align_left",
                ControlAlignment::Center => "align_center",
                ControlAlignment::Right => "align_right",
            })
            .into()
        }
        SettingItem::Images => {
            let b = backend(app).label(s.language);
            match s.appearance.images {
                ImageMode::Auto => format!("{} ({b})", app.t("auto")),
                ImageMode::Kitty => "Kitty".into(),
                ImageMode::Sixel => "Sixel".into(),
                ImageMode::Iterm2 => "iTerm2".into(),
                ImageMode::Halfblocks => app.t("img_halfblocks").into(),
                ImageMode::Text => app.t("img_text").into(),
                ImageMode::Off => app.t("off").into(),
            }
        }
        SettingItem::VinylMotion => {
            let m = app.t(match s.appearance.vinyl_motion {
                VinylMotion::Auto => "motion_auto",
                VinylMotion::Frames => "motion_frames",
                VinylMotion::Static => "motion_static",
            });
            let n = app.art.vinyl_frame_count();
            if n > 0 {
                format!("{m} · {n} × {:.1} MB", app.art.vinyl_memory() as f64 / 1048576.0)
            } else {
                m.into()
            }
        }
        SettingItem::CassetteMotion => app
            .t(match s.appearance.cassette_motion {
                CassetteMotion::Off => "off",
                CassetteMotion::Reduced => "cassette_reduced",
                CassetteMotion::Full => "cassette_full",
            })
            .into(),
        SettingItem::Bands => s.visual.bands.to_string(),
        SettingItem::Fps if s.visual.fps == 0 => format!("{} · 30–60 FPS", app.t("auto")),
        SettingItem::Fps => format!("{} fps", s.visual.fps),
        SettingItem::ReduceMotion => on_off(s.visual.reduce_motion),
        SettingItem::Startup => match s.startup_mode {
            StartupMode::Normal => app.t("startup_normal").into(),
            StartupMode::Mini => app.t("startup_mini").into(),
        },
        SettingItem::Folders => format!("{} →", app.roots.len()),
        SettingItem::CoversOnline => {
            if s.covers.online && !s.network.enabled {
                format!("{} ({})", app.t("on"), app.t("network_off"))
            } else {
                on_off(s.covers.online)
            }
        }
        SettingItem::CoverChoose => {
            let n = app.cover.as_ref().map(|c| c.candidates.len()).unwrap_or(0);
            format!("{n} {}  Enter →", app.t("variants"))
        }
        SettingItem::CacheLimit => format!("{} MB", s.covers.cache_limit_mb),
        SettingItem::CacheClear => format!("{:.1} MB  Enter →", app.covers.cache_size() as f64 / 1048576.0),
        SettingItem::Network => on_off(s.network.enabled),
        SettingItem::Contact => {
            if s.network.contact.trim().is_empty() {
                format!("{} ({})", app.t("default"), crate::net::DEFAULT_CONTACT)
            } else {
                s.network.contact.clone()
            }
        }
        SettingItem::Country => s.network.country.clone(),
        SettingItem::OnlyConfirmed => on_off(s.network.only_confirmed_flac),
        SettingItem::ProviderToggle(p) => {
            let t = &s.network.providers;
            let v = match p {
                Provider::MusicBrainz => t.musicbrainz,
                Provider::Qobuz => t.qobuz,
                Provider::Bandcamp => t.bandcamp,
                Provider::HdTracks => t.hdtracks,
                Provider::NativeDsd => t.nativedsd,
                Provider::Jamendo => t.jamendo,
            };
            if p == Provider::Jamendo && v && crate::net::jamendo::client_id(&s.network.jamendo_client_id).is_none() {
                format!("{} ({})", app.t("on"), app.t("needs_key"))
            } else {
                on_off(v)
            }
        }
        SettingItem::JamendoKey => {
            if !s.network.jamendo_client_id.trim().is_empty() {
                app.t("key_set").into()
            } else if std::env::var("JAMENDO_CLIENT_ID").is_ok() {
                "JAMENDO_CLIENT_ID".into()
            } else {
                app.t("not_set").into()
            }
        }
        SettingItem::Hotkey(a) => {
            if app.hotkey_capture == Some(a) {
                app.t("press_key").into()
            } else {
                app.keymap.spec(a).format()
            }
        }
        SettingItem::ResetAll if app.confirm_reset => app.t("reset_confirm_short").into(),
        SettingItem::Rescan
        | SettingItem::ImportM3u
        | SettingItem::Demo
        | SettingItem::EqScreen
        | SettingItem::CoverFile
        | SettingItem::CoverPlaceholder
        | SettingItem::ResetHotkeys
        | SettingItem::ResetAll => enter,
    }
}

fn setting_label(app: &App, item: SettingItem) -> String {
    let key = match item {
        SettingItem::Language => "set_language",
        SettingItem::Volume => "set_volume",
        SettingItem::Device => "set_device",
        SettingItem::Sleep => "sleep",
        SettingItem::WasapiExclusive => {
            if cfg!(windows) {
                "set_wasapi"
            } else {
                "set_exclusive"
            }
        }
        #[cfg(windows)]
        SettingItem::BitPerfect => "set_bit_perfect",
        #[cfg(windows)]
        SettingItem::DsdDop => return "DSD over PCM (DoP)".into(),
        SettingItem::Mode => "set_mode",
        SettingItem::ReplayGain => "set_replaygain",
        SettingItem::Limiter => "set_limiter",
        SettingItem::Crossfeed => return "Crossfeed".into(),
        SettingItem::AutoPreamp => "auto_preamp",
        SettingItem::EqScreen => "equalizer",
        SettingItem::Filter => "set_filter",
        SettingItem::AutoScan => "set_auto_scan",
        SettingItem::ImportDir => "set_import_dir",
        SettingItem::Bands => "set_bands",
        SettingItem::Fps => "set_fps",
        SettingItem::ReduceMotion => "set_reduce_motion",
        SettingItem::Startup => "set_startup",
        SettingItem::Folders => "set_folders",
        SettingItem::Rescan => "set_rescan",
        SettingItem::ImportM3u => "set_import",
        SettingItem::Demo => "set_demo",
        SettingItem::Color => "set_color",
        SettingItem::Layout => "set_layout",
        SettingItem::PlaybackAlignment => "set_playback_alignment",
        SettingItem::VolumeAlignment => "set_volume_alignment",
        SettingItem::Images => "set_images",
        SettingItem::VinylMotion => "set_vinyl_motion",
        SettingItem::CassetteMotion => "set_cassette_motion",
        SettingItem::CoversOnline => "set_covers_online",
        SettingItem::CoverChoose => "more_cover_choose",
        SettingItem::CoverFile => "more_cover_file",
        SettingItem::CoverPlaceholder => "more_cover_placeholder",
        SettingItem::CacheLimit => "set_cache_limit",
        SettingItem::CacheClear => "set_cache_clear",
        SettingItem::Network => "set_network",
        SettingItem::Contact => "set_contact",
        SettingItem::Country => "set_country",
        SettingItem::OnlyConfirmed => "filter_confirmed",
        SettingItem::JamendoKey => "set_jamendo_key",
        SettingItem::ResetHotkeys => "set_reset_hotkeys",
        SettingItem::ResetAll => "set_reset_all",
        SettingItem::ProviderToggle(p) => {
            return match p {
                Provider::MusicBrainz => "MusicBrainz",
                Provider::Qobuz => "Qobuz",
                Provider::Bandcamp => "Bandcamp",
                Provider::HdTracks => "HDtracks",
                Provider::NativeDsd => "NativeDSD",
                Provider::Jamendo => "Jamendo",
            }
            .to_string();
        }
        SettingItem::Hotkey(a) => return app.t(&format!("act_{}", a.id())).to_string(),
    };
    app.t(key).to_string()
}

fn draw_parametric_eq(f: &mut Frame, app: &mut App, area: Rect) {
    let eq = &app.settings.eq;
    let t = th();
    let name = eq.headphone_profile.as_deref().unwrap_or_default();
    let bypass = !eq.enabled || app.volume_locked() || app.settings.output_mode == OutputMode::Direct;
    let status = if bypass { app.t("bypass") } else { "" };
    let title = format!("{}  {name}  {status}", app.t("parametric_eq"));
    let panel = block(title.trim());
    let inner = panel.inner(area);
    f.render_widget(panel, area);
    if inner.height < 5 || inner.width < 20 {
        f.render_widget(Paragraph::new(app.t("too_small")), inner);
        return;
    }
    let rows = Layout::vertical([Constraint::Min(3), Constraint::Length(2)]).split(inner);
    let height = rows[0].height as usize;
    let start = (app.eq_sel + 1).saturating_sub(height);
    for (row, (i, filter)) in eq.filters.iter().enumerate().skip(start).take(height).enumerate() {
        let active = i == app.eq_sel;
        let fields = [
            format!(" {:>2} ", filter.kind.label()),
            format!(" {:>5.0} Hz ", filter.hz),
            format!(" {:+5.1} dB ", filter.gain),
            format!(" Q {:>4.2} ", filter.q),
        ];
        let mut line = vec![Span::raw(format!("{:>2}  ", i + 1))];
        line.extend(fields.into_iter().enumerate().map(|(field, text)| {
            Span::styled(
                text,
                if active && field == app.eq_field {
                    t.badge()
                } else if active {
                    t.sel()
                } else {
                    t.base()
                },
            )
        }));
        let area = Rect::new(rows[0].x, rows[0].y + row as u16, rows[0].width, 1);
        f.render_widget(Paragraph::new(Line::from(line)), area);
        app.mouse.add(area, Target::Band(i));
    }
    let footer = format!("Preamp {:+.1} dB   [ / ]\n{}", eq.parametric_preamp, app.t("peq_hint"));
    f.render_widget(Paragraph::new(footer).style(Style::default().fg(t.dim)), rows[1]);
}

fn setting_note(app: &App, item: SettingItem) -> &'static str {
    match item {
        SettingItem::Mode => app.t("note_direct"),
        SettingItem::Device => app.t("note_device"),
        SettingItem::Sleep => app.t("sleep_prompt"),
        #[cfg(windows)]
        SettingItem::WasapiExclusive => app.t("note_wasapi"),
        #[cfg(windows)]
        SettingItem::BitPerfect => app.t("note_bit_perfect"),
        #[cfg(windows)]
        SettingItem::DsdDop => app.t("note_dop"),
        SettingItem::ReplayGain => app.t("note_rg"),
        SettingItem::Demo => app.t("note_demo"),
        SettingItem::Images => app.t("note_images"),
        SettingItem::VinylMotion => app.t("note_vinyl_motion"),
        SettingItem::CassetteMotion => app.t("note_cassette_motion"),
        SettingItem::CoversOnline | SettingItem::Network => app.t("note_network"),
        SettingItem::Contact => app.t("note_contact"),
        SettingItem::JamendoKey | SettingItem::ProviderToggle(Provider::Jamendo) => app.t("note_jamendo"),
        SettingItem::ProviderToggle(_) | SettingItem::OnlyConfirmed | SettingItem::Country => app.t("note_providers"),
        SettingItem::Hotkey(_) => {
            if app.hotkey_capture.is_some() {
                app.t("note_hotkey_capture")
            } else {
                app.t("note_hotkey")
            }
        }
        SettingItem::ResetAll => app.t("note_reset"),
        _ => app.t("hint_settings"),
    }
}

fn draw_settings(f: &mut Frame, app: &mut App, area: Rect) {
    let t = th();
    let rows_l = Layout::vertical([Constraint::Min(5), Constraint::Length(4)]).split(area);
    let w = rows_l[0].width.saturating_sub(4) as usize;
    let items_flat = settings_items();
    let sel_item = app.settings_sel.min(items_flat.len() - 1);
    let mut list = Vec::new();
    let mut sel_row = 0;
    let mut controls = Vec::new();
    let mut idx = 0;
    for r in settings_rows() {
        match r {
            Row::Header(sec) => {
                list.push(ListItem::new(Line::from(Span::styled(
                    format!("── {} ", app.t(sec.key())),
                    Style::default().fg(t.accent).bold(),
                ))));
            }
            Row::Item(it) => {
                if idx == sel_item {
                    sel_row = list.len();
                }
                idx += 1;
                let label = setting_label(app, it);
                let val = setting_value(app, it);
                let lw = 30usize.min(w / 2).min(w.saturating_sub(24).max(8));
                let v = truncate(&val, w.saturating_sub(lw + 6));
                // Highlight conflicting keys (in case settings.toml was edited manually).
                let st = if matches!(it, SettingItem::Hotkey(a) if app.keymap.conflict(a, &app.keymap.spec(a)).is_some())
                {
                    Style::default().fg(t.err)
                } else {
                    Style::default().fg(t.accent)
                };
                let name = format!("  {}", padded(&label, lw));
                let left = rows_l[0].x + 2 + name.width() as u16;
                controls.push((list.len(), idx - 1, left, left + 3 + v.width() as u16));
                list.push(ListItem::new(Line::from(vec![
                    Span::styled(name, Style::default().fg(t.fg)),
                    Span::styled(format!("‹ {v} ›"), st),
                ])));
            }
        }
    }
    let inner = inside(rows_l[0]);
    let mut state = app.mouse.state(Panel::Settings, Some(sel_row), list.len(), inner);
    f.render_stateful_widget(
        List::new(list)
            .block(block(app.t("settings")))
            .highlight_style(t.sel())
            .highlight_symbol("›"),
        rows_l[0],
        &mut state,
    );
    for (row, idx, left, right) in controls {
        let Some(y) = row.checked_sub(state.offset()).filter(|&y| y < inner.height as usize) else {
            continue;
        };
        let row = Rect::new(inner.x, inner.y + y as u16, inner.width, 1);
        app.mouse.add(row, Target::Row(Panel::Settings, idx));
        if items_flat[idx] == SettingItem::Volume && super::mouse::volume_enabled(app) {
            app.mouse.volume_scroll = Rect::new(left, row.y, right - left + 1, 1).intersection(row);
        }
        for (x, code) in [
            (left, ratatui::crossterm::event::KeyCode::Left),
            (right, ratatui::crossterm::event::KeyCode::Right),
        ] {
            app.mouse
                .add(Rect::new(x, row.y, 1, 1).intersection(row), Target::Arrow(idx, code));
        }
    }
    let item = items_flat[sel_item];
    let lines = vec![
        Line::from(Span::styled(setting_note(app, item), Style::default().fg(t.warn))),
        Line::from(Span::styled(
            app.current_message()
                .or(app.import_progress.as_deref())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    format!(
                        "{} {}  │  {} {}",
                        app.t("src"),
                        source_line(app),
                        app.t("out"),
                        output_line(app)
                    )
                }),
            Style::default().fg(t.dim),
        )),
    ];
    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .block(Block::default().borders(Borders::TOP)),
        rows_l[1],
    );
}

fn draw_diagnostics(f: &mut Frame, app: &App, area: Rect) {
    use super::diagnostics::Sample;
    use std::sync::atomic::Ordering::Relaxed;
    let t = th();
    let d = &app.diagnostics;
    let ms = app.t("diag_ms");
    let state = app.t(match app.status.state {
        PlayState::Playing => "diag_playing",
        PlayState::Paused => "diag_paused",
        PlayState::Stopped => "diag_stopped",
    });
    let panel = block(app.t("act_diagnostics")).title_bottom(Span::styled(
        format!(" Esc · {} ", app.t("help_back")),
        Style::default().fg(t.accent),
    ));
    let inner = panel.inner(area);
    f.render_widget(panel, area);
    if inner.is_empty() {
        return;
    }
    let width = inner.width as usize;
    let compact = inner.height < 18;
    let mut lines = Vec::new();
    let heading = |s: String| Line::styled(s, Style::default().fg(t.accent).bold());
    let pair = |key: &str, value: String| {
        Line::from(vec![
            Span::styled(format!(" {} ", padded(app.t(key), 15)), Style::default().fg(t.dim)),
            Span::raw(value),
        ])
    };
    lines.push(heading(format!(" {} · {state}", app.t("diag_buffer"))));
    if let Some(out) = &app.status.output
        && let Some((used, cap)) = d.buffer_ms(out)
    {
        let ratio = used / cap;
        let label = format!(" {:.0}% · {used:.0} / {cap:.0} {ms}", ratio * 100.0);
        let bars = width.saturating_sub(label.width() + 3).min(64);
        let full = (ratio * bars as f64).round() as usize;
        let color = if ratio < 0.15 && app.status.state == PlayState::Playing {
            t.warn
        } else {
            t.ok
        };
        lines.push(Line::from(vec![
            Span::styled(label, Style::default().fg(color).bold()),
            Span::styled(format!("  {}", "━".repeat(full)), Style::default().fg(color)),
            Span::styled("─".repeat(bars - full), Style::default().fg(t.dim)),
        ]));
        if !compact {
            let frames = used * out.sample_rate as f64 / 1000.0;
            lines.push(pair("diag_frames", format!("{frames:.0}")));
        }
    } else {
        lines.push(Line::from(format!(" {}", app.t("no_output"))));
    }
    lines.push(pair(
        "diag_short",
        format!(
            "{}   ·   {}  {}",
            app.shared.underruns.load(Relaxed),
            app.t("diag_clip"),
            app.shared.clip_events.load(Relaxed)
        ),
    ));
    if !compact {
        lines.push(pair("src", source_line(app)));
        lines.push(pair("out", output_line(app)));
        lines.push(Line::default());
    }
    lines.push(heading(format!(" {}", app.t("diag_load"))));
    let metrics = |s: Sample| {
        let cpu = s.cpu.map(|p| format!("{p:.1}%")).unwrap_or_else(|| "—".to_string());
        format!("CPU {cpu}  ·  {:.1} FPS  ·  {:.2} {ms}", s.fps, s.frame_ms)
    };
    let now = d.current.map(metrics).unwrap_or_else(|| app.t("diag_wait").to_owned());
    lines.push(pair("diag_now", now));
    if let Some(prev) = d.previous {
        lines.push(pair("diag_prev", metrics(prev)));
    }
    if !compact {
        lines.push(Line::styled(
            format!(" {}", app.t("diag_cpu")),
            Style::default().fg(t.dim),
        ));
        lines.push(Line::default());
    }
    let cache = &app.covers.stats;
    lines.push(heading(format!(
        " {} · {:.1} / {} MiB",
        app.t("diag_cache"),
        cache.bytes.load(Relaxed) as f64 / 1048576.0,
        crate::cover::RAM_LIMIT >> 20
    )));
    lines.push(pair(
        "diag_hits",
        format!(
            "{}   ·   {}  {}",
            cache.hits.load(Relaxed),
            app.t("diag_misses"),
            cache.misses.load(Relaxed)
        ),
    ));
    if !compact {
        lines.push(Line::default());
        lines.push(heading(format!(" {}", app.t("library"))));
    }
    lines.push(pair("diag_tracks", app.tracks.len().to_string()));
    if let Some(progress) = app.scan_progress.as_ref().or(app.import_progress.as_ref()) {
        lines.push(Line::from(format!(" {progress}")));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_help(f: &mut Frame, app: &App, area: Rect) {
    let t = th();
    let nav: &[(&str, &str)] = &[
        (app.t("mouse_key"), "mouse_help"),
        ("↑ ↓ PgUp PgDn", "help_nav"),
        ("Enter / →", "help_enter"),
        ("← Backspace Esc", "help_back"),
        ("Tab", "help_tab"),
    ];
    let mut lines: Vec<Line> = nav
        .iter()
        .map(|(k, d)| {
            Line::from(vec![
                Span::styled(format!("{k:<18}"), Style::default().fg(t.accent)),
                Span::raw(app.t(d)),
            ])
        })
        .collect();
    for a in crate::ui::hotkeys::ACTIONS {
        lines.push(Line::from(vec![
            Span::styled(
                format!("{:<18}", app.keymap.spec(*a).format()),
                Style::default().fg(t.accent),
            ),
            Span::raw(app.t(&format!("act_{}", a.id()))),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(app.t("log"), Style::default().bold())));
    let room = (area.height as usize).saturating_sub(lines.len() + 3);
    for l in app.log.iter().rev().take(room).collect::<Vec<_>>().into_iter().rev() {
        lines.push(Line::from(Span::styled(l.clone(), Style::default().fg(t.dim))));
    }
    f.render_widget(
        Paragraph::new(lines)
            .block(block(app.t("help")))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn draw_add_root(f: &mut Frame, app: &mut App, area: Rect, first_run: bool) {
    let opts = [
        app.t("opt_enter_path"),
        app.t("opt_browse"),
        app.t("opt_create"),
        app.t("opt_skip"),
    ];
    debug_assert_eq!(opts.len(), ADD_ROOT_OPTIONS);
    let intro = vec![
        Line::from(Span::styled(
            if first_run {
                app.t("welcome")
            } else {
                app.t("add_folder")
            },
            Style::default().bold().fg(th().accent),
        )),
        Line::from(""),
        Line::from(app.t("welcome_text")),
        Line::from(""),
    ];
    let r = centered(area, 72, 16);
    f.render_widget(Clear, r);
    let panel = block("XX Player");
    let parts = Layout::vertical([Constraint::Max(6), Constraint::Length(4), Constraint::Min(0)]).split(panel.inner(r));
    f.render_widget(panel, r);
    f.render_widget(Paragraph::new(intro).wrap(Wrap { trim: true }), parts[0]);
    let mut lines = Vec::new();
    for (i, o) in opts.iter().enumerate() {
        let sel = i == app.add_root_sel;
        let num = if i < 3 { format!("{}. ", i + 1) } else { "   ".into() };
        lines.push(Line::from(Span::styled(
            format!("{} {num}{o}", if sel { "›" } else { " " }),
            if sel { th().badge() } else { Style::default() },
        )));
    }
    f.render_widget(Paragraph::new(lines), parts[1]);
    app.mouse.rows(Panel::Welcome, parts[1], 0, opts.len());
    f.render_widget(
        Paragraph::new(vec![
            Line::default(),
            Line::styled(app.t("hint_add_root"), Style::default().fg(th().dim)),
        ])
        .wrap(Wrap { trim: true }),
        parts[2],
    );
    if let Some(m) = app.current_message() {
        let s = Rect {
            y: area.y + area.height.saturating_sub(1),
            height: 1,
            ..area
        };
        f.render_widget(
            Paragraph::new(Span::styled(m.to_string(), Style::default().fg(th().warn))),
            s,
        );
    }
}

fn draw_browse(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(b) = &app.browse else { return };
    let mut items = vec![
        ListItem::new(Span::styled(
            format!("✓ {}", app.t("choose_this_folder")),
            Style::default().fg(Color::Green),
        )),
        ListItem::new(".."),
    ];
    for e in &b.entries {
        items.push(ListItem::new(format!(
            "{}/",
            e.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        )));
    }
    let rows = Layout::vertical([Constraint::Min(3), Constraint::Length(1)]).split(area);
    let inner = inside(rows[0]);
    let mut st = app.mouse.state(Panel::Browse, Some(b.sel), items.len(), inner);
    f.render_stateful_widget(
        List::new(items)
            .block(block(&truncate(
                &b.dir.to_string_lossy(),
                area.width.saturating_sub(6) as usize,
            )))
            .highlight_style(th().sel())
            .highlight_symbol("› "),
        rows[0],
        &mut st,
    );
    app.mouse.rows(Panel::Browse, inner, st.offset(), b.entries.len() + 2);
    f.render_widget(
        Paragraph::new(app.t("hint_browse")).style(Style::default().fg(th().dim)),
        rows[1],
    );
}

fn draw_roots(f: &mut Frame, app: &mut App, area: Rect) {
    let rows = Layout::vertical([Constraint::Min(3), Constraint::Length(1)]).split(area);
    let mut items: Vec<ListItem> = app
        .roots
        .iter()
        .map(|r| {
            let n = app.tracks.iter().filter(|t| t.root_id == r.id).count();
            let ok = r.path.is_dir();
            ListItem::new(Line::from(vec![
                Span::raw(r.path.to_string_lossy().into_owned()),
                Span::styled(format!("  ({n})"), Style::default().fg(th().dim)),
                if ok {
                    Span::raw("")
                } else {
                    Span::styled(format!("  {}", app.t("unavailable")), Style::default().fg(Color::Red))
                },
            ]))
        })
        .collect();
    if items.is_empty() {
        items.push(ListItem::new(Span::styled(
            app.t("no_roots"),
            Style::default().fg(th().dim),
        )));
    }
    let inner = inside(rows[0]);
    let mut st = app.mouse.state(Panel::Roots, Some(app.roots_sel), items.len(), inner);
    f.render_stateful_widget(
        List::new(items)
            .block(block(app.t("music_folders")))
            .highlight_style(th().sel())
            .highlight_symbol("› "),
        rows[0],
        &mut st,
    );
    app.mouse.rows(Panel::Roots, inner, st.offset(), app.roots.len());
    let msg = app
        .current_message()
        .or(app.import_progress.as_deref())
        .or(app.scan_progress.as_deref())
        .unwrap_or_else(|| app.t("hint_roots"));
    f.render_widget(Paragraph::new(msg).style(Style::default().fg(th().dim)), rows[1]);
}

// ---------------------------------------------------------------- overlays

fn draw_search(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(s) = &app.search else { return };
    let r = Rect {
        x: area.x + area.width / 10,
        y: area.y + 1,
        width: area.width - area.width / 5,
        height: area.height.saturating_sub(2).min(24),
    };
    f.render_widget(Clear, r);
    let b = block(app.t("search"));
    let inner = b.inner(r);
    f.render_widget(b, r);
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Length(1), Constraint::Min(1)]).split(inner);
    draw_input_line(f, &s.input, rows[0], "/ ");
    let hint = if s.pending.is_some() {
        "searching_local"
    } else {
        "hint_search"
    };
    f.render_widget(
        Paragraph::new(app.t(hint)).style(Style::default().fg(th().dim)),
        rows[1],
    );
    let items: Vec<ListItem> = s
        .hits
        .iter()
        .map(|h| {
            ListItem::new(Line::from(vec![
                Span::styled(padded(app.t(h.kind_label), 10), Style::default().fg(th().dim)),
                Span::raw(truncate(&h.label, rows[2].width.saturating_sub(14) as usize)),
            ]))
        })
        .collect();
    let mut st = app.mouse.state(
        Panel::Search,
        (!s.hits.is_empty()).then_some(s.sel),
        items.len(),
        rows[2],
    );
    f.render_stateful_widget(
        List::new(items).highlight_style(th().sel()).highlight_symbol("› "),
        rows[2],
        &mut st,
    );
    app.mouse.rows(Panel::Search, rows[2], st.offset(), s.hits.len());
}

pub fn draw_input_line(f: &mut Frame, input: &crate::ui::input::TextInput, area: Rect, prefix: &str) {
    let before: String = input.text.chars().take(input.cursor).collect();
    let max = area.width.saturating_sub(prefix.width() as u16 + 1) as usize;
    let shown = if before.width() > max {
        let skip = before.width() - max;
        let mut w = 0;
        input
            .text
            .chars()
            .skip_while(|c| {
                w += unicode_width::UnicodeWidthChar::width(*c).unwrap_or(0);
                w <= skip
            })
            .collect::<String>()
    } else {
        input.text.clone()
    };
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(prefix.to_string(), Style::default().fg(th().accent)),
            Span::raw(shown),
        ])),
        area,
    );
    let cx = area.x + prefix.width() as u16 + before.width().min(max) as u16;
    f.set_cursor_position((cx.min(area.x + area.width.saturating_sub(1)), area.y));
}

fn draw_prompt(f: &mut Frame, app: &App, area: Rect) {
    let Some(p) = &app.prompt else { return };
    let r = centered(area, area.width.saturating_sub(4).min(90), 5);
    f.render_widget(Clear, r);
    let b = block(&p.title);
    let inner = b.inner(r);
    f.render_widget(b, r);
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Length(1), Constraint::Min(0)]).split(inner);
    draw_input_line(f, &p.input, rows[0], "› ");
    f.render_widget(
        Paragraph::new(app.t("hint_prompt")).style(Style::default().fg(th().dim)),
        rows[2].union(rows[1]),
    );
}

fn draw_picker(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(p) = &app.picker else { return };
    let mut items: Vec<ListItem> = app.playlists.iter().map(|pl| ListItem::new(pl.name.clone())).collect();
    items.push(ListItem::new(Span::styled(
        format!("+ {}", app.t("new_playlist")),
        Style::default().fg(Color::Green),
    )));
    let h = (items.len() as u16 + 2).min(area.height.saturating_sub(2)).max(4);
    let r = centered(area, 50, h);
    f.render_widget(Clear, r);
    let mut st = app.mouse.state(Panel::Playlists, Some(p.sel), items.len(), inside(r));
    f.render_stateful_widget(
        List::new(items)
            .block(block(&format!("{} ({})", app.t("add_to_playlist"), p.paths.len())))
            .highlight_style(th().sel())
            .highlight_symbol("› "),
        r,
        &mut st,
    );
    app.mouse
        .rows(Panel::Playlists, inside(r), st.offset(), app.playlists.len() + 1);
}

fn more_label(app: &App, m: MoreItem) -> &'static str {
    app.t(match m {
        MoreItem::FlacSearch => "more_flac",
        MoreItem::Lyrics => "act_lyrics",
        MoreItem::Favorite => "act_favorite",
        MoreItem::Sleep => "sleep",
        MoreItem::CoverChoose => "more_cover_choose",
        MoreItem::CoverFile => "more_cover_file",
        MoreItem::CoverPlaceholder => "more_cover_placeholder",
        MoreItem::ImportFile => "more_import_file",
        MoreItem::RescanImport => "more_rescan_import",
        MoreItem::Diagnostics => "act_diagnostics",
        MoreItem::Visualizer => "act_visualizer",
        MoreItem::Settings => "settings",
    })
}

fn draw_more(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(sel) = app.more_menu else { return };
    let items: Vec<ListItem> = MORE_ITEMS.iter().map(|m| ListItem::new(more_label(app, *m))).collect();
    let r = centered(area, 44, MORE_ITEMS.len() as u16 + 2);
    f.render_widget(Clear, r);
    let mut st = app.mouse.state(Panel::More, Some(sel), items.len(), inside(r));
    f.render_stateful_widget(
        List::new(items)
            .block(block(app.t("more")))
            .style(th().base())
            .highlight_style(th().sel())
            .highlight_symbol("› "),
        r,
        &mut st,
    );
    app.mouse.rows(Panel::More, inside(r), st.offset(), MORE_ITEMS.len());
}

fn draw_cover_picker(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(sel) = app.cover_picker else { return };
    let t = th();
    let cands = app.cover.as_ref().map(|c| c.candidates.clone()).unwrap_or_default();
    let w = area.width.saturating_sub(4).min(90);
    let mut items: Vec<ListItem> = cands
        .iter()
        .map(|c| {
            ListItem::new(Line::from(vec![
                Span::raw(truncate(
                    &format!("{} — {}", c.artist, c.title),
                    w.saturating_sub(26) as usize,
                )),
                Span::styled(
                    format!("  {} {} · {}%", c.date, c.country, c.score),
                    Style::default().fg(t.dim),
                ),
            ]))
        })
        .collect();
    items.push(ListItem::new(Span::styled(
        app.t("more_cover_placeholder"),
        Style::default().fg(t.dim),
    )));
    let h = (items.len() as u16 + 3).min(area.height.saturating_sub(2)).max(5);
    let r = centered(area, w, h);
    f.render_widget(Clear, r);
    let title = if cands.is_empty() {
        app.t("cover_no_candidates")
    } else {
        app.t("cover_choose_title")
    };
    let mut st = app.mouse.state(Panel::Covers, Some(sel), items.len(), inside(r));
    f.render_stateful_widget(
        List::new(items)
            .block(block(title))
            .style(t.base())
            .highlight_style(t.sel())
            .highlight_symbol("› "),
        r,
        &mut st,
    );
    app.mouse.rows(Panel::Covers, inside(r), st.offset(), cands.len() + 1);
}
