//! Color schemes. The color palette and layout are independent.
//! In terminals without truecolor, reduce the palette to 16 colors and highlight the selection
//! with reverse video and bold so the selected item stays visible.

use std::cell::Cell;

use ratatui::style::{Color, Modifier, Style};

use crate::config::ColorScheme;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub scheme: ColorScheme,
    pub truecolor: bool,
    pub accent: Color,
    pub bg: Color,
    pub fg: Color,
    pub dim: Color,
    pub faint: Color,
    pub panel: Color,
    pub sel_bg: Color,
    pub warn: Color,
    pub err: Color,
    pub ok: Color,
}

impl Theme {
    pub fn new(scheme: ColorScheme, truecolor: bool) -> Self {
        if truecolor {
            use ColorScheme::*;
            // Colors in RRGGBB format. Order corresponds to the Theme fields.
            #[rustfmt::skip]
            let colors = match scheme {
                //              accent    bg        fg        dim       faint     panel     selection warning   error     success
                Cyan         => [0x00CFFF, 0x07131F, 0xDDEEF5, 0x6B8699, 0x1E3345, 0x0C1D2C, 0x0B3D55, 0xFFC83D, 0xFF5555, 0x4CE09A],
                Green        => [0x39FF14, 0x0A160D, 0xD8F5D0, 0x6A8F66, 0x1C331F, 0x102013, 0x1A4A14, 0xF5D03B, 0xFF5A4A, 0x39FF14],
                Black        => [0xF0F0F0, 0x000000, 0xF0F0F0, 0xA3A3A3, 0x2A2A2A, 0x0E0E0E, 0x3A3A3A, 0xE8C56A, 0xFF6B6B, 0xC8C8C8],
                Pink         => [0xFF82C3, 0x1C0C19, 0xFFEAF5, 0xBF93AB, 0x482338, 0x2A1123, 0x612345, 0xFFDA72, 0xFF645C, 0x58EDCA],
                Red          => [0xFF626C, 0x1A090E, 0xFFEAEA, 0xBE9398, 0x442024, 0x2C1016, 0x601C29, 0xFFD65C, 0xFF9C72, 0x62EAB7],
                Purple       => [0xC397FF, 0x130D22, 0xF0E9FF, 0xAC9DC9, 0x352654, 0x201638, 0x45276C, 0xFFD074, 0xFF6E98, 0x50E5C0],
                ElectricBlue => [0x69A6FF, 0x070F24, 0xE4EEFF, 0x91A7D2, 0x203761, 0x0E1B38, 0x193B78, 0xFFD05D, 0xFF6C85, 0x41EBCF],
                Mint         => [0x54F5C1, 0x061713, 0xDFFFF5, 0x85B7A5, 0x174339, 0x0D271F, 0x115247, 0xFFD074, 0xFF7882, 0x9BFF91],
                Amber        => [0xFFCB49, 0x1A1106, 0xFFF0D0, 0xC1A478, 0x463518, 0x2A1D0D, 0x5E3F0C, 0xFF9446, 0xFF6460, 0xA6F48A],
                Tangerine    => [0xFF9249, 0x1D0F0A, 0xFFEBDD, 0xC49B88, 0x4C2B1D, 0x2C1911, 0x643017, 0xFFE57A, 0xFF646C, 0x54EBB8],
                Lime         => [0xC3F956, 0x111607, 0xF2FBD8, 0xA6B58A, 0x32411A, 0x1B250C, 0x3A500F, 0xFFBE55, 0xFF7676, 0x5EF6B2],
            };
            let [accent, bg, fg, dim, faint, panel, sel_bg, warn, err, ok] = colors.map(Color::from_u32);
            Theme {
                scheme,
                truecolor,
                accent,
                bg,
                fg,
                dim,
                faint,
                panel,
                sel_bg,
                warn,
                err,
                ok,
            }
        } else {
            let (accent, dim) = match scheme {
                ColorScheme::Cyan => (Color::LightCyan, Color::DarkGray),
                ColorScheme::Green => (Color::LightGreen, Color::DarkGray),
                ColorScheme::Black => (Color::White, Color::Gray),
                ColorScheme::Pink => (Color::LightMagenta, Color::DarkGray),
                ColorScheme::Red => (Color::Red, Color::Gray),
                ColorScheme::Purple => (Color::Magenta, Color::Gray),
                ColorScheme::ElectricBlue => (Color::LightBlue, Color::Gray),
                ColorScheme::Mint => (Color::Cyan, Color::Gray),
                ColorScheme::Amber => (Color::Yellow, Color::DarkGray),
                ColorScheme::Tangerine => (Color::LightRed, Color::DarkGray),
                ColorScheme::Lime => (Color::LightYellow, Color::Gray),
            };
            Theme {
                scheme,
                truecolor,
                accent,
                bg: Color::Black,
                fg: Color::White,
                dim,
                faint: Color::DarkGray,
                panel: Color::Black,
                sel_bg: accent,
                warn: Color::Yellow,
                err: Color::LightRed,
                ok: Color::Green,
            }
        }
    }

    /// Style for the selected item. With 16 colors, reverse video and bold keep it visible.
    pub fn sel(&self) -> Style {
        if self.truecolor {
            Style::default()
                .bg(self.sel_bg)
                .fg(self.fg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        }
    }

    /// Inverted badge (tab or active EQ band).
    pub fn badge(&self) -> Style {
        Style::default()
            .fg(self.bg)
            .bg(self.accent)
            .add_modifier(Modifier::BOLD)
    }

    pub fn base(&self) -> Style {
        Style::default().fg(self.fg).bg(self.bg)
    }

    /// RGB background for blending during cover transitions.
    pub fn bg_rgb(&self) -> (u8, u8, u8) {
        match self.bg {
            Color::Rgb(r, g, b) => (r, g, b),
            _ => (0, 0, 0),
        }
    }
}

pub fn detect_truecolor() -> bool {
    if let Ok(v) = std::env::var("XX_PLAYER_COLORS") {
        return v != "16";
    }
    // Windows Terminal does not always pass WT_SESSION when an exe is launched directly.
    #[cfg(windows)]
    if ratatui::crossterm::ansi_support::supports_ansi() {
        return true;
    }
    let ct = std::env::var("COLORTERM").unwrap_or_default().to_lowercase();
    if ct.contains("truecolor") || ct.contains("24bit") {
        return true;
    }
    let tp = std::env::var("TERM_PROGRAM").unwrap_or_default();
    if matches!(tp.as_str(), "iTerm.app" | "WezTerm" | "vscode" | "ghostty") {
        return true;
    }
    // Windows Terminal sets WT_SESSION and supports 24-bit color.
    std::env::var("WT_SESSION").is_ok()
        || std::env::var("TERM").is_ok_and(|t| t.contains("kitty") || t.contains("direct") || t.contains("alacritty"))
}

thread_local! {
    static CURRENT: Cell<Theme> = Cell::new(Theme::new(ColorScheme::Cyan, true));
}

pub fn set(t: Theme) {
    CURRENT.with(|c| c.set(t));
}

/// Current theme, set at the beginning of every frame.
pub fn th() -> Theme {
    CURRENT.with(|c| c.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_match_spec() {
        let c = Theme::new(ColorScheme::Cyan, true);
        assert_eq!(
            (c.accent, c.bg),
            (Color::Rgb(0, 0xCF, 0xFF), Color::Rgb(0x07, 0x13, 0x1F))
        );
        let g = Theme::new(ColorScheme::Green, true);
        assert_eq!(
            (g.accent, g.bg),
            (Color::Rgb(0x39, 0xFF, 0x14), Color::Rgb(0x0A, 0x16, 0x0D))
        );
        let b = Theme::new(ColorScheme::Black, true);
        assert_eq!(
            (b.accent, b.bg, b.dim),
            (
                Color::Rgb(0xF0, 0xF0, 0xF0),
                Color::Rgb(0, 0, 0),
                Color::Rgb(0xA3, 0xA3, 0xA3)
            )
        );
    }

    #[test]
    fn selection_visible_in_16_colors() {
        for &s in ColorScheme::ALL {
            let t = Theme::new(s, false);
            assert!(t.sel().add_modifier.contains(Modifier::REVERSED));
            assert!(!matches!(t.accent, Color::Rgb(..)));
            assert!(!matches!(t.fg, Color::Rgb(..)) && !matches!(t.dim, Color::Rgb(..)));
        }
    }
}
