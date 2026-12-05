//! Тесты интерфейса на TestBackend: экраны, клавиши, демо, сессия.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::app::{App, Nav, Screen};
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

pub(super) fn type_text(app: &mut App, s: &str) {
    for c in s.chars() {
        key(app, KeyCode::Char(c));
    }
}

/// Дождаться окончания фонового сканирования.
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
fn first_run_shows_onboarding_and_demo_works_with_empty_library() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    assert_eq!(app.screen, Screen::AddRoot { first_run: true });
    let s = render(&mut app, 100, 30);
    assert!(s.contains("Добро пожаловать"), "{s}");

    // Демо из экрана первого запуска: подпись «ДЕМО», очередь не меняется, звук не запускается.
    key(&mut app, KeyCode::Char('d'));
    assert_eq!(app.screen, Screen::Demo);
    std::thread::sleep(Duration::from_millis(50));
    let s = render(&mut app, 30, 8);
    assert!(s.contains("ДЕМО"), "{s}");
    assert!(app.queue.is_empty());
    assert_eq!(app.status.state, crate::audio::PlayState::Stopped);
    // Столбцы нарисованы.
    assert!(s.contains('█') || s.contains('▆') || s.contains('▄'), "{s}");
    // Очень маленькое окно — текстовый резерв.
    let s = render(&mut app, 16, 2);
    assert!(s.contains("[ДЕМО]"), "{s}");
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.screen, Screen::AddRoot { first_run: true });
}

#[test]
fn demo_from_settings_returns_to_settings() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
    key(&mut app, KeyCode::Esc); // пропустить первый запуск
    assert_eq!(app.screen, Screen::Main);
    let s = render(&mut app, 100, 30);
    assert!(s.contains("Медиатека пуста"), "{s}");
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
    app.add_root(&music);
    wait_scan(&mut app, 8);
    assert_eq!(app.screen, Screen::Main);
    let s = render(&mut app, 120, 34);
    assert!(s.contains("Исполнители"), "{s}");

    // Поиск: буквы q/s/e/v — обычный ввод, а не горячие клавиши.
    key(&mut app, KeyCode::Char('/'));
    type_text(&mut app, "sweep");
    assert!(!app.quit);
    assert_eq!(app.screen, Screen::Main);
    let hits = &app.search.as_ref().unwrap().hits;
    assert!(
        hits.iter().any(|h| h.kind_label == "album"),
        "{:?}",
        hits.iter().map(|h| &h.label).collect::<Vec<_>>()
    );
    key(&mut app, KeyCode::Enter);
    assert!(app.search.is_none());
    assert!(matches!(app.level().nav, Nav::AlbumTracks { .. }));

    // A — добавить альбом в очередь.
    app.levels.truncate(1);
    app.levels[0].sel = 1; // «Альбомы»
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
    // Альбом открывается, треки по номерам.
    key(&mut app, KeyCode::Enter);
    let tr = app.items();
    assert!(
        tr[0].label.starts_with("01") && tr[2].label.starts_with("03"),
        "{:?}",
        tr.iter().map(|i| &i.label).collect::<Vec<_>>()
    );

    // Фильтр Hi-Res: 5 треков.
    app.levels.truncate(1);
    key(&mut app, KeyCode::Char('f'));
    key(&mut app, KeyCode::Char('f'));
    let items = app.items();
    assert_eq!(items[2].detail, "5");
    key(&mut app, KeyCode::Char('f'));

    // Повтор и перемешивание.
    key(&mut app, KeyCode::Char('r'));
    assert_eq!(app.repeat, Repeat::All);
    key(&mut app, KeyCode::Char('z'));
    assert!(app.shuffle);

    // Узкий экран: вкладки.
    let s = render(&mut app, 60, 24);
    assert!(s.contains("1 Медиатека") && s.contains("2 Сведения"), "{s}");
    key(&mut app, KeyCode::Tab);
    let s = render(&mut app, 60, 24);
    assert!(s.contains("Сведения"), "{s}");

    // Компактный режим ~30×8.
    key(&mut app, KeyCode::Char('v'));
    assert_eq!(app.screen, Screen::Mini);
    let s = render(&mut app, 30, 8);
    assert!(s.contains("XX Player"), "{s}");
    let s = render(&mut app, 18, 3);
    assert!(s.lines().next().unwrap().contains("00:00"), "{s}");
    key(&mut app, KeyCode::Char('v'));
    assert_eq!(app.screen, Screen::Main);

    // EQ: сброс, обход, клиппинг-индикатор отображается.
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

    // Плейлист: создать, экспорт и импорт M3U8 с относительными путями.
    let pl = app.lib.create_playlist("Тест плейлист").unwrap();
    let q = app.queue.clone();
    app.lib.append_to_playlist(pl, &q).unwrap();
    let m3u = dir.path().join("списки").join("тест.m3u8");
    app.open_prompt(crate::app::PromptKind::ExportM3u { id: pl }, &m3u.to_string_lossy());
    key(&mut app, KeyCode::Enter);
    let text = std::fs::read_to_string(&m3u).unwrap();
    assert!(text.contains("../Музыка с пробелами/"), "{text}");

    // Сессия: сохранить и восстановить на паузе.
    app.current = Some(1);
    app.save_session();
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
    // Изменение файлов → отложенное (≈2 с) инкрементальное пересканирование.
    let t0 = Instant::now();
    while app.tracks.len() < 2 && t0.elapsed() < Duration::from_secs(15) {
        app.tick();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(app.tracks.len(), 2, "индекс не обновился после добавления файла");
}

// ------------------------------------------------------------------ этапы 3–4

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
fn all_nine_color_layout_combinations_render() {
    use crate::config::{ColorScheme, LayoutStyle};
    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
    // Включить трек, чтобы панели показывали данные.
    let first = app.tracks[0].path.clone();
    app.queue = vec![first];
    app.play_index(0);
    for truecolor in [true, false] {
        app.truecolor = truecolor;
        for c in [ColorScheme::Cyan, ColorScheme::Green, ColorScheme::Black] {
            for l in [LayoutStyle::Vinyl, LayoutStyle::Hifi, LayoutStyle::Minimal] {
                app.settings.appearance.color = c;
                app.settings.appearance.layout = l;
                for (w, h) in [(140, 40), (100, 30), (60, 20), (40, 12), (24, 6)] {
                    let s = render(&mut app, w, h);
                    assert!(!s.contains("⟨?⟩"), "{c:?} {l:?} {w}x{h}\n{s}");
                }
                let s = render(&mut app, 140, 40);
                match l {
                    LayoutStyle::Hifi => assert!(s.contains("XX-90") && s.contains("┏━┓"), "{s}"),
                    LayoutStyle::Vinyl => assert!(s.contains("Винил"), "{s}"),
                    LayoutStyle::Minimal => assert!(!s.contains("Винил") && !s.contains("XX-90")),
                }
            }
        }
    }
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
    // 16 цветов: выделенный пункт — инверсия + жирный.
    app.truecolor = false;
    for c in [
        crate::config::ColorScheme::Cyan,
        crate::config::ColorScheme::Green,
        crate::config::ColorScheme::Black,
    ] {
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

#[test]
fn settings_sections_and_hotkey_editing() {
    use crate::ui::hotkeys::Action;
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new(paths(dir.path()), false, false).unwrap();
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
    // Узкий экран: настройки не паникуют.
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
    // Конфликт с «Предыдущий трек» — не назначается, режим записи остаётся.
    key(&mut app, KeyCode::Char('p'));
    assert_eq!(app.keymap.spec(Action::Next).format(), "n");
    assert_eq!(app.hotkey_capture, Some(Action::Next));
    assert!(app.current_message().unwrap().contains("Конфликт"));
    // Свободная комбинация.
    keys::handle_key(&mut app, KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
    assert_eq!(app.hotkey_capture, None);
    assert_eq!(app.keymap.spec(Action::Next).format(), "ctrl+j");
    let (saved, _) = crate::config::Settings::load(&paths(dir.path()).settings_file());
    assert_eq!(saved.hotkeys.get("next").map(String::as_str), Some("ctrl+j"));
    // Сброс всех настроек требует подтверждения.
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
    assert!(!app.settings.network.enabled);
    // «Ещё» → «Найти FLAC ↗».
    key(&mut app, KeyCode::Char('m'));
    assert!(app.more_menu.is_some());
    key(&mut app, KeyCode::Enter);
    assert!(app.flac.is_some());
    // Буквы — ввод, а не горячие клавиши; результат только после задержки.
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
    // Вкладка «Треки»: локальный трек.
    key(&mut app, KeyCode::Tab);
    std::thread::sleep(Duration::from_millis(100));
    app.tick();
    let s = render(&mut app, 120, 30);
    assert!(s.contains("Ля 440") && s.contains("в медиатеке"), "{s}");
    // Enter без выбора — искать и выделить лучший.
    key(&mut app, KeyCode::Enter);
    std::thread::sleep(Duration::from_millis(100));
    app.tick();
    assert_eq!(app.flac.as_ref().unwrap().sel, Some(0));
    // Фильтр «только подтверждённый FLAC»: непроверенный локальный файл скрывается.
    ctrl(&mut app, 'f');
    assert!(app.flac.as_ref().unwrap().shown.is_empty());
    ctrl(&mut app, 'f');
    // Shift+F тоже открывает панель; Esc закрывает.
    key(&mut app, KeyCode::Esc);
    assert!(app.flac.is_none());
    keys::handle_key(&mut app, KeyEvent::new(KeyCode::Char('F'), KeyModifiers::SHIFT));
    assert!(app.flac.is_some());
    // Узкий экран.
    render(&mut app, 40, 12);
}

#[test]
fn import_verifies_and_rescans() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = library_app(dir.path());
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
    app.import_from_dir(&dl);
    let dst = app.import_dir().unwrap().join(f.file_name().unwrap());
    assert!(dst.exists());
    assert_eq!(std::fs::read(&f).unwrap(), before, "исходник не изменяется");
    let r = app.verified.get(&dst).unwrap();
    assert!(!r.hires(), "имя файла не делает его Hi-Res");
    wait_scan(&mut app, 9);
    assert!(app.tracks.iter().any(|t| t.title == "Импорт"));
    // Повторный импорт той же папки — ничего нового.
    app.import_from_dir(&dl);
    assert!(app.current_message().unwrap().contains("Новых файлов нет"));
}
