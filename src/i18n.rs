//! Локализация интерфейса: русский и английский.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    #[default]
    Ru,
    En,
}

/// Перевод по ключу; неизвестный ключ даёт «⟨?⟩» (ловится тестом).
pub fn tr(lang: Lang, key: &str) -> &'static str {
    let (ru, en) = match key {
        // Медиатека и навигация
        "library" => ("Медиатека", "Library"),
        "artists" => ("Исполнители", "Artists"),
        "albums" => ("Альбомы", "Albums"),
        "all_tracks" => ("Все треки", "All tracks"),
        "playlists" => ("Плейлисты", "Playlists"),
        "queue" => ("Очередь", "Queue"),
        "music_folders" => ("Папки с музыкой", "Music folders"),
        "unknown_artist" => ("Неизвестный исполнитель", "Unknown artist"),
        "unknown_album" => ("Без альбома", "Unknown album"),
        "disc" => ("Диск", "Disc"),
        "new_playlist" => ("Новый плейлист…", "New playlist…"),
        "import_m3u" => ("Импорт M3U/M3U8…", "Import M3U/M3U8…"),
        "not_indexed" => ("нет в индексе", "not indexed"),
        "empty_library_hint" => (
            "Медиатека пуста. S → «Папки с музыкой», чтобы добавить папку",
            "Library is empty. S → “Music folders” to add one",
        ),
        "scanning_hint" => ("Идёт сканирование…", "Scanning…"),
        "no_audio_hint" => (
            "В папках нет аудиофайлов. Добавьте FLAC/WAV/MP3 и нажмите F5",
            "No audio files in the folders. Add FLAC/WAV/MP3 and press F5",
        ),
        "empty_list" => ("Пусто", "Empty"),
        "filter_all" => ("все", "all"),
        "tab_library" => (" 1 Медиатека ", " 1 Library "),
        "tab_info" => (" 2 Сведения ", " 2 Info "),
        "tab_queue" => (" 3 Очередь ", " 3 Queue "),
        // Сведения
        "details" => ("Сведения", "Details"),
        "artist" => ("Исполнитель", "Artist"),
        "album" => ("Альбом", "Album"),
        "track" => ("Трек", "Track"),
        "playlist" => ("Плейлист", "Playlist"),
        "disc_track" => ("Диск / трек", "Disc / track"),
        "file" => ("Файл", "File"),
        "decoder" => ("Декодер", "Decoder"),
        "bit" => ("бит", "bit"),
        "ch" => ("кан", "ch"),
        "no_cover" => ("нет обложки", "no cover"),
        "nothing_playing" => ("Ничего не играет", "Nothing playing"),
        // Транспорт
        "transport" => ("Воспроизведение", "Playback"),
        "vol" => ("Громк.", "Vol"),
        "src" => ("Исходник:", "Source:"),
        "out" => ("Вывод:", "Output:"),
        "resampler" => ("ресемплер", "resampler"),
        "no_output" => ("устройство не открыто", "device not open"),
        "hint_main" => (
            "Enter открыть/играть · Space пауза · Shift+←/→ перемотка · N/P · / поиск · A в очередь · E EQ · V компакт · S настройки · ? справка · Q выход",
            "Enter open/play · Space pause · Shift+←/→ seek · N/P · / search · A queue · E EQ · V mini · S settings · ? help · Q quit",
        ),
        // Сообщения
        "settings_error" => (
            "Ошибка в настройках, используются значения по умолчанию",
            "Settings error, using defaults",
        ),
        "file_missing" => ("Файл не найден", "File not found"),
        "root_added" => ("Папка добавлена, сканирую", "Folder added, scanning"),
        "root_removed" => ("Папка удалена из медиатеки", "Folder removed from library"),
        "rescan_started" => ("Пересканирование запущено", "Rescan started"),
        "folder_created" => ("Папка создана", "Folder created"),
        "not_a_folder" => ("Папка не существует", "Folder does not exist"),
        "added_to_queue" => ("Добавлено в очередь", "Added to queue"),
        "added_to_playlist" => ("Добавлено в плейлист", "Added to playlist"),
        "queue_end" => ("Конец очереди", "End of queue"),
        "direct_volume_note" => (
            "Direct: программная громкость отключена",
            "Direct: software volume is bypassed",
        ),
        "playback_error" => ("Ошибка воспроизведения", "Playback error"),
        "playlist_saved" => ("Плейлист сохранён", "Playlist saved"),
        "exported" => ("Экспортировано", "Exported"),
        "imported" => ("Импортировано", "Imported"),
        "missing" => ("не найдено", "missing"),
        "scanning" => ("Сканирование", "Scanning"),
        "scan_done" => ("Скан", "Scan"),
        "skipped" => ("пропущено", "skipped"),
        "preset_saved" => ("Пресет сохранён", "Preset saved"),
        "preset_deleted" => ("Пресет удалён", "Preset deleted"),
        // Поиск, ввод
        "search" => ("Поиск", "Search"),
        "hint_search" => (
            "↑↓ выбор · Enter открыть/играть · Tab трек в очередь · Esc закрыть",
            "↑↓ select · Enter open/play · Tab enqueue track · Esc close",
        ),
        "hint_prompt" => (
            "Enter — подтвердить · Esc — отмена · Tab — дополнить путь",
            "Enter confirm · Esc cancel · Tab complete path",
        ),
        "prompt_root_path" => ("Путь к папке с музыкой", "Path to music folder"),
        "prompt_create_folder" => ("Создать папку для музыки", "Create music folder"),
        "prompt_playlist_name" => ("Имя плейлиста", "Playlist name"),
        "prompt_export_path" => (
            "Экспорт M3U8 (пути относительно файла)",
            "Export M3U8 (paths relative to file)",
        ),
        "prompt_import_path" => ("Импорт M3U/M3U8: путь к файлу", "Import M3U/M3U8: file path"),
        "prompt_preset_name" => ("Имя пользовательского пресета", "User preset name"),
        "add_to_playlist" => ("Добавить в плейлист", "Add to playlist"),
        // Первый запуск
        "welcome" => ("Добро пожаловать в XX Player", "Welcome to XX Player"),
        "add_folder" => ("Добавить папку с музыкой", "Add music folder"),
        "welcome_text" => (
            "Выберите папку с музыкой. Можно добавить несколько папок; медиатека обновляется при изменении файлов.",
            "Choose a music folder. You can add several; the library updates when files change.",
        ),
        "opt_enter_path" => ("Ввести путь к существующей папке", "Enter path to an existing folder"),
        "opt_browse" => ("Выбрать папку в обзоре", "Browse for a folder"),
        "opt_create" => ("Создать новую папку для музыки", "Create a new music folder"),
        "opt_skip" => ("Пропустить", "Skip"),
        "hint_add_root" => (
            "↑↓ / 1-3 выбор · Enter · D деморежим · Esc пропустить · Q выход",
            "↑↓ / 1-3 choose · Enter · D demo · Esc skip · Q quit",
        ),
        "choose_this_folder" => ("Выбрать эту папку", "Use this folder"),
        "hint_browse" => (
            "Enter войти/выбрать · Backspace вверх · Esc отмена",
            "Enter open/select · Backspace up · Esc cancel",
        ),
        "hint_roots" => (
            "A добавить · D удалить из медиатеки · R пересканировать · F5 всё · Esc назад",
            "A add · D remove from library · R rescan · F5 all · Esc back",
        ),
        "no_roots" => ("Папок нет — нажмите A", "No folders — press A"),
        "unavailable" => ("недоступна", "unavailable"),
        // Настройки
        "settings" => ("Настройки", "Settings"),
        "hint_settings" => (
            "↑↓ выбор · ←/→ изменить · Enter действие · Esc/S закрыть",
            "↑↓ select · ←/→ change · Enter action · Esc/S close",
        ),
        "set_language" => ("Язык", "Language"),
        "set_volume" => ("Громкость", "Volume"),
        "set_device" => ("Устройство вывода", "Output device"),
        "set_mode" => ("Режим вывода", "Output mode"),
        "set_replaygain" => ("ReplayGain", "ReplayGain"),
        "set_limiter" => ("Лимитер", "Limiter"),
        "set_filter" => ("Фильтр медиатеки", "Library filter"),
        "set_bands" => ("Полос спектра", "Spectrum bands"),
        "set_fps" => ("Частота кадров", "Frame rate"),
        "set_reduce_motion" => ("Уменьшить анимацию", "Reduce motion"),
        "set_startup" => ("Стартовый режим", "Startup mode"),
        "set_folders" => ("Папки с музыкой", "Music folders"),
        "set_rescan" => ("Пересканировать всё", "Rescan all"),
        "set_import" => ("Импорт M3U/M3U8", "Import M3U/M3U8"),
        "set_demo" => ("Деморежим (анимация без звука)", "Demo mode (animation, no sound)"),
        "default_device" => ("По умолчанию", "System default"),
        "current" => ("сейчас", "current"),
        "on" => ("вкл", "on"),
        "off" => ("выкл", "off"),
        "rg_track" => ("трек", "track"),
        "rg_album" => ("альбом", "album"),
        "startup_normal" => ("Обычный", "Normal"),
        "startup_mini" => ("Компактный", "Mini"),
        "note_direct" => (
            "Direct: EQ, лимитер, ReplayGain и программная громкость отключены. Bit-perfect не гарантируется — ОС и драйвер могут микшировать или ресемплировать.",
            "Direct: EQ, limiter, ReplayGain and software volume bypassed. Not guaranteed bit-perfect — the OS/driver may mix or resample.",
        ),
        "note_device" => (
            "←/→ выбрать, Enter применить. При пропаже устройства плеер встанет на паузу и переподключится.",
            "←/→ choose, Enter apply. If the device disappears playback pauses and reconnects.",
        ),
        "note_rg" => (
            "Коррекция по тегам REPLAYGAIN_*, с защитой от клиппинга по пику. В Direct не применяется.",
            "Uses REPLAYGAIN_* tags with peak protection. Not applied in Direct.",
        ),
        "note_demo" => (
            "Декоративная анимация без файла и звука; очередь не меняется. Esc — назад.",
            "Decorative animation, no file or sound; queue untouched. Esc returns.",
        ),
        // EQ
        "equalizer" => ("Эквалайзер", "Equalizer"),
        "bypass" => ("обход", "bypass"),
        "curve" => ("АЧХ", "Response"),
        "preamp" => ("Предусиление", "Preamp"),
        "auto_preamp" => ("Авто", "Auto"),
        "total_gain" => ("Итого", "Total"),
        "bypassed_direct" => ("обход (Direct)", "bypassed (Direct)"),
        "meter_pre" => ("до DSP", "pre-DSP"),
        "meter_post" => ("после", "post"),
        "limiter" => ("Лимитер", "Limiter"),
        "direct_eq_note" => ("Direct: EQ не применяется", "Direct: EQ bypassed"),
        "band_off_nyquist" => ("Полоса отключена: на/выше Найквиста", "Band disabled: at/above Nyquist"),
        "nyquist" => ("fs/2 =", "fs/2 ="),
        "hint_eq" => (
            "←/→ полоса · ↑/↓ ±0.5 дБ · PgUp/PgDn ±3 · 0 сброс полосы · R Flat · B обход · ,/. пресет · W сохранить · X удалить · [/] предусиление · A авто · M Direct/DSP · L лимитер · Esc",
            "←/→ band · ↑/↓ ±0.5 dB · PgUp/PgDn ±3 · 0 reset band · R Flat · B bypass · ,/. preset · W save · X delete · [/] preamp · A auto · M Direct/DSP · L limiter · Esc",
        ),
        "too_small" => (
            "Окно слишком маленькое для EQ (нужно ≥ 40×8)",
            "Window too small for EQ (need ≥ 40×8)",
        ),
        "preset_flat" => ("Ровно (Flat)", "Flat"),
        "preset_rock" => ("Рок", "Rock"),
        "preset_classical" => ("Классика", "Classical"),
        "preset_jazz" => ("Джаз", "Jazz"),
        "preset_electronic" => ("Электроника", "Electronic"),
        "preset_hip_hop" => ("Хип-хоп", "Hip-hop"),
        "preset_pop" => ("Поп", "Pop"),
        "preset_metal" => ("Метал", "Metal"),
        "preset_custom" => ("Пользовательский", "Custom"),
        // Демо и компакт
        "demo_title" => ("Демо: визуализация без звука", "Demo: visuals only, no sound"),
        "demo_note" => ("Esc — вернуться", "Esc to return"),
        "demo_short" => ("ДЕМО", "DEMO"),
        // Справка
        "help" => ("Справка", "Help"),
        "log" => ("Журнал", "Log"),
        "help_nav" => ("навигация по списку", "move in list"),
        "help_enter" => ("открыть группу / включить трек", "open group / play track"),
        "help_back" => ("назад", "back"),
        "help_pause" => ("пауза / продолжить", "pause / resume"),
        "help_seek" => ("перемотка ±5 с", "seek ±5 s"),
        "help_next_prev" => ("следующий / предыдущий", "next / previous"),
        "help_volume" => ("громкость", "volume"),
        "help_search" => ("быстрый поиск", "quick search"),
        "help_add_queue" => ("добавить в очередь (трек или группу)", "add to queue (track or group)"),
        "help_add_playlist" => ("добавить в плейлист", "add to playlist"),
        "help_delete" => ("удалить из очереди/плейлиста", "remove from queue/playlist"),
        "help_export" => ("экспорт плейлиста в M3U8", "export playlist to M3U8"),
        "help_clear_queue" => ("очистить очередь", "clear queue"),
        "help_shuffle_repeat" => ("перемешивание / повтор off-all-one", "shuffle / repeat off-all-one"),
        "help_filter" => ("фильтр: все / FLAC / Hi-Res", "filter: all / FLAC / Hi-Res"),
        "help_tab" => ("вкладки на узком экране", "tabs on narrow screens"),
        "help_rescan" => ("пересканировать медиатеку", "rescan library"),
        "help_eq" => ("эквалайзер", "equalizer"),
        "help_mini" => ("компактный режим", "mini mode"),
        "help_settings" => ("настройки", "settings"),
        "help_help" => ("эта справка", "this help"),
        "help_quit" => ("выход", "quit"),

        // Этап 3–4: разделы настроек
        "sec_library" => ("Медиатека", "Library"),
        "sec_sound" => ("Звук", "Sound"),
        "sec_appearance" => ("Внешний вид", "Appearance"),
        "sec_visualizer" => ("Визуализатор", "Visualizer"),
        "sec_covers" => ("Обложки", "Covers"),
        "sec_online" => ("Онлайн-поиск", "Online search"),
        "sec_controls" => ("Управление", "Controls"),
        "set_color" => ("Цвет", "Color"),
        "set_layout" => ("Оформление", "Layout"),
        "set_images" => ("Изображения", "Images"),
        "set_vinyl_motion" => ("Вращение винила", "Vinyl motion"),
        "set_auto_scan" => ("Автосканирование (слежение за папками)", "Auto-scan (watch folders)"),
        "set_import_dir" => ("Папка импорта", "Import folder"),
        "set_covers_online" => ("Загрузка обложек из сети", "Download covers online"),
        "set_cache_limit" => ("Размер кэша обложек", "Cover cache size"),
        "set_cache_clear" => ("Очистить кэш обложек", "Clear cover cache"),
        "set_network" => ("Сеть (онлайн-поиск и обложки)", "Network (online search and covers)"),
        "set_contact" => ("Контакт для User-Agent", "User-Agent contact"),
        "set_country" => ("Страна", "Country"),
        "set_jamendo_key" => ("Ключ Jamendo (client_id)", "Jamendo key (client_id)"),
        "set_reset_hotkeys" => ("Сбросить клавиши", "Reset hotkeys"),
        "set_reset_all" => ("Сбросить все настройки", "Reset all settings"),
        "color_cyan" => ("Циан", "Cyan"),
        "color_green" => ("Зелёный", "Green"),
        "color_black" => ("Чёрный", "Black"),
        "layout_vinyl" => ("Винил", "Vinyl"),
        "layout_hifi" => ("Hi‑Fi 90-х", "90s Hi‑Fi"),
        "layout_minimal" => ("Минимал", "Minimal"),
        "motion_auto" => ("авто (статично там, где мерцает)", "auto (static where it flickers)"),
        "motion_frames" => ("кадры", "frames"),
        "motion_static" => ("статично, вращается этикетка", "static, label spins"),
        "img_halfblocks" => ("полублоки", "half-blocks"),
        "img_text" => ("текст-арт", "text art"),
        "auto" => ("авто", "auto"),
        "default" => ("по умолчанию", "default"),
        "not_set" => ("не задано", "not set"),
        "key_set" => ("ключ задан", "key set"),
        "needs_key" => ("нужен ключ", "needs a key"),
        "network_off" => ("сеть выключена", "network off"),
        "variants" => ("вариантов", "options"),
        "press_key" => ("нажмите клавишу…", "press a key…"),
        "key_conflict" => ("Конфликт клавиш", "Key conflict"),
        "key_invalid" => ("Недопустимое значение", "Invalid value"),
        "key_reserved" => (
            "Клавиша зарезервирована для навигации",
            "Key is reserved for navigation",
        ),
        "hotkeys_reset" => ("Клавиши сброшены", "Hotkeys reset"),
        "reset_confirm" => (
            "Enter ещё раз — сбросить все настройки",
            "Press Enter again to reset all settings",
        ),
        "reset_confirm_short" => ("Enter — подтвердить", "Enter to confirm"),
        "settings_reset_done" => ("Настройки сброшены", "Settings reset"),
        "note_images" => (
            "Авто: Kitty/Sixel/iTerm2 по ответу терминала, иначе полублоки. Текст-арт и «выкл» работают везде.",
            "Auto: Kitty/Sixel/iTerm2 by terminal reply, else half-blocks. Text art and off work everywhere.",
        ),
        "note_vinyl_motion" => (
            "Sixel/iTerm2 перерисовывают картинку целиком и мерцают — там «авто» оставляет обложку неподвижной.",
            "Sixel/iTerm2 redraw the whole image and flicker — “auto” keeps the cover still there.",
        ),
        "note_network" => (
            "Сеть выключена по умолчанию. Обложки: MusicBrainz + Cover Art Archive; аудиофайлы не изменяются.",
            "Network is off by default. Covers: MusicBrainz + Cover Art Archive; audio files are never modified.",
        ),
        "note_contact" => (
            "Идёт в User-Agent запросов к MusicBrainz (их правило). Пусто — общий адрес проекта.",
            "Sent in the MusicBrainz User-Agent (their rule). Empty — the project's shared address.",
        ),
        "note_jamendo" => (
            "Jamendo требует client_id; хранится только в ваших настройках или JAMENDO_CLIENT_ID.",
            "Jamendo needs a client_id; kept only in your settings or JAMENDO_CLIENT_ID.",
        ),
        "note_providers" => (
            "Без ключей: медиатека, MusicBrainz, ссылки из метаданных и переходы в магазины.",
            "Keyless: library, MusicBrainz, metadata links and store jumps.",
        ),
        "note_hotkey" => ("Enter — назначить новую клавишу", "Enter to assign a new key"),
        "note_hotkey_capture" => (
            "Нажмите комбинацию · Backspace — по умолчанию · Esc — отмена",
            "Press a combination · Backspace — default · Esc — cancel",
        ),
        "note_reset" => (
            "Медиатека, плейлисты и папки сохраняются",
            "Library, playlists and folders are kept",
        ),
        // Обложки
        "cover" => ("Обложка", "Cover"),
        "cover_src_manual" => ("выбрана вручную", "chosen manually"),
        "cover_src_tag" => ("из тегов", "from tags"),
        "cover_src_folder" => ("файл в папке", "folder image"),
        "cover_src_cache" => ("кэш", "cache"),
        "cover_src_none" => ("нет", "none"),
        "cover_src_ambiguous" => ("несколько вариантов — M → выбрать", "several matches — M to choose"),
        "cover_cache_cleared" => ("Кэш обложек очищен", "Cover cache cleared"),
        "cover_choose_title" => (
            "Выбор обложки (релиз MusicBrainz)",
            "Choose cover (MusicBrainz release)",
        ),
        "cover_no_candidates" => (
            "Вариантов нет — включите сеть или выберите файл",
            "No candidates — enable network or pick a file",
        ),
        // Меню «Ещё»
        "more" => ("Ещё", "More"),
        "more_flac" => ("Найти FLAC ↗", "Find FLAC ↗"),
        "more_cover_choose" => ("Выбрать обложку…", "Choose cover…"),
        "more_cover_file" => ("Обложка из файла…", "Cover from file…"),
        "more_cover_placeholder" => ("Без обложки (заглушка)", "No cover (placeholder)"),
        "more_import_file" => ("Импортировать скачанный файл…", "Import downloaded file…"),
        "more_rescan_import" => ("Пересканировать папку импорта", "Rescan import folder"),
        // Импорт
        "import_failed" => ("Импорт не выполнен", "Import failed"),
        "import_no_dir" => (
            "Не задана папка импорта и нет папок медиатеки",
            "No import folder and no library folders",
        ),
        "import_nothing_new" => ("Новых файлов нет", "No new files"),
        "clipboard_failed" => ("Буфер обмена недоступен", "Clipboard unavailable"),
        // Поиск FLAC
        "flac_title" => ("Найти FLAC ↗", "Find FLAC ↗"),
        "flac_field" => ("Трек, исполнитель или альбом", "Track, artist or album"),
        "flac_placeholder" => ("Трек, исполнитель или альбом", "Track, artist or album"),
        "flac_tab_releases" => (" Сборники и альбомы ", " Compilations & albums "),
        "flac_tab_tracks" => (" Треки ", " Tracks "),
        "flac_page" => ("стр.", "page"),
        "flac_offline" => (
            "офлайн: доступны медиатека и переходы в магазины",
            "offline: library and store jumps only",
        ),
        "flac_typing" => ("ввод…", "typing…"),
        "flac_loading" => ("загрузка", "loading"),
        "flac_nothing" => ("Ничего не найдено", "Nothing found"),
        "flac_empty_hint" => (
            "Введите запрос. Порядок: альбомы/сборники с треком → треки → магазины.",
            "Type a query. Order: albums/compilations with the track → tracks → stores.",
        ),
        "flac_enter_hint" => (
            "Enter без выбора — искать и выделить лучший результат",
            "Enter with no selection — search and highlight the best",
        ),
        "flac_keys" => (
            "↑↓ выбор · Enter открыть · Tab вкладка · PgUp/PgDn стр. · ^Y ссылка · ^K запрос · ^T треки · ^O Qobuz · ^F/^B/^R/^P/^L фильтры · Esc",
            "↑↓ select · Enter open · Tab tab · PgUp/PgDn page · ^Y link · ^K query · ^T tracks · ^O Qobuz · ^F/^B/^R/^P/^L filters · Esc",
        ),
        "flac_price" => ("цена", "price"),
        "flac_price_all" => ("любая", "any"),
        "flac_price_free" => ("бесплатно", "free"),
        "flac_price_paid" => ("платно", "paid"),
        "flac_any_country" => ("любая", "any"),
        "filter_confirmed" => ("Только подтверждённый FLAC", "Confirmed FLAC only"),
        "flac_no_link" => ("У результата нет ссылки", "Result has no link"),
        "flac_no_release" => ("Это не релиз MusicBrainz", "Not a MusicBrainz release"),
        "flac_opened" => ("Открыто в браузере", "Opened in browser"),
        "flac_opened_catalog" => (
            "Открыт каталог; скопируйте запрос (^K)",
            "Catalog opened; copy the query (^K)",
        ),
        "flac_open_refused" => ("Ссылка не открыта", "Link not opened"),
        "flac_copied_link" => ("Ссылка скопирована", "Link copied"),
        "flac_copied_query" => ("Запрос скопирован", "Query copied"),
        "flac_copy_hint" => (
            "проверенного поиска нет: ^K копирует запрос",
            "no verified search: ^K copies the query",
        ),
        // Действия (горячие клавиши)
        "act_play_pause" => ("Пауза / продолжить", "Pause / resume"),
        "act_seek_back" => ("Назад 5 с", "Back 5 s"),
        "act_seek_forward" => ("Вперёд 5 с", "Forward 5 s"),
        "act_volume_up" => ("Громче", "Volume up"),
        "act_volume_down" => ("Тише", "Volume down"),
        "act_next" => ("Следующий трек", "Next track"),
        "act_prev" => ("Предыдущий трек", "Previous track"),
        "act_search" => ("Быстрый поиск", "Quick search"),
        "act_flac_search" => ("Найти FLAC ↗", "Find FLAC ↗"),
        "act_more" => ("Меню «Ещё»", "“More” menu"),
        "act_add_queue" => ("В очередь", "Add to queue"),
        "act_add_playlist" => ("В плейлист", "Add to playlist"),
        "act_delete" => ("Удалить из очереди/плейлиста", "Remove from queue/playlist"),
        "act_export" => ("Экспорт плейлиста M3U8", "Export playlist M3U8"),
        "act_clear_queue" => ("Очистить очередь", "Clear queue"),
        "act_repeat" => ("Повтор", "Repeat"),
        "act_shuffle" => ("Перемешивание", "Shuffle"),
        "act_filter" => ("Фильтр все/FLAC/Hi-Res", "Filter all/FLAC/Hi-Res"),
        "act_rescan" => ("Пересканировать", "Rescan"),
        "act_eq" => ("Эквалайзер", "Equalizer"),
        "act_mini" => ("Компактный режим", "Mini mode"),
        "act_settings" => ("Настройки", "Settings"),
        "act_help" => ("Справка", "Help"),
        "act_cycle_color" => ("Следующий цвет", "Next color"),
        "act_cycle_layout" => ("Следующее оформление", "Next layout"),
        "act_quit" => ("Выход", "Quit"),
        _ => ("⟨?⟩", "⟨?⟩"),
    };
    match lang {
        Lang::Ru => ru,
        Lang::En => en,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_actions_and_sections_translated() {
        for a in crate::ui::hotkeys::ACTIONS {
            assert_ne!(tr(Lang::Ru, &format!("act_{}", a.id())), "⟨?⟩", "{a:?}");
        }
        for (s, _) in crate::ui::keys::SECTIONS {
            assert_ne!(tr(Lang::En, s.key()), "⟨?⟩");
        }
    }

    #[test]
    fn all_presets_translated() {
        for p in &crate::audio::eq::EQ_PRESETS {
            let k = format!("preset_{}", p.id);
            assert_ne!(tr(Lang::Ru, &k), k);
            assert_ne!(tr(Lang::En, &k), k);
        }
    }
}
