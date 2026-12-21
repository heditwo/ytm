//! Small user preferences, saved as JSON in the data directory.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use crate::Result;
use crate::paths::Paths;

/// Slider volume in percent, 0 to 100.
const MAX_VOLUME: f32 = 100.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub volume: f32,
    pub muted: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { volume: MAX_VOLUME, muted: false }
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
        Self { volume: clamp_volume(volume), muted }
    }

    fn save_to(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(&json!({
            "volume": clamp_volume(self.volume),
            "muted": self.muted,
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
        let settings = Settings { volume: 37.5, muted: true };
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
    fn load_clamps_volume_into_range() {
        let path = temp_path("clamp");
        fs::write(&path, r#"{"volume": 250.0, "muted": false}"#).unwrap();
        assert_eq!(Settings::load_from(&path).volume, 100.0);
        fs::write(&path, r#"{"volume": -3.0}"#).unwrap();
        assert_eq!(Settings::load_from(&path).volume, 0.0);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
