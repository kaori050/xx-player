use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::widgets::Paragraph;

use super::draw::{block, draw_transport, spectrum};
use super::theme::th;
use crate::app::{App, fmt_time};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    Spectrum,
    Waveform,
    Spectrogram,
}

impl View {
    pub fn cycle(&mut self, back: bool) {
        *self = match (*self, back) {
            (Self::Spectrum, false) | (Self::Spectrogram, true) => Self::Waveform,
            (Self::Waveform, false) | (Self::Spectrum, true) => Self::Spectrogram,
            _ => Self::Spectrum,
        };
    }
}

pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    if area.height < 9 {
        f.render_widget(Paragraph::new(app.t("view_hint")), area);
        return;
    }
    let rows = Layout::vertical([Constraint::Min(3), Constraint::Length(5), Constraint::Length(1)]).split(area);
    let title = app.t(match app.visual_view {
        View::Spectrum => "view_spectrum",
        View::Waveform => "view_waveform",
        View::Spectrogram => "view_spectrogram",
    });
    let panel = block(title);
    let inner = panel.inner(rows[0]);
    f.render_widget(panel, rows[0]);
    if !inner.is_empty() {
        match app.visual_view {
            View::Spectrum => spectrum(f, app, inner),
            View::Waveform => waveform(f, app, inner),
            View::Spectrogram => spectrogram(f, app, inner),
        }
    }
    draw_transport(f, app, rows[1], true);
    f.render_widget(
        Paragraph::new(app.t("view_hint")).style(Style::default().fg(th().dim)),
        rows[2],
    );
}

fn waveform(f: &mut Frame, app: &App, area: Rect) {
    let mut last = area.height / 2;
    let t = th();
    for x in 0..area.width {
        let sample = app.analyzer.waveform(x as usize, area.width as usize).clamp(-1.0, 1.0);
        let y = ((1.0 - sample) * 0.5 * f32::from(area.height - 1)).round() as u16;
        for yy in y.min(last)..=y.max(last) {
            if let Some(cell) = f.buffer_mut().cell_mut((area.x + x, area.y + yy)) {
                cell.set_symbol(if yy == y { "●" } else { "│" }).set_fg(t.accent);
            }
        }
        last = y;
    }
}

fn spectrogram(f: &mut Frame, app: &App, area: Rect) {
    let Some(Ok(data)) = &app.spectrogram.result else {
        let msg = match &app.spectrogram.result {
            Some(Err(err)) => err.to_string(),
            _ if app.status.path.is_none() => app.t("nothing_playing").to_string(),
            _ => app.t("view_analyzing").to_string(),
        };
        f.render_widget(Paragraph::new(msg).centered(), area);
        return;
    };
    let w = area.width as usize;
    let h = (area.height as usize).saturating_sub(1);
    let cursor = (app.engine.position() / data.duration * w.saturating_sub(1) as f64).round() as usize;
    let t = th();
    const COLORS: &[Color] = &[
        Color::Black,
        Color::DarkGray,
        Color::Blue,
        Color::Cyan,
        Color::Green,
        Color::Yellow,
        Color::LightRed,
    ];
    for x in 0..w {
        let column = &data.columns[x * data.columns.len() / w];
        for y in 0..h {
            let v = column[(h - 1 - y) * column.len() / h];
            let i = (v * (COLORS.len() - 1) as f32).round() as usize;
            if let Some(cell) = f.buffer_mut().cell_mut((area.x + x as u16, area.y + y as u16)) {
                cell.set_symbol(if x == cursor { "│" } else { " " })
                    .set_fg(t.fg)
                    .set_bg(COLORS[i]);
            }
        }
    }
    let label = format!("00:00  ─  {}", fmt_time(data.duration));
    f.render_widget(
        Paragraph::new(label).style(Style::default().fg(t.dim)),
        Rect::new(area.x, area.y + h as u16, area.width, 1),
    );
}
