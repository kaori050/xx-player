//! Physical-pixel coordinates measured from the reference face (560 × 445).
//! The moulding, printed label, mechanical recess and moving parts share a
//! coordinate system independent of the terminal's character aspect ratio.
use image::{Rgba, RgbaImage, imageops};

use super::{CORE, FULL, Rgb, crop, gray};

pub(super) const WIDTH: f32 = 560.0;
pub(super) const HEIGHT: f32 = 445.0;

fn rect(x: f32, y: f32, l: f32, t: f32, r: f32, b: f32) -> bool {
    x >= l && x < r && y >= t && y < b
}

fn dither(x: f32, y: f32, base: u8, amount: u8) -> Rgb {
    let (a, b) = (x as u32, y as u32);
    // Fixed ordered grain, not frame-dependent noise: dark injection-moulded plastic.
    let n = ((a ^ b) & 1) * 2 + ((a.wrapping_mul(13) ^ b.wrapping_mul(7)) >> 2 & 1);
    gray(base.saturating_add((n * u32::from(amount) / 3) as u8))
}

// A compact original 5×7 bitmap alphabet for the fixed, physical tape legends.
// Track/album metadata remains native Unicode in the terminal.
fn glyph(ch: u8) -> [u8; 7] {
    match ch {
        b'A' => [14, 17, 17, 31, 17, 17, 17],
        b'B' => [30, 17, 17, 30, 17, 17, 30],
        b'C' => [14, 17, 16, 16, 16, 17, 14],
        b'E' => [31, 16, 16, 30, 16, 16, 31],
        b'I' => [14, 4, 4, 4, 4, 4, 14],
        b'L' => [16, 16, 16, 16, 16, 16, 31],
        b'M' => [17, 27, 21, 21, 17, 17, 17],
        b'N' => [17, 25, 21, 19, 17, 17, 17],
        b'O' => [14, 17, 17, 17, 17, 17, 14],
        b'P' => [30, 17, 17, 30, 16, 16, 16],
        b'R' => [30, 17, 17, 30, 20, 18, 17],
        b'S' => [15, 16, 16, 14, 1, 1, 30],
        b'T' => [31, 4, 4, 4, 4, 4, 4],
        b'X' => [17, 17, 10, 4, 10, 17, 17],
        b'Y' => [17, 17, 10, 4, 4, 4, 4],
        b'0' => [14, 17, 19, 21, 25, 17, 14],
        b'9' => [14, 17, 17, 15, 1, 2, 12],
        b'-' => [0, 0, 0, 31, 0, 0, 0],
        b'.' => [0, 0, 0, 4, 0, 0, 0],
        _ => [0; 7],
    }
}
fn printed(x: f32, y: f32, origin: (f32, f32), value: &str, scale: f32) -> bool {
    let (u, v) = ((x - origin.0) / scale, (y - origin.1) / scale);
    if u < 0.0 || !(0.0..7.0).contains(&v) {
        return false;
    }
    let u = u as usize;
    if u % 6 >= 5 {
        return false;
    }
    value
        .as_bytes()
        .get(u / 6)
        .is_some_and(|&ch| glyph(ch)[v as usize] & (1 << (4 - u % 6)) != 0)
}

fn outline(x: f32, y: f32, inset: f32) -> bool {
    // Offset sides step outward at the bottom of the label and taper into the feet.
    let side = x.min(WIDTH - x);
    let step = if (310.0..402.0).contains(&y) {
        0.0
    } else if (303.0..410.0).contains(&y) {
        4.0
    } else {
        8.0
    };
    let corner_y = (y / 4.0).floor() * 4.0;
    let corner_side = (side / 4.0).floor() * 4.0;
    y >= inset
        && y < HEIGHT - inset
        && side >= step + inset
        && corner_side + corner_y >= 24.0 + inset * 1.5
        && corner_side + HEIGHT - corner_y >= 24.0 + inset * 1.5
}

fn label(x: f32, y: f32, inset: f32) -> bool {
    rect(x, y, 41.0 + inset, 35.0 + inset, 518.0 - inset, 333.0 - inset) && x.min(WIDTH - x) + y >= 101.0 + inset * 1.5
}

fn screw(x: f32, y: f32, cx: f32, cy: f32) -> Option<Rgb> {
    let (dx, dy) = (x - cx, y - cy);
    let r = dx.hypot(dy);
    if r > 13.0 {
        return None;
    }
    let oct = dx.abs().max(dy.abs()).max((dx.abs() + dy.abs()) * 0.707);
    Some(gray(if r > 12.0 {
        14
    } else if oct > 9.0 {
        154
    } else if oct > 7.4 {
        25
    } else if r > 6.2 {
        94
    } else if r > 4.7 {
        28
    } else if dx.abs() < 1.4 || dy.abs() < 1.4 {
        166
    } else {
        40
    }))
}

fn hole(x: f32, y: f32, cx: f32, cy: f32, square: bool) -> Option<Rgb> {
    let (dx, dy) = ((x - cx).abs(), (y - cy).abs());
    let r = if square {
        (dx * 1.12).max(dy)
    } else {
        dx.max(dy).max((dx + dy) * 0.707)
    };
    (r < 16.0).then(|| {
        gray(if r > 14.0 {
            8
        } else if r > 11.8 {
            136
        } else if r > 9.3 {
            if y < cy { 195 } else { 100 }
        } else {
            5
        })
    })
}

pub(super) struct Face {
    artwork: Option<RgbaImage>,
    accent: Rgb,
    bg: Rgb,
    monochrome: bool,
}

impl Face {
    pub(super) fn new(cover: Option<&RgbaImage>, accent: Rgb, bg: Rgb, monochrome: bool) -> Self {
        Self {
            artwork: cover.and_then(|im| crop(im, 469, 290)),
            accent,
            bg,
            monochrome,
        }
    }

    pub(super) fn static_pixel(&self, x: f32, y: f32) -> Rgb {
        if !outline(x, y, 0.0) {
            return self.bg;
        }
        let mut c = if !outline(x, y, 6.0) {
            gray(if y < 15.0 { 184 } else { 152 })
        } else if !outline(x, y, 9.0) {
            gray(11)
        } else if !outline(x, y, 12.0) {
            gray(101)
        } else {
            let ridge = (y - 10.0).rem_euclid(17.2);
            if ridge < 1.8 {
                gray(9)
            } else if ridge < 3.0 {
                gray(116)
            } else if ridge > 14.0 {
                gray(13)
            } else {
                dither(x, y, 31, 48)
            }
        };
        if label(x, y, 0.0) {
            c = if !label(x, y, 2.0) {
                gray(12)
            } else if !label(x, y, 4.0) {
                gray(135)
            } else if !label(x, y, 7.0) {
                gray(18)
            } else {
                self.artwork.as_ref().map_or_else(
                    || {
                        let stripe = (((x + y * 0.72) / 21.0) as u32).is_multiple_of(2);
                        if stripe {
                            self.accent.map(|v| v / 4)
                        } else {
                            dither(x, y, 28, 12)
                        }
                    },
                    |im| {
                        let px = ((x - 48.0) / 463.0 * im.width() as f32).clamp(0.0, (im.width() - 1) as f32) as u32;
                        let py = ((y - 42.0) / 284.0 * im.height() as f32).clamp(0.0, (im.height() - 1) as f32) as u32;
                        let [r, g, b, a] = im.get_pixel(px, py).0;
                        let rgb =
                            [r, g, b].map(|v| ((u16::from(v) * u16::from(a) + 32 * (255 - u16::from(a))) / 255) as u8);
                        if self.monochrome {
                            gray(((u16::from(rgb[0]) * 3 + u16::from(rgb[1]) * 6 + u16::from(rgb[2])) / 10) as u8)
                        } else {
                            rgb
                        }
                    },
                )
            };
        }
        // Paper labels are also rendered as terminal text at cell-aligned bounds.
        if rect(x, y, 65.0, 59.0, 494.0, 107.0) {
            c = gray(if y < 62.0 || y > 104.0 {
                180
            } else if (y - 82.0).abs() < 0.8 {
                172
            } else {
                235
            });
        }
        if rect(x, y, 50.0, 282.0, 190.0, 300.0) {
            c = gray(if printed(x, y, (54.0, 286.0), "TYPE I . NORMAL BIAS", 1.1) {
                25
            } else {
                218
            });
        }
        if rect(x, y, 53.0, 303.0, 140.0, 317.0) {
            let edge = (x - 53.0).min(140.0 - x).min(y - 303.0).min(317.0 - y);
            let txt = printed(x, y, (56.0, 306.0), "XX TAPE SYSTEM", 0.96);
            c = if edge < 1.0 || txt {
                gray(19)
            } else {
                c.map(|v| ((u16::from(v) + 180) / 2) as u8)
            };
        }
        if rect(x, y, 450.0, 282.0, 510.0, 320.0) {
            c = gray(
                if printed(x, y, (465.0, 287.0), "C-90", 1.3) || printed(x, y, (454.0, 305.0), "STEREO", 1.42) {
                    20
                } else {
                    220
                },
            );
        }
        // Long, fine horizontal grooves on either side of the upper label.
        if rect(x, y, 467.0, 10.0, 501.0, 29.0) || rect(x, y, 505.0, 10.0, 515.0, 25.0) {
            c = gray(if y < 12.0 || y > 27.0 { 84 } else { 10 });
        }
        // Slanted lower access plate and recessed, ribbed face.
        if (339.0..445.0).contains(&y) {
            let side = (x - 280.0).abs();
            let edge = 160.0 + (y - 339.0) * 0.23;
            if side < edge {
                let border = edge - side;
                c = if border < 3.3 || y < 342.0 {
                    gray(9)
                } else if border < 7.3 || y < 351.0 || y > 437.0 {
                    gray(171)
                } else if border < 10.0 || y < 354.0 || y > 434.0 {
                    gray(12)
                } else {
                    let band = (y - 354.0).rem_euclid(17.4);
                    if band < 1.9 {
                        gray(13)
                    } else if band < 3.0 {
                        gray(103)
                    } else {
                        dither(x, y, 30, 51)
                    }
                };
            }
        }
        for (cx, cy, sq) in [
            (150.0, 418.0, false),
            (408.0, 418.0, false),
            (204.0, 407.0, true),
            (355.0, 407.0, true),
        ] {
            if let Some(h) = hole(x, y, cx, cy, sq) {
                c = h;
            }
        }
        for (cx, cy) in [
            (29.0, 28.0),
            (529.0, 28.0),
            (29.0, 418.0),
            (529.0, 418.0),
            (279.0, 372.0),
        ] {
            if let Some(s) = screw(x, y, cx, cy) {
                c = s;
            }
        }
        c
    }

    pub(super) fn pixel(&self, x: f32, y: f32, radii: [f32; 2], phase: [f32; 2]) -> Rgb {
        mechanism(x, y, radii, phase).unwrap_or_else(|| self.static_pixel(x, y))
    }
}

// Capsule rim: two almost-circular ends, straight top/bottom edges and a
// rectangular glass deck between the hubs. All values in reference pixels.
fn mechanism(x: f32, y: f32, radii: [f32; 2], phase: [f32; 2]) -> Option<Rgb> {
    let center_y = 206.0;
    let dy = y - center_y;
    let end = (x - x.clamp(175.0, 385.0)).hypot(dy);
    if end > 56.0 {
        return None;
    }
    let mut c = gray(if end > 54.8 {
        9
    } else if end > 52.3 {
        124
    } else if end > 50.2 {
        8
    } else if end > 48.5 {
        95
    } else if end > 46.8 {
        19
    } else {
        5
    });
    // Rectangular smoked window. Both moving packs remain behind the glass;
    // their curved striations and the common tape path run through the centre.
    if rect(x, y, 211.0, 159.0, 347.0, 253.0) {
        let edge = (x - 211.0).min(347.0 - x).min(y - 159.0).min(253.0 - y);
        c = if edge < 1.6 {
            gray(135)
        } else if edge < 4.0 {
            gray(10)
        } else {
            let mut n = if y < 166.0 || y > 247.0 { 47 } else { 66 };
            for (i, cx) in [171.0, 389.0].into_iter().enumerate() {
                let rad = (x - cx).hypot(dy);
                let pack = 66.0 + 43.0 * (radii[i] - CORE) / (FULL - CORE);
                let limit = pack + 0.15 * (dy.abs());
                if rad < limit {
                    n = if (rad * 2.7).rem_euclid(3.0) < 0.72 { 46 } else { 21 };
                }
                if (rad - limit).abs() < 1.25 {
                    n = 92;
                }
            }
            if dy.abs() < 0.6 {
                n = 168;
            }
            // Calibration ticks every 8 pixels, alternating lengths.
            let tick = ((x - 279.0) / 8.0).round();
            if (x - 279.0 - tick * 8.0).abs() < 0.6
                && dy.abs()
                    < if tick as i32 % 5 == 0 {
                        14.0
                    } else if tick as i32 % 2 == 0 {
                        8.0
                    } else {
                        5.0
                    }
            {
                n = 178;
            }
            gray(n)
        };
    }
    for (i, cx) in [167.0, 390.0].into_iter().enumerate() {
        let dx = x - cx;
        let r = dx.hypot(dy);
        if r > 43.0 {
            continue;
        }
        c = gray(if r > 41.8 {
            135
        } else if r > 39.8 {
            16
        } else if r > 38.4 {
            100
        } else if r > 36.2 {
            10
        } else if r > 34.5 {
            if dy < 0.0 { 207 } else { 148 }
        } else if r > 31.5 {
            183
        } else if r > 29.5 {
            117
        } else if r > 26.0 {
            14
        } else {
            // Inward-facing rectangular teeth attached to the silver ring.
            let angle = dy.atan2(dx) - phase[i];
            let a = (angle + std::f32::consts::PI / 6.0).rem_euclid(std::f32::consts::TAU / 6.0)
                - std::f32::consts::PI / 6.0;
            if r > 19.3 && (a.sin() * r).abs() < 3.8 {
                if dy < 0.0 { 214 } else { 163 }
            } else if r > 24.9 {
                167
            } else {
                4
            }
        });
    }
    Some(c)
}

pub(super) fn frame(
    face: &Face,
    w: u32,
    h: u32,
    region: (u32, u32, u32, u32),
    radii: [f32; 2],
    phase: [f32; 2],
) -> RgbaImage {
    let (ox, oy, rw, rh) = region;
    RgbaImage::from_fn(rw, rh, |px, py| {
        let x = (px + ox) as f32 * WIDTH / w as f32;
        let y = (py + oy) as f32 * HEIGHT / h as f32;
        let [r, g, b] = face.pixel(x, y, radii, phase);
        Rgba([r, g, b, 255])
    })
}

pub(super) fn halfblocks(image: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    imageops::resize(image, w, h, imageops::FilterType::Triangle)
}
