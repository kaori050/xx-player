//! A layered half-block cassette: a cached, cropped label and plastic shell, with
//! independent, playback-clocked tape packs and hubs composited over the label.
//! No terminal image uploads or audio-path work are needed to animate the deck.

use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use image::{RgbaImage, imageops};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::app::{App, fmt_time};
use crate::audio::PlayState;
use crate::config::{CassetteMotion, ImageMode, OutputMode};
use crate::ui::draw::{block, spectrum, truncate};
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
}

#[derive(Clone, Copy)]
struct ReelPixel {
    index: usize,
    radius: f32,
    angle: f32,
}

struct Surface {
    key: CacheKey,
    base: Vec<Color>,
    reels: Vec<Option<ReelPixel>>,
}

#[derive(Default)]
pub struct Cassette {
    motion: Motion,
    surface: Option<Surface>,
    meter_peak: [f32; 2],
    meter_tick: Option<Instant>,
}

impl Cassette {
    pub fn invalidate(&mut self) {
        self.surface = None;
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

fn dist(x: f32, y: f32, cx: f32, cy: f32) -> f32 {
    (x - cx).hypot(y - cy)
}

// Coordinates are in a 100 × 64 physical face rather than character cells.
fn shell(x: f32, y: f32, accent: Rgb, label: Rgb) -> Rgb {
    let edge = x.min(100.0 - x).min(y).min(64.0 - y);
    let corner = x.min(100.0 - x) + y.min(64.0 - y);
    if corner < 4.0 {
        return gray(12);
    }
    if edge < 1.5 || corner < 5.5 {
        return gray(180);
    }
    if edge < 3.0 {
        return gray(39);
    }
    if edge < 4.0 {
        return gray(100);
    }
    // A recessed sticker, paper inscription, and contrasting lower legend.
    let mut c = if (6.0..94.0).contains(&x) && (5.0..50.0).contains(&y) {
        if y < 16.0 {
            gray(if y > 15.0 || (y - 10.0).abs() < 0.45 { 152 } else { 230 })
        } else if y < 46.5 {
            label
        } else {
            gray(29)
        }
    } else {
        gray(if (y as u32).is_multiple_of(3) { 50 } else { 33 })
    };
    // Dark inspection window, with calibration markings and a visible tape path.
    if (17.0..83.0).contains(&x) && (21.5..44.5).contains(&y) {
        let rim = (x - 17.0).min(83.0 - x).min(y - 21.5).min(44.5 - y);
        c = if rim < 0.9 {
            gray(148)
        } else if rim < 1.8 {
            gray(49)
        } else if (y - 40.0).abs() < 0.55 || (y - 26.0).abs() < 0.35 {
            gray(104)
        } else if (x - 50.0).abs() < 0.65 && (29.0..38.0).contains(&y) {
            gray(175)
        } else if (y - 28.0).abs() < 0.85 && (x as u32).is_multiple_of(5) {
            gray(113)
        } else {
            gray(if (y as u32).is_multiple_of(3) { 26 } else { 14 })
        };
    }
    // Lower trapezoidal reinforcement plate, pressure-pad slot and detection holes.
    if y > 51.0 && y < 62.0 && (x - 50.0).abs() < 22.0 + (y - 51.0) * 0.72 {
        c = gray(if y < 52.3 || (x - 50.0).abs() > 20.7 + (y - 51.0) * 0.72 {
            126
        } else {
            43
        });
        if y > 55.0 && y < 59.0 && (x - 50.0).abs() < 8.0 {
            c = gray(8);
        }
        for cx in [30.5, 69.5] {
            let d = dist(x, y, cx, 57.5);
            if d < 3.5 {
                c = gray(if d > 2.4 { 121 } else { 9 });
            }
        }
        for cx in [39.0, 61.0] {
            if (x - cx).abs() < 2.7 && (59.5..62.0).contains(&y) {
                c = gray(6);
            }
        }
    }
    if y > 61.5 && (x < 18.0 || x > 82.0) && (x as u32 % 4) < 2 {
        c = gray(91);
    }
    if (x - 12.0).abs() < 2.0 && (y - 48.5).abs() < 0.45 {
        c = accent;
    }
    for (cx, cy) in [(5.0, 5.0), (95.0, 5.0), (5.0, 59.0), (95.0, 59.0), (50.0, 61.0)] {
        let d = dist(x, y, cx, cy);
        if d < 2.15 {
            c = if d > 1.55 {
                gray(159)
            } else if (x - cx).abs() < 0.42 || (y - cy).abs() < 0.42 {
                gray(22)
            } else {
                gray(107)
            };
        }
    }
    c
}

fn reel(pixel: ReelPixel, radius: f32, phase: f32) -> Rgb {
    let r = pixel.radius;
    let a = pixel.angle;
    if r > 10.9 {
        return gray(116);
    }
    if r > 10.3 {
        return gray(42);
    }
    if r > CORE + 0.5 {
        if r > radius {
            return gray(16);
        }
        // Stationary magnetic tape pack highlights; no fake audio motion.
        let groove = ((r * 16.0).sin() * 7.0 + a.sin().abs() * 8.0 + 43.0) as u8;
        return [groove + 8, groove, groove.saturating_sub(6)];
    }
    if r > 4.8 {
        return gray(155);
    }
    if r > 4.1 {
        return gray(224);
    }
    // Six rotating metal teeth cut into the darker hollow of the hub.
    let tooth = ((a - phase) * 6.0).cos() > 0.12;
    if r > 2.0 {
        return gray(if tooth { 215 } else { 39 });
    }
    if r > 1.25 {
        return gray(115);
    }
    gray(7)
}

impl Surface {
    fn new(key: CacheKey, cover: Option<&RgbaImage>, theme: Theme) -> Self {
        let w = usize::from(key.width);
        let h = usize::from(key.height) * 2;
        let artwork = cover.and_then(|im| {
            crop(
                im,
                ((w as f32 * 0.88).ceil() as u32).max(1),
                ((h as f32 * 30.5 / 64.0).ceil() as u32).max(1),
            )
        });
        let accent = rgb(theme.accent);
        let mut base = Vec::with_capacity(w * h);
        let mut reels = Vec::with_capacity(w * h);
        for py in 0..h {
            for px in 0..w {
                let x = (px as f32 + 0.5) * 100.0 / w as f32;
                let y = (py as f32 + 0.5) * 64.0 / h as f32;
                let mut label = if ((x + y * 1.6) as u32 / 9).is_multiple_of(2) {
                    accent.map(|v| (v as f32 * 0.47) as u8)
                } else {
                    gray(if (py % 4) == 0 { 62 } else { 35 })
                };
                if let Some(im) = &artwork {
                    let ix = (((x - 6.0) / 88.0).clamp(0.0, 0.999) * im.width() as f32) as u32;
                    let iy = (((y - 16.0) / 30.5).clamp(0.0, 0.999) * im.height() as f32) as u32;
                    let [r, g, b, a] = im.get_pixel(ix, iy).0;
                    label = [r, g, b].map(|v| ((u16::from(v) * u16::from(a) + 32 * (255 - u16::from(a))) / 255) as u8);
                    if key.mode == ImageMode::Text {
                        let lum = (u16::from(label[0]) * 3 + u16::from(label[1]) * 6 + u16::from(label[2])) / 10;
                        label = gray(lum as u8);
                    }
                }
                base.push(color(shell(x, y, accent, label), key.truecolor));
                let reel = [30.5, 69.5].into_iter().enumerate().find_map(|(index, cx)| {
                    let dx = x - cx;
                    let dy = y - 33.0;
                    let radius = dx.hypot(dy);
                    (radius < 11.5).then(|| ReelPixel {
                        index,
                        radius,
                        angle: dy.atan2(dx),
                    })
                });
                reels.push(reel);
            }
        }
        Self { key, base, reels }
    }

    fn pixel(&self, index: usize, radii: [f32; 2], phase: [f32; 2]) -> Color {
        self.reels[index].map_or(self.base[index], |p| {
            color(reel(p, radii[p.index], phase[p.index]), self.key.truecolor)
        })
    }

    fn render(&self, f: &mut Frame, area: Rect, radii: [f32; 2], phase: [f32; 2]) {
        let w = area.width as usize;
        for y in 0..area.height {
            for x in 0..area.width {
                let i = (y as usize * 2) * w + x as usize;
                if let Some(cell) = f.buffer_mut().cell_mut((area.x + x, area.y + y)) {
                    cell.set_symbol("▀")
                        .set_fg(self.pixel(i, radii, phase))
                        .set_bg(self.pixel(i + w, radii, phase));
                }
            }
        }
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
    let slots = width.saturating_sub(9).max(1) as usize;
    let scale = |v: f32| (((db(v) + 60.0) / 63.0).clamp(0.0, 1.0) * slots as f32).round() as usize;
    let lit = scale(level);
    let held = scale(peak);
    let mut spans = vec![Span::styled(format!("{label} "), Style::default().fg(theme.dim))];
    for i in 0..slots {
        let (glyph, color) = if held > 0 && i == held - 1 {
            ("┃", if peak >= 1.0 { theme.err } else { theme.fg })
        } else if i < lit {
            ("■", theme.accent)
        } else {
            ("·", theme.faint)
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
    let heading = format!("XX-90 CASSETTE · {}", app.t("layout_cassette"));
    let frame = block(&heading);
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
    let details = if inner.height >= 15 { 4 } else { 2 };
    let counters = if inner.height >= 9 { 2 } else { 1 };
    let visual_h = if inner.height >= 24 {
        5
    } else if inner.height >= 17 {
        3
    } else {
        0
    };
    let available = inner.height.saturating_sub(details + counters + visual_h);
    // Fit a 100:64 face to a 2:1 character cell, with a bound on cache size.
    let width = inner
        .width
        .saturating_sub(2)
        .min(180)
        .min((f32::from(available) * 3.125).floor() as u16);
    let height = ((f32::from(width) / 3.125).round() as u16).max(1).min(available);
    let body = Rect::new(inner.x + (inner.width - width) / 2, inner.y, width, height);
    let image_mode = app.settings.appearance.images;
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
    };
    if !body.is_empty() {
        if app.cassette.surface.as_ref().is_none_or(|s| s.key != key) {
            app.cassette.surface = Some(Surface::new(key, cover.map(|(_, im)| im), theme));
        }
        let surface = app.cassette.surface.as_ref().unwrap();
        surface.render(f, body, radii(p), app.cassette.motion.phase);
        if width >= 25 && height >= 9 {
            let ink = Style::default()
                .fg(color(gray(28), theme.truecolor))
                .bg(color(gray(230), theme.truecolor));
            let x = (width / 15).max(2);
            let y = ((height as f32 * 0.09).ceil() as u16).max(1);
            let album = track
                .as_ref()
                .filter(|t| !t.album.is_empty())
                .map_or("XX AUDIO", |t| t.album.as_str());
            let label_width = width.saturating_sub(x * 2) as usize;
            text(
                f,
                body,
                x,
                y,
                &truncate(&format!("SIDE A  {}", album.to_uppercase()), label_width),
                ink.bold(),
            );
            if height >= 12 {
                text(
                    f,
                    body,
                    x,
                    y + 1,
                    &truncate(&format!("        {}", title.to_uppercase()), label_width),
                    ink,
                );
            }
            if width >= 43 && height >= 13 {
                let legend = Style::default()
                    .fg(color(gray(217), theme.truecolor))
                    .bg(color(gray(29), theme.truecolor));
                let y = (height as f32 * 0.75) as u16;
                text(f, body, x, y, "TYPE I · NORMAL BIAS", legend);
                text(f, body, width.saturating_sub(14), y, "C-90  STEREO", legend.bold());
            }
        } else if height >= 3 && width >= 9 {
            // At thumbnail sizes the raster cannot resolve individual hub teeth.
            let glyphs = ["◴", "◷", "◶", "◵"];
            for (i, cx) in [0.305, 0.695].into_iter().enumerate() {
                let step = (app.cassette.motion.phase[i] / TAU * 4.0) as usize % 4;
                text(
                    f,
                    body,
                    (width as f32 * cx) as u16,
                    height / 2,
                    glyphs[step],
                    Style::default().fg(Color::White).bg(Color::Black),
                );
            }
        }
    }
    let counter_y = height;
    let counter = region(inner, counter_y, 1);
    let active = (p * counter.width as f32).round() as u16;
    for x in 0..counter.width {
        if let Some(cell) = f.buffer_mut().cell_mut((counter.x + x, counter.y)) {
            cell.set_symbol(if x < active && duration.is_some() { "━" } else { "─" })
                .set_fg(if x < active && duration.is_some() {
                    theme.accent
                } else {
                    theme.dim
                });
        }
    }
    if duration.is_some() && state != PlayState::Stopped && counter.width > 1 {
        app.mouse.add(counter, Target::Seek);
    }
    let state_label = app.t(match state {
        PlayState::Playing => "cassette_playing",
        PlayState::Paused => "cassette_paused",
        PlayState::Stopped => "cassette_stopped",
    });
    let pos_str = fmt_time(displayed_position);
    let dur_str = duration.map_or("--:--".into(), fmt_time);
    if counters > 1 {
        let count = pos_str.replace(':', "");
        let end = dur_str.replace(':', "");
        let icon = match state {
            PlayState::Playing => "▶",
            PlayState::Paused => "Ⅱ",
            PlayState::Stopped => "■",
        };
        text(
            f,
            inner,
            0,
            counter_y + 1,
            &format!("COUNTER: {count:0>4} / {end:0>4}   A {icon} {state_label}"),
            Style::default().fg(theme.accent),
        );
    }
    let mut y = counter_y + counters;
    if visual_h > 0 {
        let meter_width = (inner.width / 2).max(18).min(inner.width);
        let graph_width = inner.width - meter_width;
        let graph = Rect::new(inner.x, inner.y + y, graph_width, visual_h);
        let meters = Rect::new(inner.x + graph_width, inner.y + y, meter_width, visual_h);
        if graph_width > 2 {
            spectrum(f, app, graph);
        }
        app.cassette.update_meters(Instant::now(), [app.meter_l, app.meter_r]);
        f.render_widget(
            Paragraph::new(meter("L", app.meter_l, app.cassette.meter_peak[0], meter_width, theme)),
            region(meters, 1, 1),
        );
        f.render_widget(
            Paragraph::new(meter("R", app.meter_r, app.cassette.meter_peak[1], meter_width, theme)),
            region(meters, 2, 1),
        );
        if state == PlayState::Playing && !app.analysis_active && app.meter_l.max(app.meter_r) < 0.001 {
            f.render_widget(
                Paragraph::new(app.t("cassette_inactive")).style(Style::default().fg(theme.dim)),
                region(meters, 0, 1),
            );
        }
        y += visual_h;
    }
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
            inner,
            0,
            y,
            &format!("{state_label}  TRK {number}  {mode}{eq}"),
            Style::default().fg(theme.accent),
        );
        y += 1;
    }
    text(
        f,
        inner,
        0,
        y,
        &format!("{pos_str} / {dur_str}  {state_label}"),
        Style::default().fg(theme.dim),
    );
    text(f, inner, 0, y + 1, &title, Style::default().fg(theme.fg).bold());
    if details >= 4 {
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
        text(f, inner, 0, y + 2, &technical, Style::default().fg(theme.dim));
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
                };
                let with = Surface::new(key, Some(&img), theme);
                let without = Surface::new(key, None, theme);
                assert_ne!(with.base, without.base);
                assert_eq!(with.base.len(), 1040);
                assert!(with.reels.iter().any(Option::is_some));
                if !truecolor {
                    assert!(!with.base.iter().any(|c| matches!(c, Color::Rgb(..))));
                }
            }
        }
    }
}
