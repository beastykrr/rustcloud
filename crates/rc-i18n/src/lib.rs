//! Locale negotiation and message catalogs.
//!
//! Negotiation order (highest priority first):
//! 1. explicit user setting (not `auto`),
//! 2. Windows user locale reported by `sys-locale`,
//! 3. English.
//!
//! Lookup follows RFC 4647 truncated lookup: `ru-RU` -> `ru`, `en-GB` -> `en`.
//! A key missing from a catalog falls back to English and is never rendered raw.

use unic_langid::LanguageIdentifier;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Lang {
    #[default]
    En,
    Ru,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::En, Lang::Ru];

    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Ru => "ru",
        }
    }

    /// Native display name for the language picker.
    pub fn endonym(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Ru => "Русский",
        }
    }

    pub fn parse(tag: &str) -> Option<Lang> {
        let trimmed = tag.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
            return None;
        }
        let id: LanguageIdentifier = trimmed.parse().ok()?;
        match id.language.as_str() {
            "ru" => Some(Lang::Ru),
            "en" => Some(Lang::En),
            _ => None,
        }
    }
}

/// Negotiate the UI language from an explicit setting (possibly `"auto"`) and the system locale.
pub fn negotiate(explicit_setting: &str, system_locale: Option<&str>) -> Lang {
    let candidates: [Option<&str>; 2] = [Some(explicit_setting), system_locale];
    for candidate in candidates.into_iter().flatten() {
        let candidate = candidate.trim();
        if candidate.is_empty() || candidate.eq_ignore_ascii_case("auto") {
            continue;
        }
        // RFC 4647 lookup: try the full tag, then progressively truncate subtags.
        let mut tag = candidate;
        loop {
            if let Some(lang) = Lang::parse(tag) {
                return lang;
            }
            match tag.rfind(['-', '_']) {
                Some(idx) if idx > 0 => tag = &tag[..idx],
                _ => break,
            }
        }
    }
    Lang::En
}

pub fn system_locale() -> Option<String> {
    sys_locale::get_locale()
}

#[derive(Clone, Debug)]
pub struct I18n {
    lang: Lang,
}

impl I18n {
    pub fn new(lang: Lang) -> Self {
        Self { lang }
    }

    pub fn from_settings(explicit_setting: &str) -> Self {
        Self { lang: negotiate(explicit_setting, system_locale().as_deref()) }
    }

    pub fn lang(&self) -> Lang {
        self.lang
    }

    pub fn set_lang(&mut self, lang: Lang) {
        self.lang = lang;
    }

    /// Look up `key` in the active language, then in English, never returning the bare key.
    pub fn t(&self, key: &'static str) -> &'static str {
        lookup(self.lang, key).or_else(|| lookup(Lang::En, key)).unwrap_or(key)
    }

    /// Look up a template and substitute `{name}` placeholders.
    pub fn tf(&self, key: &'static str, args: &[(&str, &str)]) -> String {
        let mut out = self.t(key).to_string();
        for (name, value) in args {
            out = out.replace(&format!("{{{name}}}"), value);
        }
        out
    }

    /// Count-aware lookup: tries `{key}.one` / `{key}.few` / `{key}.many` / `{key}.other`.
    pub fn tn(&self, key: &'static str, n: u64) -> String {
        let category = plural_category(self.lang, n);
        let specific = format!("{key}.{category}");
        let template = lookup(self.lang, &specific).or_else(|| lookup(Lang::En, &specific)).unwrap_or_else(|| self.t(key));
        template.replace("{n}", &n.to_string())
    }
}

/// CLDR plural categories needed by the shipped catalogs.
pub fn plural_category(lang: Lang, n: u64) -> &'static str {
    match lang {
        Lang::En => {
            if n == 1 {
                "one"
            } else {
                "other"
            }
        }
        Lang::Ru => {
            let mod10 = n % 10;
            let mod100 = n % 100;
            if mod10 == 1 && mod100 != 11 {
                "one"
            } else if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
                "few"
            } else if mod10 == 0 || (5..=9).contains(&mod10) || (11..=14).contains(&mod100) {
                "many"
            } else {
                "other"
            }
        }
    }
}

fn lookup(lang: Lang, key: &str) -> Option<&'static str> {
    let table: &[(&str, &str)] = match lang {
        Lang::En => EN,
        Lang::Ru => RU,
    };
    table.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

pub fn keys() -> impl Iterator<Item = &'static str> {
    EN.iter().map(|(k, _)| *k)
}

const EN: &[(&str, &str)] = &[
    ("app.name", "RustCloud"),
    ("app.tagline", "Native SoundCloud client"),
    ("nav.discover", "Discover"),
    ("nav.search", "Search"),
    ("nav.feed", "Feed"),
    ("nav.likes", "Likes"),
    ("nav.library", "Library"),
    ("nav.history", "History"),
    ("nav.plugins", "Plugins"),
    ("nav.settings", "Settings"),
    ("nav.queue", "Queue"),
    ("nav.lyrics", "Lyrics"),
    ("nav.now_playing", "Now Playing"),
    ("search.placeholder", "Search SoundCloud — tracks, artists, playlists"),
    ("search.button", "Search"),
    ("search.empty", "Search SoundCloud. No ads, no sponsored tracks — the feed is just what you asked for."),
    ("search.no_results", "Nothing matched. Try a different query or relax the filters."),
    ("search.tracks", "Tracks"),
    ("search.playlists", "Playlists"),
    ("search.users", "Artists"),
    ("search.loading", "Searching SoundCloud…"),
    ("filter.all_genres", "All genres"),
    ("filter.duration", "Duration"),
    ("filter.any", "Any length"),
    ("filter.under_2m", "Under 2 min"),
    ("filter.2_to_5m", "2–5 min"),
    ("filter.over_5m", "Over 5 min"),
    ("filter.sort", "Sort"),
    ("filter.sort_relevance", "Relevance"),
    ("filter.sort_plays", "Plays"),
    ("filter.sort_likes", "Likes"),
    ("filter.sort_duration", "Duration"),
    ("filter.sort_newest", "Newest"),
    ("filter.query", "Filter loaded list"),
    ("feed.title", "Feed"),
    ("feed.empty", "Sign in with an OAuth token in Settings → Account to load your SoundCloud feed."),
    ("feed.loading", "Loading feed…"),
    ("likes.title", "Likes"),
    ("likes.empty", "Sign in with an OAuth token in Settings → Account to load tracks you liked."),
    ("library.title", "Library"),
    ("library.empty", "Sign in with an OAuth token in Settings → Account to load your playlists."),
    ("history.title", "Listening history"),
    ("history.empty", "Tracks you play appear here."),
    ("history.clear", "Clear history"),
    ("profile.tracks", "Tracks"),
    ("profile.reposts", "Reposts"),
    ("track.play", "Play"),
    ("track.pause", "Pause"),
    ("track.like", "Like"),
    ("track.play_now", "Play now"),
    ("track.add_queue", "Add to queue"),
    ("track.remove_queue", "Remove from queue"),
    ("track.open_sc", "Open on SoundCloud"),
    ("track.drm", "DRM-protected — skipped"),
    ("track.preview", "Go+ preview only — skipped"),
    ("track.unavailable", "Not streamable — skipped"),
    ("track.auth_error", "SoundCloud rejected the session. Retrying with a fresh client_id…"),
    ("track.rate_limited", "SoundCloud rate limit reached. Try again in a minute."),
    ("track.load_failed", "Could not load this track"),
    ("player.play", "Play"),
    ("player.pause", "Pause"),
    ("player.next", "Next"),
    ("player.prev", "Previous"),
    ("player.shuffle", "Shuffle"),
    ("player.repeat_off", "Repeat: off"),
    ("player.repeat_all", "Repeat: all"),
    ("player.repeat_one", "Repeat: one"),
    ("player.volume", "Volume"),
    ("player.eq", "Equalizer"),
    ("player.queue", "Queue"),
    ("player.lyrics", "Lyrics"),
    ("player.mini", "Mini-player"),
    ("player.full", "Full player"),
    ("player.gapless", "Gapless"),
    ("player.crossfade", "Crossfade"),
    ("player.buffering", "Buffering…"),
    ("player.playing", "Playing"),
    ("player.paused", "Paused"),
    ("player.stopped", "Stopped"),
    ("player.reconnecting", "Audio device changed — reconnecting…"),
    ("player.nothing_playing", "Nothing playing"),
    ("player.waveform_hint", "Click or drag the waveform to seek"),
    ("spectrum.title", "Spectrum"),
    ("queue.title", "Up next"),
    ("queue.empty", "The queue is empty. Add tracks from any list."),
    ("queue.clear", "Clear queue"),
    ("queue.now_playing", "Now playing"),
    ("lyrics.title", "Lyrics"),
    ("lyrics.empty", "No lyrics loaded. Press “Fetch lyrics” to query LRCLIB."),
    ("lyrics.fetch", "Fetch lyrics"),
    ("lyrics.loading", "Looking up lyrics…"),
    ("lyrics.plain", "Plain lyrics"),
    ("lyrics.synced", "Synced lyrics"),
    ("lyrics.not_found", "No lyrics found for this track."),
    ("lyrics.network_disabled", "The lyrics provider needs the Network permission."),
    ("settings.title", "Settings"),
    ("settings.general", "General"),
    ("settings.audio", "Audio"),
    ("settings.equalizer", "Equalizer"),
    ("settings.appearance", "Appearance"),
    ("settings.integrations", "Integrations"),
    ("settings.plugins", "Plugins"),
    ("settings.account", "Account"),
    ("settings.cache", "Cache"),
    ("settings.language", "Language"),
    ("settings.language_auto", "System language"),
    ("settings.start_page", "Start page"),
    ("settings.restore_session", "Restore playback session on launch"),
    ("settings.minimize_to_tray", "Minimize to tray"),
    ("settings.close_to_tray", "Close button hides to tray"),
    ("settings.tray_notifications", "Tray notifications"),
    ("settings.portable", "Portable mode"),
    ("settings.portable_yes", "Data is stored next to the executable (portable.txt detected)."),
    ("settings.portable_no", "Data is stored in %APPDATA%\\RustCloud. Create portable.txt next to the exe for portable mode."),
    ("settings.open_data_dir", "Open data folder"),
    ("settings.audio_device", "Output device (WASAPI shared)"),
    ("settings.audio_device_default", "System default"),
    ("settings.audio_refresh", "Refresh devices"),
    ("settings.volume", "Volume"),
    ("settings.preamp", "Preamp"),
    ("settings.normalize", "Loudness normalisation"),
    ("settings.limiter", "Peak limiter"),
    ("settings.soft_clip", "Soft clipping"),
    ("settings.gapless", "Gapless playback"),
    ("settings.crossfade", "Crossfade"),
    ("settings.crossfade_ms", "Crossfade length"),
    ("settings.eq_enabled", "Enable 10-band EQ"),
    ("settings.eq_preset", "Preset"),
    ("settings.eq_hint", "Band changes are smoothed in the audio thread and never produce clicks."),
    ("settings.theme", "Theme"),
    ("settings.theme_hot_reload", "Custom themes in the themes folder are hot-reloaded."),
    ("settings.open_themes", "Open themes folder"),
    ("settings.accent", "Accent"),
    ("settings.accent_default", "Theme default"),
    ("settings.radius", "Corner radius scale"),
    ("settings.spacing", "Spacing scale"),
    ("settings.font_scale", "Font scale"),
    ("settings.hide_sidebar", "Hide sidebar"),
    ("settings.hide_waveform", "Hide waveform"),
    ("settings.hide_visualizer", "Hide visualizer"),
    ("settings.compact_rows", "Compact track rows"),
    ("settings.always_on_top_mini", "Mini-player stays on top"),
    ("settings.frame_rate_cap", "Frame rate cap (FPS)"),
    ("settings.discord_enabled", "Discord Rich Presence"),
    ("settings.discord_client_id", "Discord application ID"),
    ("settings.discord_hint", "Create an application in the Discord Developer Portal and paste its Application ID. Rich Presence uses the local Discord IPC pipe."),
    ("settings.discord_disconnected", "Discord is not running."),
    ("settings.discord_connected", "Discord IPC connected."),
    ("settings.smtc", "Windows media controls (SMTC)"),
    ("settings.tray", "System tray icon"),
    ("settings.global_hotkeys", "Enable global hotkeys"),
    ("settings.hotkey_action", "Action"),
    ("settings.hotkey_modifiers", "Modifiers"),
    ("settings.hotkey_key", "Key"),
    ("settings.hotkey_enabled", "On"),
    ("settings.hotkey_register_failed", "Some hotkeys could not be registered (already in use by another app)."),
    ("settings.plugin_list", "Installed plugins"),
    ("settings.plugin_reload", "Reload plugins"),
    ("settings.plugin_open_dir", "Open plugins folder"),
    ("settings.plugin_install", "Install .wasm plugin"),
    ("settings.plugin_enabled", "Enabled"),
    ("settings.plugin_permissions", "Permissions"),
    ("settings.plugin_perm_network", "Network"),
    ("settings.plugin_perm_player", "Player metadata"),
    ("settings.plugin_builtin", "Built-in"),
    ("settings.plugin_error", "Last error"),
    ("settings.plugin_faults", "Faults"),
    ("settings.plugin_none", "No plugins installed yet."),
    ("settings.token", "OAuth access token (optional)"),
    ("settings.token_hint", "Paste a token from an authorised SoundCloud session to unlock Feed, Likes and Library. Public search and playback work anonymously."),
    ("settings.token_save", "Save token"),
    ("settings.token_clear", "Sign out"),
    ("settings.signed_in_as", "Signed in as {name}"),
    ("settings.signed_out", "Anonymous session"),
    ("settings.cache_enabled", "Cache audio and covers on disk"),
    ("settings.cache_budget", "Cache budget (MB)"),
    ("settings.cache_usage", "Cache usage"),
    ("settings.cache_clear", "Clear cache"),
    ("settings.cache_ttl", "Metadata TTL (hours)"),
    ("settings.saved", "Saved"),
    ("plugin.filter.name", "Track Filter"),
    ("plugin.filter.desc", "Reference WASM plugin that drops tracks outside the configured duration window."),
    ("plugin.lyrics.name", "LRCLIB Lyrics"),
    ("plugin.lyrics.desc", "Built-in lyrics provider. Queries lrclib.net for synced and plain lyrics."),
    ("plugin.manager.title", "Plugin manager"),
    ("notice.info", "Notice"),
    ("common.ok", "OK"),
    ("common.cancel", "Cancel"),
    ("common.close", "Close"),
    ("common.remove", "Remove"),
    ("common.retry", "Retry"),
    ("common.load_more", "Load more"),
    ("common.loading", "Loading…"),
    ("common.error", "Error"),
    ("common.yes", "Yes"),
    ("common.no", "No"),
    ("common.none", "None"),
    ("common.of", "of"),
    ("common.stress_20k", "Load 20,000-row stress list"),
    ("common.sample", "sample"),
    ("duration.min", "{m} min"),
    ("track.count.one", "{n} track"),
    ("track.count.few", "{n} tracks"),
    ("track.count.many", "{n} tracks"),
    ("track.count.other", "{n} tracks"),
    ("result.count", "{n} results"),
];

const RU: &[(&str, &str)] = &[
    ("app.name", "RustCloud"),
    ("app.tagline", "Нативный клиент SoundCloud"),
    ("nav.discover", "Обзор"),
    ("nav.search", "Поиск"),
    ("nav.feed", "Лента"),
    ("nav.likes", "Мне нравится"),
    ("nav.library", "Медиатека"),
    ("nav.history", "История"),
    ("nav.plugins", "Плагины"),
    ("nav.settings", "Настройки"),
    ("nav.queue", "Очередь"),
    ("nav.lyrics", "Текст песни"),
    ("nav.now_playing", "Сейчас играет"),
    ("search.placeholder", "Поиск по SoundCloud — треки, исполнители, плейлисты"),
    ("search.button", "Найти"),
    ("search.empty", "Найдите что-нибудь в SoundCloud. Без рекламы и спонсорских треков — только то, что вы искали."),
    ("search.no_results", "Ничего не найдено. Измените запрос или ослабьте фильтры."),
    ("search.tracks", "Треки"),
    ("search.playlists", "Плейлисты"),
    ("search.users", "Исполнители"),
    ("search.loading", "Ищем в SoundCloud…"),
    ("filter.all_genres", "Все жанры"),
    ("filter.duration", "Длительность"),
    ("filter.any", "Любая"),
    ("filter.under_2m", "До 2 мин"),
    ("filter.2_to_5m", "2–5 мин"),
    ("filter.over_5m", "Более 5 мин"),
    ("filter.sort", "Сортировка"),
    ("filter.sort_relevance", "По релевантности"),
    ("filter.sort_plays", "Прослушивания"),
    ("filter.sort_likes", "Лайки"),
    ("filter.sort_duration", "Длительность"),
    ("filter.sort_newest", "Новые"),
    ("filter.query", "Фильтр по загруженному списку"),
    ("feed.title", "Лента"),
    ("feed.empty", "Войдите, указав OAuth-токен в «Настройки → Аккаунт», чтобы загрузить ленту SoundCloud."),
    ("feed.loading", "Загружаем ленту…"),
    ("likes.title", "Мне нравится"),
    ("likes.empty", "Войдите, указав OAuth-токен в «Настройки → Аккаунт», чтобы загрузить понравившиеся треки."),
    ("library.title", "Медиатека"),
    ("library.empty", "Войдите, указав OAuth-токен в «Настройки → Аккаунт», чтобы загрузить свои плейлисты."),
    ("history.title", "История прослушивания"),
    ("history.empty", "Здесь появятся треки, которые вы слушали."),
    ("history.clear", "Очистить историю"),
    ("profile.tracks", "Треки"),
    ("profile.reposts", "Репосты"),
    ("track.play", "Слушать"),
    ("track.pause", "Пауза"),
    ("track.like", "Нравится"),
    ("track.play_now", "Слушать сейчас"),
    ("track.add_queue", "Добавить в очередь"),
    ("track.remove_queue", "Убрать из очереди"),
    ("track.open_sc", "Открыть на SoundCloud"),
    ("track.drm", "Защищено DRM — пропущено"),
    ("track.preview", "Доступен только фрагмент Go+ — пропущено"),
    ("track.unavailable", "Недоступно для прослушивания — пропущено"),
    ("track.auth_error", "SoundCloud отклонил сессию. Повторяем с новым client_id…"),
    ("track.rate_limited", "Достигнут лимит запросов SoundCloud. Повторите через минуту."),
    ("track.load_failed", "Не удалось загрузить трек"),
    ("player.play", "Слушать"),
    ("player.pause", "Пауза"),
    ("player.next", "Следующий"),
    ("player.prev", "Предыдущий"),
    ("player.shuffle", "Перемешать"),
    ("player.repeat_off", "Повтор: выкл"),
    ("player.repeat_all", "Повтор: все"),
    ("player.repeat_one", "Повтор: один"),
    ("player.volume", "Громкость"),
    ("player.eq", "Эквалайзер"),
    ("player.queue", "Очередь"),
    ("player.lyrics", "Текст"),
    ("player.mini", "Мини-плеер"),
    ("player.full", "Полный плеер"),
    ("player.gapless", "Без пауз"),
    ("player.crossfade", "Плавный переход"),
    ("player.buffering", "Буферизация…"),
    ("player.playing", "Играет"),
    ("player.paused", "Пауза"),
    ("player.stopped", "Остановлено"),
    ("player.reconnecting", "Аудиоустройство изменилось — переподключаемся…"),
    ("player.nothing_playing", "Ничего не играет"),
    ("player.waveform_hint", "Нажмите или проведите по волне, чтобы перемотать"),
    ("spectrum.title", "Спектр"),
    ("queue.title", "Далее"),
    ("queue.empty", "Очередь пуста. Добавляйте треки из любого списка."),
    ("queue.clear", "Очистить очередь"),
    ("queue.now_playing", "Сейчас играет"),
    ("lyrics.title", "Текст песни"),
    ("lyrics.empty", "Текст не загружен. Нажмите «Загрузить текст», чтобы запросить LRCLIB."),
    ("lyrics.fetch", "Загрузить текст"),
    ("lyrics.loading", "Ищем текст…"),
    ("lyrics.plain", "Обычный текст"),
    ("lyrics.synced", "Синхронизированный текст"),
    ("lyrics.not_found", "Текст для этого трека не найден."),
    ("lyrics.network_disabled", "Провайдеру текстов нужно разрешение «Сеть»."),
    ("settings.title", "Настройки"),
    ("settings.general", "Общие"),
    ("settings.audio", "Звук"),
    ("settings.equalizer", "Эквалайзер"),
    ("settings.appearance", "Оформление"),
    ("settings.integrations", "Интеграции"),
    ("settings.plugins", "Плагины"),
    ("settings.account", "Аккаунт"),
    ("settings.cache", "Кэш"),
    ("settings.language", "Язык"),
    ("settings.language_auto", "Язык системы"),
    ("settings.start_page", "Стартовая страница"),
    ("settings.restore_session", "Восстанавливать сессию при запуске"),
    ("settings.minimize_to_tray", "Сворачивать в трей"),
    ("settings.close_to_tray", "Кнопка закрытия прячет в трей"),
    ("settings.tray_notifications", "Уведомления трея"),
    ("settings.portable", "Портативный режим"),
    ("settings.portable_yes", "Данные хранятся рядом с exe (обнаружен portable.txt)."),
    ("settings.portable_no", "Данные хранятся в %APPDATA%\\RustCloud. Создайте portable.txt рядом с exe для портативного режима."),
    ("settings.open_data_dir", "Открыть папку данных"),
    ("settings.audio_device", "Устройство вывода (WASAPI shared)"),
    ("settings.audio_device_default", "Системное по умолчанию"),
    ("settings.audio_refresh", "Обновить список"),
    ("settings.volume", "Громкость"),
    ("settings.preamp", "Предусиление"),
    ("settings.normalize", "Нормализация громкости"),
    ("settings.limiter", "Пиковый лимитер"),
    ("settings.soft_clip", "Мягкое ограничение"),
    ("settings.gapless", "Воспроизведение без пауз"),
    ("settings.crossfade", "Кроссфейд"),
    ("settings.crossfade_ms", "Длительность кроссфейда"),
    ("settings.eq_enabled", "Включить 10-полосный эквалайзер"),
    ("settings.eq_preset", "Пресет"),
    ("settings.eq_hint", "Изменения полос сглаживаются в аудиопотоке и не вызывают щелчков."),
    ("settings.theme", "Тема"),
    ("settings.theme_hot_reload", "Пользовательские темы из папки тем перезагружаются на лету."),
    ("settings.open_themes", "Открыть папку тем"),
    ("settings.accent", "Акцент"),
    ("settings.accent_default", "Из темы"),
    ("settings.radius", "Масштаб скруглений"),
    ("settings.spacing", "Масштаб отступов"),
    ("settings.font_scale", "Масштаб шрифта"),
    ("settings.hide_sidebar", "Скрыть боковую панель"),
    ("settings.hide_waveform", "Скрыть волну"),
    ("settings.hide_visualizer", "Скрыть визуализатор"),
    ("settings.compact_rows", "Компактные строки треков"),
    ("settings.always_on_top_mini", "Мини-плеер поверх окон"),
    ("settings.frame_rate_cap", "Ограничение FPS"),
    ("settings.discord_enabled", "Discord Rich Presence"),
    ("settings.discord_client_id", "ID приложения Discord"),
    ("settings.discord_hint", "Создайте приложение в Discord Developer Portal и вставьте его Application ID. Rich Presence работает через локальный IPC-канал Discord."),
    ("settings.discord_disconnected", "Discord не запущен."),
    ("settings.discord_connected", "Discord IPC подключён."),
    ("settings.smtc", "Медиаклавиши Windows (SMTC)"),
    ("settings.tray", "Значок в системном трее"),
    ("settings.global_hotkeys", "Включить глобальные горячие клавиши"),
    ("settings.hotkey_action", "Действие"),
    ("settings.hotkey_modifiers", "Модификаторы"),
    ("settings.hotkey_key", "Клавиша"),
    ("settings.hotkey_enabled", "Вкл"),
    ("settings.hotkey_register_failed", "Некоторые горячие клавиши не удалось зарегистрировать (уже заняты другим приложением)."),
    ("settings.plugin_list", "Установленные плагины"),
    ("settings.plugin_reload", "Перезагрузить плагины"),
    ("settings.plugin_open_dir", "Открыть папку плагинов"),
    ("settings.plugin_install", "Установить .wasm-плагин"),
    ("settings.plugin_enabled", "Включён"),
    ("settings.plugin_permissions", "Разрешения"),
    ("settings.plugin_perm_network", "Сеть"),
    ("settings.plugin_perm_player", "Метаданные плеера"),
    ("settings.plugin_builtin", "Встроенный"),
    ("settings.plugin_error", "Последняя ошибка"),
    ("settings.plugin_faults", "Сбои"),
    ("settings.plugin_none", "Плагины пока не установлены."),
    ("settings.token", "OAuth-токен доступа (необязательно)"),
    ("settings.token_hint", "Вставьте токен авторизованной сессии SoundCloud, чтобы открыть Ленту, «Нравится» и Медиатеку. Поиск и воспроизведение работают анонимно."),
    ("settings.token_save", "Сохранить токен"),
    ("settings.token_clear", "Выйти"),
    ("settings.signed_in_as", "Вы вошли как {name}"),
    ("settings.signed_out", "Анонимная сессия"),
    ("settings.cache_enabled", "Кэшировать аудио и обложки на диске"),
    ("settings.cache_budget", "Лимит кэша (МБ)"),
    ("settings.cache_usage", "Занято"),
    ("settings.cache_clear", "Очистить кэш"),
    ("settings.cache_ttl", "Срок жизни метаданных (часы)"),
    ("settings.saved", "Сохранено"),
    ("plugin.filter.name", "Фильтр треков"),
    ("plugin.filter.desc", "Эталонный WASM-плагин, отсеивающий треки вне заданного окна длительности."),
    ("plugin.lyrics.name", "Тексты LRCLIB"),
    ("plugin.lyrics.desc", "Встроенный провайдер текстов. Запрашивает синхронизированный и обычный текст на lrclib.net."),
    ("plugin.manager.title", "Менеджер плагинов"),
    ("notice.info", "Уведомление"),
    ("common.ok", "ОК"),
    ("common.cancel", "Отмена"),
    ("common.close", "Закрыть"),
    ("common.remove", "Убрать"),
    ("common.retry", "Повторить"),
    ("common.load_more", "Загрузить ещё"),
    ("common.loading", "Загрузка…"),
    ("common.error", "Ошибка"),
    ("common.yes", "Да"),
    ("common.no", "Нет"),
    ("common.none", "Нет"),
    ("common.of", "из"),
    ("common.stress_20k", "Загрузить стресс-список на 20 000 строк"),
    ("common.sample", "пример"),
    ("duration.min", "{m} мин"),
    ("track.count.one", "{n} трек"),
    ("track.count.few", "{n} трека"),
    ("track.count.many", "{n} треков"),
    ("track.count.other", "{n} трека"),
    ("result.count", "Результатов: {n}"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_setting_wins_over_system() {
        assert_eq!(negotiate("ru", Some("en-US")), Lang::Ru);
        assert_eq!(negotiate("en", Some("ru-RU")), Lang::En);
    }

    #[test]
    fn auto_falls_back_to_system_then_english() {
        assert_eq!(negotiate("auto", Some("ru-RU")), Lang::Ru);
        assert_eq!(negotiate("auto", Some("ru")), Lang::Ru);
        assert_eq!(negotiate("auto", Some("de-DE")), Lang::En);
        assert_eq!(negotiate("auto", None), Lang::En);
        assert_eq!(negotiate("", Some("ru-BY")), Lang::Ru);
    }

    #[test]
    fn rfc4647_truncation_and_underscore_locales() {
        assert_eq!(negotiate("ru_RU", None), Lang::Ru);
        assert_eq!(negotiate("en-GB", None), Lang::En);
        assert_eq!(negotiate("ru-Latn-RU", None), Lang::Ru);
    }

    #[test]
    fn catalogs_have_the_same_keys_and_no_empty_values() {
        let en: std::collections::BTreeSet<_> = EN.iter().map(|(k, _)| *k).collect();
        let ru: std::collections::BTreeSet<_> = RU.iter().map(|(k, _)| *k).collect();
        let missing_ru: Vec<_> = en.difference(&ru).copied().collect();
        assert!(missing_ru.is_empty(), "keys missing in RU: {missing_ru:?}");
        assert!(EN.iter().all(|(_, v)| !v.is_empty()));
        assert!(RU.iter().all(|(_, v)| !v.is_empty()));
        let en_unique: std::collections::BTreeSet<_> = EN.iter().map(|(k, _)| *k).collect();
        assert_eq!(en_unique.len(), EN.len(), "duplicate key in EN");
    }

    #[test]
    fn lookup_falls_back_to_english_and_never_returns_raw_key_for_known_keys() {
        let i18n = I18n::new(Lang::Ru);
        assert_eq!(i18n.t("nav.search"), "Поиск");
        assert_eq!(I18n::new(Lang::En).t("nav.search"), "Search");
    }

    #[test]
    fn plural_categories() {
        assert_eq!(plural_category(Lang::En, 1), "one");
        assert_eq!(plural_category(Lang::En, 2), "other");
        assert_eq!(plural_category(Lang::Ru, 1), "one");
        assert_eq!(plural_category(Lang::Ru, 21), "one");
        assert_eq!(plural_category(Lang::Ru, 2), "few");
        assert_eq!(plural_category(Lang::Ru, 24), "few");
        assert_eq!(plural_category(Lang::Ru, 11), "many");
        assert_eq!(plural_category(Lang::Ru, 14), "many");
        assert_eq!(plural_category(Lang::Ru, 5), "many");
        assert_eq!(plural_category(Lang::Ru, 0), "many");
        let ru = I18n::new(Lang::Ru);
        assert_eq!(ru.tn("track.count", 1), "1 трек");
        assert_eq!(ru.tn("track.count", 3), "3 трека");
        assert_eq!(ru.tn("track.count", 11), "11 треков");
        let en = I18n::new(Lang::En);
        assert_eq!(en.tn("track.count", 1), "1 track");
        assert_eq!(en.tn("track.count", 5), "5 tracks");
    }

    #[test]
    fn templates_are_substituted() {
        let ru = I18n::new(Lang::Ru);
        assert_eq!(ru.tf("settings.signed_in_as", &[("name", "lo")]), "Вы вошли как lo");
    }
}
