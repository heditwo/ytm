//! Small user preferences, saved as JSON in the data directory.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use crate::Result;
use crate::paths::Paths;

/// Slider volume, 0 to 100 percent.
const MAX_VOLUME: f32 = 100.0;

pub const MAX_CROSSFADE_SECONDS: f32 = 12.0;

pub const GIB: u64 = 1024 * 1024 * 1024;
pub(crate) const MIN_AUDIO_CACHE_LIMIT: u64 = 64 * 1024 * 1024;
pub(crate) const MAX_AUDIO_CACHE_LIMIT: u64 = 64 * GIB;
pub const DEFAULT_AUDIO_CACHE_LIMIT: u64 = 2 * GIB;
pub const AUDIO_CACHE_CAPS: [u64; 4] = [GIB, 2 * GIB, 5 * GIB, 10 * GIB];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioQuality {
    #[default]
    Auto,
    High,
    Normal,
    DataSaver,
}

impl AudioQuality {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::High => "high",
            Self::Normal => "normal",
            Self::DataSaver => "data_saver",
        }
    }

    pub fn from_name(value: &str) -> Self {
        match value {
            "high" => Self::High,
            "normal" => Self::Normal,
            "data_saver" => Self::DataSaver,
            _ => Self::Auto,
        }
    }

    /// Label for the Settings quality selector.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::High => "High",
            Self::Normal => "Normal",
            Self::DataSaver => "Data saver",
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::High => 1,
            Self::Normal => 2,
            Self::DataSaver => 3,
        }
    }

    pub const fn from_index(index: usize) -> Self {
        match index {
            1 => Self::High,
            2 => Self::Normal,
            3 => Self::DataSaver,
            _ => Self::Auto,
        }
    }
}

pub const AUDIO_QUALITY_ORDER: [AudioQuality; 4] =
    [AudioQuality::Auto, AudioQuality::High, AudioQuality::Normal, AudioQuality::DataSaver];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::All => "all",
            Self::One => "one",
        }
    }

    pub fn from_name(value: &str) -> Self {
        match value {
            "all" => Self::All,
            "one" => Self::One,
            _ => Self::Off,
        }
    }

    /// Off -> All -> One -> Off.
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub volume: f32,
    pub muted: bool,
    /// Report plays to YouTube, so the phone's YouTube Music history shows them.
    pub report_history: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    /// Seconds; 0 turns crossfade off.
    pub crossfade_seconds: f32,
    /// Discord Rich Presence.
    pub discord_presence: bool,
    /// Preferred stream bitrate.
    pub audio_quality: AudioQuality,
    /// Apply YouTube's loudness gain; false keeps stream level.
    pub normalize_volume: bool,
    pub audio_cache_limit_bytes: u64,
    /// Install newer releases in the background.
    pub auto_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            volume: MAX_VOLUME,
            muted: false,
            report_history: true,
            shuffle: false,
            repeat: RepeatMode::Off,
            crossfade_seconds: 0.0,
            discord_presence: true,
            audio_quality: AudioQuality::Auto,
            normalize_volume: true,
            audio_cache_limit_bytes: DEFAULT_AUDIO_CACHE_LIMIT,
            auto_update: true,
        }
    }
}

impl Settings {
    /// Saved settings, or defaults when missing or damaged.
    pub fn load() -> Self {
        Paths::resolve().map(|paths| Self::load_from(&paths.settings())).unwrap_or_default()
    }

    /// Writes atomically via a temporary file in the same directory.
    pub fn save(&self) -> Result<()> {
        let paths = Paths::resolve()?;
        self.save_to(&paths.settings())
    }

    fn load_from(path: &Path) -> Self {
        let Ok(text) = fs::read_to_string(path) else { return Self::default() };
        let Ok(value) = serde_json::from_str::<Value>(&text) else { return Self::default() };
        let volume = value.get("volume").and_then(Value::as_f64).unwrap_or(MAX_VOLUME as f64) as f32;
        let muted = value.get("muted").and_then(Value::as_bool).unwrap_or(false);
        let report_history = value.get("report_history").and_then(Value::as_bool).unwrap_or(true);
        let shuffle = value.get("shuffle").and_then(Value::as_bool).unwrap_or(false);
        let repeat = value.get("repeat").and_then(Value::as_str).map(RepeatMode::from_name).unwrap_or_default();
        let crossfade = value.get("crossfade_seconds").and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let discord_presence = value.get("discord_presence").and_then(Value::as_bool).unwrap_or(true);
        let audio_quality =
            value.get("audio_quality").and_then(Value::as_str).map(AudioQuality::from_name).unwrap_or_default();
        let normalize_volume = value.get("normalize_volume").and_then(Value::as_bool).unwrap_or(true);
        let audio_cache_limit_bytes = value
            .get("audio_cache_limit_bytes")
            .and_then(Value::as_u64)
            .map(clamp_audio_cache_limit)
            .unwrap_or(DEFAULT_AUDIO_CACHE_LIMIT);
        let auto_update = value.get("auto_update").and_then(Value::as_bool).unwrap_or(true);
        Self {
            volume: clamp_volume(volume),
            muted,
            report_history,
            shuffle,
            repeat,
            crossfade_seconds: clamp_crossfade(crossfade),
            discord_presence,
            audio_quality,
            normalize_volume,
            audio_cache_limit_bytes,
            auto_update,
        }
    }

    fn save_to(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(&json!({
            "volume": clamp_volume(self.volume),
            "muted": self.muted,
            "report_history": self.report_history,
            "shuffle": self.shuffle,
            "repeat": self.repeat.as_str(),
            "crossfade_seconds": clamp_crossfade(self.crossfade_seconds),
            "discord_presence": self.discord_presence,
            "audio_quality": self.audio_quality.as_str(),
            "normalize_volume": self.normalize_volume,
            "audio_cache_limit_bytes": clamp_audio_cache_limit(self.audio_cache_limit_bytes),
            "auto_update": self.auto_update,
        }))?;
        crate::paths::write_private(path, &text)
    }
}

pub fn clamp_volume(percent: f32) -> f32 {
    if percent.is_finite() { percent.clamp(0.0, MAX_VOLUME) } else { 0.0 }
}

pub fn clamp_crossfade(seconds: f32) -> f32 {
    if seconds.is_finite() { seconds.clamp(0.0, MAX_CROSSFADE_SECONDS) } else { 0.0 }
}

pub fn clamp_audio_cache_limit(bytes: u64) -> u64 {
    bytes.clamp(MIN_AUDIO_CACHE_LIMIT, MAX_AUDIO_CACHE_LIMIT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ytm-settings-test-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir.join("settings.json")
    }

    #[test]
    fn round_trips_settings_through_a_temporary_file() {
        let path = temp_path("round-trip");
        let settings = Settings {
            volume: 37.5,
            muted: true,
            report_history: false,
            shuffle: true,
            repeat: RepeatMode::One,
            crossfade_seconds: 5.5,
            discord_presence: false,
            audio_quality: AudioQuality::DataSaver,
            normalize_volume: false,
            audio_cache_limit_bytes: 5 * GIB,
            auto_update: false,
        };
        settings.save_to(&path).unwrap();
        assert_eq!(Settings::load_from(&path), settings);
        assert!(!path.with_extension("json.tmp").exists());
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn missing_or_invalid_settings_fall_back_to_defaults() {
        let path = temp_path("defaults");
        assert_eq!(Settings::load_from(&path), Settings::default());
        fs::write(&path, "not json").unwrap();
        assert_eq!(Settings::load_from(&path), Settings::default());
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn auto_update_defaults_on_and_can_be_turned_off() {
        let path = temp_path("auto-update");
        assert!(Settings::load_from(&path).auto_update);
        fs::write(&path, r#"{"auto_update": false}"#).unwrap();
        assert!(!Settings::load_from(&path).auto_update);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn report_history_defaults_on_and_can_be_turned_off() {
        let path = temp_path("report-history");
        assert!(Settings::load_from(&path).report_history);
        fs::write(&path, r#"{"report_history": false}"#).unwrap();
        assert!(!Settings::load_from(&path).report_history);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn discord_presence_defaults_on_and_loads_from_existing_files() {
        let path = temp_path("discord-presence");
        assert!(Settings::load_from(&path).discord_presence);
        fs::write(&path, r#"{"volume": 50.0, "muted": false}"#).unwrap();
        assert!(Settings::load_from(&path).discord_presence);
        fs::write(&path, r#"{"discord_presence": false}"#).unwrap();
        assert!(!Settings::load_from(&path).discord_presence);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn load_clamps_volume_into_range() {
        let path = temp_path("clamp");
        fs::write(&path, r#"{"volume": 250.0, "muted": false}"#).unwrap();
        assert_eq!(Settings::load_from(&path).volume, 100.0);
        fs::write(&path, r#"{"volume": -3.0}"#).unwrap();
        assert_eq!(Settings::load_from(&path).volume, 0.0);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn new_settings_default_for_old_files_and_round_trip() {
        let path = temp_path("old-file");
        fs::write(&path, r#"{"volume": 42.0, "crossfade_seconds": 3.0}"#).unwrap();
        let old = Settings::load_from(&path);
        assert_eq!(old.audio_quality, AudioQuality::Auto);
        assert!(old.normalize_volume);
        assert_eq!(old.audio_cache_limit_bytes, DEFAULT_AUDIO_CACHE_LIMIT);
        assert!(old.discord_presence);
        assert_eq!(old.volume, 42.0);

        let updated = Settings {
            audio_quality: AudioQuality::High,
            normalize_volume: false,
            audio_cache_limit_bytes: 10 * GIB,
            ..old
        };
        updated.save_to(&path).unwrap();
        let loaded = Settings::load_from(&path);
        assert_eq!(loaded.audio_quality, AudioQuality::High);
        assert!(!loaded.normalize_volume);
        assert_eq!(loaded.audio_cache_limit_bytes, 10 * GIB);

        fs::write(&path, r#"{"audio_quality": "bogus", "audio_cache_limit_bytes": 1}"#).unwrap();
        let clamped = Settings::load_from(&path);
        assert_eq!(clamped.audio_quality, AudioQuality::Auto);
        assert_eq!(clamped.audio_cache_limit_bytes, MIN_AUDIO_CACHE_LIMIT);

        fs::write(&path, r#"{"audio_quality": "data_saver", "audio_cache_limit_bytes": 999999999999}"#).unwrap();
        let high = Settings::load_from(&path);
        assert_eq!(high.audio_quality, AudioQuality::DataSaver);
        assert_eq!(high.audio_cache_limit_bytes, MAX_AUDIO_CACHE_LIMIT);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn audio_quality_names_and_indices_round_trip() {
        for (index, quality) in AUDIO_QUALITY_ORDER.into_iter().enumerate() {
            assert_eq!(quality.index(), index);
            assert_eq!(AudioQuality::from_index(index), quality);
            assert_eq!(AudioQuality::from_name(quality.as_str()), quality);
        }
        assert_eq!(AudioQuality::from_index(99), AudioQuality::Auto);
        assert_eq!(AudioQuality::from_index(0).label(), "Auto");
        assert_eq!(AudioQuality::DataSaver.label(), "Data saver");
    }

    #[test]
    fn shuffle_repeat_and_crossfade_default_off() {
        let settings = Settings::default();
        assert!(!settings.shuffle);
        assert_eq!(settings.repeat, RepeatMode::Off);
        assert_eq!(settings.crossfade_seconds, 0.0);
        let r = RepeatMode::Off;
        assert_eq!(r.next(), RepeatMode::All);
        assert_eq!(RepeatMode::All.next(), RepeatMode::One);
        assert_eq!(RepeatMode::One.next(), RepeatMode::Off);
    }

    #[test]
    fn load_clamps_crossfade_and_reads_repeat_and_shuffle() {
        let path = temp_path("crossfade");
        fs::write(&path, r#"{"crossfade_seconds": 20.0, "shuffle": true, "repeat": "all"}"#).unwrap();
        let loaded = Settings::load_from(&path);
        assert_eq!(loaded.crossfade_seconds, 12.0);
        assert!(loaded.shuffle);
        assert_eq!(loaded.repeat, RepeatMode::All);
        fs::write(&path, r#"{"crossfade_seconds": -4.0, "repeat": "bogus"}"#).unwrap();
        let loaded = Settings::load_from(&path);
        assert_eq!(loaded.crossfade_seconds, 0.0);
        assert_eq!(loaded.repeat, RepeatMode::Off);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
