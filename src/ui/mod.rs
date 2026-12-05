//! TUI: цикл событий. Терминал восстанавливается при выходе, ошибке и панике
//! (`ratatui::init` ставит panic hook, `restore` вызывается в любом случае).

#[cfg(test)]
mod acceptance;
pub mod art;
pub mod draw;
pub mod flac;
pub mod hotkeys;
pub mod input;
pub mod keys;
#[cfg(test)]
mod tests;
pub mod theme;

use std::time::Duration;

use anyhow::Result;
use ratatui::crossterm::event::{self, Event};

use crate::app::App;

/// Полная очистка без `Terminal::clear` (тот читает позицию курсора и падает, если терминал
/// не ответил вовремя): стереть экран, затем пустой кадр — следующий кадр перерисуется целиком.
fn hard_clear(terminal: &mut ratatui::DefaultTerminal) {
    use ratatui::backend::{Backend, ClearType};
    let _ = terminal.backend_mut().clear_region(ClearType::All);
    let _ = terminal.draw(|_| {});
}

pub fn run(app: &mut App) -> Result<()> {
    let mut terminal = ratatui::try_init()?;
    // Возможности графики и размер ячейки — до чтения событий из stdin.
    app.art = art::Art::new(art::Art::detect());
    let mut last_screen = app.screen.clone();
    let result = (|| -> Result<()> {
        while !app.quit {
            app.tick();
            // Смена экрана/оформления: убрать графику (Sixel/Kitty/iTerm2 остаются в ячейках).
            if app.screen != last_screen || app.needs_clear {
                last_screen = app.screen.clone();
                app.needs_clear = false;
                app.art.invalidate();
                hard_clear(&mut terminal);
            }
            terminal.draw(|f| draw::draw(f, app))?;
            let frame = Duration::from_millis((1000 / app.settings.visual.fps.max(5) as u64).clamp(16, 100));
            if event::poll(frame)? {
                // Обрабатываем все накопившиеся события до следующей отрисовки.
                loop {
                    match event::read()? {
                        Event::Key(k) => keys::handle_key(app, k),
                        Event::Resize(_, _) => app.needs_clear = true,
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
    ratatui::restore();
    app.shutdown();
    result
}
