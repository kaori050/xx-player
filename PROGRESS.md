# PROGRESS

## Этап 1 — рабочий локальный плеер ✅ (2026-12-04)
- Cargo-проект, зафиксирован `Cargo.lock`. Версии: ratatui 0.30.2, crossterm 0.29, symphonia 0.6.1 (all),
  cpal 0.18.2, lofty 0.25.5, rusqlite 0.43 (bundled), rubato 5.1 (+audioadapter-buffers 5.2), rustfft 6.4,
  notify 9, image 0.25 (jpeg/png), toml 1.2, directories 6.
- Первый запуск: путь / обзор папок / создание папки; несколько корней; удаление корня чистит индекс.
- Сканер: рекурсия без циклов симлинков, Unicode/пробелы, инкрементально по mtime+size, notify → пересканирование
  через 2 с, F5 вручную, повреждённые файлы пропускаются с сообщением (журнал в справке `?`).
- Форматы: FLAC, WAV, MP3, Ogg Vorbis, ALAC (m4a), AIFF/CAF. Фильтр Все/FLAC/Hi-Res (≥24 бит или >48 кГц).
- Группировка исполнитель → альбом → диск/трек; плейлисты; M3U/M3U8 импорт/экспорт (относительные пути).
- Очередь, shuffle, repeat off/all/one; сессия восстанавливается на паузе.
- UI: медиатека слева, сведения+обложка+спектр справа, транспорт снизу; <80 колонок — вкладки (Tab).
- Вывод: родная частота трека, если устройство её поддерживает, иначе Rubato FFT (антиалиасинг).
  Источник и фактический поток показываются раздельно. Выбор устройства, восстановление при пропаже (пауза).

## Этап 2 — звук, EQ, компактное окно ✅ (2026-12-04)
- EQ 10 полос, −12…+12 дБ шаг 0.5, обход, сброс, пресеты (8 встроенных + пользовательские), crossfade 30 мс.
- Полосы ≥ Найквиста отключаются с причиной; коэффициенты по фактической частоте DSP.
- Автопредусиление по максимуму АЧХ каскада (+0.5 дБ запас) + ручное + ReplayGain (трек/альбом, защита по пику).
- Режим Direct (обход DSP/RG/громкости), лимитер, метры до/после DSP, индикатор CLIP.
- Спектр FFT 4096 Hann, лог. полосы, лимит FPS, плавное отпускание; при паузе затухает.
- Компактный экран (V, `--mini`), текстовый резерв <24×5; деморежим (настройки → Деморежим, `D` на экране
  первого запуска, `--demo`) — без звука и без изменения очереди, Esc возвращает прежний экран.
- Настройки: язык, громкость, устройство, Direct/DSP, ReplayGain, лимитер, фильтр, полосы, FPS, уменьшение
  анимации, стартовый режим, папки, пересканирование, импорт M3U, демо.

## Этап 3 — обложки, оформление, настройки ✅ (2026-12-05)
- Обложки: ручной выбор → теги → `cover/folder/front.*` → кэш по MBID → MusicBrainz (MBID из тегов или
  исполнитель+альбом с проверкой совпадения) → Cover Art Archive `front-500`. Несколько равных кандидатов —
  заглушка и выбор (M → «Выбрать обложку…»), выбор сохраняется в `cover_choices.toml`. Фоновой поток,
  лимиты: 8 МБ файл, 10000 px сторона, 40 Мп; кэш с лимитом (по умолчанию 200 МБ) и очисткой. Аудио не меняется.
- Изображения: ratatui-image 12 (запрос к терминалу → Kitty/Sixel/iTerm2), собственные полублоки, текст-арт,
  выкл; ручной выбор в настройках. Размер ячейки из запроса; при смене экрана/размера/режима — очистка.
- Винил: кадры в фоне (круглая маска, ободок с бороздками, этикетка с меткой, вращающаяся обложка),
  ≤36 кадров и ≤32 МБ; вращение только на видимом экране и при воспроизведении. Sixel/iTerm2 в «авто» —
  статичная пластинка, этикетка вращается TUI-символами. Переход обложки 480 мс, 6 ступеней (и в текстовом режиме).
- Палитры: циан #00CFFF/#07131F, зелёная #39FF14/#0A160D, чёрная #F0F0F0/#000000 (вторичный #A3A3A3);
  без truecolor — 16 цветов, выделение инверсией + жирным. Оформления: Винил, Hi‑Fi 90-х (собственный дизайн
  «XX-90 DIGITAL»: ЖК-строка, сегментный таймер, VU L/R), Минимал (квадратная обложка без рамки).
  Переключение сразу и сохраняется (C — цвет, O — оформление, или настройки).
- Настройки по разделам: Медиатека, Звук, Внешний вид, Визуализатор, Обложки, Онлайн-поиск, Управление
  (переназначение клавиш с проверкой конфликтов и резервных клавиш, сброс клавиш, сброс всех настроек с
  подтверждением). PgUp/PgDn — между разделами. Конфиг v3: атомарная запись, старые дополняются, битые поля
  отбрасываются по одному, нечитаемый файл копируется в `settings.toml.corrupt`.

## Этап 4 — онлайн-поиск FLAC ✅ (2026-12-05)
- Панель «Найти FLAC ↗» (Shift+F или M → «Найти FLAC ↗»): одно поле, задержка 350 мс, вкладки
  «Сборники и альбомы» / «Треки», страницы по 10, поколения запросов (старый ответ не заменяет новый),
  кэш запросов (в памяти и JSON на диске), таймаут 8 с, сбой источника не влияет на остальные.
- Источники: медиатека (всегда, офлайн тоже), MusicBrainz (записи → релизы, содержащие трек; релизы; по Ctrl+T —
  треклист и отношения URL «purchase for download»/«free download»), Jamendo (только с client_id и только
  `audiodownload_allowed` + непустая HTTPS-ссылка), переходы в магазины.
- Типы результата: подтверждённый оффер / ссылка на релиз / внешний поиск. Статусы: покупка, бесплатно,
  цена не указана, качество не указано, внешний поиск, в медиатеке, Hi-Res (только проверенный), апсемплинг.
- Порядок: плейлист для скачивания (ни один источник не предлагает — слот пуст) → альбом/сборник с треком и
  исполнителем → прочие релизы → трек → магазины; внутри — подтверждённый FLAC, разрядность, частота, совпадение.
  Разные издания (дата/страна/уточнение/формат) показываются отдельно.
- Фильтры: только подтверждённый FLAC (Ctrl+F, по умолчанию из настроек), ≥24 бит, ≥96 кГц (значения
  «не указано» не проходят), страна (FR по умолчанию; «XW» и пустая проходят), бесплатно/платно.
- Команды: Enter — открыть (без выбора — искать и выделить лучший), Ctrl+Y ссылка, Ctrl+K запрос, Ctrl+T треки
  релиза, Ctrl+O поиск в Qobuz. Ссылки: HTTPS + список хостов → `open`/`xdg-open`/`rundll32` без shell.
- Импорт: M → «Импортировать скачанный файл…» (файл или папка, по умолчанию «Загрузки») — копия в папку импорта,
  проверка декодером, пересканирование; «Пересканировать папку импорта». Исходный файл не меняется.
- Проверка (`library/verify.rs`): STREAMINFO через Symphonia, фактическая разрядность по младшим битам,
  срез спектра на 22.05/24 кГц у ≥88.2 кГц → «апсемплинг», не Hi-Res. Имя файла не учитывается.

### Документация и проверенные факты
| Тема | Что используется / проверено |
|---|---|
| Qobuz Франция | Публичного API нет (`/discover/api` → 404). Поиск `https://www.qobuz.com/fr-fr/search?q=` проверен в браузере 2026-12-05 (результаты, цены в €); `de-de` тоже. Другие витрины — каталог + копирование запроса. |
| Форматы Qobuz | FLAC 16/44.1 и 24 бит до 192 кГц — по описанию магазина; в выдаче поиска качество «не указано», т.к. не подтверждено API. |
| Bandcamp | Загрузки FLAC 16 или 24 бит — как загрузил артист; API только для лейблов по запросу, поиска в API нет. `bandcamp.com/search?q=` проверен в браузере (после проверки клиента). Ссылки на релизы — только из отношений MusicBrainz. |
| HDtracks | Сайт на JS, `/search?q=` → 404: проверенного поиска с параметром нет → главная + копирование запроса. |
| NativeDSD FLAC | `search?type=product&q=` проверен в браузере (74 результата на «Kind of Blue»); раздел `collections/flac-downloads`. |
| Jamendo API | v3.0 `/tracks/?client_id=…&audiodlformat=flac`; `audiodownload_allowed` и `audiodownload`. Ключ обязателен — без него источник выключен. |
| MusicBrainz | 1 запрос/с на IP (у нас 1.1 с, общий ограничитель процесса), 503 при превышении/перегрузке → одна повторная попытка через 2 с; ответ `{"error"}` — ошибка, не кэшируется. UA `XXPlayer/0.1.0 ( контакт )`. |
| Cover Art Archive | `/release/{mbid}/front-500` → 307 на archive.org (хосты проверяются на каждом шаге), 404 — нет обложки. |
| ratatui-image | 12.0: `Picker::from_query_stdio` (до чтения событий), `new_protocol`/`Image`; Kitty передаёт картинку один раз (Unicode-заполнители), Sixel/iTerm2 — при каждой перерисовке. |

## Этап 5 — сборка и приёмка ✅ (2026-12-05)
- Виртуальные устройства вывода для CI без звуковой карты: `xx:null` (любая частота, поток по часам по дедлайнам,
  тот же DSP), `xx:null@<Гц>` (одна частота → путь ресемплера), `xx:none` (нет устройств). `XX_PLAYER_OUTPUT`,
  в `cargo test` по умолчанию `null`.
- `testgen`: FLAC с блоком PICTURE; синтетическая медиатека — встроенная обложка, `cover.png` в папке, альбом без обложки.
- В тестах `net::open_in_browser` проверяет адрес и записывает его (`net::OPENED`), браузер не запускается;
  выбор ссылки вынесен в `ui::flac::link_for`.
- Найдена и исправлена ошибка: пустая папка после окончания сканирования навсегда показывала «Идёт сканирование…».
  Теперь учитываются задания сканера (`App::scan_jobs`, `scanning()`), для пустой папки — «В папках нет аудиофайлов…».
- Найдена и исправлена ошибка (до CI): тестовый перехват браузера давал `unreachable_code` на Windows/Linux при
  `-D warnings` — запуск процесса вынесен в `spawn_browser` (`cfg(not(test))`).
- Виртуальный вывод при грубом таймере больше не замедляется (догоняет дедлайны вместо сброса).
- Clippy `--all-targets -D warnings` чист (исправлены 3 старых замечания), `cargo fmt --check` чист.
- CI `.github/workflows/ci.yml`: ubuntu/macos/windows-latest — fmt, clippy `-D warnings`, `test --locked`,
  `build --release --locked`, smoke-тест бинарника (`--help`, `--gen-test-media`, `--list-devices`,
  `--check-playback` 44.1→96 кГц на `xx:null`), артефакт бинарника. На Linux ставится `libasound2-dev pkg-config`.
- `README.md`: запуск, сборка по платформам (зависимости по дистрибутивам, включая CachyOS/Arch), клавиши,
  настройки, поведение поиска, матрица терминалов (проверено / по документации).
- `tests/pty_acceptance.py`: приёмка релизного бинарника в псевдотерминале.

### Фактически выполненные проверки (macOS 27, Apple Silicon, MacBook Air, 2026-12-05)
| Проверка | Как | Результат |
|---|---|---|
| `cargo fmt --all -- --check` | локально | OK |
| `cargo clippy --locked --all-targets -- -D warnings` | локально | OK, 0 замечаний |
| `cargo test --locked` | локально, 4 прогона подряд | 102 passed, 1 ignored (живой тест сети), 0 failed |
| `cargo build --release --locked` | локально | OK |
| Полный путь (`ui::acceptance::full_user_path_on_synthetic_album`) | TestBackend + `xx:null` | OK: создать папку «Моя музыка» с экрана первого запуска → FLAC «Привет, мир» с PICTURE → F5 → поиск «привет» → воспроизведение 44.1/16 без ресемплинга → обложка из тегов → EQ → цвет и оформление → мини → пауза (позиция стоит) → демо (очередь и пауза не тронуты) → перезапуск: очередь, цвет, оформление, позиция ±0.3 с, на паузе; файл побайтно не изменён |
| Нет устройства | `xx:none` → ошибка «нет устройства вывода», не играет → `xx:null` → играет | OK |
| Сетевые ошибки | настоящий отказ соединения ureq → «офлайн»; 503 → не «офлайн»; таймаут источника изолирован; медиатека отвечает без сети | OK |
| Пустая / удалённая папка | скан, подсказка, F5 по удалённой папке, пробел/N на пустой очереди | OK (после исправления подсказки) |
| Повреждённый файл | не попадает в медиатеку; воспроизведение напрямую → сообщение, без паники; следующий трек играет; `q` | OK |
| Терминал без графики | `choose_backend(Auto, None)` → полублоки; режимы Авто/Полублоки/Текст/Выкл × 3 оформления × размеры 160×50…1×1; 16 цветов; мини/EQ/настройки/справка на 1×1 | OK |
| Частоты на виртуальном устройстве | 44.1→48→96→192→44.1→192→48: вывод = частоте файла, без ресемплера, разрядность 16/24 видна, позиция идёт с верной скоростью | OK |
| Частоты на устройстве 48 кГц (`xx:null@48000`) | 44.1/96/192 → ресемплер, `resampled_from` = частота файла; 48 → без ресемплера | OK |
| Порядок поиска | сборник с треком и исполнителем → прочий альбом → одиночный трек (даже 24/192 подтверждённый) → магазины | OK |
| Enter в «Найти FLAC» | оффер → прямой FLAC; релиз → страница (download_url игнорируется); магазин → страница поиска; HDtracks → каталог + запрос; http и чужой хост — не открываются; без ссылки — сообщение; локальный — воспроизведение | OK |
| Реальное устройство (динамики MacBook Air) | `--check-playback` парами 44.1→48, 48→96, 96→192, 192→44.1 (синусы ffmpeg, 16/24 бит) | все OK, 0 underruns. 44.1/48/96 — нативно; **192 кГц устройство не поддерживает** → вывод 96 кГц, `resampled from 192000` |
| Бинарник в pty (`tests/pty_acceptance.py`) | реальное устройство, без ответа на запрос графики | 21/21 OK: старт (таймаут запроса 3 с), папка с кириллицей, F5, поиск, воспроизведение 44.1 кГц на динамиках, EQ, мини, пауза, обложка из тегов, выход 0 с восстановлением терминала (`?1049l`, `?25h`), файл не изменён; перезапуск на паузе; resize до 1×1 и обратно (в т. ч. в мини-режиме); `--demo` → Esc; `XX_PLAYER_OUTPUT=none` → ошибка → выход 0 |
| Ghostty (macOS) | ручной запуск, скриншот | Kitty-графика: винил с обложкой из тегов, truecolor, восстановление на паузе, вывод 44100 Hz на динамики |
| Terminal.app (macOS) | ручной запуск, скриншот | полублоки, обложка видна, остальное как в Ghostty |
| Windows / Linux | `cargo clippy --release --all-targets -D warnings` на копии (rusqlite без bundled, ureq без TLS — нет кросс-компилятора C) | OK для `x86_64-pc-windows-gnu` и `x86_64-unknown-linux-gnu` |
| CI YAML | разбор Ruby YAML, шаги smoke-теста выполнены локально | OK; **сам CI не запускался** — у репозитория нет коммитов и удалённого GitHub |

### Ограничения по платформам
- **Linux, Windows:** не запускались. Проверены только компиляция и clippy (без линковки, на копии с изменёнными
  зависимостями). Реальные ALSA/PipeWire/WASAPI и терминалы там не проверены — первая проверка будет в CI
  (только детерминированные тесты на `xx:null`, без звука) и вручную на машинах с этими ОС.
- **macOS:** проверены одно устройство (встроенные динамики, максимум 96 кГц), Ghostty и Terminal.app.
  192 кГц нативно не проверено — нет такого устройства. iTerm2, Kitty, WezTerm не проверялись.
- Время запуска в терминале без ответа на запрос графики — около 3 с (таймаут запроса).
- Пропажа устройства во время воспроизведения проверена через `xx:none`/переключение, физическое отключение — нет.

## Проверки этапов 3–4 (macOS 27 / aarch64, 2026-12-05)
```bash
cargo build --release      # 0 предупреждений
cargo test                 # 91 passed, 1 ignored (живой тест сети)
cargo clippy --all-targets # 3 косметических замечания (код этапов 1–2; исправлены на этапе 5)
cargo test live_ -- --ignored   # MusicBrainz + CAA вживую: OK
```
- Тесты этапов 3–4: все 9 сочетаний цвет×оформление на 5 размерах (140×40 … 24×6) в truecolor и 16 цветах;
  фон палитры; выделение в 16 цветах; немедленное сохранение оформления; разделы настроек и узкий экран;
  переназначение клавиш с конфликтом; сброс с подтверждением; панель FLAC офлайн (задержка, вкладки, Enter без
  выбора, фильтр); импорт с проверкой; медленный источник (таймаут) изолирован; устаревшие поколения;
  фикстуры: таймаут, нет формата (Jamendo), чужой исполнитель, совпадение внутри сборника; апсемплинг 44.1→96
  и дополнение 16→24 бит на синтетическом шуме; маска/центр вращения винила; лимит памяти кадров.
- Реальное устройство (этап 1–2): FLAC 24/96 → вывод 96 кГц F32 без ресемплинга; MP3, Ogg, ALAC, WAV — OK.
- TUI в псевдотерминале (release): добавление папки → воспроизведение → смена оформлений/цветов → Shift+F →
  ввод → вкладка «Треки» → меню «Ещё» → настройки → выход, код 0. Найдена и исправлена ошибка: ratatui
  `Terminal::clear()` читает позицию курсора и завершал программу, если терминал не ответил.
- Живые ссылки (встроенный браузер): Qobuz fr-fr и de-de, Bandcamp, NativeDSD — страницы результатов; HDtracks —
  поиска с параметром нет. Проверка шла из текущего местоположения, не из Франции (VPN нет): витрина fr-fr
  открывается явным адресом, но цены/доступность для французского покупателя не проверены.

## Кросс-платформенная проверка (2026-12-05)
Таргеты `x86_64-pc-windows-gnu` и `x86_64-unknown-linux-gnu` добавлены через rustup. Кросс-компилятора C нет
(установка zig/cargo-zigbuild не разрешена), поэтому проверка — `cargo check`/`clippy` на копии проекта, где
rusqlite без `bundled`:
```bash
# в копии: rusqlite = "0.43.0" (без bundled)
cargo check --release --all-targets --target x86_64-pc-windows-gnu          # OK, 0 предупреждений
PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_PATH=<папка с фиктивным alsa.pc> PKG_CONFIG_LIBDIR=<та же> \
  cargo check --release --all-targets --target x86_64-unknown-linux-gnu      # OK, 0 предупреждений
```
Весь Rust-код (WASAPI и ALSA бэкенды CPAL, notify, directories, тесты) компилируется под обе ОС.
Повторено после этапов 3–4: `ring` (rustls) тоже требует кросс-компилятор C, поэтому в копии ureq собран
без TLS (`features = ["gzip"]`) — весь код проекта, включая arboard и ratatui-image, проверяется под обе ОС, 0 предупреждений.

## Не проверено / ограничения
- Полная сборка с линковкой под Linux/Windows и запуск там: нужен кросс-компилятор C для встроенного SQLite
  (например, `cargo zigbuild`) и для Linux — `libasound2-dev` (на самой Linux-машине достаточно `cargo build`).
- Пропажа устройства проверена логически (флаг ошибки CPAL → пауза → переподключение каждые 2 с), не физически.
- ALAC: Symphonia не сообщает разрядность — берётся из тегов Lofty.
- Запрос графики к терминалу ждёт ответа до 2 с; в терминалах без ответа старт на 2 с дольше (затем полублоки).
- Kitty-графика проверена глазами в Ghostty (этап 5); Sixel и iTerm2 — только логикой и тестами.
- Jamendo вживую не проверен (нет client_id); разбор — на фикстуре по документации.
- Bit-perfect не гарантируется: ОС/драйвер могут микшировать (CoreAudio, WASAPI shared, PulseAudio/PipeWire).

## Следующий этап — идеи
- Gapless, WASAPI exclusive / hog mode, перестановка треков в плейлисте; удалить заглушку `catalog.rs`.
- Проверить витрины Qobuz кроме FR/DE; сохранять результаты `verify` в базе.

## Cassette deck layout (2026-12-20)
- Added Cassette as the eighth layout with the serialized identifier `cassette_deck`; the old `cassette` alias still resolves to 90s Hi-Fi.
- Cached, aspect-preserving album sticker compositing, graphite shell, tape window, independent rotating hubs, physical tape distribution, mechanical counter, click/drag seeking, actual spectrum and stereo peak meters.
- Added Full / Reduced / Off animation controls and five-language labels; the global reduced-motion setting freezes hubs while progress remains live.
- Responsive Unicode half-block rendering supports all eleven palettes and 16-color terminals without image-protocol uploads. Existing mini mode and audio processing are unchanged.
- Auto frame rate is 30 FPS for the deck. Geometry and cropped artwork are cached and bounded; no cassette work runs in the audio callback.
- Validation: cargo fmt check, Clippy with warnings denied, release build, five dedicated Cassette/config/UI tests passed. Full suite: 162 passed, 2 ignored, 3 failed locally. Two existing socket tests were denied by the sandbox; the unchanged file-watcher test also failed on a clean HEAD baseline. None of those tests was disabled or modified.
- Virtual playback smoke check: play, pause, seek and track/sample-rate change passed, 151 callbacks with zero underruns in the measured interval.
- Captured five frames from the real release binary's ANSI output in an isolated PTY with generated music, including embedded artwork, no artwork, pink palette, 100×30 resize, playing and paused states. Native Ghostty access and the original reference image were unavailable in this environment, so exact reference matching and native-GUI screenshots could not be verified.

## Cassette visual reference redesign
- Compared the supplied 1024×1024 reference with a fresh capture of the previous release binary. Measured the roughly 40:60 library/deck split, 560×445 cassette body (93% of the right panel), 41–518 × 35–333 printed label bounds, paper strip, central 57%-width capsule, tape window, five screws and sloped lower mechanical plate.
- Replaced the old cell-resolution shell with a physical-pixel procedural face: stepped rim, graphite grain and ridges, recessed label, aspect-preserving album crop, multilingual paper metadata, original XX technical markings, six-tooth silver hubs, wound tape and window measurement marks. No reference artwork or artist is embedded.
- Native Kitty graphics use cached static image tiles and a single moving mechanical tile; stable image IDs are reused on updates and track changes. The deck fits detected terminal cell proportions, and falls back to Unicode half-blocks for other terminals. Audio processing, motion settings, seeking, themes and localizations remain unchanged.
- Iterated against actual PTY captures: narrowed the capsule, attached the reel teeth, restored the complete lower legends with an original pixel font, stepped the shell corners, shortened the counter strip, and refined analyzer/meter positioning. Verified square and wide embedded covers, a missing cover, play/pause, seeking, color switching, and 100×30 resize with generated audio and original synthetic artwork. README captures replay real ANSI and Kitty output; a native GUI compositor was not available, so exact pixel equivalence across terminals is not claimed.
- Validation: formatting, Clippy with warnings denied and release build passed; 163 tests passed, 2 ignored, 3 unchanged local failures (two sandbox-denied socket tests and the baseline file-watcher failure). No tests were disabled. No version or release changes.
