# XX Player

Локальный TUI-аудиоплеер на Rust stable (Linux, macOS, Windows).
**Перед началом следующего этапа прочитай `PROGRESS.md`.**

## Архитектура (`src/`)
- `main.rs` — аргументы CLI (`--mini`, `--demo`, `--gen-test-media`, `--check-playback`, `--list-devices`).
- `app.rs` — состояние приложения: очередь, навигация, поиск, сессия, связь с движком/сканером. Без отрисовки.
- `ui/` — Ratatui + Crossterm: `mod.rs` цикл событий (`ratatui::try_init` ставит panic hook, `restore` на выходе),
  `draw.rs` все экраны, `keys.rs` клавиши по экранам, `input.rs` текстовое поле, `tests.rs` тесты на TestBackend,
  `acceptance.rs` приёмка (полный путь пользователя, ошибки, частоты 44.1–192 кГц, порядок поиска, ссылки Enter).
- `audio/` — поток движка (`mod.rs`: команды, декодирование → карта каналов → ресемплер Rubato FFT → кольцо PCM),
  `decoder.rs` Symphonia 0.6, `output.rs` CPAL 0.18 (выбор устройства/частоты/формата) и виртуальные устройства:
  `xx:null` (любая частота, поток по часам), `xx:null@<Гц>` (одна частота → ресемплер), `xx:none` (нет устройств);
  `XX_PLAYER_OUTPUT=null|none|cpal`, в `cargo test` по умолчанию `null`,
  `dsp.rs` callback: громкость, предусиление, EQ, лимитер, метры, копия для анализатора — без аллокаций/блокировок/I/O,
  `eq.rs` 10 полос RBJ peaking (Q 1.41), crossfade при изменении, АЧХ и автопредусиление, пресеты.
- `library/` — SQLite (rusqlite bundled): `mod.rs` схема/запросы, `scan.rs` фоновый сканер (Lofty, обход без циклов симлинков),
  `m3u.rs` импорт/экспорт с относительными путями.
- `config.rs` настройки TOML (каталоги ОС через `directories`; атомарная запись; старые/битые конфиги
  восстанавливаются по полям, копия `settings.toml.corrupt`), `session.rs` очередь/позиция,
  `cover.rs` обложки: ручной выбор → теги → `cover.*`/`folder.*` → кэш по MBID релиза → (сеть) MusicBrainz + CAA;
  фоновой поток, устаревшие запросы отбрасываются по поколению, лимиты размера/пикселей; аудио не изменяется.
- `net/` — HTTPS (ureq+rustls, только https, ручные редиректы с проверкой хоста, общий лимит запросов на хост,
  дисковый JSON-кэш), `musicbrainz.rs`, `coverart.rs`, `jamendo.rs`; открытие браузера без shell, буфер обмена.
- `search/` — поиск FLAC: `matching.rs` (NFKD, версии live/remix/remaster, ISRC/MBID), `providers.rs` (адаптеры:
  медиатека, MusicBrainz + отношения URL, Jamendo, переходы в магазины), `worker.rs` (поток на источник,
  поколения, трейт `Net` для подмены в тестах), `mod.rs` (типы результатов, фильтры, ранжирование).
- `library/verify.rs` — проверка файла декодером: STREAMINFO, фактическая разрядность, срез спектра (апсемплинг).
- `ui/theme.rs` палитры (cyan/green/black, 16-цветный резерв с инверсией выделения), `ui/art.rs` изображения
  (ratatui-image Kitty/Sixel/iTerm2, полублоки, текст-арт; кадры винила в фоне с лимитом памяти),
  `ui/hotkeys.rs` переназначаемые клавиши с проверкой конфликтов, `ui/flac.rs` панель «Найти FLAC ↗».
- `visual.rs` FFT-спектр и демо-анимация, `i18n.rs` ru/en, `catalog.rs` (устарел, заменён `search/`),
  `testgen.rs` синтетические FLAC/WAV.

Потоки: UI · движок · callback устройства · сканер · обложки · кадры винила · поиск (по потоку на источник) · notify. DSP — в callback, параметры через атомики
(`dsp::Shared`), сброс PCM при seek/смене трека/устройства через `flush_gen`/`flush_ack`.

## Команды
```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings   # должно быть чисто (CI)
cargo test --locked            # 103 теста, звуковая карта и сеть не нужны (вывод на xx:null)
cargo build --release --locked
cargo test live_ -- --ignored  # живая проверка MusicBrainz + Cover Art Archive (нужна сеть)
./target/release/xx-player --gen-test-media /tmp/xx-media        # синтетическая медиатека
./target/release/xx-player --check-playback a.flac b.flac        # play/pause/seek/смена трека (реальное устройство)
python3 tests/pty_acceptance.py /tmp/xx ./target/release/xx-player /tmp/xx-media   # приёмка бинарника в pty (ffmpeg)
XX_PLAYER_HOME=/tmp/xx-home ./target/release/xx-player           # изолированные настройки и база
XX_PLAYER_COLORS=16 …          # принудительно 16 цветов; XX_PLAYER_NO_GRAPHICS_QUERY=1 — без запроса графики
```
CI: `.github/workflows/ci.yml` (ubuntu/macos/windows). Пользовательская документация — `README.md`.

## Правила
- В callback аудио: никаких аллокаций, блокировок, дискового/сетевого I/O.
- Не обещать bit-perfect: Direct только обходит DSP; тракт ОС не проверяется.
- Для разработки — синтетические файлы (`testgen`), не реальная музыка.
- Новые строки интерфейса — через `i18n::tr` (ru + en).
- Сеть выключена по умолчанию. User-Agent: `XXPlayer/<версия> ( контакт )`, контакт по умолчанию — общий адрес
  проекта; личные данные пользователя в запросы не попадают. Ключи (Jamendo) — только в настройках пользователя
  или переменной окружения, никогда в репозитории.
- Внешние ссылки открываются только после `net::validate_browser_url` (HTTPS + список хостов), без shell.
- Не угадывать URL карточек магазинов; переход в магазин — только проверенная страница поиска или каталог +
  копирование запроса. Шаблоны и даты проверки — в `search/providers.rs` (`STORES`).
- Hi-Res — только по проверке декодером (`library/verify.rs`), не по имени файла; апсемплинг — не Hi-Res.
- В тестах браузер не запускается: `net::open_in_browser` проверяет адрес и пишет его в `net::OPENED`.
- Этап не считается готовым, пока падает хоть один доступный тест.
- Не использовать `Terminal::clear()` (читает позицию курсора и падает на медленных терминалах) — `ui::hard_clear`.

