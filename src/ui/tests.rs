//! UI tests using TestBackend: screens, keys, demo, and session.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use crate::app::{App, Nav, PromptKind, Screen};
use crate::config::Paths;
use crate::session::{Repeat, Session};
use crate::testgen;
use crate::ui::{draw, keys};

pub(super) fn paths(dir: &std::path::Path) -> Paths {
    Paths {
        config_dir: dir.join("config"),
        data_dir: dir.join("data"),
    }
}

pub(super) fn render(app: &mut App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    app.tick();
    term.draw(|f| draw::draw(f, app)).unwrap();
    let buf = term.backend().buffer().clone();
    let mut s = String::new();
    for y in 0..h {
        for x in 0..w {
            s.push_str(buf[(x, y)].symbol());
        }
        s.push('\n');
    }
    s
}

pub(super) fn key(app: &mut App, code: KeyCode) {
    keys::handle_key(app, KeyEvent::new(code, KeyModifiers::NONE));
}

fn click(app: &mut App, x: u16, y: u16) -> bool {
    pointer(app, x, y, MouseEventKind::Down(MouseButton::Left))
}

fn pointer(app: &mut App, x: u16, y: u16, kind: MouseEventKind) -> bool {
    super::mouse::handle(
        app,
        MouseEvent {
            column: x,
            row: y,
            kind,
            modifiers: KeyModifiers::NONE,
        },
    )
}

fn position(frame: &str, text: &str) -> (u16, u16) {
    for (y, line) in frame.lines().enumerate() {
        if let Some((before, _)) = line.split_once(text) {
            return (before.chars().count() as u16, y as u16);
        }
    }
    panic!("{text} не найдено\n{frame}");
}

#[test]
fn fullscreen_visualizer_and_parametric_controls() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::F(4));
    assert_eq!(app.screen, Screen::Visualizer);
    assert!(render(&mut app, 96, 25).contains("Spectrum"));
    key(&mut app, KeyCode::Tab);
    assert!(render(&mut app, 96, 25).contains("Waveform"));
    key(&mut app, KeyCode::Tab);
    assert!(render(&mut app, 96, 25).contains("Track spectrogram"));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('e'));
    key(&mut app, KeyCode::F(7));
    assert!(render(&mut app, 96, 25).contains("Sennheiser HD 600"));
    let old = app.settings.eq.filters[app.eq_sel];
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Up);
    assert!(app.settings.eq.filters[app.eq_sel].hz > old.hz);
    key(&mut app, KeyCode::F(6));
    assert!(!app.settings.eq.parametric);
}

#[test]
fn playback_bar_shows_track_title_only_when_info_does_not() {
    use super::acceptance::wait_for;
    use crate::app::NarrowTab;
    use crate::config::LayoutStyle;

    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    let track = app
        .tracks
        .iter()
        .find(|track| track.title == "Ля 440")
        .unwrap()
        .path
        .clone();
    app.queue.push(track.clone());
    app.play_index(0);
    wait_for(&mut app, "track", 4, |app| app.status.path.as_ref() == Some(&track));

    let check_title = |frame: &str, in_playback: bool| {
        let (_, y) = position(frame, "Playback");
        let control_row = frame.lines().nth(y as usize + 1).unwrap();
        assert_eq!(control_row.contains("Ля 440"), in_playback, "{frame}");
        if !in_playback {
            assert!(
                frame
                    .lines()
                    .take(y as usize)
                    .any(|line| line.contains("Ля 440") || line.contains("ЛЯ 440")),
                "{frame}"
            );
        }
    };
    for layout in [LayoutStyle::Hifi, LayoutStyle::Vinyl, LayoutStyle::Minimal] {
        app.settings.appearance.layout = layout;
        check_title(&render(&mut app, 110, 25), false);
        app.narrow_tab = NarrowTab::Info;
        check_title(&render(&mut app, 70, 25), false);
        app.narrow_tab = NarrowTab::Library;
        check_title(&render(&mut app, 70, 25), true);
    }
    app.screen = Screen::Mini;
    assert!(render(&mut app, 30, 8).contains("Ля 440"));
}

#[test]
fn mouse_controls_playback_and_seeks_while_paused() {
    use super::acceptance::wait_for;
    use crate::audio::PlayState;
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    key(&mut app, KeyCode::Esc);
    for name in ["1.wav", "2.wav"] {
        let path = dir.path().join(name);
        testgen::write_wav_sine(&path, 44100, 16, 2, 12.0, 440.0).unwrap();
        app.queue.push(path);
    }
    let frame = render(&mut app, 103, 25);
    let (x, y) = position(&frame, "[  ▶  ]");
    assert!(!click(&mut app, 51, y + 1));
    assert!(click(&mut app, x + 1, y));
    wait_for(&mut app, "play", 4, |a| a.status.state == PlayState::Playing);
    app.settings.appearance.playback_alignment = crate::config::ControlAlignment::Right;
    app.settings.appearance.volume_alignment = crate::config::ControlAlignment::Center;
    let frame = render(&mut app, 103, 25);
    let (x, y) = position(&frame, "[▷|]");
    assert!(click(&mut app, x + 1, y));
    wait_for(&mut app, "next", 4, |a| a.status.path.as_ref() == a.queue.get(1));
    let frame = render(&mut app, 103, 25);
    let (x, y) = position(&frame, "[|◁]");
    assert!(click(&mut app, x + 1, y));
    wait_for(&mut app, "previous", 4, |a| a.status.path.as_ref() == a.queue.first());
    let frame = render(&mut app, 103, 25);
    let (x, y) = position(&frame, "[ || ]");
    let next_button = position(&frame, "[▷|]");
    assert!(click(&mut app, x + 3, y));
    wait_for(&mut app, "pause", 4, |a| a.status.state == PlayState::Paused);
    let bar = y + 1;
    let frame = render(&mut app, 103, 25);
    assert_eq!(position(&frame, "[▷|]"), next_button);
    assert!(click(&mut app, 51, bar));
    wait_for(&mut app, "seek", 4, |a| (a.engine.position() - 6.0).abs() < 0.1);
    render(&mut app, 103, 25);
    assert!(pointer(&mut app, 76, bar, MouseEventKind::Drag(MouseButton::Left)));
    let frame = render(&mut app, 103, 25);
    assert!(frame.contains("00:09 / 00:12"), "{frame}");
    assert!((app.engine.position() - 6.0).abs() < 0.1);
    assert!(pointer(&mut app, 76, bar, MouseEventKind::Up(MouseButton::Left)));
    wait_for(&mut app, "drag", 4, |a| (a.engine.position() - 9.0).abs() < 0.1);
    assert_eq!(app.status.state, PlayState::Paused);
    key(&mut app, KeyCode::Char('v'));
    let frame = render(&mut app, 30, 8);
    let (_, y) = position(&frame, "00:12");
    assert!(click(&mut app, 1, y));
    wait_for(&mut app, "rewind", 4, |a| a.engine.position() < 0.1);
    let (x, y) = position(&frame, "[  ▶  ]");
    assert!(click(&mut app, x, y));
    wait_for(&mut app, "resume", 4, |a| a.status.state == PlayState::Playing);
}

#[test]
fn queue_reorders_with_mouse_and_keyboard_without_restarting_playback() {
    use super::acceptance::wait_for;
    use crate::app::NarrowTab;
    use crate::audio::PlayState;

    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    key(&mut app, KeyCode::Esc);
    let files: Vec<_> = ["alpha.wav", "bravo.wav", "charlie.wav", "delta.wav"]
        .iter()
        .map(|name| {
            let path = dir.path().join(name);
            testgen::write_wav_sine(&path, 44_100, 16, 2, 8.0, 330.0).unwrap();
            path
        })
        .collect();
    app.queue = files.clone();
    super::keys::select_tab(&mut app, NarrowTab::Queue);
    app.play_index(1);
    wait_for(&mut app, "playback before reorder", 4, |a| a.engine.position() >= 0.3);
    let before = app.engine.position();
    let frame = render(&mut app, 110, 22);
    let (from_x, from_y) = position(&frame, "delta.wav");
    let (to_x, to_y) = position(&frame, "charlie.wav");

    assert!(click(&mut app, from_x, from_y));
    pointer(&mut app, from_x, from_y, MouseEventKind::Up(MouseButton::Left));
    // Grabbing a just-selected row should not start playing it as a double-click.
    assert!(click(&mut app, from_x, from_y));
    assert!(pointer(&mut app, to_x, to_y, MouseEventKind::Drag(MouseButton::Left)));
    let preview = render(&mut app, 110, 22);
    assert!(preview.lines().nth(to_y as usize).unwrap().contains('↑'), "{preview}");
    assert_eq!(app.queue, files);
    assert_eq!(app.current, Some(1));
    assert!(pointer(&mut app, to_x, to_y, MouseEventKind::Up(MouseButton::Left)));
    assert_eq!(
        app.queue,
        [&files[0], &files[1], &files[3], &files[2]].map(|p| p.clone())
    );
    assert_eq!(app.current, Some(1));

    let frame = render(&mut app, 110, 22);
    let (x, y) = position(&frame, "bravo.wav");
    assert!(click(&mut app, x, y));
    assert!(!pointer(&mut app, 100, y, MouseEventKind::Up(MouseButton::Left)));
    keys::handle_key(&mut app, KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    assert_eq!(app.current, Some(2));
    assert_eq!(app.level().sel, 2);
    assert_eq!(app.status.path.as_ref(), Some(&files[1]));
    assert!(app.engine.position() >= before);
    assert_eq!(app.status.state, PlayState::Playing);

    // Move the playing occurrence back above Delta from the narrow Queue tab as well.
    let frame = render(&mut app, 65, 20);
    let (x, y) = position(&frame, "bravo.wav");
    let (to_x, to_y) = position(&frame, "delta.wav");
    assert!(click(&mut app, x, y));
    assert!(pointer(&mut app, to_x, to_y, MouseEventKind::Up(MouseButton::Left)));
    assert_eq!(app.current, Some(1));

    key(&mut app, KeyCode::Char('n'));
    wait_for(&mut app, "new next track", 4, |a| {
        a.status.path.as_ref() == Some(&files[3]) && Session::load(&a.paths.session_file()).queue == a.queue
    });
    assert_eq!(Session::load(&app.paths.session_file()).queue, app.queue);
    let frame = render(&mut app, 65, 20);
    let (x, y) = position(&frame, "alpha.wav");
    for _ in 0..2 {
        assert!(click(&mut app, x, y));
        pointer(&mut app, x, y, MouseEventKind::Up(MouseButton::Left));
    }
    wait_for(&mut app, "double-click plays queue row", 4, |a| {
        a.status.path.as_ref() == Some(&files[0])
    });
}

#[test]
fn output_picker_opens_with_no_stream_and_supports_mouse_and_keyboard() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    key(&mut app, KeyCode::Esc);

    for (screen, size) in [(Screen::Main, (76, 20)), (Screen::Mini, (36, 8))] {
        app.screen = screen;
        let frame = render(&mut app, size.0, size.1);
        let (x, y) = position(&frame, "Output:");
        assert!(click(&mut app, x, y));
        let frame = render(&mut app, size.0, size.1);
        assert!(frame.contains("Active output · device not open"), "{frame}");
        assert!(frame.contains("Loaded profile"), "{frame}");
        assert!(frame.contains("✓ System default"), "{frame}");

        key(&mut app, KeyCode::F(5));
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Enter);
        assert!(!app.output_picker);
        assert_eq!(app.settings.device.as_deref(), Some(crate::audio::output::NULL_ID));

        let frame = render(&mut app, size.0, size.1);
        let (x, y) = position(&frame, "Output:");
        assert!(click(&mut app, x, y));
        let frame = render(&mut app, size.0, size.1);
        assert!(click(&mut app, 0, 0));
        assert!(!app.output_picker);
        assert_eq!(app.settings.device.as_deref(), Some(crate::audio::output::NULL_ID));
        assert!(frame.contains("Output device"), "{frame}");

        let frame = render(&mut app, size.0, size.1);
        let (x, y) = position(&frame, "Output:");
        assert!(click(&mut app, x, y));
        let frame = render(&mut app, size.0, size.1);
        let (x, y) = position(&frame, "System default");
        assert!(click(&mut app, x, y));
        assert!(!app.output_picker);
        assert!(app.settings.device.is_none());
    }
}

#[test]
fn playback_and_volume_groups_move_independently_and_persist() {
    use crate::config::{
        ControlAlignment::{self, Center, Left, Right},
        Settings,
    };
    use keys::SettingItem;
    let dir = tempfile::tempdir().unwrap();
    let app_paths = paths(dir.path());
    app_paths.ensure().unwrap();
    std::fs::write(
        app_paths.settings_file(),
        "[appearance]\ncolor = 'mint'\nplayback_button_order = 'next_play_previous'\nvolume_placement = 'after_first'\n",
    ).unwrap();
    let mut app = App::new(app_paths.clone(), false, false).unwrap();
    assert_eq!(app.settings.appearance.playback_alignment, Left);
    assert_eq!(app.settings.appearance.volume_alignment, Right);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('s'));
    let items = keys::settings_items();
    app.settings_sel = items.iter().position(|i| *i == SettingItem::PlaybackAlignment).unwrap();
    let frame = render(&mut app, 100, 27);
    let (_, y) = position(&frame, "Playback button position");
    assert!(frame.lines().nth(y as usize).unwrap().contains("‹ Left ›"));
    key(&mut app, KeyCode::Right);
    assert_eq!(app.settings.appearance.playback_alignment, Center);
    app.settings_sel = items.iter().position(|i| *i == SettingItem::VolumeAlignment).unwrap();
    let frame = render(&mut app, 100, 27);
    let (x, y) = position(&frame, "Right ›");
    assert!(click(&mut app, x + "Right ".len() as u16, y));
    assert_eq!(app.settings.appearance.volume_alignment, Left);
    let (saved, warning) = Settings::load(&app_paths.settings_file());
    assert!(warning.is_none());
    assert_eq!(saved.appearance, app.settings.appearance);
    assert_eq!(saved.appearance.color, crate::config::ColorScheme::Mint);
    key(&mut app, KeyCode::Esc);
    let mut app = App::new(app_paths, false, false).unwrap();
    key(&mut app, KeyCode::Esc);
    let frame = render(&mut app, 110, 27);
    let (buttons_x, _) = position(&frame, "[|◁]");
    let (volume_x, y) = position(&frame, "[+]");
    // Wide windows can honor both anchors exactly.
    assert_eq!(buttons_x, 1 + (108 - 17) / 2);
    assert_eq!(position(&frame, "Vol ").0, 1);
    assert!(click(&mut app, volume_x, y));
    assert_eq!(app.settings.volume, 0.81);

    for (screen, width, height) in [(Screen::Main, 110, 27), (Screen::Mini, 30, 8), (Screen::Lyrics, 60, 24)] {
        app.screen = screen;
        for &playback in ControlAlignment::ALL {
            app.settings.appearance.playback_alignment = playback;
            for &volume in ControlAlignment::ALL {
                app.settings.appearance.volume_alignment = volume;
                let frame = render(&mut app, width, height);
                let (prev, row) = position(&frame, "[|◁]");
                assert_eq!(position(&frame, "[  ▶  ]"), (prev + 5, row), "{frame}");
                assert_eq!(position(&frame, "[▷|]"), (prev + 13, row), "{frame}");
                let (volume_start, volume_y) = position(&frame, if width > 30 { "Vol " } else { "[−]" });
                let (plus, plus_y) = position(&frame, "[+]");
                assert_eq!((volume_y, plus_y), (row, row));
                let volume_end = plus + 7;
                if playback <= volume {
                    assert!(prev + 17 < volume_start, "{frame}");
                } else {
                    assert!(volume_end < prev, "{frame}");
                }
                if playback == volume {
                    let end = width - 1;
                    let group_width = volume_end - prev;
                    let expected = match playback {
                        Left => 1,
                        Center => 1 + (width - 2 - group_width) / 2,
                        Right => end - group_width,
                    };
                    assert_eq!(prev, expected, "{frame}");
                }
            }
        }
    }
}

#[test]
fn mouse_volume_buttons_slider_wheel_and_overlays() {
    use crate::config::OutputMode;
    use crate::i18n::Lang;
    const WIDE: u16 = 180;
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    key(&mut app, KeyCode::Esc);
    app.set_volume(0.5);
    for &lang in Lang::ALL {
        app.set_language(lang);
        let frame = render(&mut app, WIDE, 24);
        let (minus, y) = position(&frame, "[−]");
        let (plus, _) = position(&frame, "[+]");
        let start = minus + 3;
        assert_eq!(plus - start, 21);
        assert!(click(&mut app, start + 10, y));
        assert!(app.mouse.volume_picker);
        assert_eq!(app.shared.volume.load(), 0.5);
        key(&mut app, KeyCode::Esc);
        render(&mut app, WIDE, 24);
        assert!(pointer(&mut app, plus + 5, y, MouseEventKind::ScrollUp));
        assert_eq!(app.settings.volume, 0.51);
        assert!(pointer(&mut app, minus + 5, y, MouseEventKind::ScrollDown));
        assert_eq!(app.settings.volume, 0.5);
    }
    for (screen, w, h) in [(Screen::Main, 60, 24), (Screen::Lyrics, 110, 24), (Screen::Mini, 30, 8)] {
        app.screen = screen;
        let frame = render(&mut app, w, h);
        let (x, y) = position(&frame, "[+]");
        assert!(click(&mut app, x + 1, y));
        assert_eq!(app.settings.volume, 0.51);
        let (x, y) = position(&frame, "[−]");
        assert!(click(&mut app, x + 1, y));
        assert_eq!(app.settings.volume, 0.5);
        assert!(pointer(&mut app, x, y, MouseEventKind::ScrollUp));
        assert_eq!(app.settings.volume, 0.51);
        assert!(pointer(&mut app, x, y, MouseEventKind::ScrollDown));
        assert_eq!(app.settings.volume, 0.5);
        assert!(!app.mouse.volume_picker);
    }
    app.screen = Screen::Main;
    app.set_language(Lang::En);
    let frame = render(&mut app, WIDE, 24);
    let (x, y) = position(&frame, "50%");
    assert!(click(&mut app, x, y));
    let frame = render(&mut app, WIDE, 24);
    let (x, y) = position(&frame, "Volume · 50%");
    let _ = pointer(&mut app, x, y, MouseEventKind::Moved);
    assert!(pointer(&mut app, x, y, MouseEventKind::ScrollUp));
    assert_eq!(app.settings.volume, 0.51);
    assert!(pointer(&mut app, x, y, MouseEventKind::ScrollDown));
    assert_eq!(app.settings.volume, 0.5);
    assert!(!pointer(&mut app, 1, 1, MouseEventKind::ScrollUp));
    assert_eq!(app.settings.volume, 0.5);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('+'));
    assert_eq!(app.settings.volume, 0.51);
    key(&mut app, KeyCode::Char('-'));
    assert_eq!(app.settings.volume, 0.5);
    key(&mut app, KeyCode::Char('s'));
    app.settings_sel = keys::settings_items()
        .iter()
        .position(|i| *i == keys::SettingItem::Volume)
        .unwrap();
    key(&mut app, KeyCode::Right);
    assert_eq!(app.settings.volume, 0.51);
    key(&mut app, KeyCode::Left);
    assert_eq!(app.settings.volume, 0.5);
    let frame = render(&mut app, 110, 24);
    let (x, y) = position(&frame, "‹ 50% ›");
    assert!(pointer(&mut app, x + 2, y, MouseEventKind::ScrollUp));
    assert_eq!(app.settings.volume, 0.51);
    assert!(pointer(&mut app, x + 2, y, MouseEventKind::ScrollDown));
    assert_eq!(app.settings.volume, 0.5);
    key(&mut app, KeyCode::Esc);
    let frame = render(&mut app, 110, 24);
    let (x, y) = position(&frame, "[+]");
    key(&mut app, KeyCode::Char('m'));
    render(&mut app, 110, 24);
    assert!(!click(&mut app, x, y));
    key(&mut app, KeyCode::Esc);
    for (mode, exact) in [(OutputMode::Direct, false), (OutputMode::Dsp, true)] {
        app.settings.output_mode = mode;
        app.settings.bit_perfect = exact;
        let frame = render(&mut app, 110, 24);
        assert!(!frame.contains("[+]"));
        assert!(!click(&mut app, x, y));
        assert!(!pointer(&mut app, x, y, MouseEventKind::ScrollDown));
        assert_eq!(app.settings.volume, 0.5);
    }
}

#[test]
fn compact_volume_picker_supports_every_percentage() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    key(&mut app, KeyCode::Esc);
    for (screen, w, h, columns) in [(Screen::Main, 180, 24, 101), (Screen::Mini, 30, 8, 28)] {
        app.screen = screen;
        app.set_volume(0.20);
        let frame = render(&mut app, w, h);
        let (x, y) = position(&frame, "20%");
        assert!(click(&mut app, x, y));
        assert_eq!(app.settings.volume, 0.20);
        let frame = render(&mut app, w, h);
        let (thumb, top) = position(&frame, "●");
        let left = thumb - 20;
        assert!(click(&mut app, left, top));
        for point in 0..=100 {
            let x = left + point % columns;
            let y = top + point / columns;
            pointer(&mut app, x, y, MouseEventKind::Drag(MouseButton::Left));
            assert_eq!(app.settings.volume, f32::from(point) / 100.0);
            assert_eq!(position(&render(&mut app, w, h), "●"), (x, y));
        }
        key(&mut app, KeyCode::Esc);
        assert!(!app.mouse.volume_picker);
    }
}

#[test]
fn mouse_selects_then_activates_and_keeps_scrolled_rows_still() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    app.set_language(crate::i18n::Lang::Ru);
    let frame = render(&mut app, 100, 30);
    let (x, y) = position(&frame, "Все треки");
    assert!(click(&mut app, x, y));
    assert_eq!(app.level().nav, Nav::Home);
    assert_eq!(app.level().sel, 2);
    render(&mut app, 100, 30);
    assert!(click(&mut app, x, y));
    assert_eq!(app.level().nav, Nav::AllTracks);
    key(&mut app, KeyCode::End);
    render(&mut app, 100, 12);
    assert!(click(&mut app, 2, 2));
    assert_eq!(app.level().sel, 5);
    assert!(app.queue.is_empty());
    render(&mut app, 100, 12);
    assert!(click(&mut app, 2, 2));
    assert_eq!(app.current, Some(5));
    render(&mut app, 100, 12);
    let mut wheel = MouseEvent {
        column: 2,
        row: 2,
        kind: MouseEventKind::Moved,
        modifiers: KeyModifiers::NONE,
    };
    assert!(!super::mouse::handle(&mut app, wheel));
    wheel.kind = MouseEventKind::ScrollDown;
    assert!(super::mouse::handle(&mut app, wheel));
    assert_eq!(app.level().sel, 6);
    render(&mut app, 70, 30);
    assert!(click(&mut app, 3, 2));
    assert_eq!(app.level().sel, 0);
    assert!(click(&mut app, 3, 1));
    assert_eq!(app.level().nav, Nav::Home);
}

#[test]
fn mouse_settings_arrows_and_noninteractive_headers() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.set_language(crate::i18n::Lang::Ru);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('s'));
    let frame = render(&mut app, 120, 35);
    let (x, y) = position(&frame, "Оформление");
    let layout = app.settings.appearance.layout;
    assert!(click(&mut app, x, y));
    assert_eq!(keys::settings_items()[app.settings_sel], keys::SettingItem::Layout);
    assert!(!click(&mut app, 4, 1));
    let before = app.settings_sel;
    assert!(super::mouse::handle(
        &mut app,
        MouseEvent {
            column: 4,
            row: 1,
            modifiers: KeyModifiers::NONE,
            kind: MouseEventKind::ScrollDown
        }
    ));
    assert_eq!(app.settings_sel, before + 1);
    render(&mut app, 120, 35);
    assert_eq!(app.settings.appearance.layout, layout);
    let line = frame.lines().nth(y as usize).unwrap();
    let left = line.chars().position(|c| c == '‹').unwrap() as u16;
    let right = line.chars().position(|c| c == '›').unwrap() as u16;
    assert!(click(&mut app, right, y));
    assert_ne!(app.settings.appearance.layout, layout);
    render(&mut app, 120, 35);
    assert!(click(&mut app, left, y));
    assert_eq!(app.settings.appearance.layout, layout);
    key(&mut app, KeyCode::End);
    let frame = render(&mut app, 90, 15);
    let (x, y) = position(&frame, "Сбросить");
    assert!(click(&mut app, x, y));
    assert!(!app.confirm_reset);
    assert!(app.settings_sel >= keys::settings_items().len() - 2);
}

#[test]
fn mouse_respects_popups_tabs_and_text_fields() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.set_language(crate::i18n::Lang::Ru);
    let frame = render(&mut app, 100, 30);
    let (x, y) = position(&frame, "Пропустить");
    assert!(click(&mut app, x, y));
    assert_eq!(app.add_root_sel, 3);
    assert!(click(&mut app, x, y));
    let frame = render(&mut app, 70, 25);
    let (x, y) = position(&frame, "3 Очередь");
    assert!(click(&mut app, x, y));
    assert_eq!(app.level().nav, Nav::Queue);
    let frame = render(&mut app, 70, 25);
    let (x, y) = position(&frame, "1 Медиатека");
    assert!(click(&mut app, x, y));
    assert_eq!(app.level().nav, Nav::Home);
    key(&mut app, KeyCode::Char('m'));
    let frame = render(&mut app, 100, 30);
    assert!(!click(&mut app, 3, 4));
    assert_eq!(app.level().sel, 0);
    let (x, y) = position(&frame, "Таймер сна");
    assert!(click(&mut app, x, y));
    render(&mut app, 100, 30);
    assert!(click(&mut app, x, y));
    assert!(app.prompt.is_some());
    render(&mut app, 100, 30);
    assert!(!click(&mut app, 3, 3));
    assert_eq!(app.level().sel, 0);
}

#[test]
#[ignore = "локальный замер запуска на 50 000 записей"]
fn large_library_startup() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(dir.path());
    p.ensure().unwrap();
    let lib = crate::library::Library::open(&p.library_db()).unwrap();
    // Disconnected drive: the scanner must retain saved entries.
    lib.conn
        .execute_batch(
            "
        INSERT INTO roots VALUES (1, 'missing-xx-player-test-volume');
        WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<50000)
        INSERT INTO tracks SELECT i,1,'missing-xx-player-test-volume/'||i||'.flac',0,42,
            'Track '||i,'Artist '||(i%431),'Album '||(i%5000),'',1,i/5000,180,
            44100,16,2,'FLAC',NULL,NULL,NULL,NULL FROM seq;
    ",
        )
        .unwrap();
    drop(lib);
    let start = Instant::now();
    let mut app = App::new(p, false, false).unwrap();
    let init = start.elapsed();
    render(&mut app, 120, 34);
    let first = start.elapsed();
    wait_scan(&mut app, 50000);
    render(&mut app, 120, 34);
    eprintln!(
        "init {init:?}, first frame {first:?}, indexed frame {:?}",
        start.elapsed()
    );
    assert_eq!(app.by_path.len(), 50_000);
    assert_eq!(app.track(&app.tracks[42000].path), Some(&app.tracks[42000]));

    app.push_nav(Nav::AllTracks);
    let rows = app.items();
    app.enqueue(vec![app.tracks[0].path.clone()]);
    let start = Instant::now();
    assert!(std::sync::Arc::ptr_eq(&rows, &app.items()));
    eprintln!("All Tracks cache after a queue change: {:?}", start.elapsed());

    app.open_search();
    app.search.as_mut().unwrap().input.text = "zzzz-no-match-999".into();
    let start = Instant::now();
    app.update_search();
    let submitted = start.elapsed();
    while app.search.as_ref().unwrap().pending.is_some() && start.elapsed() < Duration::from_secs(2) {
        app.tick();
        std::thread::yield_now();
    }
    assert!(app.search.as_ref().unwrap().pending.is_none());
    assert!(app.search.as_ref().unwrap().hits.is_empty());
    eprintln!(
        "local search submitted in {submitted:?}, completed in {:?}",
        start.elapsed()
    );

    let files = app.tracks.iter().map(|track| track.path.clone()).collect();
    app.enqueue(files);
    app.save_session();
    let start = Instant::now();
    app.save_session();
    eprintln!("position checkpoint submitted in {:?}", start.elapsed());
    app.shutdown();
    assert_eq!(Session::load(&app.paths.session_file()).queue.len(), 50_001);
}

pub(super) fn type_text(app: &mut App, s: &str) {
    for c in s.chars() {
        key(app, KeyCode::Char(c));
    }
}

/// Wait for background scanning to finish.
pub(super) fn wait_scan(app: &mut App, expect_tracks: usize) {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(20) {
        app.tick();
        if app.tracks.len() >= expect_tracks && app.scan_progress.is_none() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("сканирование не завершилось: {} треков", app.tracks.len());
}

#[test]
fn caps_lock_opens_screens_and_keeps_the_queue_and_typed_case() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    key(&mut app, KeyCode::Esc);
    for (letter, screen) in [
        ('S', Screen::Settings),
        ('Ы', Screen::Settings),
        ('E', Screen::Eq),
        ('М', Screen::Mini),
    ] {
        key(&mut app, KeyCode::Char(letter));
        assert_eq!(app.screen, screen);
        key(&mut app, KeyCode::Char(letter));
        assert_eq!(app.screen, Screen::Main);
    }
    app.queue.push(PathBuf::from("test.flac"));
    for letter in ['C', 'С'] {
        let before = app.settings.appearance.color;
        key(&mut app, KeyCode::Char(letter));
        assert_ne!(app.settings.appearance.color, before);
        assert_eq!(app.queue.len(), 1);
    }
    key(&mut app, KeyCode::Char('F'));
    assert!(app.flac.is_none());
    keys::handle_key(&mut app, KeyEvent::new(KeyCode::Char('f'), KeyModifiers::SHIFT));
    type_text(&mut app, "SЫ CС FА");
    assert_eq!(app.flac.as_ref().unwrap().input.text, "SЫ CС FА");
    key(&mut app, KeyCode::Esc);
    keys::handle_key(&mut app, KeyEvent::new(KeyCode::Char('с'), KeyModifiers::SHIFT));
    assert!(app.queue.is_empty());
}

#[test]
fn russian_layout_controls_screens_and_keeps_text_intact() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    key(&mut app, KeyCode::Char('в'));
    assert_eq!(app.screen, Screen::Demo);
    key(&mut app, KeyCode::Char('й'));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('ы'));
    assert_eq!(app.screen, Screen::Settings);
    key(&mut app, KeyCode::Char('ы'));
    assert_eq!(app.screen, Screen::Main);
    key(&mut app, KeyCode::Char('м'));
    assert_eq!(app.screen, Screen::Mini);
    key(&mut app, KeyCode::Char('м'));
    key(&mut app, KeyCode::Char('у'));
    assert_eq!(app.screen, Screen::Eq);
    let preamp = app.settings.eq.preamp_db;
    key(&mut app, KeyCode::Char('х'));
    assert_eq!(app.settings.eq.preamp_db, preamp - 0.5);
    key(&mut app, KeyCode::Char('ъ'));
    assert_eq!(app.settings.eq.preamp_db, preamp);
    let enabled = app.settings.eq.enabled;
    key(&mut app, KeyCode::Char('и'));
    assert_ne!(app.settings.eq.enabled, enabled);
    key(&mut app, KeyCode::Char('у'));
    assert_eq!(app.screen, Screen::Main);
    key(&mut app, KeyCode::Char('.'));
    type_text(&mut app, "Кино. Чёрный альбом");
    assert_eq!(app.search.as_ref().unwrap().input.text, "Кино. Чёрный альбом");
    ctrl(&mut app, 'ц');
    assert_eq!(app.search.as_ref().unwrap().input.text, "Кино. Чёрный ");
    ctrl(&mut app, 'г');
    assert!(app.search.as_ref().unwrap().input.text.is_empty());
    key(&mut app, KeyCode::Esc);
    keys::handle_key(&mut app, KeyEvent::new(KeyCode::Char('А'), KeyModifiers::SHIFT));
    let before = app.flac.as_ref().unwrap().filters.only_confirmed;
    type_text(&mut app, "Ёлка, Мумий Тролль");
    ctrl(&mut app, 'а');
    let panel = app.flac.as_ref().unwrap();
    assert_ne!(panel.filters.only_confirmed, before);
    assert_eq!(panel.input.text, "Ёлка, Мумий Тролль");
    key(&mut app, KeyCode::Esc);
    app.open_prompt(PromptKind::AddRootPath, "");
    type_text(&mut app, "Музыка/йцукен.ъ");
    assert_eq!(app.prompt.as_ref().unwrap().input.text, "Музыка/йцукен.ъ");
    assert!(!app.quit);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('й'));
    assert!(app.quit);
}

#[test]
fn first_run_shows_onboarding_and_demo_works_with_empty_library() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    assert_eq!(app.screen, Screen::AddRoot { first_run: true });
    let s = render(&mut app, 100, 30);
    assert!(s.contains("Welcome to XX Player"), "{s}");

    // Demo from the first-launch screen: show the demo label, leave the queue unchanged, and play no audio.
    key(&mut app, KeyCode::Char('d'));
    assert_eq!(app.screen, Screen::Demo);
    std::thread::sleep(Duration::from_millis(50));
    let s = render(&mut app, 30, 8);
    assert!(s.contains("DEMO"), "{s}");
    assert!(app.queue.is_empty());
    assert_eq!(app.status.state, crate::audio::PlayState::Stopped);
    // Spectrum bars are rendered.
    assert!(s.contains('█') || s.contains('▆') || s.contains('▄'), "{s}");
    // Very small window: text fallback.
    let s = render(&mut app, 16, 2);
    assert!(s.contains("[DEMO]"), "{s}");
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.screen, Screen::AddRoot { first_run: true });
}

#[test]
fn language_picker_uses_english_names_and_keeps_the_selection() {
    use crate::i18n::Lang;
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    assert_eq!(app.settings.language, Lang::En);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('s'));
    app.settings_sel = keys::settings_items()
        .iter()
        .position(|item| *item == keys::SettingItem::Language)
        .unwrap();
    let mut col = None;
    for (language, name, title, label) in [
        (Lang::En, "English", "Settings", "Language"),
        (Lang::Ru, "Russian", "Настройки", "Язык"),
        (Lang::ZhCn, "Simplified Chinese", "设置", "语言"),
        (Lang::Ko, "Korean", "설정", "언어"),
        (Lang::Ja, "Japanese", "設定", "言語"),
    ] {
        assert_eq!(app.settings.language, language);
        let frame = render(&mut app, 80, 32);
        // TestBackend stores a blank in the second cell of each wide glyph.
        assert!(frame.replace(' ', "").contains(title), "{frame}");
        let (x, y) = position(&frame, &format!("‹ {name} ›"));
        let row = frame.lines().nth(y as usize).unwrap();
        assert!(row.replace(' ', "").contains(label), "{row}");
        assert_eq!(*col.get_or_insert(x), x);
        assert!(!frame.contains("⟨?⟩"));
        if language == Lang::ZhCn {
            assert!(click(&mut app, x + name.len() as u16 + 3, y));
        } else {
            key(&mut app, KeyCode::Right);
        }
        let (saved, warning) = crate::config::Settings::load(&app.paths.settings_file());
        assert!(warning.is_none());
        assert_eq!(saved.language, app.settings.language);
    }
    assert_eq!(app.settings.language, Lang::En);
    key(&mut app, KeyCode::Left);
    key(&mut app, KeyCode::Esc);
    drop(app);
    let app = App::new(paths(dir.path()), false, false).unwrap();
    assert_eq!(app.settings.language, Lang::Ja);
}

#[test]
fn demo_from_settings_returns_to_settings() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    key(&mut app, KeyCode::Esc); // skip first-time setup
    assert_eq!(app.screen, Screen::Main);
    let s = render(&mut app, 100, 30);
    assert!(s.contains("Library is empty"), "{s}");
    key(&mut app, KeyCode::Char('s'));
    assert_eq!(app.screen, Screen::Settings);
    let demo_idx = keys::settings_items()
        .iter()
        .position(|i| *i == keys::SettingItem::Demo)
        .unwrap();
    app.settings_sel = demo_idx;
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.screen, Screen::Demo);
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.screen, Screen::Settings);
}

#[test]
fn library_flow_search_queue_mini_and_session() {
    let dir = tempfile::tempdir().unwrap();
    let music = dir.path().join("Музыка с пробелами");
    testgen::generate_demo_library(&music).unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.set_language(crate::i18n::Lang::Ru);
    app.add_root(&music);
    wait_scan(&mut app, 8);
    assert_eq!(app.screen, Screen::Main);
    let s = render(&mut app, 120, 34);
    assert!(s.contains("Исполнители"), "{s}");

    // Search: q/s/e/v letters are ordinary input rather than hotkeys.
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "sweep");
    assert!(!app.quit);
    assert_eq!(app.screen, Screen::Main);
    super::acceptance::wait_for(&mut app, "local search results", 4, |a| {
        a.search.as_ref().is_some_and(|s| s.pending.is_none())
    });
    let hits = &app.search.as_ref().unwrap().hits;
    assert!(
        hits.iter().any(|h| h.kind_label == "album"),
        "{:?}",
        hits.iter().map(|h| &h.label).collect::<Vec<_>>()
    );
    key(&mut app, KeyCode::Enter);
    assert!(app.search.is_none());
    assert!(matches!(app.level().nav, Nav::AlbumTracks { .. }));

    // A adds the album to the queue.
    app.levels.truncate(1);
    app.levels[0].sel = 1; // "Albums"
    key(&mut app, KeyCode::Enter);
    let albums = app.items();
    assert_eq!(
        albums.len(),
        4,
        "{:?}",
        albums.iter().map(|i| &i.label).collect::<Vec<_>>()
    );
    let idx = albums
        .iter()
        .position(|i| i.label.starts_with("Тоны (Hi-Res)"))
        .unwrap();
    app.levels.last_mut().unwrap().sel = idx;
    key(&mut app, KeyCode::Char('a'));
    assert_eq!(app.queue.len(), 3);
    // Open the album with tracks in numerical order.
    key(&mut app, KeyCode::Enter);
    let tr = app.items();
    assert!(
        tr[0].label.starts_with("01") && tr[2].label.starts_with("03"),
        "{:?}",
        tr.iter().map(|i| &i.label).collect::<Vec<_>>()
    );

    // Hi-Res filter: 5 tracks.
    app.levels.truncate(1);
    key(&mut app, KeyCode::Char('f'));
    key(&mut app, KeyCode::Char('f'));
    let items = app.items();
    assert_eq!(items[2].detail, "5");
    key(&mut app, KeyCode::Char('f'));

    // Repeat and shuffle.
    key(&mut app, KeyCode::Char('r'));
    assert_eq!(app.repeat, Repeat::All);
    key(&mut app, KeyCode::Char('z'));
    assert!(app.shuffle);

    // Narrow screen: tabs.
    let s = render(&mut app, 60, 24);
    assert!(s.contains("1 Медиатека") && s.contains("2 Сведения"), "{s}");
    key(&mut app, KeyCode::Tab);
    let s = render(&mut app, 60, 24);
    assert!(s.contains("Сведения"), "{s}");

    // Compact mode at approximately 30×8.
    key(&mut app, KeyCode::Char('v'));
    assert_eq!(app.screen, Screen::Mini);
    let s = render(&mut app, 30, 8);
    assert!(s.contains("XX Player"), "{s}");
    let s = render(&mut app, 18, 3);
    assert!(s.lines().next().unwrap().contains("00:00"), "{s}");
    key(&mut app, KeyCode::Char('v'));
    assert_eq!(app.screen, Screen::Main);

    // EQ: reset, bypass, and clipping indicator are displayed.
    key(&mut app, KeyCode::Char('e'));
    assert_eq!(app.screen, Screen::Eq);
    key(&mut app, KeyCode::Up);
    key(&mut app, KeyCode::Up);
    assert_eq!(app.settings.eq.gains_db[app.eq_sel], 1.0);
    assert_eq!(app.shared.eq.gains()[app.eq_sel], 1.0);
    key(&mut app, KeyCode::Char('b'));
    assert!(!app.settings.eq.enabled);
    key(&mut app, KeyCode::Char('b'));
    key(&mut app, KeyCode::Char('.'));
    assert_eq!(app.settings.eq.preset, "flat");
    key(&mut app, KeyCode::Char('.'));
    assert_eq!(app.settings.eq.preset, "rock");
    assert_eq!(app.settings.eq.gains_db, crate::audio::eq::EQ_PRESETS[1].gains_db);
    key(&mut app, KeyCode::Char('r'));
    assert!(app.settings.eq.gains_db.iter().all(|g| *g == 0.0));
    let s = render(&mut app, 100, 32);
    assert!(
        s.contains("Эквалайзер") && s.contains("clip") && s.contains("16k"),
        "{s}"
    );
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.screen, Screen::Main);

    // Playlist: create, export, and import M3U8 with relative paths.
    let pl = app.lib.create_playlist("Тест плейлист").unwrap();
    let q = app.queue.clone();
    app.lib.append_to_playlist(pl, &q).unwrap();
    let m3u = dir.path().join("списки").join("тест.m3u8");
    app.open_prompt(crate::app::PromptKind::ExportM3u { id: pl }, &m3u.to_string_lossy());
    key(&mut app, KeyCode::Enter);
    let text = std::fs::read_to_string(&m3u).unwrap();
    assert!(text.contains("../Музыка с пробелами/"), "{text}");
    app.open_prompt(PromptKind::ImportM3u, &m3u.to_string_lossy());
    key(&mut app, KeyCode::Enter);
    wait_import(&mut app);
    let imported = app.playlists.iter().find(|p| p.name == "тест").unwrap();
    assert_eq!(app.lib.playlist_items(imported.id).unwrap(), q);

    // Session: save and restore while paused.
    app.current = Some(1);
    app.shutdown();
    let saved = Session::load(&app.paths.session_file());
    assert_eq!(saved.queue, q);
    assert_eq!(saved.current, Some(1));
    assert!(saved.shuffle);
    drop(app);

    let app2 = App::new(paths(dir.path()), false, false).unwrap();
    assert_eq!(app2.queue, q);
    assert_eq!(app2.current, Some(1));
    assert_eq!(app2.repeat, Repeat::All);
    assert_eq!(app2.screen, Screen::Main);
}

#[test]
fn local_search_enter_uses_latest_query_while_results_are_pending() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    let path = app.tracks.iter().find(|t| t.title == "Ля 440").unwrap().path.clone();

    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "sweep");
    keys::handle_key(&mut app, KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    type_text(&mut app, "ля 440");
    assert!(app.search.as_ref().unwrap().pending.is_some());
    key(&mut app, KeyCode::Enter);
    assert!(app.queue.is_empty());
    super::acceptance::wait_for(&mut app, "play latest search result", 4, |a| {
        a.status.path.as_ref() == Some(&path)
    });
    assert!(app.search.is_none());
    assert_eq!(app.queue, [path]);
}

#[test]
fn removing_root_removes_tracks() {
    let dir = tempfile::tempdir().unwrap();
    let music = dir.path().join("m");
    testgen::write_flac_sine(&music.join("a.flac"), 44_100, 16, 2, 0.5, 440.0, &[]).unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.add_root(&music);
    wait_scan(&mut app, 1);
    app.remove_root(0);
    assert!(app.tracks.is_empty());
    assert!(app.roots.is_empty());
    let _ = PathBuf::new();
}

#[test]
fn file_watcher_updates_index() {
    let dir = tempfile::tempdir().unwrap();
    let music = dir.path().join("watch me");
    testgen::write_flac_sine(&music.join("a.flac"), 44_100, 16, 2, 0.5, 440.0, &[]).unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.add_root(&music);
    wait_scan(&mut app, 1);
    std::thread::sleep(Duration::from_millis(300));
    testgen::write_flac_sine(&music.join("новый трек.flac"), 44_100, 16, 2, 0.5, 440.0, &[]).unwrap();
    // File changes trigger a deferred (approximately 2 s) incremental rescan.
    let t0 = Instant::now();
    while app.tracks.len() < 2 && t0.elapsed() < Duration::from_secs(15) {
        app.tick();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(app.tracks.len(), 2, "индекс не обновился после добавления файла");
}

// ------------------------------------------------------------------ stages 3–4

pub(super) fn ctrl(app: &mut App, c: char) {
    keys::handle_key(app, KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}

pub(super) fn library_app(dir: &std::path::Path) -> App {
    let music = dir.join("music");
    testgen::generate_demo_library(&music).unwrap();
    let mut app = App::new(paths(dir), false, false).unwrap();
    app.add_root(&music);
    wait_scan(&mut app, 8);
    app
}

#[test]
fn all_color_layout_combinations_render() {
    use crate::app::NarrowTab;
    use crate::config::{ColorScheme, LayoutStyle};
    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    app.set_language(crate::i18n::Lang::Ru);
    app.narrow_tab = NarrowTab::Info;
    // Play a track so the panels display data.
    let first = app.tracks[0].path.clone();
    app.queue = vec![first];
    app.play_index(0);
    for truecolor in [true, false] {
        app.truecolor = truecolor;
        for &c in ColorScheme::ALL {
            for &l in LayoutStyle::ALL {
                app.settings.appearance.color = c;
                app.settings.appearance.layout = l;
                for (w, h) in [(140, 40), (100, 30), (60, 20), (40, 12), (24, 6)] {
                    let s = render(&mut app, w, h);
                    assert!(!s.contains("⟨?⟩"), "{c:?} {l:?} {w}x{h}\n{s}");
                }
                let s = render(&mut app, 140, 40);
                match l {
                    LayoutStyle::Cassette => assert!(s.contains("XX-90 CASSETTE"), "{s}"),
                    LayoutStyle::Hifi => assert!(s.contains("XX-90") && s.contains("┏━┓"), "{s}"),
                    LayoutStyle::Minimal => assert!(!s.contains("Винил") && !s.contains("XX-90")),
                    LayoutStyle::QueueFocus => assert!(s.contains(app.t("queue")), "{s}"),
                    LayoutStyle::AlbumBrowser => assert!(s.contains(app.t("albums")), "{s}"),
                    LayoutStyle::WaveformDeck => assert!(s.contains(app.t("wave_next")), "{s}"),
                    _ => assert!(s.contains(app.t(l.label_key())), "{s}"),
                }
            }
        }
    }
}

#[test]
fn layout_cycle_and_lyrics_panel_in_the_library() {
    use super::acceptance::wait_for;
    use crate::config::{LayoutStyle, Settings};

    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    key(&mut app, KeyCode::Esc);
    let order = [
        LayoutStyle::Minimal,
        LayoutStyle::LyricsFocus,
        LayoutStyle::QueueFocus,
        LayoutStyle::AlbumBrowser,
        LayoutStyle::WaveformDeck,
        LayoutStyle::Cassette,
        LayoutStyle::Vinyl,
        LayoutStyle::Hifi,
    ];
    for layout in order {
        key(&mut app, KeyCode::Char('o'));
        assert_eq!(app.settings.appearance.layout, layout);
        let (saved, warning) = Settings::load(&paths(dir.path()).settings_file());
        assert!(warning.is_none());
        assert_eq!(saved.appearance.layout, layout);
    }

    app.settings.appearance.layout = LayoutStyle::LyricsFocus;
    let audio = dir.path().join("lyrics.wav");
    testgen::write_wav_sine(&audio, 44_100, 16, 2, 4.0, 440.0).unwrap();
    std::fs::write(
        audio.with_extension("lrc"),
        "[00:00.00] First line\n[00:03.00] Next line",
    )
    .unwrap();
    app.queue.push(audio);
    app.play_index(0);
    wait_for(&mut app, "lyrics in the main panel", 4, |app| {
        !app.lyrics.lines.is_empty()
    });
    assert_eq!(app.screen, Screen::Main);
    let frame = render(&mut app, 120, 26);
    assert!(frame.contains("First line") && frame.contains("Next line"), "{frame}");
}

#[test]
fn queue_layout_moves_tracks_without_losing_library_selection() {
    use crate::config::LayoutStyle;

    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    app.set_layout(LayoutStyle::QueueFocus);
    app.push_nav(Nav::AllTracks);
    app.move_sel(1);
    let selection = app.level().sel;
    let paths = ["queue-one.wav", "queue-two.wav", "queue-three.wav"].map(|name| dir.path().join(name));
    app.enqueue(paths.to_vec());

    let frame = render(&mut app, 120, 25);
    let from = position(&frame, "queue-one.wav");
    let to = position(&frame, "queue-three.wav");
    assert!(click(&mut app, from.0, from.1));
    pointer(&mut app, to.0, to.1, MouseEventKind::Drag(MouseButton::Left));
    pointer(&mut app, to.0, to.1, MouseEventKind::Up(MouseButton::Left));
    assert_eq!(app.queue, [paths[1].clone(), paths[2].clone(), paths[0].clone()]);

    render(&mut app, 120, 25);
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.level().nav, Nav::AllTracks);
    assert_eq!(app.level().sel, selection);
}

#[test]
fn album_layout_switches_to_the_clicked_album_tracklist() {
    use crate::config::LayoutStyle;

    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("alpha.flac");
    let b = dir.path().join("beta.flac");
    for (path, album, title) in [(&a, "Album Alpha", "Alpha Track"), (&b, "Album Beta", "Beta Track")] {
        testgen::write_flac_sine(path, 44_100, 16, 2, 1.0, 440.0, &[("ALBUM", album), ("TITLE", title)]).unwrap();
    }
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.add_root(dir.path());
    super::acceptance::wait_for(&mut app, "index", 5, |app| app.tracks.len() == 2);
    app.screen = Screen::Main;
    app.set_layout(LayoutStyle::AlbumBrowser);
    let frame = render(&mut app, 120, 26);
    let (x, y) = position(&frame, "Album Beta");
    assert!(click(&mut app, x, y));
    let frame = render(&mut app, 120, 26);
    assert!(frame.contains("Beta Track"), "{frame}");
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        app.queue,
        [app.tracks
            .iter()
            .find(|t| t.album == "Album Beta")
            .unwrap()
            .path
            .clone()]
    );
}

#[test]
fn waveform_layout_renders_the_track_and_seeks_from_the_graph() {
    use super::acceptance::wait_for;
    use crate::audio::PlayState;
    use crate::config::LayoutStyle;

    let dir = tempfile::tempdir().unwrap();
    let audio = dir.path().join("Waveform test.wav");
    let mut samples = vec![0.0; 8_000 * 4];
    samples[8_000 * 2..].fill(0.5);
    testgen::write_wav(&audio, 8_000, 16, 1, &samples).unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.screen = Screen::Main;
    app.set_layout(LayoutStyle::WaveformDeck);
    app.play_queue(vec![audio], 0);
    wait_for(&mut app, "playing", 4, |a| a.status.state == PlayState::Playing);
    app.toggle_pause();
    render(&mut app, 120, 28);
    wait_for(&mut app, "waveform", 4, |a| {
        a.status.state == PlayState::Paused && matches!(a.waveform.result, Some(Ok(_)))
    });
    let wave = app.waveform.result.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(wave.duration, 4.0);
    assert_eq!(wave.peaks[0], 0);
    assert_eq!(wave.peaks.last().copied(), Some(180));
    let frame = render(&mut app, 120, 28);
    assert!(frame.contains("┃"), "{frame}");
    assert!(click(&mut app, 89, 3));
    wait_for(&mut app, "clicked graph position", 4, |a| {
        (a.engine.position() - 3.0).abs() < 0.1
    });
    app.set_layout(LayoutStyle::Hifi);
    app.tick();
    assert!(app.waveform.result.is_none());
}

#[test]
fn cassette_metadata_cover_selection_resizing_and_mouse_seek() {
    use crate::audio::PlayState;
    use crate::config::{CassetteMotion, LayoutStyle};

    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("art.flac");
    let b = dir.path().join("no-art.flac");
    let samples = testgen::sine_samples(8_000, 2, 10.0, 440.0, 0.1);
    let png = testgen::cover_png(64, [236, 70, 29]);
    testgen::write_flac_with_picture(
        &a,
        8_000,
        16,
        2,
        &samples,
        &[
            ("ALBUM", "東京 Привет album"),
            ("TITLE", "A very long title with 日本語 and Cyrillic Привет"),
            ("ARTIST", "Test artist"),
        ],
        Some(&png),
    )
    .unwrap();
    testgen::write_flac_with_picture(
        &b,
        8_000,
        16,
        2,
        &samples,
        &[("ALBUM", "Second album"), ("TITLE", "Second track")],
        None,
    )
    .unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.add_root(dir.path());
    super::acceptance::wait_for(&mut app, "tracks", 4, |a| a.tracks.len() == 2);
    app.screen = Screen::Main;
    app.set_layout(LayoutStyle::Cassette);
    let a = app
        .tracks
        .iter()
        .find(|t| t.path.ends_with("art.flac"))
        .unwrap()
        .path
        .clone();
    let b = app
        .tracks
        .iter()
        .find(|t| t.path.ends_with("no-art.flac"))
        .unwrap()
        .path
        .clone();
    app.play_queue(vec![a, b], 0);
    super::acceptance::wait_for(&mut app, "embedded artwork", 5, |a| a.cassette_cover().is_some());
    app.toggle_pause();
    super::acceptance::wait_for(&mut app, "pause", 5, |a| a.status.state == PlayState::Paused);
    for &lang in crate::i18n::Lang::ALL {
        app.set_language(lang);
        for &motion in &[CassetteMotion::Off, CassetteMotion::Reduced, CassetteMotion::Full] {
            app.settings.appearance.cassette_motion = motion;
            for (w, h) in [(160, 50), (120, 40), (100, 30), (80, 24), (60, 20), (10, 3), (1, 1)] {
                app.narrow_tab = crate::app::NarrowTab::Info;
                let frame = render(&mut app, w, h);
                assert!(!frame.contains("⟨?⟩"));
                if w >= 100 {
                    assert!(
                        frame.contains("XX-90 CASSETTE") && frame.contains("東") && frame.contains("京"),
                        "{frame}"
                    );
                }
            }
        }
    }
    app.set_language(crate::i18n::Lang::En);
    app.settings.visual.reduce_motion = true;
    let frame = render(&mut app, 120, 40);
    let (_, count_y) = position(&frame, "COUNTER:");
    assert!(click(&mut app, 102, count_y - 1));
    super::acceptance::wait_for(&mut app, "cassette seek", 4, |a| a.engine.position() > 6.0);
    app.play_index(1);
    super::acceptance::wait_for(&mut app, "second track", 4, |a| {
        a.status.path.as_ref().is_some_and(|p| p.ends_with("no-art.flac"))
    });
    assert!(app.cassette_cover().is_none(), "must not show previous track's cover");
    app.set_layout(LayoutStyle::Hifi);
    render(&mut app, 120, 40);
    app.set_layout(LayoutStyle::Cassette);
    assert!(render(&mut app, 120, 40).contains("Second track"));
}

#[test]
fn palette_background_and_16_color_selection() {
    use ratatui::style::{Color, Modifier};
    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    app.truecolor = true;
    app.settings.appearance.color = crate::config::ColorScheme::Green;
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term.draw(|f| draw::draw(f, &mut app)).unwrap();
    let buf = term.backend().buffer().clone();
    assert_eq!(buf[(99, 29)].bg, Color::Rgb(0x0A, 0x16, 0x0D), "фон зелёной схемы");
    // 16 colors: selected item uses reverse video and bold.
    app.truecolor = false;
    for &c in crate::config::ColorScheme::ALL {
        app.settings.appearance.color = c;
        term.draw(|f| draw::draw(f, &mut app)).unwrap();
        let buf = term.backend().buffer().clone();
        let found = (0..30).any(|y| (0..100).any(|x| buf[(x, y)].modifier.contains(Modifier::REVERSED)));
        assert!(found, "выделение видно в 16 цветах для {c:?}");
        let rgb =
            (0..30).any(|y| (0..100).any(|x| matches!(buf[(x, y)].fg, Color::Rgb(..)) && buf[(x, y)].symbol() != "▀"));
        assert!(!rgb, "в 16-цветном режиме нет RGB-текста");
    }
}

#[test]
fn hi_fi_default_and_palette_cycle_in_both_directions() {
    use crate::config::{ColorScheme, LayoutStyle, Settings};
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.set_language(crate::i18n::Lang::Ru);
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.settings.appearance.layout, LayoutStyle::Hifi);
    assert_eq!(ColorScheme::ALL.len(), 11);
    for &color in ColorScheme::ALL {
        assert_eq!(app.settings.appearance.color, color);
        key(&mut app, KeyCode::Char('с')); // Russian keyboard layout
    }
    assert_eq!(app.settings.appearance.color, ColorScheme::Cyan);
    key(&mut app, KeyCode::Char('s'));
    app.settings_sel = keys::settings_items()
        .iter()
        .position(|i| *i == keys::SettingItem::Color)
        .unwrap();
    for &color in ColorScheme::ALL.iter().rev() {
        key(&mut app, KeyCode::Left);
        let (saved, warning) = Settings::load(&paths(dir.path()).settings_file());
        assert!(warning.is_none());
        assert_eq!(saved.appearance.color, color);
        assert_eq!(saved.appearance.layout, LayoutStyle::Hifi);
    }
    for _ in 0..3 {
        key(&mut app, KeyCode::Right);
    }
    assert!(render(&mut app, 120, 40).contains("Розовый"));
    app.set_language(crate::i18n::Lang::En);
    assert!(render(&mut app, 120, 40).contains("Pink"));
    app.settings.appearance.layout = LayoutStyle::Vinyl;
    app.reset_settings();
    assert_eq!(app.settings.appearance.layout, LayoutStyle::Hifi);
}

#[test]
fn appearance_switch_is_immediate_and_saved() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    let before = (app.settings.appearance.color, app.settings.appearance.layout);
    key(&mut app, KeyCode::Char('c'));
    key(&mut app, KeyCode::Char('o'));
    assert!(app.needs_clear, "смена оформления очищает графику");
    let after = (app.settings.appearance.color, app.settings.appearance.layout);
    assert_ne!(before.0, after.0);
    assert_ne!(before.1, after.1);
    let (saved, _) = crate::config::Settings::load(&paths(dir.path()).settings_file());
    assert_eq!((saved.appearance.color, saved.appearance.layout), after);
}

#[cfg(windows)]
#[test]
fn bit_perfect_needs_enter_and_preserves_user_settings() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('s'));
    let old = app.settings.clone();
    let items = keys::settings_items();
    let index = items.iter().position(|i| *i == keys::SettingItem::BitPerfect).unwrap();
    app.settings_sel = index;
    key(&mut app, KeyCode::Right);
    assert!(!app.settings.bit_perfect);
    key(&mut app, KeyCode::Enter);
    assert!(app.settings.bit_perfect);
    assert!(render(&mut app, 120, 40).contains("Exclusive"));
    app.change_volume(-20);
    for item in [keys::SettingItem::WasapiExclusive, keys::SettingItem::Mode] {
        app.settings_sel = items.iter().position(|i| *i == item).unwrap();
        key(&mut app, KeyCode::Enter);
    }
    let (saved, _) = crate::config::Settings::load(&paths(dir.path()).settings_file());
    assert!(saved.bit_perfect);
    app.settings_sel = index;
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.settings, old);
}

#[cfg(windows)]
#[test]
fn wasapi_setting_is_opt_in_persistent_and_independent_of_dsp() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('s'));
    let mode = app.settings.output_mode;
    assert!(!app.settings.wasapi_exclusive);
    app.settings_sel = keys::settings_items()
        .iter()
        .position(|i| *i == keys::SettingItem::WasapiExclusive)
        .unwrap();
    assert!(render(&mut app, 100, 30).contains("Shared"));
    key(&mut app, KeyCode::Right);
    assert!(render(&mut app, 100, 30).contains("Exclusive"));
    let (saved, _) = crate::config::Settings::load(&paths(dir.path()).settings_file());
    assert!(saved.wasapi_exclusive);
    assert_eq!(saved.output_mode, mode);
    app.reset_settings();
    assert!(!app.settings.wasapi_exclusive);
}

#[test]
fn selected_audio_outputs_restore_individual_profiles_after_restart() {
    use super::acceptance::wait_for;
    use crate::audio::{autoeq::PROFILES, output::DeviceEntry};
    use crate::config::Settings;

    let dir = tempfile::tempdir().unwrap();
    let app_paths = paths(dir.path());
    // The existing settings become the initial profile without a migration step.
    std::fs::create_dir_all(&app_paths.config_dir).unwrap();
    std::fs::write(
        app_paths.settings_file(),
        "volume = 0.35\ncrossfeed = 2\n[eq]\nenabled = false\n",
    )
    .unwrap();
    let devices = [
        DeviceEntry {
            id: "xx:null@48000".into(),
            name: "Headphones".into(),
        },
        DeviceEntry {
            id: "xx:null@96000".into(),
            name: "DAC".into(),
        },
    ];
    let mut app = App::new(app_paths.clone(), false, false).unwrap();
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('s'));
    app.devices = devices.to_vec();
    let items = keys::settings_items();
    let device_row = items.iter().position(|v| *v == keys::SettingItem::Device).unwrap();
    let crossfeed_row = items.iter().position(|v| *v == keys::SettingItem::Crossfeed).unwrap();

    app.save_user_preset("Desk");
    app.settings_sel = device_row;
    key(&mut app, KeyCode::Right);
    assert_eq!(app.settings.volume, 0.35);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.shared.volume.load(), 0.20);
    assert_eq!(app.shared.crossfeed.load(), 0.0);
    let (name, profile) = PROFILES[0];
    app.load_autoeq(name, profile).unwrap();
    app.set_volume(0.07);
    app.settings_sel = crossfeed_row;
    key(&mut app, KeyCode::Right);
    let headphones_eq = app.settings.eq.clone();
    let headphones_gains = app.shared.eq.gains();
    assert_eq!(app.shared.crossfeed.load(), 0.12);

    let track = dir.path().join("switch.wav");
    testgen::write_wav_sine(&track, 44_100, 16, 2, 6.0, 440.0).unwrap();
    app.queue.push(track);
    app.play_index(0);
    wait_for(&mut app, "headphone playback", 4, |a| a.engine.position() >= 0.2);
    let before = app.engine.position();
    app.settings_sel = device_row;
    key(&mut app, KeyCode::Right);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.settings.device.as_deref(), Some(devices[1].id.as_str()));
    wait_for(&mut app, "DAC playback", 4, |a| {
        a.status.output.as_ref().is_some_and(|o| o.sample_rate == 96_000) && a.engine.position() >= before + 0.05
    });
    assert!(!app.settings.eq.parametric);
    app.eq_adjust(5, 3.0);
    app.set_volume(0.42);
    app.shutdown();
    drop(app);

    let mut app = App::new(app_paths.clone(), false, false).unwrap();
    assert_eq!(app.shared.volume.load(), 0.42);
    assert_eq!(app.shared.eq.gains()[5], 3.0);
    // Device enumeration order can change between launches.
    app.devices = devices.into_iter().rev().collect();
    app.select_device(2);
    assert_eq!(app.shared.volume.load(), 0.07);
    assert_eq!(app.shared.crossfeed.load(), 0.12);
    assert_eq!(app.shared.eq.gains(), headphones_gains);
    assert_eq!(app.settings.eq, headphones_eq);
    app.select_device(0);
    assert_eq!(app.shared.volume.load(), 0.35);
    assert_eq!(app.shared.crossfeed.load(), 0.21);
    assert!(!app.settings.eq.enabled);
    assert_eq!(app.settings.eq.user_presets[0].name, "Desk");

    let (saved, warning) = Settings::load(&app_paths.settings_file());
    assert!(warning.is_none());
    assert_eq!(saved, app.settings);
}

#[test]
fn system_output_switch_restores_profiles_and_disconnect_saves_paused_position() {
    use super::acceptance::wait_for;
    use crate::audio::{PlayState, output::DeviceEntry};
    use std::sync::atomic::Ordering;

    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    let headphones = "xx:null@48000";
    let dac = "xx:null@96000";
    app.follow_system_output(Some(headphones.into()), true);
    app.set_volume(0.08);
    app.eq_adjust(5, 2.0);
    app.settings.crossfeed = 1;
    app.apply_audio_settings();
    app.follow_system_output(Some(dac.into()), true);
    app.set_volume(0.44);
    app.eq_adjust(5, -3.0);
    app.settings.crossfeed = 3;
    app.apply_audio_settings();

    let track = dir.path().join("audio.wav");
    testgen::write_wav_sine(&track, 44_100, 16, 2, 8.0, 440.0).unwrap();
    app.queue.push(track.clone());
    app.play_index(0);
    wait_for(&mut app, "playback over DAC", 4, |a| a.engine.position() >= 0.3);
    let before = app.engine.position();
    app.follow_system_output(Some(headphones.into()), true);
    wait_for(&mut app, "system switched while playing", 4, |a| {
        a.status.state == PlayState::Playing
            && a.status.output.as_ref().is_some_and(|o| o.sample_rate == 48_000)
            && a.engine.position() >= before + 0.04
    });
    assert!(app.settings.device.is_none());
    assert_eq!(app.shared.volume.load(), 0.08);
    assert_eq!(app.shared.eq.gains()[5], 2.0);
    assert_eq!(app.shared.crossfeed.load(), 0.12);

    // The old system endpoint disappears while the system selects a replacement.
    let before_loss = app.engine.position();
    app.follow_system_output(Some(dac.into()), false);
    wait_for(&mut app, "system output loss", 4, |a| {
        a.status.state == PlayState::Paused
            && a.current_message() == Some(a.t("output_disconnected"))
            && Session::load(&a.paths.session_file()).position_secs >= before_loss
    });
    let saved = Session::load(&app.paths.session_file());
    assert_eq!(saved.queue, [track]);
    assert_eq!(saved.current, Some(0));
    assert!(saved.position_secs >= before_loss);
    assert!((app.engine.position() - saved.position_secs).abs() < 0.04);
    assert_eq!(app.shared.volume.load(), 0.44);
    assert_eq!(app.shared.eq.gains()[5], -3.0);
    assert_eq!(app.shared.crossfeed.load(), 0.32);

    // Selecting the same endpoint explicitly reuses its profile, and loss still pauses it.
    app.devices = vec![DeviceEntry {
        id: dac.into(),
        name: "USB DAC".into(),
    }];
    app.select_device(1);
    assert_eq!(app.shared.volume.load(), 0.44);
    app.toggle_pause();
    wait_for(&mut app, "resumed DAC", 4, |a| {
        a.status.state == PlayState::Playing && a.engine.position() >= saved.position_secs + 0.08
    });
    app.shared.device_error.store(true, Ordering::Release);
    wait_for(&mut app, "explicit DAC disconnected", 4, |a| {
        a.status.state == PlayState::Paused
            && a.status.output.is_none()
            && Session::load(&a.paths.session_file()).position_secs >= saved.position_secs + 0.08
    });
    let disconnected = Session::load(&app.paths.session_file());
    assert!(disconnected.position_secs >= saved.position_secs + 0.08);
    assert_eq!(app.engine.position(), disconnected.position_secs);

    key(&mut app, KeyCode::Esc);
    let frame = render(&mut app, 108, 25);
    let (x, y) = position(&frame, "Output:");
    assert!(click(&mut app, x, y));
    app.devices = vec![DeviceEntry {
        id: headphones.into(),
        name: "Headphones".into(),
    }];
    let frame = render(&mut app, 108, 25);
    let (x, y) = position(&frame, "Headphones");
    assert!(click(&mut app, x, y));
    wait_for(&mut app, "headphone output prepared", 4, |a| {
        a.status.state == PlayState::Paused && a.status.output.as_ref().is_some_and(|o| o.sample_rate == 48_000)
    });
    assert!((app.engine.position() - disconnected.position_secs).abs() < 0.04);
    assert_eq!(app.shared.volume.load(), 0.08);
    assert_eq!(app.shared.eq.gains()[5], 2.0);
    assert_eq!(app.shared.crossfeed.load(), 0.12);
    key(&mut app, KeyCode::Char(' '));
    wait_for(&mut app, "headphones resumed from saved position", 4, |a| {
        a.status.state == PlayState::Playing && a.engine.position() >= disconnected.position_secs + 0.08
    });
}

#[test]
fn settings_sections_and_hotkey_editing() {
    use crate::ui::hotkeys::Action;
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.set_language(crate::i18n::Lang::Ru);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('s'));
    let s = render(&mut app, 100, 200);
    for sec in [
        "Медиатека",
        "Звук",
        "Внешний вид",
        "Визуализатор",
        "Обложки",
        "Онлайн-поиск",
        "Управление",
    ] {
        assert!(s.contains(&format!("── {sec}")), "{sec}\n{s}");
    }
    // Narrow screen: settings render without panicking.
    for (w, h) in [(30, 8), (50, 12)] {
        render(&mut app, w, h);
    }
    let items = keys::settings_items();
    let idx = items
        .iter()
        .position(|i| *i == keys::SettingItem::Hotkey(Action::Next))
        .unwrap();
    app.settings_sel = idx;
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.hotkey_capture, Some(Action::Next));
    // Conflict with Previous Track: reject the binding and remain in capture mode.
    key(&mut app, KeyCode::Char('p'));
    assert_eq!(app.keymap.spec(Action::Next).format(), "n");
    assert_eq!(app.hotkey_capture, Some(Action::Next));
    assert!(app.current_message().unwrap().contains("Конфликт"));
    // Unassigned key combination.
    keys::handle_key(&mut app, KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
    assert_eq!(app.hotkey_capture, None);
    assert_eq!(app.keymap.spec(Action::Next).format(), "ctrl+j");
    let (saved, _) = crate::config::Settings::load(&paths(dir.path()).settings_file());
    assert_eq!(saved.hotkeys.get("next").map(String::as_str), Some("ctrl+j"));
    // Resetting all settings requires confirmation.
    app.settings_sel = items.iter().position(|i| *i == keys::SettingItem::ResetAll).unwrap();
    app.settings.visual.fps = 55;
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.settings.visual.fps, 55);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.settings.visual.fps, crate::config::Settings::default().visual.fps);
    assert_eq!(app.keymap.spec(Action::Next).format(), "n");
}

#[test]
fn flac_panel_offline_flow() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    app.set_language(crate::i18n::Lang::Ru);
    assert!(!app.settings.network.enabled);
    // More → Find FLAC ↗.
    key(&mut app, KeyCode::Char('m'));
    assert!(app.more_menu.is_some());
    key(&mut app, KeyCode::Enter);
    assert!(app.flac.is_some());
    // Letters are treated as input, not hotkeys; results appear only after the debounce delay.
    type_text(&mut app, "Ля 440");
    app.tick();
    assert!(app.flac.as_ref().unwrap().due.is_some(), "подсказки ждут 350 мс");
    std::thread::sleep(Duration::from_millis(400));
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(3) {
        app.tick();
        let p = app.flac.as_ref().unwrap();
        if p.due.is_none() && p.pending.is_empty() && !p.shown.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let s = render(&mut app, 120, 30);
    assert!(s.contains("офлайн"), "{s}");
    assert!(
        s.contains("Qobuz") && s.contains("Bandcamp"),
        "переходы в магазины без сети:\n{s}"
    );
    // Tracks tab: local track.
    key(&mut app, KeyCode::Tab);
    std::thread::sleep(Duration::from_millis(100));
    app.tick();
    let s = render(&mut app, 120, 30);
    assert!(s.contains("Ля 440") && s.contains("в медиатеке"), "{s}");
    // Enter without selection searches and highlights the best match.
    key(&mut app, KeyCode::Enter);
    std::thread::sleep(Duration::from_millis(100));
    app.tick();
    assert_eq!(app.flac.as_ref().unwrap().sel, Some(0));
    // Confirmed FLAC only filter hides an unverified local file.
    ctrl(&mut app, 'f');
    assert!(app.flac.as_ref().unwrap().shown.is_empty());
    ctrl(&mut app, 'f');
    // Shift+F also opens the panel; Esc closes it.
    key(&mut app, KeyCode::Esc);
    assert!(app.flac.is_none());
    keys::handle_key(&mut app, KeyEvent::new(KeyCode::Char('F'), KeyModifiers::SHIFT));
    assert!(app.flac.is_some());
    // Narrow screen.
    render(&mut app, 40, 12);
}

fn wait_import(app: &mut App) {
    let start = Instant::now();
    while app.import_progress.is_some() {
        assert!(start.elapsed() < Duration::from_secs(15), "импорт завис");
        app.tick();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn import_single_cue_copies_companions_and_playlist_roundtrips() {
    use crate::library::m3u;
    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    let dl = dir.path().join("cue import");
    let flac = dl.join("One.flac");
    testgen::write_flac_sine(&flac, 48000, 16, 2, 2.0, 440.0, &[]).unwrap();
    let cue = dl.join("Index.cue");
    std::fs::write(&cue,"FILE \"One.flac\" WAVE\n TRACK 01 AUDIO\n TITLE \"Part 1\"\n INDEX 01 00:00:00\n TRACK 02 AUDIO\n TITLE \"Part 2\"\n INDEX 01 00:01:00\n").unwrap();
    std::fs::write(dl.join("One.02.lrc"), "[00:00.00] текст").unwrap();
    std::fs::write(dl.join("Other.lrc"), "unrelated").unwrap();
    app.open_prompt(PromptKind::ImportFile, &cue.to_string_lossy());
    key(&mut app, KeyCode::Enter);
    wait_import(&mut app);
    let dest = app.import_dir().unwrap();
    assert!(dest.join("Index.cue").is_file());
    assert!(!dest.join("Other.lrc").exists());
    let second = &app.tracks.iter().find(|t| t.title == "Part 2").unwrap().path;
    assert_eq!(crate::library::lyrics::Lyrics::load(second, 2).lines[0].1, "текст");
    let playlist = dest.join("sample.m3u8");
    m3u::export(
        &playlist,
        &[m3u::ExportItem {
            path: second,
            duration: 1.0,
            label: "Part 2".into(),
        }],
    )
    .unwrap();
    assert_eq!(m3u::import(&playlist).unwrap().0, vec![second.clone()]);
}

#[test]
fn import_verifies_and_rescans() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    app.set_language(crate::i18n::Lang::Ru);
    let dl = dir.path().join("Downloads");
    std::fs::create_dir_all(&dl).unwrap();
    let f = dl.join("Новый [24-192].flac");
    testgen::write_flac_sine(
        &f,
        44_100,
        16,
        2,
        0.5,
        330.0,
        &[("TITLE", "Импорт"), ("ARTIST", "Тест")],
    )
    .unwrap();
    let before = std::fs::read(&f).unwrap();
    app.open_prompt(PromptKind::ImportFile, &dl.to_string_lossy());
    key(&mut app, KeyCode::Enter);
    assert!(app.import_progress.is_some());
    key(&mut app, KeyCode::Char('v'));
    assert_eq!(app.screen, Screen::Mini);
    key(&mut app, KeyCode::Char('v'));
    wait_import(&mut app);
    let dst = app.import_dir().unwrap().join(f.file_name().unwrap());
    assert!(dst.exists());
    assert_eq!(std::fs::read(&f).unwrap(), before, "исходник не изменяется");
    let r = app.verified.get(&dst).unwrap();
    assert!(!r.hires(), "имя файла не делает его Hi-Res");
    wait_scan(&mut app, 9);
    assert!(app.tracks.iter().any(|t| t.title == "Импорт"));
    // Importing the same folder again adds nothing.
    app.open_prompt(PromptKind::ImportFile, &dl.to_string_lossy());
    key(&mut app, KeyCode::Enter);
    wait_import(&mut app);
    assert!(app.current_message().unwrap().contains("Новых файлов нет"));
}

#[test]
fn import_skips_bad_files_and_keeps_original_destination() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.set_language(crate::i18n::Lang::Ru);
    let dl = dir.path().join("Downloads");
    let dest = dir.path().join("Music");
    std::fs::create_dir(&dl).unwrap();
    let song = dl.join("music.flac");
    testgen::write_flac_sine(&song, 44_100, 16, 2, 0.3, 440.0, &[]).unwrap();
    std::fs::write(dl.join("bad.flac"), b"bad").unwrap();
    app.settings.library.import_dir = Some(dest.clone());
    app.open_prompt(PromptKind::ImportFile, &dl.to_string_lossy());
    app.submit_prompt();
    app.settings.library.import_dir = Some(dir.path().join("other"));
    wait_import(&mut app);
    assert_eq!(app.scan_jobs, 0);
    assert_eq!(app.current_message(), Some("Импортировано: 1 · Ошибок: 1"));
    assert_eq!(app.verified.len(), 1);
    assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 1);
    assert!(app.log.iter().any(|m| m.contains("bad.flac")));
    wait_scan(&mut app, 1);
    assert!(app.verified.contains_key(&app.tracks[0].path));
    app.settings.library.import_dir = Some(dest.clone());
    std::fs::write(&song, b"changed").unwrap();
    app.open_prompt(PromptKind::ImportFile, &song.to_string_lossy());
    app.submit_prompt();
    wait_import(&mut app);
    assert!(app.current_message().unwrap().contains("Новых файлов нет"));
    assert_ne!(std::fs::read(dest.join("music.flac")).unwrap(), b"changed");
}

#[test]
fn idle_frames_sleep_until_content_changes() {
    use super::{animating, poll_interval};
    use crate::audio::PlayState;
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.screen = Screen::Main;
    assert!(!app.tick());
    assert!(!animating(&app));
    assert_eq!(poll_interval(&app, false, false), Duration::from_millis(250));
    app.notify("проверка");
    app.messages.back_mut().unwrap().0 -= Duration::from_secs(8);
    assert!(app.tick());
    assert!(!app.tick());
    assert_eq!(app.settings.visual.fps, 0);
    app.status.state = PlayState::Playing;
    assert_eq!(app.effective_fps(), 60);
    assert_eq!(poll_interval(&app, true, true), Duration::from_secs_f64(1.0 / 30.0));
    app.settings.visual.reduce_motion = true;
    assert_eq!(app.effective_fps(), 30);
    app.settings.visual.reduce_motion = false;
    app.settings.visual.fps = 25;
    app.status.state = PlayState::Playing;
    assert!(animating(&app));
    assert_eq!(poll_interval(&app, true, false), Duration::from_millis(40));
    app.status.state = PlayState::Paused;
    assert!(!animating(&app));
    app.screen = Screen::Demo;
    assert!(animating(&app));
}
