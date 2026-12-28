#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! rustcloud — native desktop client for SoundCloud.
//!
//! Single-file egui application over the workspace crates:
//! `rc-net` for discovery, `rc-player` for the online stream source and the
//! playback coordinator, `rc-audio` for the FFT tap and the output devices,
//! `rc-theme` for styling, `rc-core` for the domain types.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender};
use eframe::egui;
use egui::{Color32, RichText};

use rc_audio::{list_output_devices, AudioTap, DeviceInfo, SharedAudio, SpectrumAnalyzer, MAX_BANDS};
use rc_cache::Cache;
use rc_core::{format_duration, AppPaths, Track, TrackAccess};
use rc_net::SoundCloudClient;
use rc_player::{
    Command, Player, PlayerConfig, PlayerEventOut, PlayerHandle, PlayerSnapshot,
    RepeatMode, SoundCloudStreamSource, StreamSource,
};
use rc_theme::{apply_theme, builtin_themes, Theme, ThemeTuning};

const APP_TITLE: &str = "rustcloud";
const CRASH_LOG: &str = "rustcloud-crash.log";
const CACHE_BUDGET_BYTES: u64 = 2u64 << 30;
const SEARCH_PAGE: u32 = 40;
const FFT_SIZE: usize = 2048;
const VIS_BANDS: usize = if MAX_BANDS > 48 { 48 } else { MAX_BANDS };
const EQ_LABELS: [&str; 10] = ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];

// ---------------------------------------------------------------------------------------------
// Crash reporting
// ---------------------------------------------------------------------------------------------

fn crash_log_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(CRASH_LOG)))
        .unwrap_or_else(|| PathBuf::from(CRASH_LOG))
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let path = crash_log_path();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "<non-string panic>".to_string());
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_string());
        let body = format!(
            "rustcloud panic\nwhen: {stamp}\nthread: {}\nwhere: {location}\nmessage: {payload}\n\nbacktrace:\n{}\n",
            std::thread::current().name().unwrap_or("<unnamed>"),
            std::backtrace::Backtrace::force_capture()
        );
        let _ = std::fs::write(&path, body);
        default_hook(info);
    }));
}

// ---------------------------------------------------------------------------------------------
// Search worker
// ---------------------------------------------------------------------------------------------

enum SearchJob {
    Fresh(String),
    More { query: String, cursor: String },
}

enum SearchMsg {
    Done {
        append: bool,
        items: Vec<Track>,
        next: Option<String>,
    },
    Failed(String),
}

struct SearchWorker {
    jobs: Sender<(u64, SearchJob)>,
    results: Receiver<SearchMsg>,
    generation: Arc<AtomicU64>,
    counter: u64,
}

impl SearchWorker {
    fn new(client: Arc<SoundCloudClient>, ctx: egui::Context) -> Self {
        let (job_tx, job_rx) = unbounded::<(u64, SearchJob)>();
        let (res_tx, res_rx) = unbounded::<SearchMsg>();
        let generation = Arc::new(AtomicU64::new(0));
        let worker_gen = generation.clone();

        let spawned = std::thread::Builder::new()
            .name("rustcloud-search".into())
            .spawn(move || {
                while let Ok((gen, job)) = job_rx.recv() {
                    if worker_gen.load(Ordering::Relaxed) != gen {
                        continue;
                    }
                    let (append, query, cursor) = match job {
                        SearchJob::Fresh(q) => (false, q, None),
                        SearchJob::More { query, cursor } => (true, query, Some(cursor)),
                    };
                    let outcome = client.search_tracks(&query, SEARCH_PAGE, cursor.as_deref());
                    let msg = match outcome {
                        Ok(page) => SearchMsg::Done {
                            append,
                            items: page.items,
                            next: page.next,
                        },
                        Err(err) => SearchMsg::Failed(err.to_string()),
                    };
                    if worker_gen.load(Ordering::Relaxed) != gen {
                        continue;
                    }
                    if res_tx.send(msg).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });

        if let Err(err) = spawned {
            eprintln!("search worker failed to start: {err}");
        }

        Self { jobs: job_tx, results: res_rx, generation, counter: 0 }
    }

    fn submit(&mut self, job: SearchJob) {
        self.counter += 1;
        let gen = self.counter;
        self.generation.store(gen, Ordering::Relaxed);
        let _ = self.jobs.send((gen, job));
    }

    fn poll(&self) -> Vec<SearchMsg> {
        let mut out = Vec::new();
        while let Ok(msg) = self.results.try_recv() {
            out.push(msg);
        }
        out
    }
}

// ---------------------------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------------------------

struct RustcloudApp {
    client: Arc<SoundCloudClient>,
    cache: Option<Cache>,
    player: Player,
    audio: Arc<SharedAudio>,
    tap: Arc<AudioTap>,

    search: SearchWorker,
    query: String,
    results: Vec<Track>,
    cursor: Option<String>,
    searching: bool,
    loading_more: bool,
    search_error: Option<String>,
    last_query: String,

    themes: Vec<Theme>,
    theme_idx: usize,
    tuning: ThemeTuning,
    theme_dirty: bool,

    spectrum: SpectrumAnalyzer,
    tap_buf: Vec<f32>,

    devices: Vec<DeviceInfo>,
    devices_loaded: bool,
    device_id: Option<String>,

    seek_drag: Option<f32>,
    status: (String, Instant),
    configured_volume: f32,
}

impl RustcloudApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let paths = AppPaths::detect(false);
        let _ = paths.ensure();

        let cache = Cache::open(&paths.cache_dir, CACHE_BUDGET_BYTES).ok();
        let client = Arc::new(SoundCloudClient::new(Some(&paths.cache_dir)));

        let player = Player::start(PlayerConfig { volume: 0.8, ..PlayerConfig::default() })
            .expect("audio host could not start on any device");

        let audio = player.audio();
        let tap = audio.tap.clone();

        let mut spectrum = SpectrumAnalyzer::new(FFT_SIZE, VIS_BANDS, audio.sample_rate());
        spectrum.set_sample_rate(audio.sample_rate());

        let themes = builtin_themes();
        let theme_idx = themes
            .iter()
            .position(|t| t.id == "soundcloud_dark")
            .or_else(|| themes.iter().position(|t| t.dark))
            .unwrap_or(0);

        let search = SearchWorker::new(client.clone(), cc.egui_ctx.clone());

        Self {
            client,
            cache,
            player,
            audio,
            tap,
            search,
            query: String::new(),
            results: Vec::new(),
            cursor: None,
            searching: false,
            loading_more: false,
            search_error: None,
            last_query: String::new(),
            themes,
            theme_idx,
            tuning: ThemeTuning::default(),
            theme_dirty: true,
            spectrum,
            tap_buf: Vec::with_capacity(16384),
            devices: Vec::new(),
            devices_loaded: false,
            device_id: None,
            seek_drag: None,
            status: (String::new(), Instant::now()),
            configured_volume: 0.8,
        }
    }

    fn handle(&self) -> &PlayerHandle {
        self.player.handle()
    }

    fn make_source(&self, track: &Track) -> Option<Arc<dyn StreamSource>> {
        if !track.streamable {
            return None;
        }
        if matches!(track.access, TrackAccess::Unavailable | TrackAccess::DrmProtected) {
            return None;
        }
        let source = SoundCloudStreamSource::new(track, self.client.clone(), self.cache.clone());
        Some(Arc::new(source) as Arc<dyn StreamSource>)
    }

    fn say(&mut self, text: impl Into<String>) {
        self.status = (text.into(), Instant::now());
    }

    fn play_track(&mut self, track: &Track) {
        match self.make_source(track) {
            Some(src) => {
                let label = if track.artist.is_empty() {
                    track.title.clone()
                } else {
                    format!("{} — {}", track.artist, track.title)
                };
                self.handle().enqueue_and_play(src);
                self.say(format!("Играет: {label}"));
            }
            None => self.say(format!("«{}» недоступен для потока", track.title)),
        }
    }

    fn enqueue_track(&mut self, track: &Track) {
        match self.make_source(track) {
            Some(src) => {
                self.handle().enqueue(src);
                self.say(format!("В очередь: {}", track.title));
            }
            None => self.say(format!("«{}» недоступен для потока", track.title)),
        }
    }

    fn play_next_track(&mut self, track: &Track) {
        match self.make_source(track) {
            Some(src) => {
                self.handle().send(Command::PlayNext(src));
                self.say(format!("Далее: {}", track.title));
            }
            None => self.say(format!("«{}» недоступен для потока", track.title)),
        }
    }

    fn start_search(&mut self) {
        let q = self.query.trim().to_string();
        if q.is_empty() {
            self.results.clear();
            self.cursor = None;
            self.last_query.clear();
            return;
        }
        self.last_query = q.clone();
        self.searching = true;
        self.loading_more = false;
        self.search_error = None;
        self.search.submit(SearchJob::Fresh(q));
    }

    fn load_more(&mut self) {
        let Some(cursor) = self.cursor.clone() else { return };
        if self.last_query.is_empty() || self.loading_more {
            return;
        }
        self.loading_more = true;
        self.search.submit(SearchJob::More { query: self.last_query.clone(), cursor });
    }

    fn poll_search(&mut self) {
        for msg in self.search.poll() {
            match msg {
                SearchMsg::Done { append, items, next } => {
                    self.searching = false;
                    self.loading_more = false;
                    self.cursor = next;
                    if append {
                        self.results.extend(items);
                    } else {
                        self.results = items;
                    }
                }
                SearchMsg::Failed(message) => {
                    self.searching = false;
                    self.loading_more = false;
                    self.search_error = Some(message);
                }
            }
        }
    }

    fn poll_events(&mut self) {
        let mut last: Option<String> = None;
        while let Some(ev) = self.handle().try_recv() {
            match ev {
                PlayerEventOut::Failed { message, retryable } => {
                    last = Some(if retryable {
                        format!("Сбой воспроизведения: {message}")
                    } else {
                        format!("Ошибка: {message}")
                    });
                }
                PlayerEventOut::Devices(list) => {
                    self.devices_loaded = true;
                    if self.device_id.is_none() {
                        self.device_id = list.iter().find(|d| d.is_default).map(|d| d.id.clone());
                    }
                    self.devices = list;
                }
                PlayerEventOut::TrackStarted { .. }
                | PlayerEventOut::TrackEnded { .. }
                | PlayerEventOut::QueueChanged => {}
            }
        }
        if let Some(msg) = last {
            self.say(msg);
        }
    }

    fn poll_tap(&mut self) {
        let rate = self.audio.sample_rate();
        if self.spectrum.sample_rate() != rate {
            self.spectrum.set_sample_rate(rate);
        }
        self.tap_buf.clear();
        self.tap.drain(&mut self.tap_buf);
        if self.tap_buf.is_empty() {
            self.spectrum.decay();
        } else {
            self.spectrum.push(&self.tap_buf);
        }
    }

    fn apply_theme_if_needed(&mut self, ctx: &egui::Context) {
        if !self.theme_dirty {
            return;
        }
        if let Some(theme) = self.themes.get(self.theme_idx) {
            apply_theme(ctx, theme, &self.tuning);
        }
        self.theme_dirty = false;
    }

    fn refresh_devices(&mut self) {
        self.devices = list_output_devices();
        self.devices_loaded = true;
        if self.device_id.is_none() {
            self.device_id = self.devices.iter().find(|d| d.is_default).map(|d| d.id.clone());
        }
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        let (space, left, right, up, down) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
            )
        });
        if space {
            self.handle().toggle_pause();
        }
        if left {
            let pos = self.handle().snapshot().position_ms;
            self.handle().seek_ms(pos.saturating_sub(5_000));
        }
        if right {
            let pos = self.handle().snapshot().position_ms;
            self.handle().seek_ms(pos.saturating_add(5_000));
        }
        if up {
            self.configured_volume = (self.configured_volume + 0.05).min(1.5);
            self.handle().set_volume(self.configured_volume);
        }
        if down {
            self.configured_volume = (self.configured_volume - 0.05).max(0.0);
            self.handle().set_volume(self.configured_volume);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// UI — search
// ---------------------------------------------------------------------------------------------

impl RustcloudApp {
    fn ui_search(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 96.0).max(160.0);
            let edit = egui::TextEdit::singleline(&mut self.query)
                .hint_text("Поиск треков на SoundCloud")
                .desired_width(width);
            let resp = ui.add(edit);
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("Найти").clicked() || enter) && !self.searching {
                self.start_search();
            }
            if self.searching {
                ui.spinner();
            }
        });

        if let Some(err) = self.search_error.clone() {
            ui.add_space(4.0);
            ui.colored_label(ui.visuals().error_fg_color, format!("Поиск не удался: {err}"));
        }

        ui.add_space(4.0);
        ui.separator();

        if self.results.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Введите запрос — треки SoundCloud появятся здесь").weak());
            });
            return;
        }

        let mut play: Option<Track> = None;
        let mut queue: Option<Track> = None;
        let mut upcoming: Option<Track> = None;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for track in &self.results {
                    let mut row_play = false;
                    let mut row_queue = false;
                    let mut row_next = false;

                    ui.horizontal(|ui| {
                        if ui
                            .button(RichText::new("▶").size(14.0))
                            .on_hover_text("Играть")
                            .clicked()
                        {
                            row_play = true;
                        }
                        if ui.button("＋").on_hover_text("В очередь").clicked() {
                            row_queue = true;
                        }
                        if ui.button("⤴").on_hover_text("Играть следующим").clicked() {
                            row_next = true;
                        }

                        if ui
                            .selectable_label(false, RichText::new(&track.title).strong())
                            .clicked()
                        {
                            row_play = true;
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format_duration(track.duration_ms))
                                    .monospace()
                                    .weak(),
                            );
                        });
                    });

                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&track.artist).small().weak());
                        if let Some(genre) = &track.genre {
                            ui.label(RichText::new(genre).small().weak());
                        }
                        match track.access {
                            TrackAccess::PreviewOnly => {
                                ui.label(
                                    RichText::new("превью")
                                        .small()
                                        .color(ui.visuals().warn_fg_color),
                                );
                            }
                            TrackAccess::DrmProtected => {
                                ui.label(
                                    RichText::new("DRM")
                                        .small()
                                        .color(ui.visuals().error_fg_color),
                                );
                            }
                            TrackAccess::Unavailable => {
                                ui.label(
                                    RichText::new("недоступен")
                                        .small()
                                        .color(ui.visuals().error_fg_color),
                                );
                            }
                            TrackAccess::Full => {}
                        }
                    });

                    if row_play {
                        play = Some(track.clone());
                    }
                    if row_queue {
                        queue = Some(track.clone());
                    }
                    if row_next {
                        upcoming = Some(track.clone());
                    }

                    ui.separator();
                }

                if self.cursor.is_some() {
                    ui.add_space(8.0);
                    ui.vertical_centered(|ui| {
                        if self.loading_more {
                            ui.spinner();
                        } else if ui.button("Загрузить ещё").clicked() {
                            self.load_more();
                        }
                    });
                }
            });

        if let Some(t) = play {
            self.play_track(&t);
        }
        if let Some(t) = queue {
            self.enqueue_track(&t);
        }
        if let Some(t) = upcoming {
            self.play_next_track(&t);
        }
    }

    // -----------------------------------------------------------------------------------------
    // UI — queue
    // -----------------------------------------------------------------------------------------

    fn ui_queue(&mut self, ui: &mut egui::Ui, snap: &PlayerSnapshot) {
        ui.horizontal(|ui| {
            ui.heading("Очередь");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if snap.queue_len > 0 && ui.small_button("очистить").clicked() {
                    self.handle().send(Command::ClearQueue);
                }
            });
        });

        if snap.queue_len == 0 {
            ui.label(RichText::new("Пусто").weak());
            return;
        }

        let mut play_index: Option<usize> = None;
        let mut remove: Option<usize> = None;

        egui::ScrollArea::vertical()
            .max_height(200.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for idx in 0..snap.queue_len {
                    let label = format!("Трек {}", idx + 1);
                    let current = snap.current == Some(idx);
                    ui.horizontal(|ui| {
                        if ui.small_button("✕").on_hover_text("Убрать").clicked() {
                            remove = Some(idx);
                        }
                        let text = if current {
                            RichText::new(format!("▶ {label}")).strong()
                        } else {
                            RichText::new(format!("{}. {label}", idx + 1))
                        };
                        if ui.selectable_label(current, text).clicked() {
                            play_index = Some(idx);
                        }
                    });
                }
            });

        if let Some(idx) = play_index {
            self.handle().play_index(idx);
        }
        if let Some(idx) = remove {
            self.handle().send(Command::RemoveAt(idx));
        }
    }

    // -----------------------------------------------------------------------------------------
    // UI — visualiser
    // -----------------------------------------------------------------------------------------

    fn ui_visualizer(&mut self, ui: &mut egui::Ui) {
        let height = 110.0;
        let size = egui::vec2(ui.available_width(), height);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let painter = ui.painter_at(rect);
        let visuals = ui.visuals().clone();
        painter.rect_filled(rect, 6.0, visuals.extreme_bg_color);

        let levels = self.spectrum.levels();
        if levels.is_empty() {
            return;
        }

        let accent = visuals.hyperlink_color;
        let count = levels.len() as f32;
        let gap = 2.0f32;
        let bar_w = ((rect.width() - gap * (count + 1.0)) / count).max(1.0);
        let floor = rect.bottom() - 4.0;

        for (i, level) in levels.iter().enumerate() {
            let v = level.clamp(0.0, 1.0).powf(0.62);
            let h = (rect.height() - 10.0) * v;
            if h < 0.5 {
                continue;
            }
            let x = rect.left() + gap + i as f32 * (bar_w + gap);
            let bar = egui::Rect::from_min_size(egui::pos2(x, floor - h), egui::vec2(bar_w, h));
            let alpha = (150.0 + 105.0 * v) as u8;
            let color = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), alpha);
            painter.rect_filled(bar, 1.5, color);
        }
    }

    // -----------------------------------------------------------------------------------------
    // UI — equaliser
    // -----------------------------------------------------------------------------------------

    fn ui_eq(&mut self, ui: &mut egui::Ui, snap: &PlayerSnapshot) {
        ui.heading("Эквалайзер");

        let mut enabled = snap.eq_enabled;
        if ui.checkbox(&mut enabled, "Включён").changed() {
            self.handle().set_eq_enabled(enabled);
        }

        ui.horizontal_wrapped(|ui| {
            for (name, key, _) in rc_core::EQ_PRESETS {
                if ui.small_button(*name).clicked() {
                    self.handle().set_eq_preset(*key);
                }
            }
        });

        ui.add_enabled_ui(enabled, |ui| {
            for i in 0..10 {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(EQ_LABELS[i]).small().monospace());
                    let mut gain = snap.eq_gains[i];
                    let resp = ui.add(
                        egui::Slider::new(&mut gain, -12.0..=12.0)
                            .show_value(true)
                            .fixed_decimals(1),
                    );
                    if resp.changed() {
                        self.handle().set_eq_band(i, gain);
                    }
                });
            }
        });
    }

    // -----------------------------------------------------------------------------------------
    // UI — themes / devices
    // -----------------------------------------------------------------------------------------

    fn ui_themes(&mut self, ui: &mut egui::Ui) {
        ui.heading("Оформление");
        let current = self
            .themes
            .get(self.theme_idx)
            .map(|t| t.name.clone())
            .unwrap_or_else(|| "—".to_string());

        egui::ComboBox::from_label("Тема")
            .selected_text(current)
            .show_ui(ui, |ui| {
                for (i, theme) in self.themes.iter().enumerate() {
                    if ui.selectable_label(i == self.theme_idx, &theme.name).clicked() {
                        self.theme_idx = i;
                        self.theme_dirty = true;
                    }
                }
            });

        if ui
            .add(egui::Slider::new(&mut self.tuning.font_scale, 0.8..=1.4).text("шрифт"))
            .changed()
        {
            self.theme_dirty = true;
        }
        if ui
            .add(egui::Slider::new(&mut self.tuning.radius_scale, 0.0..=2.0).text("радиус"))
            .changed()
        {
            self.theme_dirty = true;
        }
        if ui.button("Сбросить").clicked() {
            self.tuning = ThemeTuning::default();
            self.theme_dirty = true;
        }
    }

    fn ui_devices(&mut self, ui: &mut egui::Ui) {
        ui.heading("Устройство вывода");

        if !self.devices_loaded {
            if ui.button("Найти устройства").clicked() {
                self.refresh_devices();
            }
            return;
        }

        let current = self
            .device_id
            .as_ref()
            .and_then(|id| self.devices.iter().find(|d| &d.id == id))
            .map(|d| d.name.clone())
            .unwrap_or_else(|| "По умолчанию".to_string());

        egui::ComboBox::from_label("Выход")
            .selected_text(current)
            .show_ui(ui, |ui| {
                if ui.selectable_label(self.device_id.is_none(), "По умолчанию").clicked() {
                    self.device_id = None;
                    self.handle().set_device(None);
                }
                for dev in &self.devices {
                    let selected = self.device_id.as_deref() == Some(dev.id.as_str());
                    if ui.selectable_label(selected, &dev.name).clicked() {
                        self.device_id = Some(dev.id.clone());
                        self.handle().set_device(Some(dev.id.clone()));
                    }
                }
            });

        if ui.small_button("Обновить список").clicked() {
            self.refresh_devices();
        }
    }

    // -----------------------------------------------------------------------------------------
    // UI — transport
    // -----------------------------------------------------------------------------------------

    fn ui_transport(&mut self, ui: &mut egui::Ui, snap: &PlayerSnapshot) {
        let ready = snap.current.is_some();
        let duration = snap.duration_ms;

        ui.horizontal(|ui| {
            if ui
                .add_enabled(ready, egui::Button::new(RichText::new("⏮").size(16.0)))
                .on_hover_text("Предыдущий")
                .clicked()
            {
                self.handle().previous();
            }
            let play_label = if snap.playing { "⏸" } else { "▶" };
            if ui
                .add_enabled(ready, egui::Button::new(RichText::new(play_label).size(16.0)))
                .clicked()
            {
                self.handle().toggle_pause();
            }
            if ui
                .add_enabled(ready, egui::Button::new(RichText::new("⏭").size(16.0)))
                .on_hover_text("Следующий")
                .clicked()
            {
                self.handle().next();
            }
            if ui
                .add_enabled(ready, egui::Button::new(RichText::new("⏹").size(16.0)))
                .on_hover_text("Стоп")
                .clicked()
            {
                self.handle().send(Command::Stop);
            }

            ui.separator();

            let mut shuffle = snap.shuffle;
            if ui.toggle_value(&mut shuffle, "🔀").on_hover_text("Перемешать").changed() {
                self.handle().set_shuffle(shuffle);
            }

            let repeat = match snap.repeat {
                RepeatMode::Off => "без повтора",
                RepeatMode::All => "повтор всех",
                RepeatMode::One => "повтор одного",
            };
            if ui.button(repeat).clicked() {
                let next = match snap.repeat {
                    RepeatMode::Off => RepeatMode::All,
                    RepeatMode::All => RepeatMode::One,
                    RepeatMode::One => RepeatMode::Off,
                };
                self.handle().set_repeat(next);
            }

            ui.separator();

            ui.label(RichText::new(format_duration(snap.position_ms)).monospace());
            ui.label(RichText::new("/").weak());
            ui.label(RichText::new(format_duration(duration)).monospace().weak());

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut volume = self.configured_volume;
                if ui
                    .add(
                        egui::Slider::new(&mut volume, 0.0..=1.5)
                            .show_value(false)
                            .text("🔊"),
                    )
                    .changed()
                {
                    self.configured_volume = volume;
                    self.handle().set_volume(volume);
                }
            });
        });

        if duration > 0 {
            let max = duration as f32;
            let mut value = self.seek_drag.unwrap_or(snap.position_ms as f32);
            let resp = ui.add(
                egui::Slider::new(&mut value, 0.0..=max)
                    .show_value(false)
                    .trailing_fill(true),
            );
            if resp.dragged() {
                self.seek_drag = Some(value);
            }
            if resp.drag_stopped() {
                self.seek_drag = None;
                self.handle().seek_ms(value as u64);
            }
        } else {
            self.seek_drag = None;
        }

        ui.horizontal(|ui| {
            let now = snap
                .current
                .map(|i| format!("Трек {}", i + 1))
                .unwrap_or_default();
            if now.is_empty() {
                ui.label(RichText::new("Ничего не играет").weak());
            } else {
                ui.label(RichText::new(now).strong());
            }
            ui.label(RichText::new(snap.phase).small().weak());
            if snap.underruns > 0 {
                ui.label(
                    RichText::new(format!("underruns {}", snap.underruns))
                        .small()
                        .color(ui.visuals().warn_fg_color),
                );
            }
            if let Some(dev) = &snap.device {
                ui.label(RichText::new(dev).small().weak());
            }
        });
    }
}

// ---------------------------------------------------------------------------------------------
// eframe glue
// ---------------------------------------------------------------------------------------------

impl eframe::App for RustcloudApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.apply_theme_if_needed(&ctx);
        self.poll_events();
        self.poll_search();
        self.poll_tap();
        self.keyboard(&ctx);
        ctx.request_repaint_after(Duration::from_millis(33));

        let snap = self.handle().snapshot();

        egui::Panel::top("header").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading(RichText::new(APP_TITLE).strong());
                ui.label(RichText::new("SoundCloud").weak().small());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(err) = &snap.error {
                        ui.colored_label(ui.visuals().error_fg_color, RichText::new(err).small());
                    }
                });
            });
            ui.add_space(4.0);
        });

        egui::Panel::bottom("transport").resizable(false).show(ui, |ui| {
            ui.add_space(6.0);
            self.ui_transport(ui, &snap);

            let (text, at) = self.status.clone();
            if !text.is_empty() && at.elapsed() < Duration::from_secs(12) {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(text).small().color(ui.visuals().warn_fg_color));
                });
            }
            ui.add_space(6.0);
        });

        egui::Panel::right("side")
            .resizable(true)
            .default_size(340.0)
            .min_size(280.0)
            .max_size(560.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(6.0);
                        self.ui_queue(ui, &snap);
                        ui.add_space(8.0);
                        ui.separator();
                        self.ui_visualizer(ui);
                        ui.add_space(8.0);
                        ui.separator();
                        self.ui_eq(ui, &snap);
                        ui.add_space(8.0);
                        ui.separator();
                        self.ui_themes(ui);
                        ui.add_space(8.0);
                        ui.separator();
                        self.ui_devices(ui);
                        ui.add_space(12.0);
                    });
            });

        self.ui_search(ui);
    }
}

fn main() -> eframe::Result<()> {
    install_panic_hook();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([860.0, 560.0])
            .with_title(APP_TITLE)
            .with_app_id("rustcloud"),
        ..Default::default()
    };

    eframe::run_native(
        APP_TITLE,
        options,
        Box::new(|cc| Ok(Box::new(RustcloudApp::new(cc)))),
    )
}

