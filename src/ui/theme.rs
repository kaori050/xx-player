//! Цветовые схемы. «Цвет» (палитра) и «Оформление» (раскладка) независимы.
//! В терминалах без truecolor палитра сводится к 16 цветам, а выделение рисуется
//! инверсией + жирным, чтобы выбранный пункт оставался видимым.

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
            match scheme {
                ColorScheme::Cyan => Theme {
                    scheme,
                    truecolor,
                    accent: Color::Rgb(0x00, 0xCF, 0xFF),
                    bg: Color::Rgb(0x07, 0x13, 0x1F),
                    fg: Color::Rgb(0xDD, 0xEE, 0xF5),
                    dim: Color::Rgb(0x6B, 0x86, 0x99),
                    faint: Color::Rgb(0x1E, 0x33, 0x45),
                    panel: Color::Rgb(0x0C, 0x1D, 0x2C),
                    sel_bg: Color::Rgb(0x0B, 0x3D, 0x55),
                    warn: Color::Rgb(0xFF, 0xC8, 0x3D),
                    err: Color::Rgb(0xFF, 0x55, 0x55),
                    ok: Color::Rgb(0x4C, 0xE0, 0x9A),
                },
                ColorScheme::Green => Theme {
                    scheme,
                    truecolor,
                    accent: Color::Rgb(0x39, 0xFF, 0x14),
                    bg: Color::Rgb(0x0A, 0x16, 0x0D),
                    fg: Color::Rgb(0xD8, 0xF5, 0xD0),
                    dim: Color::Rgb(0x6A, 0x8F, 0x66),
                    faint: Color::Rgb(0x1C, 0x33, 0x1F),
                    panel: Color::Rgb(0x10, 0x20, 0x13),
                    sel_bg: Color::Rgb(0x1A, 0x4A, 0x14),
                    warn: Color::Rgb(0xF5, 0xD0, 0x3B),
                    err: Color::Rgb(0xFF, 0x5A, 0x4A),
                    ok: Color::Rgb(0x39, 0xFF, 0x14),
                },
                ColorScheme::Black => Theme {
                    scheme,
                    truecolor,
                    accent: Color::Rgb(0xF0, 0xF0, 0xF0),
                    bg: Color::Rgb(0, 0, 0),
                    fg: Color::Rgb(0xF0, 0xF0, 0xF0),
                    dim: Color::Rgb(0xA3, 0xA3, 0xA3),
                    faint: Color::Rgb(0x2A, 0x2A, 0x2A),
                    panel: Color::Rgb(0x0E, 0x0E, 0x0E),
                    sel_bg: Color::Rgb(0x3A, 0x3A, 0x3A),
                    warn: Color::Rgb(0xE8, 0xC5, 0x6A),
                    err: Color::Rgb(0xFF, 0x6B, 0x6B),
                    ok: Color::Rgb(0xC8, 0xC8, 0xC8),
                },
            }
        } else {
            let (accent, dim) = match scheme {
                ColorScheme::Cyan => (Color::LightCyan, Color::DarkGray),
                ColorScheme::Green => (Color::LightGreen, Color::DarkGray),
                ColorScheme::Black => (Color::White, Color::Gray),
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

    /// Стиль выделенного пункта. В 16 цветах — инверсия + жирный (виден всегда).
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

    /// Инвертированная плашка (вкладка, активная полоса EQ).
    pub fn badge(&self) -> Style {
        Style::default()
            .fg(self.bg)
            .bg(self.accent)
            .add_modifier(Modifier::BOLD)
    }

    pub fn base(&self) -> Style {
        Style::default().fg(self.fg).bg(self.bg)
    }

    /// RGB-фон для смешивания (переход обложки).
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
    let ct = std::env::var("COLORTERM").unwrap_or_default().to_lowercase();
    if ct.contains("truecolor") || ct.contains("24bit") {
        return true;
    }
    let tp = std::env::var("TERM_PROGRAM").unwrap_or_default();
    if matches!(tp.as_str(), "iTerm.app" | "WezTerm" | "vscode" | "ghostty") {
        return true;
    }
    // Windows Terminal выставляет WT_SESSION и поддерживает 24 бита.
    std::env::var("WT_SESSION").is_ok()
        || std::env::var("TERM").is_ok_and(|t| t.contains("kitty") || t.contains("direct") || t.contains("alacritty"))
}

thread_local! {
    static CURRENT: Cell<Theme> = Cell::new(Theme::new(ColorScheme::Cyan, true));
}

pub fn set(t: Theme) {
    CURRENT.with(|c| c.set(t));
}

/// Текущая тема (устанавливается в начале каждого кадра).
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
        for s in [ColorScheme::Cyan, ColorScheme::Green, ColorScheme::Black] {
            let t = Theme::new(s, false);
            assert!(t.sel().add_modifier.contains(Modifier::REVERSED));
            assert!(!matches!(t.accent, Color::Rgb(..)));
            assert!(!matches!(t.fg, Color::Rgb(..)) && !matches!(t.dim, Color::Rgb(..)));
        }
    }
}
