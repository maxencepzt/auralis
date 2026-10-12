//! Settings remembered between launches, as TOML in the OS config directory.

use std::path::PathBuf;

use auralis_audio::Waveform;
use auralis_dsp::notes::Notation;
use serde::{Deserialize, Serialize};

use crate::app::Screen;
use crate::engine::AnalysisSettings;
use crate::render::spectrogram::Palette;
use crate::screens::levels::{Hold, Scale, Target};
use crate::screens::scope::Display;
use crate::screens::stereo::GonioMode;

/// Everything persisted. Every level has `#[serde(default)]` so files from older versions
/// (missing fields) still load.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Inner window size in points.
    pub window_size: Option<[f32; 2]>,
    pub screen: Screen,
    pub show_settings: bool,
    /// ASIO drivers listed and usable (Windows ASIO builds only).
    pub asio: bool,
    pub input: Input,
    pub generator: Generator,
    pub analysis: AnalysisSettings,
    pub note_markers: bool,
    pub harmonics: bool,
    pub keyboard: bool,
    pub spectrogram: Spectrogram,
    pub scope: Scope,
    pub tuner: Tuner,
    pub levels: Levels,
    pub stereo: Stereo,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            window_size: None,
            screen: Screen::Overview,
            show_settings: true,
            asio: false,
            input: Input::default(),
            generator: Generator::default(),
            analysis: AnalysisSettings::default(),
            note_markers: true,
            harmonics: true,
            keyboard: true,
            spectrogram: Spectrogram::default(),
            scope: Scope::default(),
            tuner: Tuner::default(),
            levels: Levels::default(),
            stereo: Stereo::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Input {
    /// `None` = test generator.
    pub device_id: Option<String>,
    pub device_name: String,
    pub pair: (u16, u16),
    pub buffer_frames: Option<u32>,
    /// Comparison pair ("Entrée 2") on the same device.
    pub pair_b: Option<(u16, u16)>,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            device_id: None,
            device_name: String::new(),
            pair: (0, 1),
            buffer_frames: None,
            pair_b: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Generator {
    pub waveform: Waveform,
    pub freq_hz: f32,
    pub level_db: f32,
}

impl Default for Generator {
    fn default() -> Self {
        Self {
            waveform: Waveform::Sine,
            freq_hz: 440.0,
            level_db: -12.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Spectrogram {
    pub palette: Palette,
    pub seconds: f32,
    pub range_db: f32,
    pub vertical: bool,
}

impl Default for Spectrogram {
    fn default() -> Self {
        Self {
            palette: Palette::Ice,
            seconds: 12.0,
            range_db: 96.0,
            vertical: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scope {
    pub display: Display,
    pub persistence: f32,
    pub auto_gain: bool,
}

impl Default for Scope {
    fn default() -> Self {
        Self {
            display: Display::Overlay,
            persistence: 0.6,
            auto_gain: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tuner {
    pub a4_hz: f32,
    pub notation: Notation,
}

impl Default for Tuner {
    fn default() -> Self {
        Self {
            a4_hz: 440.0,
            notation: Notation::French,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Levels {
    pub target: Target,
    pub scale: Scale,
    pub hold: Hold,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stereo {
    pub mode: GonioMode,
    pub persistence: f32,
    pub zoom: f32,
    pub auto_gain: bool,
    pub mono_alert: bool,
}

impl Default for Stereo {
    fn default() -> Self {
        Self {
            mode: GonioMode::Lissajous,
            persistence: 0.8,
            zoom: 1.0,
            auto_gain: true,
            mono_alert: true,
        }
    }
}

fn path() -> Option<PathBuf> {
    directories::ProjectDirs::from("app", "Auralis", "Auralis")
        .map(|d| d.config_dir().join("settings.toml"))
}

/// Saved settings, or defaults when there are none or the file is unreadable.
pub fn load() -> Settings {
    let Some(path) = path() else {
        return Settings::default();
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).unwrap_or_else(|e| {
            tracing::warn!(path = %path.display(), error = %e, "ignoring unreadable settings");
            Settings::default()
        }),
        Err(_) => Settings::default(),
    }
}

/// Writes through a temporary file so a crash mid-write never leaves a truncated file.
pub fn save(settings: &Settings) {
    let Some(path) = path() else {
        return;
    };
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, toml::to_string_pretty(settings)?)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    })();
    if let Err(e) = result {
        tracing::warn!(path = %path.display(), error = %e, "could not save settings");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_toml() {
        let mut s = Settings {
            window_size: Some([1400.0, 900.0]),
            screen: Screen::Tuner,
            ..Settings::default()
        };
        s.input.device_id = Some("wasapi:{0.0.1}".into());
        s.analysis.smoothing = None;
        s.tuner.notation = Notation::English;
        let text = toml::to_string_pretty(&s).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), s);
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let s: Settings = toml::from_str("screen = \"Scope\"\n[tuner]\na4_hz = 442.0\n").unwrap();
        assert_eq!(s.screen, Screen::Scope);
        assert_eq!(s.tuner.a4_hz, 442.0);
        assert_eq!(s.tuner.notation, Notation::French);
        assert_eq!(s.analysis, AnalysisSettings::default());
    }
}
