//! Reference-proportioned cassette with cached pixel-art housing and printed
//! artwork, independently animated tape packs and a Unicode fallback.
mod kitty;
mod raster;

use kitty::{ImageIds, TileFrame};
use std::io::{self, Write};

use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use image::{RgbaImage, imageops};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::BorderType;
use ratatui::widgets::Paragraph;
use ratatui_image::{
    FontSize,
    picker::{Capability, Picker, ProtocolType},
};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, fmt_time};
use crate::audio::PlayState;
use crate::config::{CassetteMotion, ImageMode, OutputMode};
use crate::ui::art::{Backend, choose_backend};
use crate::ui::draw::{block, truncate};
use crate::ui::mouse::Target;
use crate::ui::theme::{Theme, th};

const CORE: f32 = 5.2;
const FULL: f32 = 10.1;
const TAPE_SPEED: f32 = 24.0;
type Rgb = [u8; 3];

fn radii(progress: f32) -> [f32; 2] {
    let p = progress.clamp(0.0, 1.0);
    let span = FULL * FULL - CORE * CORE;
    [(CORE * CORE + (1.0 - p) * span).sqrt(), (CORE * CORE + p * span).sqrt()]
}

fn progress(position: f64, duration: Option<f64>) -> f32 {
    duration
        .filter(|d| d.is_finite() && *d > 0.0 && position.is_finite())
        .map_or(0.5, |d| (position / d).clamp(0.0, 1.0) as f32)
}

struct Motion {
    track: Option<PathBuf>,
    tick: Instant,
    position: f64,
    phase: [f32; 2],
    speed: f32,
    seek: f32,
    seek_left: f32,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            track: None,
            tick: Instant::now(),
            position: 0.0,
            phase: [0.0, 0.4],
            speed: 0.0,
            seek: 0.0,
            seek_left: 0.0,
        }
    }
}

impl Motion {
    fn advance(
        &mut self,
        now: Instant,
        track: Option<&Path>,
        position: f64,
        duration: Option<f64>,
        state: PlayState,
        mode: CassetteMotion,
    ) {
        let position = if position.is_finite() { position.max(0.0) } else { 0.0 };
        let elapsed = now.saturating_duration_since(self.tick).as_secs_f32();
        self.tick = now;
        let dt = elapsed.min(0.25);
        if self.track.as_deref() != track {
            self.track = track.map(Path::to_path_buf);
            self.phase = [0.0, 0.4];
            self.position = position;
            self.speed = 0.0;
            self.seek_left = 0.0;
        }
        let delta = (position - self.position) as f32;
        let old_radii = radii(progress(self.position, duration));
        self.position = position;
        if mode == CassetteMotion::Off || state == PlayState::Stopped {
            self.speed = 0.0;
            self.seek_left = 0.0;
            return;
        }
        // Seeking is an explicit jump in the playback clock, distinct from normal
        // clock advancement (including frames missed while another screen was open).
        if (delta < -0.15 || delta > elapsed + 0.30) && elapsed < 1.0 {
            self.seek = delta.signum() * 3.5;
            self.seek_left = 0.20;
        }
        let target = if state == PlayState::Playing { 1.0 } else { 0.0 };
        let blend = 1.0 - (-dt * 15.0).exp();
        let old_speed = self.speed;
        self.speed += (target - self.speed) * blend;
        if (self.speed - target).abs() < 0.005 {
            self.speed = target;
        }
        let factor = if mode == CassetteMotion::Reduced { 0.24 } else { 1.0 };
        let distance = if self.seek_left > 0.0 {
            let time = dt.min(self.seek_left);
            self.seek_left = (self.seek_left - dt).max(0.0);
            self.seek * time
        } else if state == PlayState::Playing {
            // Derive displacement from the actual playback clock, not frame count.
            // Ease speed during the brief startup ramp.
            delta.max(0.0) * (old_speed + self.speed) * 0.5
        } else {
            // A short, purely visual coast on pause.
            (old_speed + self.speed) * 0.5 * dt
        };
        let new_radii = radii(progress(position, duration));
        for (i, phase) in self.phase.iter_mut().enumerate() {
            let radius = (old_radii[i] + new_radii[i]) * 0.5;
            *phase = (*phase + distance * TAPE_SPEED * factor / radius).rem_euclid(TAU);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CacheKey {
    width: u16,
    height: u16,
    cover: Option<u64>,
    mode: ImageMode,
    scheme: crate::config::ColorScheme,
    truecolor: bool,
    native: bool,
    compress: bool,
    cell: (u16, u16),
}

struct Surface {
    key: CacheKey,
    face: raster::Face,
    pixels: RgbaImage,
    native: Option<NativeDeck>,
    last: Option<([f32; 2], [f32; 2])>,
    fallback: Option<RgbaImage>,
}

struct Tile {
    rect: Rect,
    moving: bool,
    frame: TileFrame,
    // Only the moving tile needs a pixel comparison to suppress identical uploads.
    moving_pixels: Option<RgbaImage>,
}
struct NativeDeck {
    tiles: Vec<Tile>,
    tmux: bool,
    compress: bool,
}

pub struct Cassette {
    image_ids: ImageIds,
    drew_surface: bool,
    drew_native: bool,
    motion: Motion,
    surface: Option<Surface>,
    meter_peak: [f32; 2],
    meter_tick: Option<Instant>,
}

impl Default for Cassette {
    fn default() -> Self {
        Self {
            image_ids: ImageIds::default(),
            drew_surface: false,
            drew_native: false,
            motion: Motion::default(),
            surface: None,
            meter_peak: [0.0; 2],
            meter_tick: None,
        }
    }
}
impl Cassette {
    pub fn invalidate(&mut self) {
        self.surface = None;
    }

    pub(super) fn begin_frame(&mut self) {
        self.drew_surface = false;
        self.drew_native = false;
    }

    /// True if the previous frame contained the cassette body (native or
    /// halfblocks). Both are cell-based; neither needs a destructive clear
    /// when the next frame is another cassette.
    pub(super) fn drew_surface(&self) -> bool {
        self.drew_surface
    }

    pub(super) fn drew_native(&self) -> bool {
        self.drew_native
    }

    /// Upload complete images before Ratatui writes the placeholder diff.
    /// Uploads do not depend on any particular cell surviving popup rendering.
    pub(super) fn upload_pending(&mut self, out: &mut impl Write) -> io::Result<()> {
        if self.drew_native
            && let Some(deck) = self.surface.as_mut().and_then(|s| s.native.as_mut())
        {
            deck.upload_pending(&mut self.image_ids, out)?;
        }
        Ok(())
    }

    pub(super) fn release_images(&mut self, tmux: bool, out: &mut impl Write) -> io::Result<()> {
        self.image_ids.release(tmux, out)
    }

    fn update_meters(&mut self, now: Instant, levels: [f32; 2]) {
        let dt = self
            .meter_tick
            .replace(now)
            .map_or(0.0, |tick| now.saturating_duration_since(tick).as_secs_f32());
        let decay = (-dt * 1.8).exp();
        for (peak, level) in self.meter_peak.iter_mut().zip(levels) {
            *peak = level.max(*peak * decay);
        }
    }

    pub fn settling(&self) -> bool {
        ((self.motion.speed > 0.005 || self.motion.seek_left > 0.0)
            && self.motion.tick.elapsed() < Duration::from_secs(1))
            || (self.meter_peak.iter().any(|&p| p > 0.001)
                && self.meter_tick.is_some_and(|t| t.elapsed() < Duration::from_secs(1)))
    }
}

fn gray(n: u8) -> Rgb {
    [n; 3]
}

fn color(c: Rgb, truecolor: bool) -> Color {
    if truecolor {
        return Color::Rgb(c[0], c[1], c[2]);
    }
    const ANSI: [(Rgb, Color); 16] = [
        ([0, 0, 0], Color::Black),
        ([128, 0, 0], Color::Red),
        ([0, 128, 0], Color::Green),
        ([128, 128, 0], Color::Yellow),
        ([0, 0, 128], Color::Blue),
        ([128, 0, 128], Color::Magenta),
        ([0, 128, 128], Color::Cyan),
        ([192, 192, 192], Color::Gray),
        ([96, 96, 96], Color::DarkGray),
        ([255, 0, 0], Color::LightRed),
        ([0, 255, 0], Color::LightGreen),
        ([255, 255, 0], Color::LightYellow),
        ([0, 0, 255], Color::LightBlue),
        ([255, 0, 255], Color::LightMagenta),
        ([0, 255, 255], Color::LightCyan),
        ([255, 255, 255], Color::White),
    ];
    ANSI.iter()
        .min_by_key(|(rgb, _)| {
            rgb.iter()
                .zip(c)
                .map(|(&a, b)| (i32::from(a) - i32::from(b)).pow(2))
                .sum::<i32>()
        })
        .unwrap()
        .1
}

fn rgb(c: Color) -> Rgb {
    match c {
        Color::Rgb(r, g, b) => [r, g, b],
        Color::Black => [0, 0, 0],
        Color::White => [240, 240, 240],
        Color::Red | Color::LightRed => [245, 55, 55],
        Color::Green | Color::LightGreen => [65, 235, 65],
        Color::Yellow | Color::LightYellow => [245, 210, 60],
        Color::Blue | Color::LightBlue => [65, 120, 245],
        Color::Magenta | Color::LightMagenta => [230, 75, 220],
        _ => [60, 205, 225],
    }
}

fn crop(cover: &RgbaImage, w: u32, h: u32) -> Option<RgbaImage> {
    let (cw, ch) = cover.dimensions();
    if cw == 0 || ch == 0 || w == 0 || h == 0 {
        return None;
    }
    let ratio = w as f64 / h as f64;
    let (sw, sh) = if cw as f64 / ch as f64 > ratio {
        (((ch as f64 * ratio).round() as u32).clamp(1, cw), ch)
    } else {
        (cw, ((cw as f64 / ratio).round() as u32).clamp(1, ch))
    };
    let view = imageops::crop_imm(cover, (cw - sw) / 2, (ch - sh) / 2, sw, sh).to_image();
    Some(imageops::resize(&view, w, h, imageops::FilterType::Triangle))
}

// Text is real Unicode (including CJK and Cyrillic), not baked into a bitmap.
// Split the native image at cell boundaries around the printed text strips.
#[derive(Clone, Copy)]
struct Labels {
    paper: Rect,
    left: Rect,
    right: Rect,
    mechanism: Rect,
}
fn labels(w: u16, h: u16) -> Labels {
    let x = |p: f32| (w as f32 * p / raster::WIDTH).round() as u16;
    let y = |p: f32| (h as f32 * p / raster::HEIGHT).round() as u16;
    let paper = if w >= 25 && h >= 9 {
        Rect::new(x(65.0), y(59.0).max(1), x(494.0) - x(65.0), if h >= 12 { 2 } else { 1 })
    } else {
        Rect::default()
    };
    let left = if w >= 44 && h >= 15 {
        Rect::new(x(50.0), y(282.0), (x(190.0) - x(50.0)).max(12).min(w - x(50.0)), 2)
    } else {
        Rect::default()
    };
    let right = if !left.is_empty() {
        Rect::new(x(449.0), left.y, (x(511.0) - x(449.0)).max(6).min(w - x(449.0)), 2)
    } else {
        Rect::default()
    };
    let mx = (w as f32 * 112.0 / raster::WIDTH).floor() as u16;
    let my = (h as f32 * 148.0 / raster::HEIGHT).floor() as u16;
    let mr = (w as f32 * 448.0 / raster::WIDTH).ceil() as u16;
    let mb = (h as f32 * 265.0 / raster::HEIGHT).ceil() as u16;
    Labels {
        paper,
        left,
        right,
        mechanism: Rect::new(mx, my, mr - mx, mb - my),
    }
}
fn pixel_rect(r: Rect, cell: (u16, u16)) -> (u32, u32, u32, u32) {
    let (cw, ch) = (u32::from(cell.0), u32::from(cell.1));
    (
        u32::from(r.x) * cw,
        u32::from(r.y) * ch,
        u32::from(r.width) * cw,
        u32::from(r.height) * ch,
    )
}
impl NativeDeck {
    fn new(key: CacheKey, pixels: &RgbaImage, tmux: bool, ids: &mut ImageIds) -> Option<Self> {
        let mut staged = *ids;
        let Labels { paper, mechanism, .. } = labels(key.width, key.height);
        let cuts = [paper, mechanism];
        let mut rows = vec![0, key.height];
        for r in cuts {
            if !r.is_empty() {
                rows.extend([r.y, r.bottom()]);
            }
        }
        rows.sort_unstable();
        rows.dedup();
        let mut tiles = Vec::new();
        for band in rows.windows(2) {
            let (top, bottom) = (band[0], band[1]);
            let mut cols = vec![0, key.width];
            for r in cuts {
                if !r.is_empty() && r.y <= top && r.bottom() >= bottom {
                    cols.extend([r.x, r.right()]);
                }
            }
            cols.sort_unstable();
            cols.dedup();
            for col in cols.windows(2) {
                let rect = Rect::new(col[0], top, col[1] - col[0], bottom - top);
                let inside = |r: Rect| {
                    !r.is_empty()
                        && r.x <= rect.x
                        && r.right() >= rect.right()
                        && r.y <= rect.y
                        && r.bottom() >= rect.bottom()
                };
                if inside(paper) {
                    continue;
                }
                let (x, y, w, h) = pixel_rect(rect, key.cell);
                let image = imageops::crop_imm(pixels, x, y, w, h).to_image();
                let slot = tiles.len();
                let id = staged.next(slot)?;
                let frame = TileFrame::encode(&image, rect, id, tmux, key.compress)?;
                staged.select(slot);
                let moving = inside(mechanism);
                tiles.push(Tile {
                    rect,
                    moving,
                    frame,
                    moving_pixels: moving.then_some(image),
                });
            }
        }
        *ids = staged;
        Some(Self {
            tiles,
            tmux,
            compress: key.compress,
        })
    }
    fn update(
        &mut self,
        key: CacheKey,
        face: &raster::Face,
        radii: [f32; 2],
        phase: [f32; 2],
        ids: &mut ImageIds,
    ) -> bool {
        let (w, h) = (
            u32::from(key.width) * u32::from(key.cell.0),
            u32::from(key.height) * u32::from(key.cell.1),
        );
        for (slot, tile) in self.tiles.iter_mut().enumerate() {
            if tile.moving {
                let im = raster::frame(face, w, h, pixel_rect(tile.rect, key.cell), radii, phase);
                if tile.moving_pixels.as_ref() == Some(&im) {
                    continue;
                }
                // Encode the inactive bank completely before choosing it. If
                // encoding fails, retain the previous visible frame and retry.
                let Some(id) = ids.next(slot) else {
                    return false;
                };
                let Some(frame) = TileFrame::encode(&im, tile.rect, id, self.tmux, self.compress) else {
                    return false;
                };
                tile.frame = frame;
                tile.moving_pixels = Some(im);
                ids.select(slot);
            }
        }
        true
    }
    fn render(&self, f: &mut Frame, area: Rect) {
        for tile in &self.tiles {
            let mut r = tile.rect;
            r.x += area.x;
            r.y += area.y;
            tile.frame.render(r, f.buffer_mut());
        }
    }
    fn upload_pending(&mut self, ids: &mut ImageIds, out: &mut impl Write) -> io::Result<()> {
        for tile in &mut self.tiles {
            tile.frame.upload(ids, self.tmux, out)?;
        }
        Ok(())
    }
}
impl Surface {
    fn new(
        key: CacheKey,
        cover: Option<&RgbaImage>,
        theme: Theme,
        tmux: bool,
        ids: &mut ImageIds,
        initial: ([f32; 2], [f32; 2]),
    ) -> Self {
        let face = raster::Face::new(cover, rgb(theme.accent), rgb(theme.bg), key.mode == ImageMode::Text);
        let (w, h) = (
            u32::from(key.width) * u32::from(key.cell.0),
            u32::from(key.height) * u32::from(key.cell.1),
        );
        let pixels = raster::frame(&face, w, h, (0, 0, w, h), initial.0, initial.1);
        let native = if key.native {
            NativeDeck::new(key, &pixels, tmux, ids)
        } else {
            None
        };
        Self {
            key,
            face,
            pixels,
            native,
            last: Some(initial),
            fallback: None,
        }
    }
    fn render(&mut self, f: &mut Frame, area: Rect, radii: [f32; 2], phase: [f32; 2], ids: &mut ImageIds) {
        let changed = self.last != Some((radii, phase));
        if let Some(native) = &mut self.native {
            if changed && native.update(self.key, &self.face, radii, phase, ids) {
                self.last = Some((radii, phase));
            }
            native.render(f, area);
            return;
        } else {
            if changed || self.fallback.is_none() {
                // Only regenerate the mechanics. Downsample the cached pixel-art
                // face to two vertical pixels per character for Unicode terminals.
                let region = pixel_rect(labels(self.key.width, self.key.height).mechanism, self.key.cell);
                let (x, y, _, _) = region;
                let moving = raster::frame(
                    &self.face,
                    self.pixels.width(),
                    self.pixels.height(),
                    region,
                    radii,
                    phase,
                );
                let half = self.fallback.get_or_insert_with(|| {
                    raster::halfblocks(&self.pixels, u32::from(area.width), u32::from(area.height) * 2)
                });
                let m = labels(self.key.width, self.key.height).mechanism;
                let moving = raster::halfblocks(&moving, u32::from(m.width), u32::from(m.height) * 2);
                imageops::replace(
                    half,
                    &moving,
                    i64::from(x / self.key.cell.0 as u32),
                    i64::from(y / self.key.cell.1 as u32 * 2),
                );
            }
            let im = self.fallback.as_ref().unwrap();
            for y in 0..area.height {
                for x in 0..area.width {
                    let pixel = |dy: u32| {
                        let [r, g, b, _] = im.get_pixel(u32::from(x), u32::from(y) * 2 + dy).0;
                        color([r, g, b], self.key.truecolor)
                    };
                    if let Some(cell) = f.buffer_mut().cell_mut((area.x + x, area.y + y)) {
                        cell.set_symbol("▀").set_fg(pixel(0)).set_bg(pixel(1));
                    }
                }
            }
        }
        self.last = Some((radii, phase));
    }
}

fn text(f: &mut Frame, area: Rect, x: u16, y: u16, value: &str, style: Style) {
    if x < area.width && y < area.height {
        let max = area.width - x;
        let value = truncate(value, max as usize);
        f.buffer_mut()
            .set_stringn(area.x + x, area.y + y, value, max as usize, style);
    }
}

fn meter(label: &str, level: f32, peak: f32, width: u16, theme: Theme) -> Line<'static> {
    let db = |v: f32| if v > 1e-6 { 20.0 * v.log10() } else { -120.0 };
    let slots = width.saturating_sub(9).clamp(1, 16) as usize;
    let scale = |v: f32| (((db(v) + 40.0) / 43.0).clamp(0.0, 1.0) * slots as f32).round() as usize;
    let lit = scale(level);
    let held = scale(peak);
    let mut spans = vec![Span::styled(format!("{label} "), Style::default().fg(theme.dim))];
    for i in 0..slots {
        let (glyph, color) = if held > 0 && i == held - 1 {
            ("┃", if peak >= 1.0 { theme.err } else { theme.fg })
        } else if i < lit {
            ("▪", theme.fg)
        } else {
            ("▫", theme.dim)
        };
        spans.push(Span::styled(glyph, Style::default().fg(color)));
    }
    let value = if db(level) < -60.0 {
        "  -∞".into()
    } else {
        format!(" {:>+4.0}", db(level))
    };
    spans.push(Span::styled(value, Style::default().fg(theme.dim)));
    Line::from(spans)
}

fn region(area: Rect, y: u16, height: u16) -> Rect {
    Rect::new(
        area.x,
        area.y + y.min(area.height),
        area.width,
        height.min(area.height.saturating_sub(y)),
    )
}

pub(super) fn draw(f: &mut Frame, app: &mut App, area: Rect) -> bool {
    let theme = th();
    let frame = block("XX-90 CASSETTE").border_type(BorderType::Plain);
    let inner = frame.inner(area);
    f.render_widget(frame, area);
    if inner.is_empty() {
        return false;
    }
    let track = app.current_track().cloned();
    let title = track
        .as_ref()
        .map(|t| {
            if t.artist.is_empty() {
                t.title.clone()
            } else {
                format!("{} — {}", t.artist, t.title)
            }
        })
        .unwrap_or_else(|| {
            app.status
                .path
                .as_ref()
                .and_then(|p| p.file_stem())
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| app.t("nothing_playing").into())
        });
    let state = app.status.state;
    let position = app.engine.position();
    let duration = app.seek_duration();
    let preview = app.mouse.seek_preview(app.status.path.as_deref());
    let displayed_position = preview.and_then(|r| duration.map(|d| d * r)).unwrap_or(position);
    let p = progress(displayed_position, duration);
    let mode = if app.settings.visual.reduce_motion {
        CassetteMotion::Off
    } else {
        app.settings.appearance.cassette_motion
    };
    if app.cassette.motion.track.as_deref() != app.status.path.as_deref() {
        app.cassette.meter_peak = [0.0; 2];
    }
    app.cassette.motion.advance(
        Instant::now(),
        app.status.path.as_deref(),
        position,
        duration,
        state,
        mode,
    );
    if inner.width < 12 || inner.height < 5 {
        f.render_widget(Paragraph::new(truncate(&title, inner.width as usize)), inner);
        return track.is_some();
    }
    let picker = app.art.picker.clone().unwrap_or_else(Picker::halfblocks);
    let FontSize { width: cw, height: ch } = picker.font_size();
    let cell = (cw.clamp(1, 32), ch.clamp(1, 64));
    let aspect = (raster::HEIGHT / raster::WIDTH) * f32::from(cell.0) / f32::from(cell.1);
    let image_mode = app.settings.appearance.images;
    let native = theme.truecolor
        && !app.output_picker
        && matches!(
            choose_backend(image_mode, app.art.detected()),
            Backend::Graphics(ProtocolType::Kitty)
        );
    // The reference leaves a small margin around its wide body, a two-line
    // counter, a separate analyzer/meter row and a four-line information block.
    let details = if inner.height >= 28 {
        4
    } else if inner.height >= 15 {
        3
    } else {
        2
    };
    let counters = if inner.height >= 9 { 2 } else { 1 };
    let visual_h = if inner.height >= 42 {
        7
    } else if inner.height >= 32 {
        5
    } else if inner.height >= 19 {
        2
    } else {
        0
    };
    let top = if inner.height >= 36 {
        2
    } else if inner.height >= 28 {
        1
    } else {
        0
    };
    let gap = if inner.height >= 40 { 1 } else { 0 };
    let available = inner.height.saturating_sub(details + counters + visual_h + top + gap);
    let width = inner
        .width
        .saturating_sub(if inner.width >= 45 { 4 } else { 2 })
        .min(180)
        .min((f32::from(available) / aspect).floor() as u16);
    let height = ((f32::from(width) * aspect).round() as u16).max(1).min(available);
    let body = Rect::new(inner.x + (inner.width - width) / 2, inner.y + top, width, height);
    let mut ids = app.cassette.image_ids;
    let mechanics = (radii(p), app.cassette.motion.phase);
    let cover = if image_mode == ImageMode::Off {
        None
    } else {
        app.cassette_cover()
    };
    let key = CacheKey {
        width,
        height,
        cover: cover.map(|(id, _)| id),
        mode: image_mode,
        scheme: theme.scheme,
        truecolor: theme.truecolor,
        native: native && width >= 25 && height >= 9,
        compress: picker.capabilities().contains(&Capability::KittyCompression),
        cell,
    };
    if !body.is_empty() {
        if app.cassette.surface.as_ref().is_none_or(|s| s.key != key) {
            app.cassette.surface = Some(Surface::new(
                key,
                cover.map(|(_, im)| im),
                theme,
                picker.tmux_detected(),
                &mut ids,
                mechanics,
            ));
            app.cassette.image_ids = ids;
        }
        let cassette = &mut app.cassette;
        let surface = cassette.surface.as_mut().unwrap();
        surface.render(f, body, mechanics.0, mechanics.1, &mut cassette.image_ids);
        cassette.drew_surface = true;
        cassette.drew_native = surface.native.is_some();
        let Labels { paper, left, right, .. } = labels(width, height);
        let ink = Style::default()
            .fg(color(gray(21), theme.truecolor))
            .bg(color(gray(235), theme.truecolor));
        let panel_text = |f: &mut Frame, r: Rect, row: u16, value: &str, style: Style, center: bool| {
            if r.is_empty() || row >= r.height {
                return;
            }
            let val = truncate(value, r.width as usize);
            let used = UnicodeWidthStr::width(val.as_str()) as u16;
            let pad = if center { (r.width - used) / 2 } else { 0 };
            // Clear the entire paper row; no graphics placeholders beneath it.
            text(f, body, r.x, r.y + row, &" ".repeat(r.width as usize), style);
            text(f, body, r.x + pad, r.y + row, &val, style);
        };
        if !paper.is_empty() {
            let album = track
                .as_ref()
                .filter(|t| !t.album.is_empty())
                .map_or("XX AUDIO", |t| t.album.as_str());
            let first = if paper.width >= 18 {
                let a = truncate(&album.to_uppercase(), paper.width.saturating_sub(14) as usize);
                let padding = (paper.width.saturating_sub(UnicodeWidthStr::width(a.as_str()) as u16)) / 2;
                format!("SIDE A{}{}", " ".repeat(padding.saturating_sub(6) as usize), a)
            } else {
                album.to_uppercase()
            };
            panel_text(f, paper, 0, &first, ink, false);
            panel_text(f, paper, 1, &title.to_uppercase(), ink, true);
        } else if height >= 3 && width >= 9 {
            let glyphs = ["◴", "◷", "◶", "◵"];
            for (i, cx) in [0.298, 0.696].into_iter().enumerate() {
                let step = (app.cassette.motion.phase[i] / TAU * 4.0) as usize % 4;
                text(
                    f,
                    body,
                    (width as f32 * cx) as u16,
                    (height as f32 * 0.46) as u16,
                    glyphs[step],
                    Style::default().fg(Color::White).bg(Color::Black),
                );
            }
        }
        if !left.is_empty() && !key.native {
            panel_text(f, left, 0, "TYPE I · BIAS", ink, false);
            panel_text(
                f,
                left,
                1,
                "XX TAPE SYSTEM",
                Style::default().fg(color(gray(22), theme.truecolor)).bg(theme.dim),
                false,
            );
            panel_text(f, right, 0, "C-90", ink, true);
            panel_text(f, right, 1, "STEREO", ink, true);
        }
    }
    let counter_y = top + height + gap;
    let counter = Rect::new(body.x, inner.y + counter_y, body.width, counters);
    let state_label = app.t(match state {
        PlayState::Playing => "cassette_playing",
        PlayState::Paused => "cassette_paused",
        PlayState::Stopped => "cassette_stopped",
    });
    let pos_str = fmt_time(displayed_position);
    let dur_str = duration.map_or("--:--".into(), fmt_time);
    let icon = match state {
        PlayState::Playing => "▶",
        PlayState::Paused => "Ⅱ",
        PlayState::Stopped => "■",
    };
    let strip_style = Style::default()
        .bg(if theme.truecolor {
            Color::Rgb(30, 30, 30)
        } else {
            Color::DarkGray
        })
        .fg(theme.fg);
    for row in 0..counter.height {
        text(f, counter, 0, row, &" ".repeat(counter.width as usize), strip_style);
    }
    let playback = format!(
        "TAPE {} {pos_str}",
        if state == PlayState::Playing {
            "PLAY"
        } else if state == PlayState::Paused {
            "PAUSE"
        } else {
            "STOP"
        }
    );
    let playback_width = UnicodeWidthStr::width(playback.as_str()) as u16;
    let bar_width = counter
        .width
        .saturating_sub(playback_width + 2)
        .min(counter.width * 36 / 100);
    let active = (p * f32::from(bar_width)).round() as u16;
    for x in 0..bar_width {
        text(
            f,
            counter,
            x,
            0,
            if x < active && duration.is_some() { "▥" } else { "░" },
            strip_style.fg(if x < active && duration.is_some() {
                theme.dim
            } else {
                theme.faint
            }),
        );
    }
    text(
        f,
        counter,
        counter.width.saturating_sub(playback_width),
        0,
        &playback,
        strip_style,
    );
    if duration.is_some() && state != PlayState::Stopped && counter.width > 1 {
        app.mouse.add(region(counter, 0, 1), Target::Seek);
    }
    if counters > 1 {
        let count = pos_str.replace(':', "");
        let end = dur_str.replace(':', "");
        text(
            f,
            counter,
            0,
            1,
            &format!("COUNTER: {count:0>4} / {end:0>4}"),
            strip_style,
        );
        let v = format!("A {icon} {state_label}");
        let vx = counter.width.saturating_sub(UnicodeWidthStr::width(v.as_str()) as u16);
        if vx >= 23 {
            text(f, counter, vx, 1, &v, strip_style);
        }
    }
    let extra = inner.height.saturating_sub(counter_y + counters + visual_h + details);
    let mut y = counter_y + counters + if visual_h > 0 { extra * 2 / 3 } else { 0 };
    if visual_h > 0 {
        let graph_width = (body.width * 39 / 100).max(1);
        let meter_width = (body.width * 38 / 100).max(1);
        let meters = Rect::new(body.x + body.width * 52 / 100, inner.y + y, meter_width, visual_h);
        app.update_visual();
        let bars = &app.analyzer.bars;
        if !bars.is_empty() {
            let graph = Rect::new(body.x, inner.y + y, graph_width, visual_h);
            let accent = if theme.scheme == crate::config::ColorScheme::Black && theme.truecolor {
                Color::Rgb(166, 230, 158)
            } else {
                theme.accent
            };
            for x in 0..graph.width {
                let i = usize::from(x) * bars.len() / usize::from(graph.width);
                let units = (bars[i].clamp(0.0, 1.0).powf(0.7) * f32::from(graph.height) * 8.0).round() as i32;
                for row in 0..graph.height {
                    let sym = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"]
                        [(units - i32::from(row) * 8).clamp(0, 8) as usize];
                    if let Some(cell) = f.buffer_mut().cell_mut((graph.x + x, graph.bottom() - 1 - row)) {
                        cell.set_symbol(sym).set_fg(accent);
                    }
                }
            }
        }
        app.cassette.update_meters(Instant::now(), [app.meter_l, app.meter_r]);
        let meter_y = visual_h.saturating_sub(3) / 2;
        if visual_h >= 5 {
            let guides = if meter_width >= 22 {
                let a = meter_width.saturating_sub(13) as usize;
                format!("[-{:>a$}-]  [-   -]", "")
            } else {
                format!("[-{:>width$}-]", "", width = meter_width.saturating_sub(4) as usize)
            };
            text(
                f,
                meters,
                0,
                meter_y.saturating_sub(1),
                &guides,
                Style::default().fg(theme.dim),
            );
            text(f, meters, 0, meter_y + 2, &guides, Style::default().fg(theme.dim));
        }
        f.render_widget(
            Paragraph::new(meter("L", app.meter_l, app.cassette.meter_peak[0], meter_width, theme)),
            region(meters, meter_y, 1),
        );
        f.render_widget(
            Paragraph::new(meter("R", app.meter_r, app.cassette.meter_peak[1], meter_width, theme)),
            region(meters, meter_y + 1, 1),
        );
        if state == PlayState::Playing && !app.analysis_active && app.meter_l.max(app.meter_r) < 0.001 {
            f.render_widget(
                Paragraph::new(app.t("cassette_inactive")).style(Style::default().fg(theme.dim)),
                region(meters, visual_h - 1, 1),
            );
        }
        y += visual_h + if extra >= 3 { 1 } else { 0 };
    }
    let info = Rect::new(
        body.x,
        inner.y + y.min(inner.height),
        body.width,
        inner.height.saturating_sub(y),
    );
    let mut y = 0;
    let mode = if app.dop_active() {
        "DoP"
    } else if app.settings.bit_perfect {
        "BIT-PERFECT"
    } else if app.settings.output_mode == OutputMode::Direct {
        "DIRECT"
    } else {
        "DSP"
    };
    let number = track
        .as_ref()
        .filter(|t| t.track_no > 0)
        .map_or("--".into(), |t| format!("{:02}", t.track_no));
    let eq = if app.settings.eq.enabled && mode == "DSP" {
        " EQ"
    } else {
        ""
    };
    if details >= 4 {
        text(
            f,
            info,
            0,
            y,
            &format!(
                "{}  TRK {number}  {mode}{eq}  TAPE MODE",
                if state == PlayState::Playing && state_label == "PLAYING" {
                    "PLAY"
                } else {
                    state_label
                }
            ),
            Style::default().fg(theme.fg),
        );
        y += 1;
    }
    text(
        f,
        info,
        0,
        y,
        &format!("{pos_str} / {dur_str}"),
        Style::default().fg(theme.dim),
    );
    // The full-color deck uses printed uppercase typography; retain the exact
    // original title in the low-color accessibility fallback.
    let displayed_title = if theme.truecolor { title.to_uppercase() } else { title };
    text(f, info, 0, y + 1, &displayed_title, Style::default().fg(theme.fg));
    if details >= 3 {
        let technical = if let Some(src) = &app.status.source {
            let bits = src
                .bits_per_sample
                .or_else(|| track.as_ref().map(|t| t.bits).filter(|b| *b > 0));
            let bits = bits.map_or(String::new(), |n| format!("{n}BIT "));
            format!(
                "{} {bits}{:.1}KHZ {}CH",
                src.codec.to_uppercase(),
                src.dsd_rate.unwrap_or(src.sample_rate) as f32 / 1000.0,
                src.channels
            )
        } else {
            String::new()
        };
        text(f, info, 0, y + 2, &technical, Style::default().fg(theme.dim));
    }
    track.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tape_conserves_area_and_moves_between_reels() {
        let mut last = radii(0.0);
        assert_eq!(last, [FULL, CORE]);
        for p in [0.25, 0.5, 0.75, 1.0] {
            let r = radii(p);
            assert!(r[0] < last[0] && r[1] > last[1]);
            assert!((r[0].powi(2) + r[1].powi(2) - FULL.powi(2) - CORE.powi(2)).abs() < 0.001);
            last = r;
        }
        assert_eq!(last, [CORE, FULL]);
        assert_eq!(progress(5.0, None), 0.5);
        assert_eq!(progress(5.0, Some(0.0)), 0.5);
    }

    #[test]
    fn motion_follows_playback_pauses_seeks_and_resets() {
        let mut motion = Motion::default();
        let start = motion.tick;
        let track = Some(Path::new("one.flac"));
        motion.advance(start, track, 0.0, Some(100.0), PlayState::Playing, CassetteMotion::Full);
        motion.advance(
            start + Duration::from_millis(100),
            track,
            0.1,
            Some(100.0),
            PlayState::Playing,
            CassetteMotion::Full,
        );
        assert!(motion.phase[0] > 0.0 && motion.phase[1] > 0.4);
        assert!(motion.phase[1] - 0.4 > motion.phase[0]);
        motion.advance(
            start + Duration::from_millis(200),
            track,
            50.0,
            Some(100.0),
            PlayState::Playing,
            CassetteMotion::Full,
        );
        assert!(motion.seek > 0.0);
        motion.advance(
            start + Duration::from_millis(300),
            track,
            5.0,
            Some(100.0),
            PlayState::Playing,
            CassetteMotion::Full,
        );
        assert!(motion.seek < 0.0);
        for i in 4..20 {
            motion.advance(
                start + Duration::from_millis(i * 100),
                track,
                5.0,
                Some(100.0),
                PlayState::Paused,
                CassetteMotion::Full,
            );
        }
        assert_eq!(motion.speed, 0.0);
        let phase = motion.phase;
        motion.advance(
            start + Duration::from_secs(2),
            track,
            5.0,
            Some(100.0),
            PlayState::Paused,
            CassetteMotion::Full,
        );
        assert_eq!(phase, motion.phase);
        motion.advance(
            start + Duration::from_secs(3),
            Some(Path::new("two.flac")),
            0.0,
            None,
            PlayState::Playing,
            CassetteMotion::Off,
        );
        assert_eq!(motion.phase, [0.0, 0.4]);
    }

    #[test]
    fn crop_and_cache_handle_missing_and_invalid_artwork() {
        assert!(crop(&RgbaImage::new(0, 0), 20, 10).is_none());
        let img = RgbaImage::from_pixel(100, 50, image::Rgba([232, 12, 65, 255]));
        assert_eq!(crop(&img, 20, 20).unwrap().dimensions(), (20, 20));
        for &scheme in crate::config::ColorScheme::ALL {
            for truecolor in [false, true] {
                let theme = Theme::new(scheme, truecolor);
                let key = CacheKey {
                    width: 40,
                    height: 13,
                    cover: Some(1),
                    mode: ImageMode::Auto,
                    scheme,
                    truecolor,
                    native: false,
                    compress: false,
                    cell: (5, 10),
                };
                let with = Surface::new(
                    key,
                    Some(&img),
                    theme,
                    false,
                    &mut ImageIds::default(),
                    (radii(0.5), [0.0, 0.4]),
                );
                let without = Surface::new(
                    key,
                    None,
                    theme,
                    false,
                    &mut ImageIds::default(),
                    (radii(0.5), [0.0, 0.4]),
                );
                assert_ne!(with.pixels, without.pixels);
                assert_eq!(with.pixels.dimensions(), (200, 130));
                assert_ne!(
                    raster::frame(&with.face, 200, 130, (60, 45, 80, 40), radii(0.0), [0.0, 0.4]),
                    raster::frame(&with.face, 200, 130, (60, 45, 80, 40), radii(1.0), [0.3, 1.2])
                );
            }
        }
    }
    #[test]
    fn high_resolution_tiles_cover_face_without_touching_metadata() {
        let theme = Theme::new(crate::config::ColorScheme::Black, true);
        let key = CacheKey {
            width: 72,
            height: 29,
            cover: Some(1),
            mode: ImageMode::Kitty,
            scheme: theme.scheme,
            truecolor: true,
            native: true,
            compress: true,
            cell: (10, 20),
        };
        let red = RgbaImage::from_pixel(100, 300, image::Rgba([240, 12, 9, 255]));
        let blue = RgbaImage::from_pixel(300, 100, image::Rgba([9, 12, 240, 255]));
        let mut image_ids = ImageIds::default();
        let mut a = Surface::new(key, Some(&red), theme, false, &mut image_ids, (radii(0.5), [0.0, 0.4]));
        let b = Surface::new(
            key,
            Some(&blue),
            theme,
            false,
            &mut ImageIds::default(),
            (radii(0.5), [0.0, 0.4]),
        );
        assert_eq!(a.pixels.get_pixel(20, 300), b.pixels.get_pixel(20, 300));
        assert_ne!(a.pixels.get_pixel(130, 250), b.pixels.get_pixel(130, 250));
        let deck = a.native.as_mut().unwrap();
        let paper = labels(key.width, key.height).paper;
        let area: u32 = deck
            .tiles
            .iter()
            .map(|t| u32::from(t.rect.width) * u32::from(t.rect.height))
            .sum();
        assert_eq!(
            area,
            u32::from(key.width) * u32::from(key.height) - u32::from(paper.width) * u32::from(paper.height)
        );
        assert_eq!(deck.tiles.iter().filter(|t| t.moving).count(), 1);
        let ids: Vec<_> = deck.tiles.iter().map(|t| t.frame.id).collect();
        assert!(deck.update(key, &a.face, radii(0.9), [1.3, 2.1], &mut image_ids));
        for (before, tile) in ids.into_iter().zip(&deck.tiles) {
            assert_eq!(before.abs_diff(tile.frame.id), u32::from(tile.moving));
        }
    }
}
