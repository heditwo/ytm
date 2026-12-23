//! Settings page state and cache actions.

use std::path::Path;
use std::process::{Command, Stdio};

use ytm_core::{AUDIO_CACHE_CAPS, AudioQuality, DEFAULT_AUDIO_CACHE_LIMIT, Settings, clamp_audio_cache_limit};

use super::{State, spawn};

pub(crate) struct SettingsUi {
    pub(crate) audio_quality: AudioQuality,
    pub(crate) report_history: bool,
    pub(crate) auto_update: bool,
    pub(crate) cache_limit_bytes: u64,
    pub(crate) cache_bytes: u64,
    pub(crate) cache_loaded: bool,
    pub(crate) cache_loading: bool,
    pub(crate) clearing: bool,
    pub(crate) notice: Option<String>,
}

impl Default for SettingsUi {
    fn default() -> Self {
        Self {
            audio_quality: AudioQuality::Auto,
            report_history: true,
            auto_update: true,
            cache_limit_bytes: DEFAULT_AUDIO_CACHE_LIMIT,
            cache_bytes: 0,
            cache_loaded: false,
            cache_loading: false,
            clearing: false,
            notice: None,
        }
    }
}

impl State {
    pub(crate) fn enter_settings_page(&mut self) {
        if !self.is_ready() {
            return;
        }
        let settings = Settings::load();
        self.settings_page.audio_quality = settings.audio_quality;
        self.settings_page.report_history = settings.report_history;
        self.settings_page.auto_update = settings.auto_update;
        self.settings_page.cache_limit_bytes = settings.audio_cache_limit_bytes;
        self.settings_page.cache_loaded = false;
        self.settings_page.notice = None;
        self.refresh_cache_usage();
    }

    pub(crate) fn apply_settings_values(&mut self, settings: &Settings) {
        self.settings_page.audio_quality = settings.audio_quality;
        self.settings_page.report_history = settings.report_history;
        self.settings_page.auto_update = settings.auto_update;
        self.settings_page.cache_limit_bytes = settings.audio_cache_limit_bytes;
        if let Some(client) = self.client() {
            client.streams().set_audio_quality(settings.audio_quality);
            client.streams().set_audio_cache_limit(settings.audio_cache_limit_bytes);
        }
    }

    fn save_settings_fields(&mut self) {
        let mut settings = Settings::load();
        settings.audio_quality = self.settings_page.audio_quality;
        settings.normalize_volume = self.playback.normalize_volume;
        settings.report_history = self.settings_page.report_history;
        settings.auto_update = self.settings_page.auto_update;
        settings.audio_cache_limit_bytes = self.settings_page.cache_limit_bytes;
        if let Err(err) = settings.save() {
            eprintln!("ytm: couldn't save settings: {err}");
            self.error = Some(format!("Couldn't save settings: {err}"));
        }
    }

    pub(crate) fn set_audio_quality(&mut self, quality: AudioQuality) {
        self.settings_page.audio_quality = quality;
        if let Some(client) = self.client() {
            client.streams().set_audio_quality(quality);
        }
        self.save_settings_fields();
    }

    pub(crate) fn set_audio_quality_index(&mut self, index: usize) {
        self.set_audio_quality(AudioQuality::from_index(index));
    }

    pub(crate) fn toggle_normalize_volume(&mut self) {
        self.playback.normalize_volume = !self.playback.normalize_volume;
        self.save_settings_fields();
    }

    pub(crate) fn set_report_history(&mut self, on: bool) {
        self.settings_page.report_history = on;
        self.save_settings_fields();
    }

    pub(crate) fn set_auto_update(&mut self, on: bool) {
        self.settings_page.auto_update = on;
        self.save_settings_fields();
        self.auto_update_changed(on);
    }

    pub(crate) fn set_cache_limit_index(&mut self, index: usize) {
        let bytes = AUDIO_CACHE_CAPS.get(index).copied().unwrap_or(DEFAULT_AUDIO_CACHE_LIMIT);
        self.set_cache_limit_bytes(bytes);
    }

    pub(crate) fn set_cache_limit_bytes(&mut self, bytes: u64) {
        self.settings_page.cache_limit_bytes = clamp_audio_cache_limit(bytes);
        if let Some(client) = self.client() {
            client.streams().set_audio_cache_limit(self.settings_page.cache_limit_bytes);
            self.settings_page.cache_bytes = client.streams().audio_cache_bytes();
            self.settings_page.cache_loaded = true;
        }
        self.save_settings_fields();
    }

    pub(crate) fn refresh_cache_usage(&mut self) {
        let Some(client) = self.client() else { return };
        if self.settings_page.cache_loading {
            return;
        }
        self.settings_page.cache_loading = true;
        let handle = self.handle.clone();
        spawn("ytm-cache-usage", move || {
            let bytes = client.streams().audio_cache_bytes();
            handle.update(move |s, _| {
                s.settings_page.cache_bytes = bytes;
                s.settings_page.cache_loaded = true;
                s.settings_page.cache_loading = false;
            });
        });
    }

    pub(crate) fn clear_cache(&mut self) {
        let Some(client) = self.client() else {
            self.settings_page.notice = Some("Cache is empty".into());
            return;
        };
        if self.settings_page.clearing {
            return;
        }
        self.settings_page.clearing = true;
        self.settings_page.notice = None;
        let handle = self.handle.clone();
        spawn("ytm-clear-cache", move || {
            let result = client.clear_cache();
            handle.update(move |s, _| {
                s.settings_page.clearing = false;
                match result {
                    Ok(()) => {
                        s.settings_page.cache_bytes = 0;
                        s.settings_page.cache_loaded = true;
                        s.settings_page.notice = Some("Cache cleared.".into());
                    }
                    Err(err) => s.error = Some(format!("Couldn't clear cache: {err}")),
                }
            });
        });
    }

    pub(crate) fn open_data_folder(&mut self) {
        let Some(client) = self.client() else { return };
        let path = client.data_dir().to_path_buf();
        if let Err(err) = open_path(&path) {
            self.error = Some(format!("Couldn't open data folder: {err}"));
        }
    }

    pub(crate) fn open_log(&mut self) {
        let Some(path) = crate::log::path() else {
            self.error = Some("Couldn't find the log file location.".into());
            return;
        };
        if !path.is_file() {
            self.error = Some(format!("Log file not found: {}", path.display()));
            return;
        }
        if let Err(err) = open_path(&path) {
            self.error = Some(format!("Couldn't open log file: {err}"));
        }
    }
}

fn open_path(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(path);
        command
    };
    #[cfg(windows)]
    let mut command = {
        let mut command = Command::new("explorer");
        command.arg(path);
        command
    };
    #[cfg(not(any(target_os = "linux", windows)))]
    let mut command = {
        let mut command = Command::new("open");
        command.arg(path);
        command
    };
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(drop)
}
