//! TUI event loop. Restore the terminal on exit, error, or panic
//! (`ratatui::init` installs a panic hook; `restore` is called in all cases).

#[cfg(test)]
mod acceptance;
pub mod art;
pub mod cassette;
pub mod diagnostics;
pub mod draw;
pub mod flac;
pub mod hotkeys;
pub mod input;
pub mod keys;
mod layouts;
pub mod mouse;
#[cfg(windows)]
mod system_media;
#[cfg(test)]
mod tests;
pub mod theme;
pub mod visualizer;

use std::time::Duration;

use anyhow::Result;
use ratatui::crossterm::event::{self, Event};

use crate::app::{App, Screen};
use crate::audio::PlayState;

fn animating(app: &App) -> bool {
    let playing = app.status.state == PlayState::Playing;
    match app.screen {
        Screen::Demo => true,
        Screen::Eq => playing || app.meter_pre.max(app.meter_post) > 1e-6,
        Screen::Main | Screen::Mini | Screen::Visualizer => {
            playing
                || app.meter_l.max(app.meter_r) > 0.001
                || app.analyzer.peaks().iter().any(|&p| p > 0.0)
                || (app.screen == Screen::Main && app.art.shown_at.elapsed() < art::FADE)
                || (app.screen == Screen::Main
                    && app.settings.appearance.layout == crate::config::LayoutStyle::Cassette
                    && app.cassette.settling())
        }
        _ => false,
    }
}

fn poll_interval(app: &App, animated: bool, input: bool) -> Duration {
    if animated {
        let fps = if input && app.screen == Screen::Main && app.settings.visual.fps == 0 {
            30
        } else {
            app.effective_fps()
        };
        Duration::from_secs_f64(1.0 / fps as f64)
    } else if input
        || app.scanning()
        || app.import_progress.is_some()
        || app.search.as_ref().is_some_and(|search| search.pending.is_some())
        || app.status.state == PlayState::Playing
        || app
            .flac
            .as_ref()
            .is_some_and(|p| p.due.is_some() || !p.pending.is_empty())
    {
        Duration::from_millis(50)
    } else {
        // poll wakes immediately on input. The timeout is needed for background thread messages.
        Duration::from_millis(250)
    }
}

/// Fully clear the terminal without `Terminal::clear` (it reads the cursor position and fails if
/// the terminal does not respond in time). Clear the screen, then draw an empty frame to force a full redraw.
fn hard_clear(terminal: &mut ratatui::DefaultTerminal) {
    use ratatui::backend::{Backend, ClearType};
    let _ = terminal.backend_mut().clear_region(ClearType::All);
    let _ = terminal.draw(|_| {});
}

/// Keep the last complete screen visible during graphics uploads and the
/// following placeholder diff. Unsupported terminals ignore DEC mode 2026;
/// the cassette's double buffer still keeps both image IDs valid there.
#[derive(Default)]
struct SynchronizedFrame(bool);

impl SynchronizedFrame {
    fn begin(&mut self) -> std::io::Result<()> {
        if !self.0 {
            self.0 = true;
            ratatui::crossterm::execute!(std::io::stdout(), ratatui::crossterm::terminal::BeginSynchronizedUpdate)?;
        }
        Ok(())
    }

    fn finish(&mut self) -> std::io::Result<()> {
        if self.0 {
            ratatui::crossterm::execute!(std::io::stdout(), ratatui::crossterm::terminal::EndSynchronizedUpdate)?;
            self.0 = false;
        }
        Ok(())
    }
}

impl Drop for SynchronizedFrame {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

struct MouseCapture;

impl MouseCapture {
    fn start() -> std::io::Result<Self> {
        use ratatui::crossterm::execute;
        #[cfg(windows)]
        execute!(std::io::stdout(), event::EnableMouseCapture)?;
        // 1002 reports drags while a button is held, without idle mouse movement.
        #[cfg(not(windows))]
        execute!(
            std::io::stdout(),
            ratatui::crossterm::style::Print("\x1b[?1002h\x1b[?1006h")
        )?;
        Ok(Self)
    }
}

impl Drop for MouseCapture {
    fn drop(&mut self) {
        let _ = ratatui::crossterm::execute!(std::io::stdout(), event::DisableMouseCapture);
    }
}

pub fn run(app: &mut App) -> Result<()> {
    let mut terminal = ratatui::try_init()?;
    // Detect graphics capabilities and cell size before reading events from stdin.
    app.art = art::Art::new(art::Art::detect());
    let mut last_screen = app.screen.clone();
    let mut input = true;
    let mut was_animated = false;
    #[cfg(windows)]
    let mut media = system_media::MediaControls::new()
        .map_err(|error| {
            app.log.push_back(format!("Windows media controls: {error}"));
        })
        .ok();
    let result = (|| -> Result<()> {
        let _capture = MouseCapture::start().ok();
        while !app.quit {
            let frame_start = std::time::Instant::now();
            let changed = app.tick();
            #[cfg(windows)]
            let changed = system_media::tick(&mut media, app) || changed;
            let animated = animating(app);
            let clear_requested = app.screen != last_screen || app.needs_clear;
            if clear_requested {
                last_screen = app.screen.clone();
                app.needs_clear = false;
                app.art.invalidate();
                input = true;
            }
            // The final frame completes the fade-out of the cover, meters, and spectrum.
            if input || changed || animated || was_animated {
                let mut sync = SynchronizedFrame::default();
                let cassette_continues = app.cassette.drew_surface()
                    && app.screen == Screen::Main
                    && app.settings.appearance.layout == crate::config::LayoutStyle::Cassette;
                // Ratatui clears the terminal in try_draw's autoresize *before*
                // invoking our render callback. Protect that clear too, even if
                // the resize event has not been consumed yet. An actual resize
                // can discard virtual placements without changing the body size.
                let resized = if app.cassette.drew_native() {
                    let size = terminal.size()?;
                    let area = terminal.get_frame().area();
                    size.width != area.width || size.height != area.height
                } else {
                    false
                };
                if resized || (clear_requested && !cassette_continues) {
                    if app.cassette.drew_native() {
                        sync.begin()?;
                    }
                    app.cassette.invalidate();
                    if clear_requested && !cassette_continues {
                        // Other layouts may use non-cell-based Sixel/iTerm2 images.
                        hard_clear(&mut terminal);
                    }
                }
                // Cassette-to-cassette updates are ordinary cell diffs. The
                // surface's cache key handles palette, cover and geometry changes;
                // don't draw an empty screen or re-upload a paused, unchanged deck.
                app.cassette.begin_frame();
                terminal.try_draw(|f| -> std::io::Result<()> {
                    draw::draw(f, app);
                    if app.cassette.drew_native() {
                        // Render/compress off-screen first. Then send complete
                        // incoming images before any cell references them.
                        sync.begin()?;
                        use std::io::Write;
                        let mut out = std::io::stdout().lock();
                        app.cassette.upload_pending(&mut out)?;
                        out.flush()?;
                    }
                    Ok(())
                })?;
                sync.finish()?;
                app.diagnostics.frame(frame_start.elapsed());
            }
            was_animated = animated;
            let frame = poll_interval(app, animated, input).saturating_sub(frame_start.elapsed());
            input = false;
            if event::poll(frame)? {
                // Process all pending events before drawing the next frame.
                loop {
                    match event::read()? {
                        Event::Key(k) => {
                            keys::handle_key(app, k);
                            input = true;
                        }
                        Event::Mouse(m) if mouse::handle(app, m) => {
                            input = true;
                            // Batch motion events, but refresh hit areas before the next click.
                            if !matches!(m.kind, event::MouseEventKind::Drag(_)) {
                                break;
                            }
                        }
                        Event::Resize(_, _) => {
                            app.mouse.cancel();
                            app.needs_clear = true;
                            break;
                        }
                        _ => {}
                    }
                    if app.quit || !event::poll(Duration::ZERO)? {
                        break;
                    }
                }
            }
        }
        Ok(())
    })();
    #[cfg(windows)]
    drop(media);
    // Free only IDs owned by the cassette, including the inactive bank.
    let tmux = app.art.picker.as_ref().is_some_and(|p| p.tmux_detected());
    let _ = app.cassette.release_images(tmux, &mut std::io::stdout());
    ratatui::restore();
    app.shutdown();
    result
}
