//! Small user preferences, saved as JSON in the data directory.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use crate::Result;
use crate::paths::Paths;

/// Slider volume in percent, 0 to 100.
const MAX_VOLUME: f32 = 100.0;

/// Crossfade length in seconds, 0 to 12.
pub const MAX_CROSSFADE_SECONDS: f32 = 12.0;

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
        }
    }
}

impl Settings {
    /// Reads the saved settings; a missing or damaged file gives the defaults.
    pub fn load() -> Self {
        Paths::resolve().map(|paths| Self::load_from(&paths.settings())).unwrap_or_default()
    }

    /// Writes atomically through a temporary file in the same directory.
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
        Self {
            volume: clamp_volume(volume),
            muted,
            report_history,
            shuffle,
            repeat,
            crossfade_seconds: clamp_crossfade(crossfade),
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
        }))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, text)?;
        fs::rename(&temp, path)?;
        Ok(())
    }
}

/// Keeps volume finite and within 0 to 100 percent.
pub fn clamp_volume(percent: f32) -> f32 {
    if percent.is_finite() { percent.clamp(0.0, MAX_VOLUME) } else { 0.0 }
}

/// Keeps crossfade seconds finite and within 0 to 12.
pub fn clamp_crossfade(seconds: f32) -> f32 {
    if seconds.is_finite() { seconds.clamp(0.0, MAX_CROSSFADE_SECONDS) } else { 0.0 }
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
    fn report_history_defaults_on_and_can_be_turned_off() {
        let path = temp_path("report-history");
        assert!(Settings::load_from(&path).report_history);
        fs::write(&path, r#"{"report_history": false}"#).unwrap();
        assert!(!Settings::load_from(&path).report_history);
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
