//! Terminal images: cover art and vinyl.
//! Backends: ratatui-image graphics protocols (Kitty/Sixel/iTerm2, detected by querying
//! the terminal), custom half-blocks, text art, or disabled.
//! Vinyl: prepare a bounded number of frames in the background (circular mask, grooved rim,
//! label, rotating cover); frame memory is limited by `VINYL_MEM_CAP`.
//! Sixel/iTerm2 redraw the entire image and flicker; in Auto mode the cover
//! stays static and the label rotates using TUI characters.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use image::{DynamicImage, Rgba, RgbaImage};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Rect, Size};
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Widget};
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::Protocol;
use ratatui_image::{Image, Resize};

use crate::config::{ImageMode, VinylMotion};
use crate::ui::theme::Theme;

/// Memory limit for vinyl frames (RGBA + encoded protocols).
pub const VINYL_MEM_CAP: usize = 32 * 1024 * 1024;
pub const VINYL_MAX_FRAMES: usize = 36;
pub const VINYL_MIN_FRAMES: usize = 8;
/// Maximum frame side length in pixels.
pub const VINYL_MAX_PX: u32 = 420;
/// 33⅓ RPM.
pub const VINYL_REV_SECS: f32 = 1.8;
/// Cover transition duration and number of steps (quantization).
pub const FADE: Duration = Duration::from_millis(480);
pub const FADE_STEPS: u32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Graphics(ProtocolType),
    Halfblocks,
    Text,
    Off,
}

impl Backend {
    pub fn label(self, lang: crate::i18n::Lang) -> &'static str {
        use crate::i18n::tr;
        match self {
            Backend::Graphics(ProtocolType::Kitty) => "Kitty",
            Backend::Graphics(ProtocolType::Sixel) => "Sixel",
            Backend::Graphics(ProtocolType::Iterm2) => "iTerm2",
            Backend::Graphics(ProtocolType::Halfblocks) | Backend::Halfblocks => tr(lang, "img_halfblocks"),
            Backend::Text => tr(lang, "img_text"),
            Backend::Off => tr(lang, "off"),
        }
    }
    /// Redrawing flickers because the image is sent again on each change.
    pub fn flickers(self) -> bool {
        matches!(self, Backend::Graphics(ProtocolType::Sixel | ProtocolType::Iterm2))
    }
}

/// Select backend from the manual setting or detection result.
pub fn choose_backend(mode: ImageMode, detected: Option<ProtocolType>) -> Backend {
    match mode {
        ImageMode::Off => Backend::Off,
        ImageMode::Text => Backend::Text,
        ImageMode::Halfblocks => Backend::Halfblocks,
        ImageMode::Kitty => Backend::Graphics(ProtocolType::Kitty),
        ImageMode::Sixel => Backend::Graphics(ProtocolType::Sixel),
        ImageMode::Iterm2 => Backend::Graphics(ProtocolType::Iterm2),
        ImageMode::Auto => match detected {
            Some(p) if p != ProtocolType::Halfblocks => Backend::Graphics(p),
            _ => Backend::Halfblocks,
        },
    }
}

/// Rotate using image frames or use a static image with a TUI label.
pub fn vinyl_animated(motion: VinylMotion, backend: Backend, reduce_motion: bool) -> bool {
    if reduce_motion || backend == Backend::Off {
        return false;
    }
    match motion {
        VinylMotion::Frames => true,
        VinylMotion::Static => false,
        VinylMotion::Auto => !backend.flickers(),
    }
}

// ------------------------------------------------------------------ frame generation

fn smooth(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn sample(img: &RgbaImage, u: f32, v: f32) -> [f32; 3] {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let x = (u * w).clamp(0.0, w - 1.0);
    let y = (v * h).clamp(0.0, h - 1.0);
    let (x0, y0) = (x.floor() as u32, y.floor() as u32);
    let (x1, y1) = ((x0 + 1).min(img.width() - 1), (y0 + 1).min(img.height() - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let p = |x, y| {
        let Rgba([r, g, b, _]) = *img.get_pixel(x, y);
        [r as f32, g as f32, b as f32]
    };
    mix(mix(p(x0, y0), p(x1, y0), fx), mix(p(x0, y1), p(x1, y1), fx), fy)
}

/// One record frame: angle `angle` (rad), side length `side` pixels.
pub fn vinyl_frame(
    cover: Option<&RgbaImage>,
    side: u32,
    angle: f32,
    bg: (u8, u8, u8),
    accent: (u8, u8, u8),
) -> RgbaImage {
    let s = side.max(8);
    let c = (s as f32 - 1.0) / 2.0;
    let r_out = s as f32 / 2.0 - 0.5;
    let r_cover = r_out * 0.60;
    let r_label = r_out * 0.13;
    let r_hole = (r_out * 0.025).max(1.0);
    let bgc = [bg.0 as f32, bg.1 as f32, bg.2 as f32];
    let acc = [accent.0 as f32, accent.1 as f32, accent.2 as f32];
    let (sin, cos) = angle.sin_cos();
    let mut img = RgbaImage::new(s, s);
    for y in 0..s {
        for x in 0..s {
            let (dx, dy) = (x as f32 - c, y as f32 - c);
            let r = (dx * dx + dy * dy).sqrt();
            // Rotated coordinates (rotation around the center).
            let (rx, ry) = (dx * cos + dy * sin, -dx * sin + dy * cos);
            // Grooves: dark base, concentric rings, and a stationary highlight.
            let groove = 0.5 + 0.5 * (r * 1.9).sin();
            let sheen = (dy.atan2(dx) * 2.0).cos().max(0.0).powi(6) * 26.0;
            let base = 16.0 + groove * 9.0 + sheen;
            let mut col = [base, base, base + 2.0];
            // Rim.
            let rim = smooth(r_out - 3.0, r_out - 1.5, r);
            col = mix(col, [58.0, 58.0, 62.0], rim);
            // Cover (rotating).
            if r < r_cover + 1.0 {
                let inner = match cover {
                    Some(cv) => sample(cv, rx / (r_cover * 2.0) + 0.5, ry / (r_cover * 2.0) + 0.5),
                    None => mix([30.0, 30.0, 34.0], acc, 0.35),
                };
                col = mix(inner, col, smooth(r_cover - 1.0, r_cover + 1.0, r));
            }
            // Label with a marker so rotation is visible even without cover art.
            if r < r_label + 1.0 {
                let mark = if rx > 0.0 && ry.abs() < r_label * 0.18 {
                    0.55
                } else {
                    0.0
                };
                let lab = mix(acc, [250.0, 250.0, 250.0], mark);
                col = mix(lab, col, smooth(r_label - 1.0, r_label + 1.0, r));
            }
            // Use the background for the hole and everything outside the disc.
            let hole = 1.0 - smooth(r_hole - 0.5, r_hole + 0.5, r);
            col = mix(col, bgc, hole);
            col = mix(col, bgc, smooth(r_out - 0.5, r_out + 0.5, r));
            img.put_pixel(x, y, Rgba([col[0] as u8, col[1] as u8, col[2] as u8, 255]));
        }
    }
    img
}

/// Number of frames that fit the memory limit.
pub fn frame_budget(side: u32, encoded: bool) -> usize {
    let per = side as usize * side as usize * 4 * if encoded { 14 } else { 10 } / 10;
    (VINYL_MEM_CAP / per.max(1)).clamp(VINYL_MIN_FRAMES, VINYL_MAX_FRAMES)
}

pub struct VinylJob {
    pub id: u64,
    pub cover: Option<Arc<RgbaImage>>,
    pub side: u32,
    pub frames: usize,
    pub bg: (u8, u8, u8),
    pub accent: (u8, u8, u8),
    /// For graphics protocols, encode frames in the background for the cell dimensions.
    pub picker: Option<(Picker, Size)>,
}

pub enum VinylFrames {
    Pixels(Vec<RgbaImage>),
    Encoded(Vec<Protocol>),
}

pub struct VinylDone {
    pub id: u64,
    pub frames: VinylFrames,
    pub bytes: usize,
}

pub struct VinylWorker {
    tx: Sender<VinylJob>,
    pub rx: Receiver<VinylDone>,
    latest: Arc<AtomicU64>,
}

impl VinylWorker {
    pub fn spawn() -> Self {
        let (tx, jobs) = mpsc::channel::<VinylJob>();
        let (dtx, rx) = mpsc::channel();
        let latest = Arc::new(AtomicU64::new(0));
        let lt = latest.clone();
        std::thread::Builder::new()
            .name("xx-vinyl".into())
            .spawn(move || {
                while let Ok(mut job) = jobs.recv() {
                    while let Ok(n) = jobs.try_recv() {
                        job = n;
                    }
                    let mut pixels = Vec::with_capacity(job.frames);
                    let mut encoded = Vec::new();
                    let mut bytes = 0;
                    for k in 0..job.frames {
                        if lt.load(Ordering::SeqCst) != job.id {
                            break;
                        }
                        let a = std::f32::consts::TAU * k as f32 / job.frames as f32;
                        let f = vinyl_frame(job.cover.as_deref(), job.side, a, job.bg, job.accent);
                        match &job.picker {
                            Some((p, size)) => {
                                if let Ok(proto) = p.new_protocol(DynamicImage::ImageRgba8(f), *size, Resize::Fit(None))
                                {
                                    bytes += (job.side * job.side * 4) as usize * 14 / 10;
                                    encoded.push(proto);
                                }
                            }
                            None => {
                                bytes += (job.side * job.side * 4) as usize;
                                pixels.push(f);
                            }
                        }
                    }
                    if lt.load(Ordering::SeqCst) != job.id {
                        continue;
                    }
                    let frames = if job.picker.is_some() {
                        VinylFrames::Encoded(encoded)
                    } else {
                        VinylFrames::Pixels(pixels)
                    };
                    let _ = dtx.send(VinylDone {
                        id: job.id,
                        frames,
                        bytes,
                    });
                }
            })
            .expect("поток винила");
        Self { tx, rx, latest }
    }

    pub fn request(&self, job: VinylJob) {
        self.latest.store(job.id, Ordering::SeqCst);
        let _ = self.tx.send(job);
    }
}

// ------------------------------------------------------------------ widgets

/// Half-blocks: fit a square image in `area` accounting for the 1:2 cell aspect ratio.
pub struct HalfBlocks<'a> {
    pub img: &'a RgbaImage,
    /// 0..1 opacity during the transition (blend with the background).
    pub alpha: f32,
    pub bg: (u8, u8, u8),
}

fn blend(p: &Rgba<u8>, bg: (u8, u8, u8), a: f32) -> Color {
    let m = |c: u8, b: u8| (b as f32 + (c as f32 - b as f32) * a) as u8;
    Color::Rgb(m(p[0], bg.0), m(p[1], bg.1), m(p[2], bg.2))
}

pub fn square_cells(area: Rect) -> Rect {
    let w = area.width.min(area.height * 2);
    let h = w / 2;
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

impl Widget for HalfBlocks<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let r = square_cells(area);
        if r.width == 0 || r.height == 0 {
            return;
        }
        let (iw, ih) = (self.img.width(), self.img.height());
        for cy in 0..r.height {
            for cx in 0..r.width {
                let px = (cx as u32 * iw / r.width as u32).min(iw - 1);
                let py_t = ((cy as u32 * 2) * ih / (r.height as u32 * 2)).min(ih - 1);
                let py_b = ((cy as u32 * 2 + 1) * ih / (r.height as u32 * 2)).min(ih - 1);
                let top = blend(self.img.get_pixel(px, py_t), self.bg, self.alpha);
                let bot = blend(self.img.get_pixel(px, py_b), self.bg, self.alpha);
                if let Some(cell) = buf.cell_mut((r.x + cx, r.y + cy)) {
                    cell.set_symbol("▀").set_fg(top).set_bg(bot);
                }
            }
        }
    }
}

const RAMP: &[u8] = b" .:-=+*#%@";

/// Text art: brightness maps to a character; use pixel color (truecolor) or the accent.
pub struct TextArt<'a> {
    pub img: &'a RgbaImage,
    pub alpha: f32,
    pub theme: Theme,
}

impl Widget for TextArt<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let r = square_cells(area);
        let r = Rect {
            height: r.height.max(1),
            ..r
        };
        if r.width == 0 {
            return;
        }
        let (iw, ih) = (self.img.width(), self.img.height());
        let bg = self.theme.bg_rgb();
        let lbg = 0.299 * bg.0 as f32 + 0.587 * bg.1 as f32 + 0.114 * bg.2 as f32;
        for cy in 0..r.height {
            for cx in 0..r.width {
                let p = self.img.get_pixel(
                    (cx as u32 * iw / r.width as u32).min(iw - 1),
                    ((cy as u32 * 2 + 1) * ih / (r.height as u32 * 2)).min(ih - 1),
                );
                let l = 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32;
                // The character reflects contrast with the background; the transition reduces density.
                let k = ((l - lbg).abs() / 255.0 * self.alpha * (RAMP.len() - 1) as f32).round() as usize;
                let ch = RAMP[k.min(RAMP.len() - 1)] as char;
                let fg = if self.theme.truecolor {
                    blend(p, bg, self.alpha)
                } else {
                    self.theme.accent
                };
                if let Some(cell) = buf.cell_mut((r.x + cx, r.y + cy)) {
                    cell.set_char(ch).set_fg(fg).set_bg(self.theme.bg);
                }
            }
        }
    }
}

/// Quantized transition fraction (0..1); `None` means the transition has finished.
pub fn fade_alpha(started: Instant, reduce_motion: bool) -> Option<f32> {
    if reduce_motion {
        return None;
    }
    let t = started.elapsed().as_secs_f32() / FADE.as_secs_f32();
    if t >= 1.0 {
        None
    } else {
        let step = ((t * FADE_STEPS as f32).floor() + 1.0) / FADE_STEPS as f32;
        Some(step.min(1.0))
    }
}

/// Rotating label characters for static mode.
pub const LABEL_SPIN: [&str; 4] = ["◴", "◷", "◶", "◵"];

// ------------------------------------------------------------------ state

struct StaticProto {
    id: u64,
    cells: Rect,
    proto: Protocol,
}

struct VinylCache {
    key: (u64, u16, u16, Backend, bool),
    frames: Option<VinylFrames>,
    bytes: usize,
}

pub struct Art {
    /// Terminal query result (None for tests or unknown capability, falling back to half-blocks).
    pub picker: Option<Picker>,
    pub cover: Option<Arc<RgbaImage>>,
    pub cover_id: u64,
    pub shown_at: Instant,
    static_proto: Option<StaticProto>,
    vinyl: Option<VinylCache>,
    worker: Option<VinylWorker>,
    vinyl_job: u64,
    /// Rotation phase from 0 to 1.
    pub phase: f32,
    last_tick: Instant,
}

impl Default for Art {
    fn default() -> Self {
        Self::new(None)
    }
}

impl Art {
    pub fn new(picker: Option<Picker>) -> Self {
        Self {
            picker,
            cover: None,
            cover_id: 0,
            shown_at: Instant::now() - FADE,
            static_proto: None,
            vinyl: None,
            worker: None,
            vinyl_job: 0,
            phase: 0.0,
            last_tick: Instant::now(),
        }
    }

    /// Query terminal capabilities (after entering the alternate screen, before reading events).
    pub fn detect() -> Option<Picker> {
        if std::env::var("XX_PLAYER_NO_GRAPHICS_QUERY").is_ok() {
            return None;
        }
        Picker::from_query_stdio_with_options(ratatui_image::picker::cap_parser::QueryStdioOptions {
            kitty_compression: true,
            ..Default::default()
        })
        .ok()
    }

    pub fn detected(&self) -> Option<ProtocolType> {
        self.picker.as_ref().map(|p| p.protocol_type())
    }

    pub fn set_cover(&mut self, img: Option<Arc<RgbaImage>>, id: u64) {
        let same = match (&self.cover, &img) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.cover = img;
        self.cover_id = id;
        self.shown_at = Instant::now();
        self.static_proto = None;
        self.vinyl = None;
    }

    /// Invalidate encoded images after a screen, size, or mode change.
    pub fn invalidate(&mut self) {
        self.static_proto = None;
        self.vinyl = None;
    }

    pub fn vinyl_memory(&self) -> usize {
        self.vinyl.as_ref().map(|v| v.bytes).unwrap_or(0)
    }

    pub fn poll_vinyl(&mut self) -> bool {
        let Some(worker) = &self.worker else { return false };
        let mut changed = false;
        while let Ok(done) = worker.rx.try_recv() {
            if done.id == self.vinyl_job
                && let Some(v) = &mut self.vinyl
            {
                v.frames = Some(done.frames);
                v.bytes = done.bytes;
                changed = true;
            }
        }
        changed
    }

    pub fn vinyl_frame_count(&self) -> usize {
        match self.vinyl.as_ref().and_then(|v| v.frames.as_ref()) {
            Some(VinylFrames::Pixels(p)) => p.len(),
            Some(VinylFrames::Encoded(e)) => e.len(),
            None => 0,
        }
    }

    fn picker_for(&self, p: ProtocolType) -> Picker {
        let mut pk = self.picker.clone().unwrap_or_else(Picker::halfblocks);
        pk.set_protocol_type(p);
        pk
    }

    /// Cell rectangle that fits a square accounting for font size.
    fn graphic_cells(&self, area: Rect) -> Rect {
        let fs = self.picker.as_ref().map(|p| p.font_size()).unwrap_or((10, 20).into());
        let (fw, fh) = (fs.width.max(1) as u32, fs.height.max(1) as u32);
        let side_px = (area.width as u32 * fw).min(area.height as u32 * fh);
        let w = (side_px / fw) as u16;
        let h = (side_px / fh) as u16;
        Rect {
            x: area.x + (area.width - w) / 2,
            y: area.y + (area.height - h) / 2,
            width: w,
            height: h,
        }
    }

    /// Static square cover without a border.
    pub fn render_cover(
        &mut self,
        f: &mut Frame,
        area: Rect,
        backend: Backend,
        theme: &Theme,
        reduce_motion: bool,
        placeholder: &str,
    ) {
        if area.width < 4 || area.height < 2 {
            return;
        }
        let Some(img) = self.cover.clone() else {
            draw_placeholder(f, area, theme, placeholder);
            return;
        };
        let fade = fade_alpha(self.shown_at, reduce_motion);
        match backend {
            Backend::Off => draw_placeholder(f, area, theme, placeholder),
            Backend::Text => f.render_widget(
                TextArt {
                    img: &img,
                    alpha: fade.unwrap_or(1.0),
                    theme: *theme,
                },
                area,
            ),
            Backend::Halfblocks | Backend::Graphics(ProtocolType::Halfblocks) => f.render_widget(
                HalfBlocks {
                    img: &img,
                    alpha: fade.unwrap_or(1.0),
                    bg: theme.bg_rgb(),
                },
                area,
            ),
            Backend::Graphics(p) => {
                if let Some(a) = fade {
                    // Render the transition with half-blocks, then display graphics.
                    f.render_widget(
                        HalfBlocks {
                            img: &img,
                            alpha: a,
                            bg: theme.bg_rgb(),
                        },
                        area,
                    );
                    return;
                }
                let cells = self.graphic_cells(area);
                let fresh = self
                    .static_proto
                    .as_ref()
                    .is_none_or(|s| s.id != self.cover_id || s.cells != cells);
                if fresh {
                    self.static_proto = self
                        .picker_for(p)
                        .new_protocol(
                            DynamicImage::ImageRgba8((*img).clone()),
                            Size::new(cells.width, cells.height),
                            Resize::Fit(None),
                        )
                        .ok()
                        .map(|proto| StaticProto {
                            id: self.cover_id,
                            cells,
                            proto,
                        });
                }
                match &self.static_proto {
                    Some(s) => f.render_widget(Image::new(&s.proto), cells),
                    None => f.render_widget(
                        HalfBlocks {
                            img: &img,
                            alpha: 1.0,
                            bg: theme.bg_rgb(),
                        },
                        area,
                    ),
                }
            }
        }
    }

    /// Advance rotation only when the screen is visible and music is playing.
    pub fn advance(&mut self, playing: bool) {
        let dt = self.last_tick.elapsed().as_secs_f32().min(0.25);
        self.last_tick = Instant::now();
        if playing {
            self.phase = (self.phase + dt / VINYL_REV_SECS).fract();
        }
    }

    /// Record rendering. Returns true if another frame is needed.
    #[allow(clippy::too_many_arguments)]
    pub fn render_vinyl(
        &mut self,
        f: &mut Frame,
        area: Rect,
        backend: Backend,
        animated: bool,
        playing: bool,
        theme: &Theme,
        label: &str,
    ) -> bool {
        if area.width < 6 || area.height < 3 {
            return false;
        }
        if self.worker.is_none() {
            self.worker = Some(VinylWorker::spawn());
        }
        self.advance(playing);
        if backend == Backend::Off {
            draw_placeholder(f, area, theme, label);
            return false;
        }
        // Static mode (flickering terminals, reduce motion, or Static): frame 0 plus the TUI label.
        let (img_area, label_row) = if animated {
            (area, None)
        } else {
            let a = Rect {
                height: area.height.saturating_sub(1),
                ..area
            };
            (
                a,
                Some(Rect {
                    y: area.y + area.height - 1,
                    height: 1,
                    ..area
                }),
            )
        };
        let encoded = matches!(backend, Backend::Graphics(p) if p != ProtocolType::Halfblocks);
        let cells = if encoded {
            self.graphic_cells(img_area)
        } else {
            square_cells(img_area)
        };
        let side = if encoded {
            let fs = self.picker.as_ref().map(|p| p.font_size()).unwrap_or((10, 20).into());
            (cells.width as u32 * fs.width as u32).min(VINYL_MAX_PX)
        } else {
            (cells.width as u32).min(cells.height as u32 * 2).max(8)
        };
        let frames_wanted = if animated { frame_budget(side, encoded) } else { 1 };
        let key = (self.cover_id, cells.width, cells.height, backend, animated);
        if self.vinyl.as_ref().is_none_or(|v| v.key != key) {
            self.vinyl_job += 1;
            let picker = encoded.then(|| {
                (
                    self.picker_for(match backend {
                        Backend::Graphics(p) => p,
                        _ => ProtocolType::Halfblocks,
                    }),
                    Size::new(cells.width, cells.height),
                )
            });
            let acc = match theme.accent {
                Color::Rgb(r, g, b) => (r, g, b),
                _ => (0, 207, 255),
            };
            self.worker.as_ref().unwrap().request(VinylJob {
                id: self.vinyl_job,
                cover: self.cover.clone(),
                side,
                frames: frames_wanted,
                bg: theme.bg_rgb(),
                accent: acc,
                picker,
            });
            self.vinyl = Some(VinylCache {
                key,
                frames: None,
                bytes: 0,
            });
        }
        self.poll_vinyl();
        let n = self.frames_len();
        let idx = if n == 0 || !animated {
            0
        } else {
            ((self.phase * n as f32) as usize).min(n - 1)
        };
        let fade = fade_alpha(self.shown_at, false);
        let drawn = match self.vinyl.as_ref().and_then(|v| v.frames.as_ref()) {
            Some(VinylFrames::Encoded(p)) if !p.is_empty() && fade.is_none() => {
                f.render_widget(Image::new(&p[idx]), cells);
                true
            }
            Some(VinylFrames::Pixels(p)) if !p.is_empty() => {
                let a = fade.unwrap_or(1.0);
                if backend == Backend::Text {
                    f.render_widget(
                        TextArt {
                            img: &p[idx],
                            alpha: a,
                            theme: *theme,
                        },
                        img_area,
                    );
                } else {
                    f.render_widget(
                        HalfBlocks {
                            img: &p[idx],
                            alpha: a,
                            bg: theme.bg_rgb(),
                        },
                        img_area,
                    );
                }
                true
            }
            _ => false,
        };
        if !drawn {
            // While frames are being prepared or a transition is active, use a half-block cover or placeholder.
            let still = vinyl_frame(
                self.cover.as_deref(),
                (square_cells(img_area).width as u32).max(8),
                0.0,
                theme.bg_rgb(),
                (0, 160, 200),
            );
            if backend == Backend::Text {
                f.render_widget(
                    TextArt {
                        img: &still,
                        alpha: fade.unwrap_or(1.0),
                        theme: *theme,
                    },
                    img_area,
                );
            } else {
                f.render_widget(
                    HalfBlocks {
                        img: &still,
                        alpha: fade.unwrap_or(1.0),
                        bg: theme.bg_rgb(),
                    },
                    img_area,
                );
            }
        }
        if let Some(row) = label_row {
            let spin = LABEL_SPIN[(self.phase * 8.0) as usize % LABEL_SPIN.len()];
            f.render_widget(
                Paragraph::new(Line::from(format!("{spin} {label} {spin}")).centered())
                    .style(Style::default().fg(theme.accent).bg(theme.bg)),
                row,
            );
        }
        playing && (animated || label_row.is_some()) || !drawn || fade.is_some()
    }

    fn frames_len(&self) -> usize {
        self.vinyl_frame_count()
    }
}

fn draw_placeholder(f: &mut Frame, area: Rect, theme: &Theme, text: &str) {
    let r = Rect {
        y: area.y + area.height.saturating_sub(3) / 2,
        height: area.height.min(3),
        ..area
    };
    f.render_widget(
        Paragraph::new(vec![
            Line::from("♪").centered(),
            Line::from(text.to_string()).centered(),
        ])
        .style(Style::default().fg(theme.dim).bg(theme.bg)),
        r,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vinyl_frame_has_round_mask_and_centred_rotation() {
        let cover = RgbaImage::from_fn(64, 64, |x, _| {
            if x < 32 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([0, 0, 255, 255])
            }
        });
        let bg = (7, 19, 31);
        let f0 = vinyl_frame(Some(&cover), 101, 0.0, bg, (0, 207, 255));
        // Corners use the background (circular mask); the center hole also uses the background color.
        assert_eq!(f0.get_pixel(0, 0).0[..3], [7, 19, 31]);
        assert_eq!(f0.get_pixel(50, 50).0[..3], [7, 19, 31]);
        // The left half of the cover is red and the right half is blue.
        assert!(f0.get_pixel(30, 50)[0] > 200);
        assert!(f0.get_pixel(70, 50)[2] > 200);
        // A 180° rotation swaps the sides around the center.
        let f180 = vinyl_frame(Some(&cover), 101, std::f32::consts::PI, bg, (0, 207, 255));
        assert!(f180.get_pixel(30, 50)[2] > 200);
        assert!(f180.get_pixel(70, 50)[0] > 200);
        // Mask symmetry: the disc is centered.
        assert_eq!(f0.get_pixel(1, 50).0, f0.get_pixel(99, 50).0);
    }

    #[test]
    fn frame_budget_respects_memory_cap() {
        for side in [32, 100, 200, 420, 2000] {
            for enc in [false, true] {
                let n = frame_budget(side, enc);
                assert!((VINYL_MIN_FRAMES..=VINYL_MAX_FRAMES).contains(&n));
                if side <= VINYL_MAX_PX {
                    let per = side as usize * side as usize * 4 * if enc { 14 } else { 10 } / 10;
                    assert!(n * per <= VINYL_MEM_CAP || n == VINYL_MIN_FRAMES);
                }
            }
        }
    }

    #[test]
    fn backend_choice_and_motion() {
        assert_eq!(choose_backend(ImageMode::Auto, None), Backend::Halfblocks);
        assert_eq!(
            choose_backend(ImageMode::Auto, Some(ProtocolType::Kitty)),
            Backend::Graphics(ProtocolType::Kitty)
        );
        assert_eq!(
            choose_backend(ImageMode::Text, Some(ProtocolType::Kitty)),
            Backend::Text
        );
        assert!(vinyl_animated(
            VinylMotion::Auto,
            Backend::Graphics(ProtocolType::Kitty),
            false
        ));
        assert!(!vinyl_animated(
            VinylMotion::Auto,
            Backend::Graphics(ProtocolType::Sixel),
            false
        ));
        assert!(
            !vinyl_animated(VinylMotion::Auto, Backend::Halfblocks, true),
            "reduce motion"
        );
        assert!(vinyl_animated(
            VinylMotion::Frames,
            Backend::Graphics(ProtocolType::Iterm2),
            false
        ));
    }

    #[test]
    fn fade_is_quantized() {
        let a = fade_alpha(Instant::now(), false).unwrap();
        assert!((a - 1.0 / FADE_STEPS as f32).abs() < 1e-6);
        assert!(fade_alpha(Instant::now() - FADE, false).is_none());
        assert!(fade_alpha(Instant::now(), true).is_none());
    }
}
