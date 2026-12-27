use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::types::TrackId;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub general: GeneralSettings,
    pub audio: AudioSettings,
    pub ui: UiSettings,
    pub cache: CacheSettings,
    pub integrations: IntegrationSettings,
    pub hotkeys: HotkeysSettings,
    pub plugins: PluginSettings,
    pub account: AccountSettings,
    pub playback: PlaybackSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            general: GeneralSettings::default(),
            audio: AudioSettings::default(),
            ui: UiSettings::default(),
            cache: CacheSettings::default(),
            integrations: IntegrationSettings::default(),
            hotkeys: HotkeysSettings::default(),
            plugins: PluginSettings::default(),
            account: AccountSettings::default(),
            playback: PlaybackSettings::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum StartPage {
    #[default]
    Search,
    Feed,
    Likes,
    Library,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GeneralSettings {
    /// BCP-47 tag, or `auto` to follow the Windows display language.
    pub locale: String,
    pub start_page: StartPage,
    pub restore_session: bool,
    pub minimize_to_tray: bool,
    pub close_to_tray: bool,
    pub tray_notifications: bool,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            locale: "auto".into(),
            start_page: StartPage::Search,
            restore_session: true,
            minimize_to_tray: true,
            close_to_tray: false,
            tray_notifications: false,
        }
    }
}

pub const EQ_BAND_COUNT: usize = 10;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EqBandSetting {
    pub freq_hz: f32,
    pub gain_db: f32,
    pub q: f32,
}

impl Default for EqBandSetting {
    fn default() -> Self {
        Self { freq_hz: 1_000.0, gain_db: 0.0, q: 1.41 }
    }
}

pub fn default_eq_bands() -> Vec<EqBandSetting> {
    const FREQS: [f32; EQ_BAND_COUNT] = [
        31.0, 62.0, 125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 16_000.0,
    ];
    FREQS
        .iter()
        .map(|&f| EqBandSetting { freq_hz: f, gain_db: 0.0, q: 1.41 })
        .collect()
}

/// Named EQ presets as (name, key, gains in dB for the 10 default bands).
pub const EQ_PRESETS: &[(&str, &str, [f32; EQ_BAND_COUNT])] = &[
    ("Flat", "flat", [0.0; 10]),
    ("Bass Boost", "bass_boost", [6.0, 5.0, 4.0, 2.5, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Treble Boost", "treble_boost", [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.5, 4.5, 5.5]),
    ("V-Shape", "v_shape", [4.0, 3.5, 2.0, 0.0, -1.5, -1.5, 0.0, 2.0, 3.5, 4.5]),
    ("Vocal", "vocal", [-2.0, -1.5, 0.0, 1.5, 3.0, 3.5, 2.5, 1.0, 0.0, -1.0]),
    ("Loudness", "loudness", [5.0, 4.0, 1.0, 0.0, -1.0, -1.0, 0.5, 2.0, 4.0, 5.0]),
    ("Podcast", "podcast", [-4.0, -3.0, 0.0, 2.0, 3.0, 3.0, 2.0, 1.0, -1.0, -2.0]),
];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AudioSettings {
    /// `None` = system default output device.
    pub device: Option<String>,
    pub volume: f32,
    pub eq_enabled: bool,
    pub eq_preset: String,
    pub eq_bands: Vec<EqBandSetting>,
    pub preamp_db: f32,
    /// Loudness normalisation (RMS based, computed in the decode pump).
    pub normalize: bool,
    /// Brick-wall style peak limiter before the output stage.
    pub limiter: bool,
    pub soft_clip: bool,
    /// Overlap crossfade between consecutive queue tracks, milliseconds. 0 = gapless.
    pub crossfade_ms: u32,
    pub gapless: bool,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            device: None,
            volume: 0.8,
            eq_enabled: false,
            eq_preset: "flat".into(),
            eq_bands: default_eq_bands(),
            preamp_db: 0.0,
            normalize: false,
            limiter: true,
            soft_clip: false,
            crossfade_ms: 0,
            gapless: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UiSettings {
    pub theme: String,
    pub accent_override: Option<String>,
    pub radius_scale: f32,
    pub spacing_scale: f32,
    pub font_scale: f32,
    pub hide_sidebar: bool,
    pub hide_waveform: bool,
    pub hide_visualizer: bool,
    pub show_queue_panel: bool,
    pub compact_track_rows: bool,
    pub always_on_top_mini: bool,
    pub frame_rate_cap: u32,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            theme: "soundcloud".into(),
            accent_override: None,
            radius_scale: 1.0,
            spacing_scale: 1.0,
            font_scale: 1.0,
            hide_sidebar: false,
            hide_waveform: false,
            hide_visualizer: false,
            show_queue_panel: true,
            compact_track_rows: false,
            always_on_top_mini: true,
            frame_rate_cap: 144,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CacheSettings {
    pub enabled: bool,
    pub budget_mb: u64,
    pub metadata_ttl_hours: u32,
}

impl Default for CacheSettings {
    fn default() -> Self {
        Self { enabled: true, budget_mb: 2048, metadata_ttl_hours: 24 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct IntegrationSettings {
    pub discord_enabled: bool,
    /// Discord application id. Rich Presence requires an application registered in the Discord developer portal.
    pub discord_client_id: String,
    pub smtc_enabled: bool,
    pub tray_enabled: bool,
}

impl Default for IntegrationSettings {
    fn default() -> Self {
        Self { discord_enabled: false, discord_client_id: String::new(), smtc_enabled: true, tray_enabled: true }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyAction {
    PlayPause,
    Next,
    Prev,
    VolumeUp,
    VolumeDown,
    ToggleMini,
    ShowHide,
}

impl HotkeyAction {
    pub const ALL: [HotkeyAction; 7] = [
        HotkeyAction::PlayPause,
        HotkeyAction::Next,
        HotkeyAction::Prev,
        HotkeyAction::VolumeUp,
        HotkeyAction::VolumeDown,
        HotkeyAction::ToggleMini,
        HotkeyAction::ShowHide,
    ];
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct GlobalHotkey {
    pub action: HotkeyAction,
    pub enabled: bool,
    /// `+` separated modifiers: ctrl, alt, shift, win.
    pub modifiers: String,
    /// Key name: A-Z, 0-9, Space, Left, Right, Up, Down, MediaPlayPause, MediaNext, MediaPrev, ...
    pub key: String,
}

impl Default for GlobalHotkey {
    fn default() -> Self {
        Self { action: HotkeyAction::PlayPause, enabled: false, modifiers: "ctrl+alt".into(), key: "Space".into() }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HotkeysSettings {
    pub global_enabled: bool,
    pub bindings: Vec<GlobalHotkey>,
}

impl Default for HotkeysSettings {
    fn default() -> Self {
        Self {
            global_enabled: false,
            bindings: vec![
                GlobalHotkey { action: HotkeyAction::PlayPause, enabled: true, modifiers: "ctrl+alt".into(), key: "Space".into() },
                GlobalHotkey { action: HotkeyAction::Next, enabled: true, modifiers: "ctrl+alt".into(), key: "Right".into() },
                GlobalHotkey { action: HotkeyAction::Prev, enabled: true, modifiers: "ctrl+alt".into(), key: "Left".into() },
                GlobalHotkey { action: HotkeyAction::ToggleMini, enabled: true, modifiers: "ctrl+alt".into(), key: "M".into() },
            ],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct PluginSettings {
    /// Explicit enable override per plugin id; missing = manifest default.
    pub enabled: BTreeMap<String, bool>,
    /// Granted permissions per plugin id (e.g. "network").
    pub permissions: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct AccountSettings {
    pub oauth_token: Option<String>,
    pub user_id: Option<u64>,
    pub username: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PlaybackSettings {
    pub current_track: Option<TrackId>,
    pub position_ms: u64,
    pub queue: Vec<TrackId>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
}

impl Default for PlaybackSettings {
    fn default() -> Self {
        Self { current_track: None, position_ms: 0, queue: Vec::new(), shuffle: false, repeat: RepeatMode::Off }
    }
}

impl Settings {
    /// Apply a named EQ preset to `audio.eq_bands`, keeping band frequencies.
    pub fn apply_eq_preset(&mut self, key: &str) {
        if let Some((_, k, gains)) = EQ_PRESETS.iter().find(|(_, k, _)| *k == key) {
            self.audio.eq_preset = (*k).to_string();
            if self.audio.eq_bands.len() != EQ_BAND_COUNT {
                self.audio.eq_bands = default_eq_bands();
            }
            for (band, gain) in self.audio.eq_bands.iter_mut().zip(gains.iter()) {
                band.gain_db = *gain;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_and_forward_compat() {
        let mut s = Settings::default();
        s.apply_eq_preset("bass_boost");
        s.audio.eq_enabled = true;
        let json = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(s, back);

        // Unknown fields and missing fields must not break loading.
        let partial: Settings = serde_json::from_str(r#"{"audio":{"volume":0.5},"future_field":1}"#).unwrap();
        assert!((partial.audio.volume - 0.5).abs() < f32::EPSILON);
        assert_eq!(partial.audio.eq_bands.len(), EQ_BAND_COUNT);
        assert_eq!(partial.ui.theme, "soundcloud");
    }

    #[test]
    fn eq_preset_applies_ten_gains() {
        let mut s = Settings::default();
        s.apply_eq_preset("v_shape");
        assert_eq!(s.audio.eq_preset, "v_shape");
        let gains: Vec<f32> = s.audio.eq_bands.iter().map(|b| b.gain_db).collect();
        assert_eq!(gains, [4.0, 3.5, 2.0, 0.0, -1.5, -1.5, 0.0, 2.0, 3.5, 4.5]);
        // unknown preset is a no-op
        s.apply_eq_preset("does-not-exist");
        assert_eq!(s.audio.eq_preset, "v_shape");
    }
}
