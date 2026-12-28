//! Theme model, built-in presets, custom JSON themes and hot reload.
//!
//! The default preset (`soundcloud`) mirrors SoundCloud's classic look: white surfaces, dark grey
//! type and the orange `#FF5500` accent. All other presets are opt-in from Settings → Appearance.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crossbeam_channel::{unbounded, Receiver};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub dark: bool,
    /// Primary accent (buttons, active nav, sliders).
    pub accent: String,
    /// Window/content background.
    pub bg: String,
    /// Cards, sidebars, panels.
    pub surface: String,
    /// Inputs, hovered rows, alternate surfaces.
    pub surface_alt: String,
    pub text: String,
    pub text_muted: String,
    pub border: String,
    pub danger: String,
    pub success: String,
    pub warning: String,
    /// Base corner radius in pixels (scaled by the user's radius scale).
    pub radius: f32,
    /// Base spacing unit in pixels.
    pub spacing: f32,
    /// Base font scale multiplier baked into the theme.
    pub font_scale: f32,
    /// Use monospace type for body text (industrial theme).
    pub mono: bool,
    pub author: Option<String>,
}

impl Default for Theme {
    fn default() -> Self {
        soundcloud()
    }
}

impl Theme {
    pub fn color(hex: &str) -> egui::Color32 {
        parse_hex(hex).unwrap_or(egui::Color32::from_rgb(128, 128, 128))
    }

    pub fn accent_color(&self) -> egui::Color32 {
        Self::color(&self.accent)
    }
    pub fn bg_color(&self) -> egui::Color32 {
        Self::color(&self.bg)
    }
    pub fn surface_color(&self) -> egui::Color32 {
        Self::color(&self.surface)
    }
    pub fn surface_alt_color(&self) -> egui::Color32 {
        Self::color(&self.surface_alt)
    }
    pub fn text_color(&self) -> egui::Color32 {
        Self::color(&self.text)
    }
    pub fn muted_color(&self) -> egui::Color32 {
        Self::color(&self.text_muted)
    }
    pub fn border_color(&self) -> egui::Color32 {
        Self::color(&self.border)
    }
    pub fn danger_color(&self) -> egui::Color32 {
        Self::color(&self.danger)
    }
    pub fn success_color(&self) -> egui::Color32 {
        Self::color(&self.success)
    }

    /// Validate and clamp fields coming from a user-edited JSON file.
    pub fn sanitized(mut self) -> Self {
        if self.id.trim().is_empty() {
            self.id = slugify(&self.name);
        }
        if self.id.is_empty() {
            self.id = "custom".into();
        }
        if self.name.trim().is_empty() {
            self.name = self.id.clone();
        }
        self.id = slugify(&self.id);
        for hex in [
            &mut self.accent,
            &mut self.bg,
            &mut self.surface,
            &mut self.surface_alt,
            &mut self.text,
            &mut self.text_muted,
            &mut self.border,
            &mut self.danger,
            &mut self.success,
            &mut self.warning,
        ] {
            if parse_hex(hex).is_none() {
                *hex = "#808080".into();
            }
        }
        self.radius = self.radius.clamp(0.0, 24.0);
        self.spacing = self.spacing.clamp(2.0, 20.0);
        self.font_scale = self.font_scale.clamp(0.75, 1.6);
        self
    }
}

/// User-tunable multipliers layered on top of the theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeTuning {
    pub accent_override: Option<egui::Color32>,
    pub radius_scale: f32,
    pub spacing_scale: f32,
    pub font_scale: f32,
}

impl Default for ThemeTuning {
    fn default() -> Self {
        Self { accent_override: None, radius_scale: 1.0, spacing_scale: 1.0, font_scale: 1.0 }
    }
}

pub fn parse_hex(hex: &str) -> Option<egui::Color32> {
    let s = hex.trim().trim_start_matches('#');
    if !s.is_ascii() {
        return None;
    }
    let (r, g, b, a) = match s.len() {
        6 => (
            u8::from_str_radix(&s[0..2], 16).ok()?,
            u8::from_str_radix(&s[2..4], 16).ok()?,
            u8::from_str_radix(&s[4..6], 16).ok()?,
            255,
        ),
        8 => (
            u8::from_str_radix(&s[0..2], 16).ok()?,
            u8::from_str_radix(&s[2..4], 16).ok()?,
            u8::from_str_radix(&s[4..6], 16).ok()?,
            u8::from_str_radix(&s[6..8], 16).ok()?,
        ),
        _ => return None,
    };
    Some(egui::Color32::from_rgba_unmultiplied(r, g, b, a))
}

pub fn to_hex(c: egui::Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

pub fn slugify(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn mix(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    egui::Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

pub fn soundcloud() -> Theme {
    Theme {
        id: "soundcloud".into(),
        name: "SoundCloud".into(),
        dark: false,
        accent: "#FF5500".into(),
        bg: "#FFFFFF".into(),
        surface: "#F6F6F6".into(),
        surface_alt: "#EEEEEE".into(),
        text: "#333333".into(),
        text_muted: "#999999".into(),
        border: "#E5E5E5".into(),
        danger: "#D93A3A".into(),
        success: "#2E9E5B".into(),
        warning: "#E0A030".into(),
        radius: 4.0,
        spacing: 8.0,
        font_scale: 1.0,
        mono: false,
        author: Some("RustCloud".into()),
    }
}

pub fn soundcloud_dark() -> Theme {
    Theme {
        id: "soundcloud-dark".into(),
        name: "SoundCloud Dark".into(),
        dark: true,
        accent: "#FF5500".into(),
        bg: "#121212".into(),
        surface: "#1A1A1A".into(),
        surface_alt: "#242424".into(),
        text: "#F2F2F2".into(),
        text_muted: "#9B9B9B".into(),
        border: "#2E2E2E".into(),
        danger: "#FF6B6B".into(),
        success: "#4ADE80".into(),
        warning: "#FBBF24".into(),
        radius: 4.0,
        spacing: 8.0,
        font_scale: 1.0,
        mono: false,
        author: Some("RustCloud".into()),
    }
}

pub fn light() -> Theme {
    Theme {
        id: "light".into(),
        name: "Light".into(),
        dark: false,
        accent: "#2F6FED".into(),
        bg: "#FBFCFE".into(),
        surface: "#F1F4F9".into(),
        surface_alt: "#E6EBF3".into(),
        text: "#1B2230".into(),
        text_muted: "#687386".into(),
        border: "#D5DDE9".into(),
        danger: "#D14343".into(),
        success: "#1F9D63".into(),
        warning: "#C98A1B".into(),
        radius: 8.0,
        spacing: 9.0,
        font_scale: 1.0,
        mono: false,
        author: Some("RustCloud".into()),
    }
}

pub fn amoled() -> Theme {
    Theme {
        id: "amoled".into(),
        name: "AMOLED".into(),
        dark: true,
        accent: "#FF5500".into(),
        bg: "#000000".into(),
        surface: "#060606".into(),
        surface_alt: "#101010".into(),
        text: "#FFFFFF".into(),
        text_muted: "#8C8C8C".into(),
        border: "#1C1C1C".into(),
        danger: "#FF5252".into(),
        success: "#39D98A".into(),
        warning: "#FFB020".into(),
        radius: 2.0,
        spacing: 8.0,
        font_scale: 1.0,
        mono: false,
        author: Some("RustCloud".into()),
    }
}

pub fn industrial() -> Theme {
    Theme {
        id: "industrial".into(),
        name: "Industrial".into(),
        dark: true,
        accent: "#C6FF4A".into(),
        bg: "#000000".into(),
        surface: "#0B0C0A".into(),
        surface_alt: "#141612".into(),
        text: "#E8EAE3".into(),
        text_muted: "#7E8474".into(),
        border: "#23261F".into(),
        danger: "#FF4D3D".into(),
        success: "#C6FF4A".into(),
        warning: "#FFC24A".into(),
        radius: 0.0,
        spacing: 7.0,
        font_scale: 0.97,
        mono: true,
        author: Some("RustCloud".into()),
    }
}

pub fn ocean() -> Theme {
    Theme {
        id: "ocean".into(),
        name: "Ocean".into(),
        dark: true,
        accent: "#38BDF8".into(),
        bg: "#081018".into(),
        surface: "#0D1824".into(),
        surface_alt: "#142436".into(),
        text: "#E6F1FA".into(),
        text_muted: "#7B93A8".into(),
        border: "#1D3147".into(),
        danger: "#FB7185".into(),
        success: "#34D399".into(),
        warning: "#FBBF24".into(),
        radius: 6.0,
        spacing: 9.0,
        font_scale: 1.0,
        mono: false,
        author: Some("RustCloud".into()),
    }
}

pub fn sunset() -> Theme {
    Theme {
        id: "sunset".into(),
        name: "Sunset".into(),
        dark: true,
        accent: "#FF7A59".into(),
        bg: "#140D12".into(),
        surface: "#1E131A".into(),
        surface_alt: "#2A1B24".into(),
        text: "#FAEDE7".into(),
        text_muted: "#A88B96".into(),
        border: "#3A2632".into(),
        danger: "#FF5C7A".into(),
        success: "#5EE2A0".into(),
        warning: "#FFC857".into(),
        radius: 10.0,
        spacing: 9.0,
        font_scale: 1.0,
        mono: false,
        author: Some("RustCloud".into()),
    }
}

pub fn builtin_themes() -> Vec<Theme> {
    vec![soundcloud(), soundcloud_dark(), light(), amoled(), industrial(), ocean(), sunset()]
}

/// Apply a theme plus user tuning to an egui context.
pub fn apply_theme(ctx: &egui::Context, theme: &Theme, tuning: &ThemeTuning) {
    let accent = tuning.accent_override.unwrap_or_else(|| theme.accent_color());
    let bg = theme.bg_color();
    let surface = theme.surface_color();
    let surface_alt = theme.surface_alt_color();
    let text = theme.text_color();
    let muted = theme.muted_color();
    let border = theme.border_color();
    let dark = theme.dark;
    let radius = ((theme.radius * tuning.radius_scale).round().clamp(0.0, 24.0)) as u8;
    let spacing = theme.spacing * tuning.spacing_scale;
    let font_scale = (theme.font_scale * tuning.font_scale).clamp(0.7, 2.0);

    let theme_mode = egui::Theme::from_dark_mode(dark);
    let mut style = (*ctx.style_of(theme_mode)).clone();
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.dark_mode = dark;
    v.panel_fill = bg;
    v.window_fill = surface;
    v.extreme_bg_color = surface_alt;
    v.faint_bg_color = surface_alt;
    v.override_text_color = None;
    v.hyperlink_color = accent;
    v.warn_fg_color = Theme::color(&theme.warning);
    v.error_fg_color = theme.danger_color();
    v.selection.bg_fill = egui::Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 90);
    v.selection.stroke = egui::Stroke::new(1.0, text);
    v.window_corner_radius = egui::CornerRadius::same(radius.saturating_add(2));
    v.menu_corner_radius = egui::CornerRadius::same(radius);

    let hover_surface = mix(surface_alt, accent, 0.18);
    let active_surface = mix(surface_alt, accent, 0.30);

    let noninteractive = egui::style::WidgetVisuals {
        bg_fill: bg,
        weak_bg_fill: bg,
        bg_stroke: egui::Stroke::new(1.0, border),
        corner_radius: egui::CornerRadius::same(radius),
        fg_stroke: egui::Stroke::new(1.0, text),
        expansion: 0.0,
    };
    let inactive = egui::style::WidgetVisuals {
        bg_fill: surface_alt,
        weak_bg_fill: surface_alt,
        bg_stroke: egui::Stroke::new(1.0, border),
        corner_radius: egui::CornerRadius::same(radius),
        fg_stroke: egui::Stroke::new(1.0, text),
        expansion: 0.0,
    };
    let hovered = egui::style::WidgetVisuals {
        bg_fill: hover_surface,
        weak_bg_fill: hover_surface,
        bg_stroke: egui::Stroke::new(1.0, accent),
        corner_radius: egui::CornerRadius::same(radius),
        fg_stroke: egui::Stroke::new(1.0, text),
        expansion: 1.0,
    };
    let active = egui::style::WidgetVisuals {
        bg_fill: active_surface,
        weak_bg_fill: active_surface,
        bg_stroke: egui::Stroke::new(1.0, accent),
        corner_radius: egui::CornerRadius::same(radius),
        fg_stroke: egui::Stroke::new(1.0, text),
        expansion: 0.0,
    };
    let open = egui::style::WidgetVisuals {
        bg_fill: surface,
        weak_bg_fill: surface,
        bg_stroke: egui::Stroke::new(1.0, accent),
        corner_radius: egui::CornerRadius::same(radius),
        fg_stroke: egui::Stroke::new(1.0, muted),
        expansion: 0.0,
    };
    v.widgets = egui::style::Widgets { noninteractive, inactive, hovered, active, open };

    style.visuals = v;
    style.spacing.item_spacing = egui::vec2(spacing, (spacing * 0.75).max(2.0));
    style.spacing.button_padding = egui::vec2(spacing * 1.25, (spacing * 0.65).max(3.0));
    style.spacing.window_margin = egui::Margin::same((spacing * 1.25).round().clamp(0.0, 40.0) as i8);
    style.spacing.menu_margin = egui::Margin::same((spacing * 0.75).round().clamp(0.0, 40.0) as i8);
    style.spacing.interact_size = egui::vec2(40.0, 28.0);
    style.spacing.slider_width = 160.0 * tuning.spacing_scale.clamp(0.8, 1.3);
    style.spacing.combo_width = 180.0;
    style.spacing.scroll = egui::style::ScrollStyle::solid();

    let family = if theme.mono { egui::FontFamily::Monospace } else { egui::FontFamily::Proportional };
    let font = |size: f32| egui::FontId::new(size * font_scale, family.clone());
    style.text_styles.insert(egui::TextStyle::Small, font(11.5));
    style.text_styles.insert(egui::TextStyle::Body, font(14.0));
    style.text_styles.insert(egui::TextStyle::Button, font(14.0));
    style.text_styles.insert(egui::TextStyle::Heading, font(22.0));
    style.text_styles.insert(egui::TextStyle::Monospace, egui::FontId::new(13.0 * font_scale, egui::FontFamily::Monospace));
    ctx.set_style_of(theme_mode, style);
    ctx.set_theme(egui::ThemePreference::from(theme_mode));
}

/// Palette resolved once per frame for custom-painted widgets (rows, waveform, spectrum).
#[derive(Clone, Debug)]
pub struct Palette {
    pub accent: egui::Color32,
    pub bg: egui::Color32,
    pub surface: egui::Color32,
    pub surface_alt: egui::Color32,
    pub text: egui::Color32,
    pub muted: egui::Color32,
    pub border: egui::Color32,
    pub danger: egui::Color32,
    pub success: egui::Color32,
    pub dark: bool,
    pub radius: u8,
    pub spacing: f32,
    pub font_scale: f32,
    pub mono: bool,
    pub name: String,
}

impl Palette {
    pub fn resolve(theme: &Theme, tuning: &ThemeTuning) -> Self {
        Self {
            accent: tuning.accent_override.unwrap_or_else(|| theme.accent_color()),
            bg: theme.bg_color(),
            surface: theme.surface_color(),
            surface_alt: theme.surface_alt_color(),
            text: theme.text_color(),
            muted: theme.muted_color(),
            border: theme.border_color(),
            danger: theme.danger_color(),
            success: theme.success_color(),
            dark: theme.dark,
            radius: ((theme.radius * tuning.radius_scale).round().clamp(0.0, 24.0)) as u8,
            spacing: theme.spacing * tuning.spacing_scale,
            font_scale: (theme.font_scale * tuning.font_scale).clamp(0.7, 2.0),
            mono: theme.mono,
            name: theme.name.clone(),
        }
    }

    pub fn blend(&self, a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
        mix(a, b, t)
    }

    pub fn row_hover(&self) -> egui::Color32 {
        mix(self.bg, self.surface_alt, 0.85)
    }

    pub fn row_selected(&self) -> egui::Color32 {
        mix(self.bg, self.accent, if self.dark { 0.16 } else { 0.10 })
    }

    pub fn f32_size(&self, size: f32) -> f32 {
        size * self.font_scale
    }
}

/// Directory-backed theme store with hot reload (file watcher + manual reload).
pub struct ThemeStore {
    dir: PathBuf,
    themes: Vec<Theme>,
    _watcher: Option<RecommendedWatcher>,
    rx: Receiver<()>,
    last_reload: std::time::Instant,
}

impl ThemeStore {
    pub fn load(dir: &Path) -> Self {
        let _ = fs::create_dir_all(dir);
        let (tx, rx) = unbounded::<()>();
        let tx_event = tx.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if res.is_ok() {
                let _ = tx_event.send(());
            }
        })
        .ok()
        .and_then(|mut w| {
            let ok = w.watch(dir, RecursiveMode::Recursive).is_ok();
            if ok {
                Some(w)
            } else {
                None
            }
        });
        let mut store = Self {
            dir: dir.to_path_buf(),
            themes: Vec::new(),
            _watcher: watcher,
            rx,
            last_reload: std::time::Instant::now(),
        };
        store.reload();
        store
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Re-read built-ins and the custom themes folder. Returns the number of custom themes loaded.
    pub fn reload(&mut self) -> usize {
        self.last_reload = std::time::Instant::now();
        let mut themes = builtin_themes();
        let mut custom = 0usize;
        if let Ok(entries) = fs::read_dir(&self.dir) {
            let mut files: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json")))
                .collect();
            files.sort();
            for file in files {
                let Ok(text) = fs::read_to_string(&file) else { continue };
                let Ok(parsed) = serde_json::from_str::<Theme>(&text) else { continue };
                let mut theme = parsed.sanitized();
                // Custom themes never override a built-in id.
                if themes.iter().any(|t| t.id == theme.id) {
                    theme.id = format!("{}-custom", theme.id);
                }
                themes.push(theme);
                custom += 1;
            }
        }
        self.themes = themes;
        custom
    }

    pub fn themes(&self) -> &[Theme] {
        &self.themes
    }

    pub fn get(&self, id: &str) -> Option<&Theme> {
        self.themes.iter().find(|t| t.id == id)
    }

    pub fn get_or_default(&self, id: &str) -> Theme {
        self.get(id).cloned().unwrap_or_else(soundcloud)
    }

    /// Non-blocking check for filesystem changes (debounced to 200 ms).
    pub fn poll_changed(&mut self) -> bool {
        let mut changed = false;
        while self.rx.try_recv().is_ok() {
            changed = true;
        }
        if changed && self.last_reload.elapsed() >= Duration::from_millis(200) {
            self.reload();
            true
        } else {
            false
        }
    }

    /// Write an example custom theme if the folder has no JSON files yet.
    pub fn write_example_if_empty(&self) -> std::io::Result<Option<PathBuf>> {
        let has_json = fs::read_dir(&self.dir)
            .map(|it| {
                it.filter_map(|e| e.ok())
                    .any(|e| e.path().extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("json")))
            })
            .unwrap_or(false);
        if has_json {
            return Ok(None);
        }
        let example = Theme {
            id: "midnight-orange".into(),
            name: "Midnight Orange".into(),
            dark: true,
            accent: "#FF7A1A".into(),
            bg: "#0A0A0C".into(),
            surface: "#111116".into(),
            surface_alt: "#1A1A22".into(),
            text: "#F1F1F4".into(),
            text_muted: "#8B8B99".into(),
            border: "#262630".into(),
            danger: "#FF5C6C".into(),
            success: "#52D689".into(),
            warning: "#FFB547".into(),
            radius: 5.0,
            spacing: 8.0,
            font_scale: 1.0,
            mono: false,
            author: Some("RustCloud example".into()),
        };
        let path = self.dir.join("midnight-orange.json");
        fs::write(&path, serde_json::to_vec_pretty(&example).unwrap_or_default())?;
        Ok(Some(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_theme_is_soundcloud_light_with_orange_accent() {
        let t = Theme::default();
        assert_eq!(t.id, "soundcloud");
        assert!(!t.dark);
        assert_eq!(t.accent, "#FF5500");
        assert_eq!(t.bg, "#FFFFFF");
        assert_eq!(t.text, "#333333");
    }

    #[test]
    fn presets_have_unique_ids_and_valid_colors() {
        let themes = builtin_themes();
        let mut ids: Vec<_> = themes.iter().map(|t| t.id.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), themes.len());
        for t in &themes {
            for hex in [&t.accent, &t.bg, &t.surface, &t.surface_alt, &t.text, &t.text_muted, &t.border, &t.danger, &t.success, &t.warning] {
                assert!(parse_hex(hex).is_some(), "{} has invalid color {hex}", t.id);
            }
            assert!(!t.name.is_empty());
        }
        let kinds: Vec<_> = themes.iter().map(|t| t.id.as_str()).collect();
        assert!(kinds.contains(&"soundcloud") && kinds.contains(&"amoled") && kinds.contains(&"light"));
        assert!(themes.iter().any(|t| t.dark) && themes.iter().any(|t| !t.dark));
    }

    #[test]
    fn hex_parsing_and_serialization() {
        assert!(parse_hex("a\u{20ac}bb").is_none());
        assert_eq!(parse_hex("#FF5500"), Some(egui::Color32::from_rgb(255, 85, 0)));
        assert_eq!(parse_hex("ff5500"), Some(egui::Color32::from_rgb(255, 85, 0)));
        assert_eq!(parse_hex("#FF550080").map(|c| c.a()), Some(128));
        assert_eq!(to_hex(egui::Color32::from_rgb(255, 85, 0)), "#FF5500");
        assert_eq!(parse_hex("#12"), None);
        assert_eq!(parse_hex("nonsense"), None);
    }

    #[test]
    fn custom_theme_loading_sanitizes_and_protects_builtin_ids() {
        let dir = tempfile::tempdir().unwrap();
        let mut custom = soundcloud_dark();
        custom.id = "soundcloud".into();
        custom.name = "Impostor".into();
        custom.accent = "not-a-color".into();
        custom.radius = 999.0;
        fs::write(dir.path().join("impostor.json"), serde_json::to_vec(&custom).unwrap()).unwrap();
        let mut invalid = String::from("{broken");
        invalid.push_str("json");
        fs::write(dir.path().join("zz-broken.json"), invalid).unwrap();
        let mut store = ThemeStore::load(dir.path());
        assert_eq!(store.reload(), 1);
        let loaded = store.get("soundcloud").unwrap();
        assert_eq!(loaded.name, "SoundCloud");
        let custom = store.get("soundcloud-custom").expect("custom id rewritten");
        assert_eq!(custom.accent, "#808080");
        assert_eq!(custom.radius, 24.0);
    }

    #[test]
    fn example_theme_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let store = ThemeStore::load(dir.path());
        let path = store.write_example_if_empty().unwrap().expect("written");
        assert!(path.exists());
        let parsed: Theme = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(parsed.id, "midnight-orange");
        let mut store2 = ThemeStore::load(dir.path());
        assert_eq!(store2.reload(), 1);
        assert!(store2.get("midnight-orange").is_some());
    }

    #[test]
    fn example_theme_respects_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("x.json"), "{}").unwrap();
        let store = ThemeStore::load(dir.path());
        assert!(store.write_example_if_empty().unwrap().is_none());
    }

    #[test]
    fn missing_theme_falls_back_to_soundcloud() {
        let dir = tempfile::tempdir().unwrap();
        let store = ThemeStore::load(dir.path());
        assert_eq!(store.get_or_default("does-not-exist").id, "soundcloud");
    }
}
