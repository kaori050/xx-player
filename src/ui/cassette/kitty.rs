//! Bounded, double-buffered Kitty image transport for the cassette.
//! Image transmission and the Unicode placeholder grid are separate: Ratatui
//! must never drop an upload because a popup overwrote its first cell.
use std::io::{self, Write};
use std::sync::atomic::{AtomicU32, Ordering};

use image::RgbaImage;
use ratatui::{
    buffer::Buffer,
    layout::{Rect, Size},
    widgets::Widget,
};
use ratatui_image::{
    Image,
    protocol::{Protocol, kitty::Kitty},
};

const PLACEHOLDER: char = '\u{10EEEE}';
const SLOTS: usize = 32;
static NEXT_ID: AtomicU32 = AtomicU32::new(0x5858_0100);

/// The two IDs of each tile slot are reserved for the lifetime of the deck,
/// including cover, palette, and geometry changes. Only the inactive ID may be
/// recycled. Re-uploading the visible ID would delete its virtual placement.
#[derive(Clone, Copy)]
pub(super) struct ImageIds {
    base: u32,
    banks: [u8; SLOTS],
    uploaded: u64,
}

impl Default for ImageIds {
    fn default() -> Self {
        Self {
            base: NEXT_ID.fetch_add((SLOTS * 2) as u32, Ordering::Relaxed),
            banks: [0; SLOTS],
            uploaded: 0,
        }
    }
}

impl ImageIds {
    pub(super) fn next(&self, slot: usize) -> Option<u32> {
        Some(self.base + (slot * 2) as u32 + u32::from(1 - *self.banks.get(slot)?))
    }

    pub(super) fn select(&mut self, slot: usize) {
        self.banks[slot] ^= 1;
    }

    fn bit(&self, id: u32) -> u64 {
        1 << (id - self.base)
    }

    /// The caller has prepared the whole new image before this is called.
    /// Retire the *inactive* ID's old data/placements first, even on terminals
    /// which accumulate anonymous virtual placements on same-ID retransmits.
    fn upload(&mut self, id: u32, bytes: &str, tmux: bool, out: &mut impl Write) -> io::Result<()> {
        let bit = self.bit(id);
        if self.uploaded & bit != 0 {
            delete(id, tmux, out)?;
        }
        out.write_all(bytes.as_bytes())?;
        self.uploaded |= bit;
        Ok(())
    }

    pub(super) fn release(&mut self, tmux: bool, out: &mut impl Write) -> io::Result<()> {
        for offset in 0..SLOTS * 2 {
            if self.uploaded & (1 << offset) != 0 {
                delete(self.base + offset as u32, tmux, out)?;
            }
        }
        self.uploaded = 0;
        Ok(())
    }
}

fn delete(id: u32, tmux: bool, out: &mut impl Write) -> io::Result<()> {
    let cmd = format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\");
    if tmux {
        write!(out, "\x1bPtmux;{}\x1b\\", cmd.replace('\x1b', "\x1b\x1b"))
    } else {
        out.write_all(cmd.as_bytes())
    }
}

pub(super) struct TileFrame {
    pub(super) id: u32,
    cells: Buffer,
    pending: Option<String>,
}

impl TileFrame {
    pub(super) fn encode(pixels: &RgbaImage, rect: Rect, id: u32, tmux: bool, compress: bool) -> Option<Self> {
        let protocol = Protocol::Kitty(
            Kitty::new(
                pixels.clone().into(),
                Size::new(rect.width, rect.height),
                id,
                tmux,
                compress,
                false,
            )
            .ok()?,
        );
        let area = Rect::new(0, 0, rect.width, rect.height);
        let mut cells = Buffer::empty(area);
        Image::new(&protocol).render(area, &mut cells);
        let (bytes, _) = cells[(0, 0)].symbol().split_once(PLACEHOLDER)?;
        if bytes.is_empty() {
            return None;
        }
        let pending = Some(bytes.to_owned());
        let extra = cells[(0, 0)].symbol().chars().last()?;
        // Make every cell self-contained (explicit row, column, high ID byte).
        // A popup or partial Ratatui diff may otherwise erase the leftmost
        // diacritics on which the rest of a row depends.
        for y in 0..rect.height {
            let row = *DIACRITICS.get(usize::from(y))?;
            for x in 0..rect.width {
                let col = *DIACRITICS.get(usize::from(x))?;
                let mut symbol = String::new();
                symbol.extend([PLACEHOLDER, row, col, extra]);
                cells[(x, y)].set_symbol(&symbol);
            }
        }
        Some(Self { id, cells, pending })
    }

    pub(super) fn render(&self, area: Rect, buf: &mut Buffer) {
        for y in 0..area.height {
            for x in 0..area.width {
                let source = &self.cells[(x, y)];
                if let Some(cell) = buf.cell_mut((area.x + x, area.y + y)) {
                    cell.set_symbol(source.symbol())
                        .set_fg(source.fg)
                        .set_diff_option(source.diff_option);
                }
            }
        }
    }

    pub(super) fn upload(&mut self, ids: &mut ImageIds, tmux: bool, out: &mut impl Write) -> io::Result<()> {
        if let Some(bytes) = self.pending.as_deref() {
            ids.upload(self.id, bytes, tmux, out)?;
            self.pending = None;
        }
        Ok(())
    }
}

// First 180 entries of Kitty's standardized row/column diacritic table. The
// cassette is capped at 180 columns; no coordinates outside this table occur.
// https://sw.kovidgoyal.net/kitty/graphics-protocol/#unicode-placeholders
const DIACRITICS: [char; 180] = [
    '\u{305}', '\u{30D}', '\u{30E}', '\u{310}', '\u{312}', '\u{33D}', '\u{33E}', '\u{33F}', '\u{346}', '\u{34A}',
    '\u{34B}', '\u{34C}', '\u{350}', '\u{351}', '\u{352}', '\u{357}', '\u{35B}', '\u{363}', '\u{364}', '\u{365}',
    '\u{366}', '\u{367}', '\u{368}', '\u{369}', '\u{36A}', '\u{36B}', '\u{36C}', '\u{36D}', '\u{36E}', '\u{36F}',
    '\u{483}', '\u{484}', '\u{485}', '\u{486}', '\u{487}', '\u{592}', '\u{593}', '\u{594}', '\u{595}', '\u{597}',
    '\u{598}', '\u{599}', '\u{59C}', '\u{59D}', '\u{59E}', '\u{59F}', '\u{5A0}', '\u{5A1}', '\u{5A8}', '\u{5A9}',
    '\u{5AB}', '\u{5AC}', '\u{5AF}', '\u{5C4}', '\u{610}', '\u{611}', '\u{612}', '\u{613}', '\u{614}', '\u{615}',
    '\u{616}', '\u{617}', '\u{657}', '\u{658}', '\u{659}', '\u{65A}', '\u{65B}', '\u{65D}', '\u{65E}', '\u{6D6}',
    '\u{6D7}', '\u{6D8}', '\u{6D9}', '\u{6DA}', '\u{6DB}', '\u{6DC}', '\u{6DF}', '\u{6E0}', '\u{6E1}', '\u{6E2}',
    '\u{6E4}', '\u{6E7}', '\u{6E8}', '\u{6EB}', '\u{6EC}', '\u{730}', '\u{732}', '\u{733}', '\u{735}', '\u{736}',
    '\u{73A}', '\u{73D}', '\u{73F}', '\u{740}', '\u{741}', '\u{743}', '\u{745}', '\u{747}', '\u{749}', '\u{74A}',
    '\u{7EB}', '\u{7EC}', '\u{7ED}', '\u{7EE}', '\u{7EF}', '\u{7F0}', '\u{7F1}', '\u{7F3}', '\u{816}', '\u{817}',
    '\u{818}', '\u{819}', '\u{81B}', '\u{81C}', '\u{81D}', '\u{81E}', '\u{81F}', '\u{820}', '\u{821}', '\u{822}',
    '\u{823}', '\u{825}', '\u{826}', '\u{827}', '\u{829}', '\u{82A}', '\u{82B}', '\u{82C}', '\u{82D}', '\u{951}',
    '\u{953}', '\u{954}', '\u{F82}', '\u{F83}', '\u{F86}', '\u{F87}', '\u{135D}', '\u{135E}', '\u{135F}', '\u{17DD}',
    '\u{193A}', '\u{1A17}', '\u{1A75}', '\u{1A76}', '\u{1A77}', '\u{1A78}', '\u{1A79}', '\u{1A7A}', '\u{1A7B}',
    '\u{1A7C}', '\u{1B6B}', '\u{1B6D}', '\u{1B6E}', '\u{1B6F}', '\u{1B70}', '\u{1B71}', '\u{1B72}', '\u{1B73}',
    '\u{1CD0}', '\u{1CD1}', '\u{1CD2}', '\u{1CDA}', '\u{1CDB}', '\u{1CE0}', '\u{1DC0}', '\u{1DC1}', '\u{1DC3}',
    '\u{1DC4}', '\u{1DC5}', '\u{1DC6}', '\u{1DC7}', '\u{1DC8}', '\u{1DC9}', '\u{1DCB}', '\u{1DCC}', '\u{1DD1}',
    '\u{1DD2}', '\u{1DD3}', '\u{1DD4}', '\u{1DD5}',
];

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn double_buffer_uploads_inactive_id_and_reclaims_only_owned_images() {
        let mut ids = ImageIds::default();
        let rect = Rect::new(0, 0, 4, 3);
        let pixels = RgbaImage::from_pixel(40, 60, Rgba([220, 100, 40, 255]));
        let mut visible = None;
        let mut seen = std::collections::BTreeSet::new();
        for i in 0..120 {
            let id = ids.next(3).unwrap();
            // No frame is uploaded or deleted using the visible bank.
            assert_ne!(visible, Some(id));
            let mut frame = TileFrame::encode(&pixels, rect, id, false, i % 2 == 0).unwrap();
            let mut buf = Buffer::empty(rect);
            frame.render(rect, &mut buf);
            assert!(buf.content.iter().all(|cell| cell.symbol().starts_with(PLACEHOLDER)
                && !cell.symbol().contains('\x1b')
                && cell.symbol().chars().count() == 4));
            // A popup can erase the first placeholder; the full upload is not lost.
            buf[(0, 0)].set_symbol(" ");
            assert!(buf[(1, 0)].symbol().starts_with(PLACEHOLDER));
            let mut sent = Vec::new();
            frame.upload(&mut ids, false, &mut sent).unwrap();
            let sent = String::from_utf8(sent).unwrap();
            assert!(sent.contains(&format!("i={id},a=T,U=1")));
            assert_eq!(sent.contains("a=d,d=I"), seen.contains(&id));
            if let Some(old) = visible {
                assert!(!sent.contains(&format!("a=d,d=I,i={old},")));
            }
            // Repainting a paused frame sends no packet, and does not change any cells.
            let mut paused_a = Buffer::empty(rect);
            let mut paused_b = Buffer::empty(rect);
            frame.render(rect, &mut paused_a);
            frame.render(rect, &mut paused_b);
            assert_eq!(paused_a, paused_b);
            let mut idle = Vec::new();
            frame.upload(&mut ids, false, &mut idle).unwrap();
            assert!(idle.is_empty());
            ids.select(3);
            visible = Some(id);
            seen.insert(id);
        }
        assert_eq!(seen.len(), 2);
        let mut cleanup = Vec::new();
        ids.release(false, &mut cleanup).unwrap();
        let cleanup = String::from_utf8(cleanup).unwrap();
        assert_eq!(cleanup.matches("a=d,d=I").count(), 2);
        assert!(seen.iter().all(|id| cleanup.contains(&format!("i={id},"))));
        let mut twice = Vec::new();
        ids.release(false, &mut twice).unwrap();
        assert!(twice.is_empty());
    }

    #[test]
    fn tmux_transmission_and_retirement_use_passthrough() {
        let mut ids = ImageIds::default();
        let id = ids.next(0).unwrap();
        let pixels = RgbaImage::from_pixel(20, 20, Rgba([40, 80, 120, 255]));
        let mut frame = TileFrame::encode(&pixels, Rect::new(0, 0, 2, 1), id, true, true).unwrap();
        let mut out = Vec::new();
        frame.upload(&mut ids, true, &mut out).unwrap();
        assert!(out.starts_with(b"\x1bPtmux;\x1b\x1b_G"));
        out.clear();
        ids.release(true, &mut out).unwrap();
        assert!(out.starts_with(b"\x1bPtmux;\x1b\x1b_Ga=d,d=I"));
    }

    #[test]
    fn ratatui_diff_switches_every_placeholder_to_the_uploaded_bank() {
        use ratatui::style::Color;

        let rect = Rect::new(1, 1, 8, 4);
        let area = Rect::new(0, 0, 12, 6);
        let mut ids = ImageIds::default();
        let mut prev = Buffer::empty(area);
        let mut visible = None;
        for i in 0..6 {
            let id = ids.next(0).unwrap();
            let pixels = RgbaImage::from_pixel(80, 80, Rgba([50 + i, 100, 150, 255]));
            let mut frame = TileFrame::encode(&pixels, rect, id, false, true).unwrap();
            let mut next = Buffer::empty(area);
            frame.render(rect, &mut next);
            // The graphics packet must be sent independently of the cell diff.
            let mut out = Vec::new();
            frame.upload(&mut ids, false, &mut out).unwrap();
            let packet = String::from_utf8(out).unwrap();
            if let Some(old) = visible {
                assert!(!packet.contains(&format!("a=d,d=I,i={old},")));
            }
            assert!(packet.contains(&format!("i={id},a=T,U=1")));
            let [_, r, g, b] = id.to_be_bytes();
            let diff = prev.diff(&next);
            assert_eq!(diff.len(), usize::from(rect.width * rect.height));
            assert!(diff.iter().all(|&(x, y, cell)| rect.contains((x, y).into())
                && cell.fg == Color::Rgb(r, g, b)
                && cell.symbol().starts_with(PLACEHOLDER)
                && cell.symbol().chars().count() == 4));
            // Unrelated changes and a popup covering part of the image do not
            // require resending the currently visible image's data.
            let mut overlay = next.clone();
            overlay[(0, 0)].set_symbol("!");
            overlay[(rect.x, rect.y)].reset();
            let restoration = overlay.diff(&next);
            assert_eq!(restoration.len(), 2);
            assert!(
                restoration
                    .iter()
                    .any(|&(x, y, cell)| x == rect.x && y == rect.y && cell.symbol().starts_with(PLACEHOLDER))
            );
            let mut idle = Vec::new();
            frame.upload(&mut ids, false, &mut idle).unwrap();
            assert!(idle.is_empty());
            assert!(next.diff(&next).is_empty());
            ids.select(0);
            visible = Some(id);
            prev = next;
        }
    }
}
