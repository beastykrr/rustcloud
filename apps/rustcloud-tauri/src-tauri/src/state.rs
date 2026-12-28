//! Persisted application state stored in `<root>/settings.json`.
//!
//! Non-portable installs resolve to `%APPDATA%\RustCloud\settings.json`; portable installs
//! (`portable.txt` next to the executable) resolve to `<exe_dir>\data\settings.json`.

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use rc_core::{AppPaths, HistoryEntry, Track, TrackId};
use serde::{Deserialize, Serialize};

pub const HISTORY_MAX: usize = 30;
pub const LOCAL_LIKES_MAX: usize = 500;
pub const DEFAULT_SEED: &str = "#FF5500";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeSettings {
    #[serde(rename = "baseMode")]
    pub base_mode: String,
    #[serde(rename = "dynamicCover")]
    pub dynamic_cover: bool,
    #[serde(rename = "seedColor")]
    pub seed_color: String,
    #[serde(rename = "tintStrength")]
    pub tint_strength: u8,
    #[serde(rename = "customCssName")]
    pub custom_css_name: String,
    #[serde(rename = "surfaceStyle")]
    pub surface_style: String,
    pub animations_enabled: bool,
}

impl Default for ThemeSettings {
    fn default() -> Self {
        Self {
            base_mode: "material-dark".into(),
            dynamic_cover: true,
            seed_color: DEFAULT_SEED.into(),
            tint_strength: 45,
            custom_css_name: String::new(),
            surface_style: "flat".into(),
            animations_enabled: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileRef {
    pub username: String,
    pub user_id: u64,
    pub avatar_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqState {
    pub enabled: bool,
    pub gains: [f32; 10],
    pub preamp_db: f32,
    pub preset: String,
}

impl Default for EqState {
    fn default() -> Self {
        Self {
            enabled: false,
            gains: [0.0; 10],
            preamp_db: 0.0,
            preset: "flat".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomEqPreset {
    pub name: String,
    pub gains: [f32; 10],
    pub preamp_db: f32,
}

pub fn preset_name(name: &str) -> Result<&str, String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 64 || n.chars().any(char::is_control) {
        return Err("Название пресета: от 1 до 64 символов, без управляющих знаков".into());
    }
    Ok(n)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppStateDto {
    pub profile: Option<ProfileRef>,
    pub history: Vec<HistoryEntry>,
    pub local_likes: Vec<Track>,
    pub theme: ThemeSettings,
    pub volume: f32,
    pub eq: EqState,
    pub custom_eq_presets: Vec<CustomEqPreset>,
    /// SoundCloud OAuth token used as `Authorization: OAuth <token>` on API requests.
    pub oauth_token: Option<String>,
    /// Hide the window into the system tray instead of exiting on close.
    pub minimize_to_tray: bool,
    pub unload_webview_in_tray: bool,
    pub hardware_acceleration: bool,
    pub auto_skip_unavailable: bool,
    pub sync_play_history: bool,
    pub show_visualizer: bool,
}

impl Default for AppStateDto {
    fn default() -> Self {
        Self {
            profile: None,
            history: Vec::new(),
            local_likes: Vec::new(),
            theme: ThemeSettings::default(),
            volume: 0.8,
            eq: EqState::default(),
            custom_eq_presets: Vec::new(),
            oauth_token: None,
            minimize_to_tray: true,
            unload_webview_in_tray: true,
            hardware_acceleration: false,
            auto_skip_unavailable: true,
            sync_play_history: false,
            show_visualizer: true,
        }
    }
}

/// Trim an OAuth token and reject values that could not be a SoundCloud bearer token
/// (empty, whitespace/control characters or absurdly long).
pub fn sanitize_oauth_token(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || trimmed.len() > 4096 {
        return None;
    }
    if !trimmed.chars().all(|c| c.is_ascii_graphic()) {
        return None;
    }
    Some(trimmed.to_string())
}

fn valid_hex_color(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if !trimmed.starts_with('#') {
        return None;
    }
    let hex = &trimmed[1..];
    if (hex.len() == 3 || hex.len() == 6) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(format!("#{}", hex.to_ascii_uppercase()))
    } else {
        None
    }
}

fn normalize_base_mode(mode: &str) -> String {
    match mode.trim().to_ascii_lowercase().as_str() {
        "amoled" => "amoled".into(),
        "light" => "light".into(),
        _ => "material-dark".into(),
    }
}

impl ThemeSettings {
    pub fn sanitize(&mut self) {
        if self.surface_style != "glass" { self.surface_style = "flat".into(); }
        self.tint_strength = self.tint_strength.min(100);
        self.base_mode = normalize_base_mode(&self.base_mode);
        self.seed_color = valid_hex_color(&self.seed_color).unwrap_or_else(|| DEFAULT_SEED.into());
        let trimmed_css = self.custom_css_name.trim().to_string();
        self.custom_css_name = if trimmed_css.to_ascii_lowercase().ends_with(".css") {
            trimmed_css
        } else {
            String::new()
        };
    }
}

impl AppStateDto {
    /// Clamp lengths and numeric ranges, drop malformed entries and normalise theme enums.
    pub fn sanitize(&mut self) {
        let mut seen = HashSet::new();
        self.history
            .retain(|entry| entry.track.id.0 != 0 && seen.insert(entry.track.id));
        self.history.truncate(HISTORY_MAX);

        let mut seen_likes: HashSet<TrackId> = HashSet::new();
        self.local_likes
            .retain(|track| track.id.0 != 0 && seen_likes.insert(track.id));
        self.local_likes.truncate(LOCAL_LIKES_MAX);

        if !self.volume.is_finite() {
            self.volume = 0.8;
        }
        self.volume = self.volume.clamp(0.0, 2.0);

        self.theme.sanitize();

        self.oauth_token = sanitize_oauth_token(self.oauth_token.as_deref());

        let mut names = HashSet::new();
        self.custom_eq_presets.retain_mut(|p| {
            let Ok(name) = preset_name(&p.name) else { return false };
            if !names.insert(name.to_lowercase()) { return false; }
            p.name = name.to_owned();
            p.preamp_db = if p.preamp_db.is_finite() { p.preamp_db.clamp(-12.0, 12.0) } else { 0.0 };
            for g in &mut p.gains { *g = if g.is_finite() { g.clamp(-24.0, 24.0) } else { 0.0 }; }
            true
        });
        self.custom_eq_presets.truncate(64);
        self.eq.preamp_db = if self.eq.preamp_db.is_finite() { self.eq.preamp_db.clamp(-12.0, 12.0) } else { 0.0 };
        for gain in &mut self.eq.gains {
            if !gain.is_finite() {
                *gain = 0.0;
            } else {
                *gain = gain.clamp(-24.0, 24.0);
            }
        }
    }
}

pub fn settings_path(paths: &AppPaths) -> PathBuf {
    paths.root.join("settings.json")
}

/// Load `settings.json`, migrating the legacy `data/history.json` on first run.
pub fn load_settings(paths: &AppPaths) -> AppStateDto {
    let path = settings_path(paths);
    if path.exists() {
        if let Some(mut dto) = rc_core::load_json::<AppStateDto>(&path) {
            dto.sanitize();
            return dto;
        }
    }

    let mut dto = AppStateDto::default();
    let legacy = paths.data_dir.join("history.json");
    if let Ok(bytes) = fs::read(&legacy) {
        if let Ok(entries) = serde_json::from_slice::<Vec<HistoryEntry>>(&bytes) {
            dto.history = entries;
            dto.sanitize();
            let _ = save_settings(paths, &dto);
        }
    }
    dto
}

static SETTINGS_SAVE_LOCK: Mutex<()> = Mutex::new(());

/// Preserve legacy IPC shape, but persist only the authoritative native state.
pub fn save_ui_checkpoint(paths: &AppPaths, current: &AppStateDto, _snapshot: AppStateDto) -> Result<(), String> {
    save_settings(paths, current)
}

/// Atomically persist `settings.json`: write `settings.json.tmp` next to it, fsync, then rename
/// over the target (retrying briefly for transient Windows sharing violations).
pub fn save_settings(paths: &AppPaths, state: &AppStateDto) -> Result<(), String> {
    let _guard = SETTINGS_SAVE_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = settings_path(paths);
    let tmp = paths.root.join("settings.json.tmp");
    let bytes = serde_json::to_vec_pretty(state)
        .map_err(|e| format!("Не удалось сохранить настройки: {e}"))?;
    if let Err(e) = fs::create_dir_all(&paths.root) {
        return Err(format!("Не удалось сохранить настройки: {e}"));
    }
    let written = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(&bytes)?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Не удалось сохранить настройки: {e}"));
    }
    let mut last_err = None;
    for attempt in 0..5 {
        match fs::rename(&tmp, &path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(10 * (attempt + 1)));
            }
        }
    }
    let _ = fs::remove_file(&tmp);
    let detail = last_err
        .map(|e| e.to_string())
        .unwrap_or_else(|| "не удалось переименовать временный файл".into());
    Err(format!("Не удалось сохранить настройки: {detail}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rc_core::TrackAccess;

    fn track(id: u64) -> Track {
        Track {
            id: TrackId(id),
            title: format!("Track {id}"),
            artist: "artist".into(),
            access: TrackAccess::Full,
            streamable: true,
            ..Track::default()
        }
    }

    fn entry(id: u64, played_at: u64) -> HistoryEntry {
        HistoryEntry {
            track: track(id),
            played_at_unix: played_at,
            position_ms: 0,
        }
    }

    #[test]
    fn old_settings_keep_safe_defaults_for_new_preferences() {
        let state: AppStateDto = serde_json::from_str(r#"{"minimize_to_tray":false,"volume":0.25}"#).unwrap();
        assert!(!state.minimize_to_tray && state.unload_webview_in_tray);
        assert!(!state.hardware_acceleration && !state.sync_play_history);
        assert!(state.auto_skip_unavailable && state.show_visualizer);
        assert_eq!(state.volume, 0.25);
    }

    #[test]
    fn eq_presets_and_theme_round_trip_and_migrate_old_json() {
        let mut s: AppStateDto = serde_json::from_str(r#"{"eq":{"enabled":true,"gains":[0,0,0,0,0,0,0,0,0,0]}}"#).unwrap();
        assert_eq!(s.eq.preamp_db, 0.);
        assert_eq!(s.theme.surface_style, "flat");
        assert!(s.theme.animations_enabled && s.custom_eq_presets.is_empty());
        s.custom_eq_presets.push(CustomEqPreset { name: "Night".into(), gains: [3.; 10], preamp_db: -4. });
        s.eq.preamp_db = 18.;
        s.theme.surface_style = "glass".into();
        s.theme.animations_enabled = false;
        s.sanitize();
        assert_eq!(s.eq.preamp_db, 12.);
        let migrated: AppStateDto = serde_json::from_value(serde_json::to_value(&s).unwrap()).unwrap();
        assert_eq!(s, migrated);
        assert!(preset_name("  ").is_err() && preset_name("bad\nname").is_err());
    }

    #[test]
    fn stale_ui_state_cannot_revert_backend_account_or_narrow_settings() {
        let live = AppStateDto {
            profile: Some(ProfileRef { username: "current".into(), user_id: 2, avatar_url: None }),
            oauth_token: Some("current-token".into()),
            theme: ThemeSettings { base_mode: "light".into(), ..Default::default() },
            hardware_acceleration: true,
            volume: 0.65,
            eq: EqState { enabled: false, gains: [1.0; 10], ..Default::default() },
            history: vec![entry(1, 5)],
            local_likes: vec![track(1)],
            ..Default::default()
        };
        let stale = AppStateDto {
            profile: Some(ProfileRef { username: "stale".into(), user_id: 1, avatar_url: None }),
            volume: 0.25,
            eq: EqState { enabled: true, ..Default::default() },
            ..Default::default()
        };
        let dir = std::env::temp_dir().join(format!("rc-tauri-checkpoint-test-{}", std::process::id()));
        let paths = AppPaths {
            root: dir.clone(), config_dir: dir.join("config"), data_dir: dir.join("data"),
            cache_dir: dir.join("cache"), themes_dir: dir.join("themes"),
            plugins_dir: dir.join("plugins"), lyrics_dir: dir.join("lyrics"),
            logs_dir: dir.join("logs"), portable: false,
        };
        save_ui_checkpoint(&paths, &live, stale).unwrap();
        let live = load_settings(&paths);
        let _ = fs::remove_file(settings_path(&paths));
        let _ = fs::remove_dir(&dir);
        assert_eq!(live.profile.as_ref().unwrap().user_id, 2);
        assert_eq!(live.oauth_token.as_deref(), Some("current-token"));
        assert_eq!(live.theme.base_mode, "light");
        assert!(live.hardware_acceleration);
        assert_eq!(live.history.len(), 1);
        assert_eq!(live.local_likes.len(), 1);
        assert_eq!(live.volume, 0.65);
        assert!(!live.eq.enabled);
        assert_eq!(live.eq.gains, [1.0; 10]);
    }

    #[test]
    fn sanitize_clamps_and_dedupes() {
        let mut state = AppStateDto {
            profile: Some(ProfileRef {
                username: "lo".into(),
                user_id: 42,
                avatar_url: None,
            }),
            history: (0..60).map(|i| entry(i % 45, i)).collect(),
            local_likes: vec![track(1), track(1), track(2)],
            theme: ThemeSettings {
                base_mode: "weird".into(),
                dynamic_cover: true,
                seed_color: "ff5500".into(),
                tint_strength: 200,
                custom_css_name: "  custom.css ".into(),
                ..Default::default()
            },
            volume: 9.0,
            eq: EqState {
                enabled: true,
                gains: [99.0; 10],
                ..Default::default()
            },
            oauth_token: Some("  bad token \n".into()),
            minimize_to_tray: false,
            ..Default::default()
        };
        state.sanitize();
        assert_eq!(state.oauth_token, None);
        assert!(!state.minimize_to_tray);
        assert_eq!(state.history.len(), HISTORY_MAX);
        assert_eq!(state.history[0].track.id, TrackId(1));
        assert_eq!(state.local_likes.len(), 2);
        assert_eq!(state.theme.base_mode, "material-dark");
        assert_eq!(state.theme.seed_color, "#FF5500");
        assert_eq!(state.theme.tint_strength, 100);
        assert_eq!(state.theme.custom_css_name, "custom.css");
        assert_eq!(state.volume, 2.0);
        assert!(state.eq.gains.iter().all(|g| *g == 24.0));
    }

    #[test]
    fn save_and_load_roundtrip_with_legacy_migration() {
        let dir = std::env::temp_dir().join(format!("rc-tauri-state-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let paths = AppPaths {
            root: dir.clone(),
            config_dir: dir.join("config"),
            data_dir: dir.join("data"),
            cache_dir: dir.join("cache"),
            themes_dir: dir.join("data").join("themes"),
            plugins_dir: dir.join("data").join("plugins"),
            lyrics_dir: dir.join("data").join("lyrics"),
            logs_dir: dir.join("data").join("logs"),
            portable: false,
        };
        paths.ensure().unwrap();

        // First run: migrate legacy history file.
        fs::write(paths.data_dir.join("history.json"), serde_json::to_vec(&vec![entry(7, 100), entry(8, 90)]).unwrap()).unwrap();
        let loaded = load_settings(&paths);
        assert_eq!(loaded.history.len(), 2);
        assert_eq!(loaded.history[0].track.id, TrackId(7));
        assert!(settings_path(&paths).exists());

        let mut state = loaded.clone();
        state.profile = Some(ProfileRef {
            username: "lo".into(),
            user_id: 5,
            avatar_url: None,
        });
        state.local_likes.push(track(11));
        state.theme = ThemeSettings {
            base_mode: "amoled".into(),
            dynamic_cover: false,
            seed_color: "#a855f7".into(),
            tint_strength: 12,
            custom_css_name: String::new(),
            ..Default::default()
        };
        state.volume = 0.35;
        state.eq = EqState {
            enabled: true,
            gains: [1.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            ..Default::default()
        };
        state.oauth_token = Some("  oauth-token_123  ".into());
        state.minimize_to_tray = false;
        state.unload_webview_in_tray = false;
        state.hardware_acceleration = true;
        state.auto_skip_unavailable = false;
        state.sync_play_history = true;
        state.show_visualizer = false;
        state.sanitize();
        save_settings(&paths, &state).unwrap();
        assert!(!paths.root.join("settings.json.tmp").exists());
        let reloaded = load_settings(&paths);
        assert_eq!(reloaded, state);
        assert_eq!(reloaded.theme.seed_color, "#A855F7");
        assert_eq!(reloaded.theme.base_mode, "amoled");
        assert_eq!(reloaded.profile.unwrap().username, "lo");
        assert_eq!(reloaded.oauth_token.as_deref(), Some("oauth-token_123"));
        assert!(!reloaded.minimize_to_tray);

        // Written JSON uses the snake_case keys for OAuth settings.
        let raw: serde_json::Value = serde_json::from_slice(&fs::read(settings_path(&paths)).unwrap()).unwrap();
        assert_eq!(raw["oauth_token"], "oauth-token_123");
        assert_eq!(raw["minimize_to_tray"], false);
        assert_eq!(raw["unload_webview_in_tray"], false);
        assert_eq!(raw["hardware_acceleration"], true);
        assert_eq!(raw["auto_skip_unavailable"], false);
        assert_eq!(raw["sync_play_history"], true);
        assert_eq!(raw["show_visualizer"], false);
        assert_eq!(raw["theme"]["baseMode"], "amoled");
        assert_eq!(raw["theme"]["seedColor"], "#A855F7");
        assert_eq!(raw["theme"]["tintStrength"], 12);
        assert_eq!(raw["theme"]["customCssName"], "");
        assert_eq!(raw["theme"]["dynamicCover"], false);

        // Old settings files without the new keys load with defaults (tray collapse on).
        let dir2 = dir.join("legacy");
        fs::create_dir_all(&dir2).unwrap();
        fs::write(dir2.join("settings.json"), br#"{"volume":0.5}"#).unwrap();
        let legacy_paths = AppPaths {
            root: dir2.clone(),
            config_dir: dir2.join("config"),
            data_dir: dir2.join("data"),
            cache_dir: dir2.join("cache"),
            themes_dir: dir2.join("themes"),
            plugins_dir: dir2.join("plugins"),
            lyrics_dir: dir2.join("lyrics"),
            logs_dir: dir2.join("logs"),
            portable: false,
        };
        let legacy = load_settings(&legacy_paths);
        assert_eq!(legacy.oauth_token, None);
        assert!(legacy.minimize_to_tray);
        assert_eq!(legacy.volume, 0.5);

        let _ = fs::remove_dir_all(&dir);
    }
}
