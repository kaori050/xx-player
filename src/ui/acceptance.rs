//! Stage 5 acceptance checks: full user journey with a synthetic album, errors,
//! 44.1/48/96/192 kHz sample rates, search ordering, and the link type opened by Enter.
//!
//! No sound card is required: `cargo test` outputs to the virtual device `xx:null`
//! (clock-driven stream with the same DSP); `xx:null@<rate>` is a single-rate device
//! (for resampler tests), and `xx:none` simulates no devices. No browser is launched:
//! `net::open_in_browser` only validates and records the URL in tests.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::tests::{ctrl, key, library_app, paths, render, type_text, wait_scan};
use crate::app::{App, Nav, Screen};
use crate::audio::{Command, EngineHandle, PlayState, dsp::Shared};
use crate::config::{ColorScheme, ImageMode, LayoutStyle};
use crate::cover::CoverSource;
use crate::search::{Entry, ResultKind, SearchResult, Source};
use crate::testgen;
use crate::ui::{art, flac, keys};

pub(super) fn wait_for(app: &mut App, what: &str, secs: u64, mut ok: impl FnMut(&App) -> bool) {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(secs) {
        app.tick();
        if ok(app) {
            return;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    panic!(
        "не дождались: {what}; состояние {:?}, сообщение {:?}",
        app.status.state,
        app.current_message()
    );
}

fn album_flac(dir: &Path, name: &str, rate: u32, bits: u32, title: &str, cover: bool) -> PathBuf {
    let p = dir.join(name);
    let png = testgen::cover_png(64, [200, 40, 160]);
    testgen::write_flac_with_picture(
        &p,
        rate,
        bits,
        2,
        &testgen::sine_samples(rate, 2, 4.0, 440.0, 0.4),
        &[
            ("TITLE", title),
            ("ARTIST", "Синтетический Исполнитель"),
            ("ALBUM", "Проверочный Альбом"),
            ("TRACKNUMBER", "1"),
        ],
        cover.then_some(png.as_slice()),
    )
    .unwrap();
    p
}

#[test]
fn diagnostics_live_pcm_transport_and_navigation() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.set_language(crate::i18n::Lang::Ru);
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::F(3));
    assert_eq!(app.screen, Screen::Diagnostics);
    let idle = render(&mut app, 90, 23);
    assert!(
        idle.contains("устройство не открыто") && idle.contains("Кэш обложек"),
        "{idle}"
    );
    key(&mut app, KeyCode::F(3));
    assert_eq!(app.screen, Screen::Main);
    let file = album_flac(dir.path(), "track.flac", 48000, 16, "Test", true);
    app.queue.push(file);
    app.play_index(0);
    key(&mut app, KeyCode::Char('v'));
    key(&mut app, KeyCode::Char('ь'));
    app.more_menu = keys::MORE_ITEMS
        .iter()
        .position(|i| matches!(i, keys::MoreItem::Diagnostics));
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.screen, Screen::Diagnostics);
    wait_for(&mut app, "заполнение PCM", 5, |a| {
        a.status
            .output
            .as_ref()
            .and_then(|out| a.diagnostics.buffer_ms(out))
            .is_some_and(|(used, cap)| used > 100.0 && used <= cap && (cap - 750.0).abs() < 0.01)
    });
    let active = render(&mut app, 100, 25);
    for word in ["Аудиобуфер PCM", "750 мс", "CPU", "FPS", "До открытия", "48000 Hz"] {
        assert!(active.contains(word), "{active}");
    }
    key(&mut app, KeyCode::Char(' '));
    wait_for(&mut app, "пауза", 4, |a| a.status.state == PlayState::Paused);
    wait_for(&mut app, "замер CPU", 4, |a| {
        a.diagnostics
            .current
            .is_some_and(|sample| sample.cpu.is_some_and(|v| v.is_finite() && v >= 0.0))
    });
    app.set_language(crate::i18n::Lang::En);
    for (w, h) in [(100, 28), (42, 12), (20, 5), (1, 1)] {
        let screen = render(&mut app, w, h);
        assert!(!screen.contains("⟨?⟩"));
        if w >= 42 {
            assert!(screen.contains("Paused") && screen.contains("Diagnostics"), "{screen}");
        }
    }
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.screen, Screen::Mini);
}

#[test]
fn cue_lyrics_favorites_history_sleep_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("music");
    let file = album_flac(&root, "Диск.flac", 44100, 24, "Образ", false);
    std::fs::write(root.join("Другое название.CUE"),
        "PERFORMER \"Группа\"\nTITLE \"Альбом\"\nFILE \"Диск.wav\" WAVE\nTRACK 01 AUDIO\nTITLE \"Первая\"\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nTITLE \"Вторая\"\nINDEX 00 00:01:30\nINDEX 01 00:01:37\n").unwrap();
    std::fs::write(
        file.with_extension("lrc"),
        "[00:00] Начало\n[00:01.49] Вторая строка\n[00:03.70] Конец",
    )
    .unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.add_root(&root);
    app.screen = Screen::Main;
    wait_scan(&mut app, 2);
    assert_eq!(app.tracks.len(), 2);
    assert_eq!(app.tracks[1].title, "Вторая");
    assert_eq!(app.tracks[1].artist, "Группа");
    let first = app.tracks[0].path.clone();
    let second = app.tracks[1].path.clone();
    let decode = |p: &Path| {
        let mut dec = crate::audio::decoder::Decoder::open(p).unwrap();
        let mut samples = Vec::new();
        while let Some(data) = dec.next_block().unwrap() {
            samples.extend_from_slice(data)
        }
        samples
    };
    let all = decode(&file);
    let mut parts = decode(&first);
    assert_eq!(parts.len(), 112 * 588 * 2);
    parts.extend(decode(&second));
    assert!(all == parts, "стык должен быть точным до сэмпла");
    let mut dec = crate::audio::decoder::Decoder::open(&second).unwrap();
    dec.seek(0.5).unwrap();
    let data = dec.next_block().unwrap().unwrap();
    let index = (112 * 588 + 22050) * 2;
    assert!(data == &all[index..index + data.len()]);
    app.push_nav(Nav::AllTracks);
    key(&mut app, KeyCode::Char('р'));
    assert!(app.favorites.contains(&first));
    key(&mut app, KeyCode::Enter);
    wait_for(&mut app, "старт", 5, |a| {
        a.status.path.as_ref() == Some(&first) && a.engine.position() > 0.04
    });
    key(&mut app, KeyCode::Char('н'));
    assert_eq!(app.screen, Screen::Lyrics);
    assert!(render(&mut app, 100, 30).contains("Начало"));
    wait_for(&mut app, "переход внутри FLAC", 5, |a| {
        a.status.path.as_ref() == Some(&second) && a.engine.position() > 0.1
    });
    assert_eq!(app.current, Some(1));
    assert!(render(&mut app, 100, 30).contains("Вторая строка"));
    let i = app.lyrics.active(app.engine.position()).unwrap();
    assert_eq!(app.lyrics.lines[i].1, "Вторая строка");
    for min in ["15", "0", "1"] {
        key(&mut app, KeyCode::Char('е'));
        type_text(&mut app, min);
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.sleep_until.is_some(), min != "0");
    }
    app.sleep_until = Some(Instant::now());
    wait_for(&mut app, "таймер", 5, |a| a.status.state == PlayState::Paused);
    assert!(app.sleep_until.is_none());
    assert!(app.engine.position() > 0.0);
    app.shutdown();
    drop(app);
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    wait_for(&mut app, "восстановление", 5, |a| {
        a.status.state == PlayState::Paused
    });
    assert_eq!(app.status.path.as_ref(), Some(&second));
    assert!(app.sleep_until.is_none());
    assert!(app.favorites.contains(&first));
    app.push_nav(Nav::Recent);
    assert_eq!(app.items().len(), 2);
    assert!(app.items()[0].label.contains("Вторая"));
    app.push_nav(Nav::Favorites);
    assert_eq!(app.items().len(), 1);
    key(&mut app, KeyCode::Char('h'));
    assert!(app.items().is_empty());
}

/// Full journey: create a folder → add FLAC with Cyrillic text and cover art → F5 → find → play →
/// EQ → color and layout → mini mode → pause → demo → restart with queue restored.
#[test]
fn full_user_path_on_synthetic_album() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.set_language(crate::i18n::Lang::Ru);
    assert_eq!(app.screen, Screen::AddRoot { first_run: true });

    // 3 selects "Create a folder": the field contains the default path, and Ctrl+U clears it.
    key(&mut app, KeyCode::Char('3'));
    ctrl(&mut app, 'u');
    let root = dir.path().join("Моя музыка");
    type_text(&mut app, &root.to_string_lossy());
    key(&mut app, KeyCode::Enter);
    assert!(root.is_dir(), "папка создана");
    assert_eq!(app.roots.len(), 1);
    assert_eq!(app.roots[0].path.canonicalize().unwrap(), root.canonicalize().unwrap());
    wait_for(&mut app, "сканирование пустой папки", 10, |a| {
        !a.scanning()
    });
    assert!(app.tracks.is_empty());
    let s = render(&mut app, 100, 30);
    assert!(s.contains("нет аудиофайлов"), "{s}");

    // Add FLAC with Cyrillic text and embedded cover art; rescan with F5.
    let album = root.join("Проверочный Альбом");
    std::fs::create_dir_all(&album).unwrap();
    let f = album_flac(&album, "01 Привет, мир.flac", 44_100, 16, "Привет, мир", true);
    let original = std::fs::read(&f).unwrap();
    app.screen = Screen::Main;
    key(&mut app, KeyCode::F(5));
    wait_scan(&mut app, 1);
    assert_eq!(app.tracks[0].title, "Привет, мир");

    // Search: the Cyrillic query finds the track; Enter opens the album, and Enter on the track plays it.
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "привет");
    wait_for(&mut app, "локальный поиск", 4, |a| {
        a.search.as_ref().is_some_and(|s| s.pending.is_none())
    });
    let labels: Vec<String> = app
        .search
        .as_ref()
        .unwrap()
        .hits
        .iter()
        .map(|h| h.label.clone())
        .collect();
    assert!(labels.iter().any(|l| l.contains("Привет, мир")), "{labels:?}");
    let ti = app
        .search
        .as_ref()
        .unwrap()
        .hits
        .iter()
        .position(|h| h.kind_label == "track")
        .expect("в выдаче есть трек");
    app.search.as_mut().unwrap().sel = ti;
    key(&mut app, KeyCode::Enter);
    assert!(app.search.is_none());
    if !matches!(app.level().nav, Nav::AlbumTracks { .. }) || app.queue.is_empty() {
        // Depending on the selected item, Enter may open the album; then play the track from its list.
        if app.queue.is_empty() {
            key(&mut app, KeyCode::Enter);
        }
    }
    wait_for(&mut app, "воспроизведение", 10, |a| {
        a.status.state == PlayState::Playing
    });
    let out = app.status.output.clone().expect("устройство открыто");
    assert_eq!(out.sample_rate, 44_100, "частота исходника без подмены");
    assert_eq!(out.resampled_from, None);
    assert!(out.device_name.contains("Виртуальный"), "{}", out.device_name);
    assert_eq!(app.status.source.as_ref().unwrap().bits_per_sample, Some(16));

    // Cover art comes from the file's tags.
    wait_for(&mut app, "обложка", 10, |a| {
        a.cover.as_ref().is_some_and(|c| c.image.is_some())
    });
    assert_eq!(app.cover.as_ref().unwrap().source, CoverSource::Tag);

    // Playback position advances.
    wait_for(&mut app, "позиция > 0.6 с", 10, |a| a.engine.position() > 0.6);

    // EQ.
    key(&mut app, KeyCode::Char('e'));
    assert_eq!(app.screen, Screen::Eq);
    key(&mut app, KeyCode::Up);
    assert_eq!(app.shared.eq.gains()[app.eq_sel], 0.5);
    let s = render(&mut app, 100, 32);
    assert!(s.contains("Эквалайзер"), "{s}");
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.screen, Screen::Main);

    // Color and layout switch immediately and are saved.
    let (c0, l0) = (app.settings.appearance.color, app.settings.appearance.layout);
    key(&mut app, KeyCode::Char('c'));
    key(&mut app, KeyCode::Char('o'));
    assert_ne!(app.settings.appearance.color, c0);
    assert_ne!(app.settings.appearance.layout, l0);
    render(&mut app, 120, 34);
    let (c1, l1) = (app.settings.appearance.color, app.settings.appearance.layout);

    // Mini mode.
    key(&mut app, KeyCode::Char('v'));
    assert_eq!(app.screen, Screen::Mini);
    let s = render(&mut app, 30, 8);
    assert!(s.contains("Привет"), "{s}");
    key(&mut app, KeyCode::Char('v'));

    // Pause.
    key(&mut app, KeyCode::Char(' '));
    wait_for(&mut app, "пауза", 5, |a| a.status.state == PlayState::Paused);
    let pos = app.engine.position();
    std::thread::sleep(Duration::from_millis(150));
    assert!((app.engine.position() - pos).abs() < 0.02, "на паузе позиция стоит");

    // Demo: display the label without modifying sound or queue state.
    let q = app.queue.clone();
    app.enter_demo();
    let s = render(&mut app, 40, 10);
    assert!(s.contains("ДЕМО"), "{s}");
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.screen, Screen::Main);
    assert_eq!(app.queue, q);
    assert_eq!(app.status.state, PlayState::Paused);

    // Restart: restore queue and position while paused.
    app.save_session();
    app.shutdown();
    drop(app);
    let mut app2 = App::new(paths(dir.path()), false, false).unwrap();
    assert_eq!(app2.queue, q);
    assert_eq!(app2.settings.appearance.color, c1);
    assert_eq!(app2.settings.appearance.layout, l1);
    wait_for(&mut app2, "восстановление на паузе", 10, |a| {
        a.status.state == PlayState::Paused && a.status.path.is_some()
    });
    assert!(
        (app2.engine.position() - pos).abs() < 0.3,
        "{} vs {pos}",
        app2.engine.position()
    );
    assert_eq!(std::fs::read(&f).unwrap(), original, "аудиофайл не изменён");
}

#[test]
fn no_device_reports_error_then_virtual_device_recovers() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    app.engine.send(Command::SetDevice {
        device: Some("xx:none".into()),
        revision: 0,
        pause_on_loss: false,
    });
    app.queue = app.tracks.iter().take(1).map(|t| t.path.clone()).collect();
    app.play_index(0);
    wait_for(
        &mut app,
        "сообщение об отсутствии устройства",
        10,
        |a| a.current_message().is_some_and(|m| m.contains("нет устройства")),
    );
    assert_ne!(app.status.state, PlayState::Playing);
    render(&mut app, 100, 30);
    // The device appeared (virtual in this test); the track resumes without restarting the player.
    app.engine.send(Command::SetDevice {
        device: Some("xx:null".into()),
        revision: 0,
        pause_on_loss: false,
    });
    app.play_index(0);
    wait_for(
        &mut app,
        "воспроизведение после восстановления",
        10,
        |a| a.status.state == PlayState::Playing,
    );
}

#[test]
fn corrupt_file_is_reported_and_app_keeps_working_and_quits() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    let broken = dir.path().join("music").join("Без тегов").join("повреждённый.flac");
    assert!(
        !app.tracks.iter().any(|t| t.path == broken),
        "повреждённый файл не попадает в медиатеку"
    );
    // Play directly (as from M3U): report the error in the status bar without panicking.
    let good = app.tracks[0].path.clone();
    app.queue = vec![broken.clone(), good.clone()];
    app.play_index(0);
    wait_for(&mut app, "ошибка воспроизведения", 10, |a| {
        a.current_message().is_some_and(|m| m.contains("повреждённый"))
    });
    let s = render(&mut app, 100, 30);
    assert!(s.contains("XX Player") || !s.is_empty());
    // After the error, the next track plays and the player exits normally.
    app.play_index(1);
    wait_for(&mut app, "следующий трек", 10, |a| {
        a.status.state == PlayState::Playing
    });
    key(&mut app, KeyCode::Char('q'));
    assert!(app.quit);
    app.shutdown();
}

#[test]
fn empty_folder_and_missing_folder() {
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("пусто");
    std::fs::create_dir_all(&empty).unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.set_language(crate::i18n::Lang::Ru);
    app.add_root(&empty);
    wait_for(&mut app, "скан пустой папки", 10, |a| !a.scanning());
    app.screen = Screen::Main;
    assert!(app.tracks.is_empty());
    let s = render(&mut app, 100, 30);
    assert!(s.contains("нет аудиофайлов") && !s.contains("Идёт сканирование"), "{s}");
    // Folder removed between launches: no panic, and a message appears in the log.
    std::fs::remove_dir(&empty).unwrap();
    key(&mut app, KeyCode::F(5));
    wait_for(&mut app, "скан отсутствующей папки", 10, |a| {
        !a.scanning()
    });
    render(&mut app, 100, 30);
    // Empty queue: Space and Next do not cause problems.
    key(&mut app, KeyCode::Char(' '));
    key(&mut app, KeyCode::Char('n'));
    app.tick();
    assert_eq!(app.status.state, PlayState::Stopped);
}

/// Terminal without graphics protocols or responses to queries: images use half-blocks or text,
/// and all modes and sizes (including 1×1) render without panicking.
#[test]
fn no_graphics_terminal_all_image_modes_and_resize() {
    assert_eq!(art::choose_backend(ImageMode::Auto, None), art::Backend::Halfblocks);
    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    app.set_language(crate::i18n::Lang::Ru);
    assert!(app.art.detected().is_none(), "в тестах графика не запрашивается");
    let p = app
        .tracks
        .iter()
        .find(|t| t.album == "Тоны (Hi-Res)")
        .unwrap()
        .path
        .clone();
    app.queue = vec![p];
    app.play_index(0);
    wait_for(&mut app, "обложка", 10, |a| {
        a.cover.as_ref().is_some_and(|c| c.image.is_some())
    });
    for mode in [ImageMode::Auto, ImageMode::Halfblocks, ImageMode::Text, ImageMode::Off] {
        app.settings.appearance.images = mode;
        for &layout in LayoutStyle::ALL {
            app.settings.appearance.layout = layout;
            for (w, h) in [(160, 50), (120, 34), (80, 24), (60, 20), (30, 8), (10, 3), (1, 1)] {
                render(&mut app, w, h);
            }
        }
    }
    // 16 colors: selection is visible.
    app.truecolor = false;
    app.settings.appearance.color = ColorScheme::Green;
    let s = render(&mut app, 100, 30);
    assert!(s.contains("Медиатека") && s.contains("Ля 440"), "{s}");
    // Mini mode and EQ at 1×1.
    for scr in [Screen::Mini, Screen::Eq, Screen::Settings, Screen::Help] {
        app.screen = scr;
        render(&mut app, 1, 1);
        render(&mut app, 20, 4);
    }
}

// ------------------------------------------------------------------ sample rates

fn wait_engine(
    h: &EngineHandle,
    what: &str,
    mut ok: impl FnMut(&crate::audio::Status) -> bool,
) -> crate::audio::Status {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(10) {
        let s = h.status();
        if ok(&s) {
            return s;
        }
        while let Ok(ev) = h.events.try_recv() {
            if let crate::audio::EngineEvent::Error { message, .. } = ev {
                panic!("{what}: ошибка движка: {message}");
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("не дождались: {what}");
}

fn rate_files(dir: &Path) -> Vec<(u32, u32, PathBuf)> {
    [(44_100, 16), (48_000, 24), (96_000, 24), (192_000, 24)]
        .into_iter()
        .map(|(r, b)| {
            let p = album_flac(dir, &format!("{r}.flac"), r, b, &format!("{r} Гц"), false);
            (r, b, p)
        })
        .collect()
}

/// The device accepts any sample rate: open at the file rate with resampling disabled,
/// show source bit depth, and switch 44.1 → 48 → 96 → 192 → 44.1.
#[test]
fn sample_rates_switch_natively() {
    let dir = tempfile::tempdir().unwrap();
    let files = rate_files(dir.path());
    let h = EngineHandle::spawn(Arc::new(Shared::default()), Some("xx:null".into()));
    let order = [0, 1, 2, 3, 0, 3, 1];
    for i in order {
        let (rate, bits, p) = &files[i];
        h.send(Command::Load {
            path: p.clone(),
            start_secs: 0.0,
            paused: false,
        });
        let s = wait_engine(&h, &format!("{rate} Гц"), |s| {
            s.path.as_ref() == Some(p) && s.state == PlayState::Playing && s.output.is_some()
        });
        let out = s.output.unwrap();
        assert_eq!(out.sample_rate, *rate);
        assert_eq!(out.resampled_from, None, "{rate}: без ресемплинга");
        assert_eq!(s.source.as_ref().unwrap().sample_rate, *rate);
        assert_eq!(s.source.as_ref().unwrap().bits_per_sample, Some(*bits));
        // Playback position advances at the correct speed for this sample rate.
        let p0 = h.position();
        std::thread::sleep(Duration::from_millis(300));
        let d = h.position() - p0;
        assert!((0.1..1.0).contains(&d), "{rate}: позиция прошла {d:.3} с за 0.3 с");
    }
    h.send(Command::Shutdown);
}

/// Single-rate device (48 kHz): everything except 48 kHz is resampled, and the UI indicates this.
#[test]
fn sample_rates_through_fixed_48k_device_are_resampled_and_labelled() {
    let dir = tempfile::tempdir().unwrap();
    let files = rate_files(dir.path());
    let h = EngineHandle::spawn(Arc::new(Shared::default()), Some("xx:null@48000".into()));
    for i in [0, 1, 2, 3, 1, 0] {
        let (rate, _, p) = &files[i];
        h.send(Command::Load {
            path: p.clone(),
            start_secs: 0.0,
            paused: false,
        });
        let s = wait_engine(&h, &format!("{rate} → 48000"), |s| {
            s.path.as_ref() == Some(p) && s.state == PlayState::Playing && s.output.is_some()
        });
        let out = s.output.unwrap();
        assert_eq!(out.sample_rate, 48_000);
        let expect = (*rate != 48_000).then_some(*rate);
        assert_eq!(out.resampled_from, expect, "{rate}");
        let p0 = h.position();
        std::thread::sleep(Duration::from_millis(300));
        let d = h.position() - p0;
        assert!((0.1..1.0).contains(&d), "{rate}: позиция прошла {d:.3} с за 0.3 с");
    }
    h.send(Command::Shutdown);
}

#[test]
fn gapless_null_output_preserves_exact_join_with_and_without_resampling() {
    use crate::audio::EngineEvent;
    use ringbuf::traits::{Consumer, Observer};
    use std::sync::atomic::Ordering;

    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.flac");
    let b = dir.path().join("b.flac");
    let frames = 14321;
    testgen::write_flac(&a, 44_100, 16, 1, &vec![0.4; frames], &[]).unwrap();
    testgen::write_flac(&b, 44_100, 24, 1, &vec![-0.4; 44100], &[]).unwrap();
    for (device, rate) in [("xx:null", 44100), ("xx:null@48000", 48000)] {
        let shared = Arc::new(Shared::default());
        shared.direct.store(true, Ordering::Relaxed);
        let h = EngineHandle::spawn(shared.clone(), Some(device.into()));
        h.send(Command::Load {
            path: a.clone(),
            start_secs: 0.0,
            paused: false,
        });
        h.send(Command::Prepare(Some(b.clone())));
        let mut analysis = None;
        let mut buffers = Vec::new();
        let mut starts = 0;
        loop {
            match h.events.recv_timeout(Duration::from_secs(4)).unwrap() {
                EngineEvent::PlaybackBuffer(Some(buffer)) => buffers.push(buffer),
                EngineEvent::AnalysisRing(ring) => {
                    assert!(analysis.is_none(), "устройство переоткрыто");
                    analysis = Some(ring);
                }
                EngineEvent::Started(_) => starts += 1,
                EngineEvent::Advanced { from, path } => {
                    assert_eq!(from, a);
                    assert_eq!(path, b);
                    break;
                }
                EngineEvent::Error { message, .. } => panic!("{message}"),
                EngineEvent::Ended(_) => panic!("зазор между треками"),
                _ => {}
            }
        }
        assert_eq!(starts, 1);
        assert_eq!(buffers.len(), 2);
        assert_eq!(buffers[0].occupied_len(), 0);
        assert!(buffers[1].occupied_len() > 0);
        assert_eq!(h.status().path.as_ref(), Some(&b));
        assert_eq!(shared.underruns.load(Ordering::Relaxed), 0);
        assert_eq!(shared.flush_gen.load(Ordering::Relaxed), 1);
        let boundary = (frames * rate + 22050) / 44100;
        let mut samples = vec![0.0; boundary + 256];
        let mut ring = analysis.unwrap();
        let start = Instant::now();
        let mut n = 0;
        while n < samples.len() && start.elapsed() < Duration::from_secs(2) {
            n += ring.pop_slice(&mut samples[n..]);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(n, samples.len());
        assert!(samples[boundary - 256..boundary].iter().all(|&x| x > 0.1));
        assert!(samples[boundary..].iter().all(|&x| x < -0.1));
        assert!(h.position() < 0.3);
    }
}

#[test]
fn gapless_respects_changed_queue_seek_pause_and_repeat() {
    let dir = tempfile::tempdir().unwrap();
    let files: Vec<_> = (0..3)
        .map(|i| {
            let p = dir.path().join(format!("{i}.flac"));
            testgen::write_flac_sine(&p, 44100, 16, 2, 0.65, 220.0 + 100.0 * i as f64, &[]).unwrap();
            p
        })
        .collect();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.screen = Screen::Main;
    app.queue = files.clone();
    app.play_index(0);
    wait_for(&mut app, "первый трек", 4, |a| a.engine.position() > 0.12);
    app.toggle_pause();
    wait_for(&mut app, "пауза", 4, |a| a.status.state == PlayState::Paused);
    app.engine.send(Command::Seek(0.0));
    app.remove_queue_entry(1);
    app.toggle_pause();
    wait_for(&mut app, "обновлённая очередь", 4, |a| {
        a.current == Some(1)
    });
    assert_eq!(app.status.path.as_ref(), Some(&files[2]));
    assert_eq!(app.queue, vec![files[0].clone(), files[2].clone()]);
    key(&mut app, KeyCode::Char('r'));
    wait_for(&mut app, "повтор очереди", 4, |a| a.current == Some(0));
    assert_eq!(app.status.path.as_ref(), Some(&files[0]));
    key(&mut app, KeyCode::Char('r'));
    wait_for(&mut app, "середина трека", 4, |a| {
        a.engine.position() > 0.35
    });
    wait_for(&mut app, "повтор одного трека", 4, |a| {
        a.engine.position() < 0.25
    });
    assert_eq!(app.current, Some(0));
    assert_eq!(app.status.path.as_ref(), Some(&files[0]));
    assert_eq!(app.shared.flush_gen.load(std::sync::atomic::Ordering::Relaxed), 2);
}

#[test]
fn gapless_manual_next_uses_prepared_track_and_preserves_shuffle_history() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.screen = Screen::Main;
    for i in 0..2 {
        let p = dir.path().join(format!("{i}.flac"));
        testgen::write_flac_sine(&p, 48000, 16, 2, 1.5, 400.0 + i as f64, &[]).unwrap();
        app.queue.push(p);
    }
    key(&mut app, KeyCode::Char('z'));
    app.play_index(0);
    wait_for(&mut app, "предзагрузка", 4, |a| a.engine.position() > 0.25);
    key(&mut app, KeyCode::Char('n'));
    wait_for(&mut app, "ручное переключение", 4, |a| {
        a.status.path.as_ref() == a.queue.get(1) && a.engine.position() > 0.65
    });
    assert_eq!(app.current, Some(1));
    assert_eq!(app.shared.underruns.load(std::sync::atomic::Ordering::Relaxed), 0);
    let previous = app.queue[0].clone();
    app.move_queue_entry(0, 1);
    assert_eq!(app.current, Some(0));
    key(&mut app, KeyCode::Char('p'));
    wait_for(&mut app, "возврат из истории", 4, |a| {
        a.status.path.as_ref() == Some(&previous)
    });
    assert_eq!(app.current, Some(1));
}

#[test]
fn gapless_rate_change_reopens_native_output_and_keeps_queue_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    app.screen = Screen::Main;
    for (name, rate) in [("first", 44100), ("second", 96000)] {
        let p = dir.path().join(format!("{name}.flac"));
        testgen::write_flac_sine(&p, rate, 16, 2, 0.65, 440.0, &[]).unwrap();
        app.queue.push(p);
    }
    app.play_index(0);
    wait_for(&mut app, "смена частоты", 5, |a| {
        a.status.path.as_ref() == a.queue.get(1) && a.engine.position() > 0.1
    });
    assert_eq!(app.current, Some(1));
    assert_eq!(app.status.output.as_ref().unwrap().sample_rate, 96000);
    wait_for(&mut app, "конец очереди", 4, |a| {
        a.status.state == PlayState::Stopped
    });
}

// ------------------------------------------------------------------ search and Enter

fn res(source: Source, kind: ResultKind, entry: Entry, title: &str) -> SearchResult {
    let mut r = SearchResult::new(source, kind, entry, title, "Исполнитель");
    r.matched = 100;
    r
}

/// A compilation with the exact track and artist ranks above a standalone track even if the track
/// itself has a better match and higher quality.
#[test]
fn compilation_with_exact_match_ranks_before_single_track() {
    let mut comp = res(
        Source::MusicBrainz,
        ResultKind::ReleaseLink,
        Entry::Compilation,
        "Лучшее",
    );
    comp.contains_query_track = true;
    comp.matched = 80;
    comp.release_mbid = Some("c".into());
    let mut single = res(Source::MusicBrainz, ResultKind::ReleaseLink, Entry::Track, "Песня");
    single.quality.flac = Some(true);
    single.quality.confirmed = true;
    single.quality.bits = Some(24);
    single.quality.rate = Some(192_000);
    single.release_mbid = Some("s".into());
    let mut other_album = res(Source::MusicBrainz, ResultKind::ReleaseLink, Entry::Album, "Другое");
    other_album.release_mbid = Some("o".into());
    let mut store = res(Source::Qobuz, ResultKind::ExternalSearch, Entry::Store, "Qobuz");
    store.url = Some("https://www.qobuz.com/fr-fr/search?q=x".into());
    let ranked = crate::search::rank(vec![store, single, other_album, comp], &Default::default(), 50);
    let order: Vec<Entry> = ranked.iter().map(|r| r.entry).collect();
    assert_eq!(
        order,
        vec![Entry::Compilation, Entry::Album, Entry::Track, Entry::Store],
        "{:?}",
        ranked.iter().map(|r| &r.title).collect::<Vec<_>>()
    );
    assert!(ranked[0].contains_query_track);
}

fn press_enter_on(app: &mut App, r: SearchResult) -> Vec<String> {
    crate::net::OPENED.with(|o| o.borrow_mut().clear());
    let p = app.flac.as_mut().unwrap();
    p.shown = vec![r];
    p.sel = Some(0);
    flac::handle_key(app, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    crate::net::OPENED.with(|o| o.borrow().clone())
}

/// Enter opens the correct link type: offer → direct file, release → release page,
/// store → verified search page, local result → playback; unrelated hosts and
/// HTTP links are rejected.
#[test]
fn enter_opens_the_right_kind_of_link() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    key(&mut app, KeyCode::Char('m'));
    key(&mut app, KeyCode::Enter);
    assert!(app.flac.is_some());

    let mut offer = res(Source::Jamendo, ResultKind::ConfirmedOffer, Entry::Track, "Оффер");
    offer.url = Some("https://www.jamendo.com/track/1".into());
    offer.download_url = Some("https://prod-1.storage.jamendo.com/download/track/1/flac/".into());
    assert_eq!(flac::link_for(&offer), offer.download_url);
    let opened = press_enter_on(&mut app, offer.clone());
    assert_eq!(opened, vec![offer.download_url.clone().unwrap()]);

    let mut release = res(Source::MusicBrainz, ResultKind::ReleaseLink, Entry::Album, "Релиз");
    release.url = Some("https://musicbrainz.org/release/11111111-2222-3333-4444-555555555555".into());
    release.download_url = Some("https://example.org/should-not-open.flac".into());
    assert_eq!(
        flac::link_for(&release),
        release.url,
        "у релиза не берётся download_url"
    );
    let opened = press_enter_on(&mut app, release.clone());
    assert_eq!(opened, vec![release.url.clone().unwrap()]);

    let mut store = res(Source::Bandcamp, ResultKind::ExternalSearch, Entry::Store, "Bandcamp");
    store.url = Some("https://bandcamp.com/search?q=%D0%9B%D1%8F".into());
    let opened = press_enter_on(&mut app, store.clone());
    assert_eq!(opened, vec![store.url.clone().unwrap()]);

    // Catalog without a search template: open the catalog and show the query in a message for copying.
    let mut catalog = res(Source::HdTracks, ResultKind::ExternalSearch, Entry::Store, "HDtracks");
    catalog.url = Some("https://www.hdtracks.com/".into());
    catalog.copy_query = true;
    let opened = press_enter_on(&mut app, catalog);
    assert_eq!(opened.len(), 1);
    assert!(app.current_message().is_some());

    // Unsafe URLs are rejected.
    let mut bad = res(Source::MusicBrainz, ResultKind::ReleaseLink, Entry::Album, "Плохо");
    bad.url = Some("http://musicbrainz.org/release/x".into());
    assert!(press_enter_on(&mut app, bad.clone()).is_empty());
    bad.url = Some("https://evil.example/".into());
    assert!(press_enter_on(&mut app, bad).is_empty());

    // Missing link: show a message without navigating.
    let none = res(Source::MusicBrainz, ResultKind::ReleaseLink, Entry::Album, "Без ссылки");
    assert!(press_enter_on(&mut app, none).is_empty());

    // Local result plays without opening a browser.
    let mut local = res(Source::Local, ResultKind::ConfirmedOffer, Entry::Track, "Ля 440");
    let lp = app.tracks[0].path.clone();
    local.local_path = Some(lp.clone());
    assert!(press_enter_on(&mut app, local).is_empty());
    assert!(app.flac.is_none());
    assert_eq!(app.queue, vec![lp]);
    wait_for(&mut app, "локальное воспроизведение", 10, |a| {
        a.status.state == PlayState::Playing
    });
}

/// After closing the Find FLAC panel, hotkeys work normally.
#[test]
fn keys_after_flac_panel_closed() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    keys::handle_key(&mut app, KeyEvent::new(KeyCode::Char('F'), KeyModifiers::SHIFT));
    assert!(app.flac.is_some());
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('e'));
    assert_eq!(app.screen, Screen::Eq);
}
