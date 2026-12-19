use crate::audio::AudioEngine;
use crate::level::SnapDivision;
use anyhow::{Context as _, Result};
use gpui::{Context, EventEmitter};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub master_volume: f32,
    pub master_muted: bool,
    pub song_volume: f32,
    pub notes_volume: f32,
    pub metronome_volume: f32,
    pub preview_volume: f32,
    pub audition_on_edit: bool,
    pub default_snap: SnapDivision,
    pub show_waveform: bool,
    pub show_inspector: bool,
    pub follow_playhead: bool,
    pub default_levels_dir: Option<PathBuf>,
    pub check_updates_on_startup: bool,
    pub include_prereleases: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            master_volume: 1.0,
            master_muted: false,
            song_volume: 0.85,
            notes_volume: 0.85,
            metronome_volume: 0.55,
            preview_volume: 1.0,
            audition_on_edit: true,
            default_snap: SnapDivision::Eighth,
            show_waveform: true,
            show_inspector: true,
            follow_playhead: true,
            default_levels_dir: None,
            check_updates_on_startup: true,
            include_prereleases: false,
        }
    }
}

impl AppSettings {
    pub fn sanitized(mut self) -> Self {
        self.master_volume = clamp_finite(self.master_volume, 0.0, 1.5, 1.0);
        self.song_volume = clamp_finite(self.song_volume, 0.0, 1.25, 0.85);
        self.notes_volume = clamp_finite(self.notes_volume, 0.0, 1.25, 0.85);
        self.metronome_volume = clamp_finite(self.metronome_volume, 0.0, 1.25, 0.55);
        self.preview_volume = clamp_finite(self.preview_volume, 0.0, 1.5, 1.0);
        self
    }

    pub fn apply_to_audio(&self, audio: &AudioEngine) {
        audio.set_master_gain(self.master_volume);
        audio.set_master_muted(self.master_muted);
        audio.set_song_gain(self.song_volume);
        audio.set_notes_gain(self.notes_volume);
        audio.set_metronome_gain(self.metronome_volume);
        audio.set_preview_gain(self.preview_volume);
        audio.set_audition_on_edit(self.audition_on_edit);
    }
}

fn clamp_finite(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

pub fn settings_file_path() -> PathBuf {
    dirs::config_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("SMTLevelEditor")
        .join("settings.json")
}

pub fn load_settings_from(path: &Path) -> AppSettings {
    let Ok(raw) = fs::read_to_string(path) else {
        return AppSettings::default();
    };
    serde_json::from_str::<AppSettings>(&raw)
        .map(AppSettings::sanitized)
        .unwrap_or_default()
}

pub fn save_settings_to(path: &Path, settings: &AppSettings) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).with_context(|| {
            format!("Failed to create settings directory '{}'", parent.display())
        })?;
    }
    let clean = settings.clone().sanitized();
    let json = serde_json::to_string_pretty(&clean).context("Failed to serialize settings")?;
    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, format!("{json}\n"))
        .with_context(|| format!("Failed to write temp settings '{}'", tmp_path.display()))?;
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(path);
        fs::rename(&tmp_path, path).with_context(|| {
            format!(
                "Failed to replace settings file '{}' ({err})",
                path.display()
            )
        })?;
    }
    Ok(())
}

pub fn load_settings() -> AppSettings {
    load_settings_from(&settings_file_path())
}

pub fn save_settings(settings: &AppSettings) -> Result<()> {
    save_settings_to(&settings_file_path(), settings)
}

#[derive(Debug, Clone)]
pub enum SettingsEvent {
    Changed,
    LevelsDirChanged(Option<PathBuf>),
}

pub struct SettingsStore {
    pub settings: AppSettings,
    pub audio: Arc<AudioEngine>,
    pub last_save_error: Option<String>,
}

impl EventEmitter<SettingsEvent> for SettingsStore {}

impl SettingsStore {
    pub fn new(audio: Arc<AudioEngine>) -> Self {
        let settings = load_settings();
        settings.apply_to_audio(&audio);
        Self {
            settings,
            audio,
            last_save_error: None,
        }
    }

    pub fn update_and_save(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut AppSettings)) {
        f(&mut self.settings);
        self.settings = self.settings.clone().sanitized();
        self.settings.apply_to_audio(&self.audio);
        self.persist();
        cx.emit(SettingsEvent::Changed);
        cx.notify();
    }

    pub fn update_live(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut AppSettings)) {
        f(&mut self.settings);
        self.settings = self.settings.clone().sanitized();
        self.settings.apply_to_audio(&self.audio);
        cx.emit(SettingsEvent::Changed);
        cx.notify();
    }

    pub fn save_now(&mut self, cx: &mut Context<Self>) {
        self.persist();
        cx.notify();
    }

    pub fn set_levels_dir(&mut self, dir: Option<PathBuf>, cx: &mut Context<Self>) {
        self.settings.default_levels_dir = dir.clone();
        self.persist();
        cx.emit(SettingsEvent::LevelsDirChanged(dir));
        cx.emit(SettingsEvent::Changed);
        cx.notify();
    }

    pub fn reset_defaults(&mut self, cx: &mut Context<Self>) {
        self.settings = AppSettings::default();
        self.settings.apply_to_audio(&self.audio);
        self.persist();
        cx.emit(SettingsEvent::LevelsDirChanged(None));
        cx.emit(SettingsEvent::Changed);
        cx.notify();
    }

    fn persist(&mut self) {
        match save_settings(&self.settings) {
            Ok(()) => self.last_save_error = None,
            Err(err) => self.last_save_error = Some(err.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_save_and_load() {
        let dir = std::env::temp_dir().join("smt_settings_roundtrip_test");
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("settings.json");

        let custom = AppSettings {
            master_volume: 0.72,
            master_muted: true,
            song_volume: 0.9,
            notes_volume: 0.4,
            metronome_volume: 0.3,
            preview_volume: 1.1,
            audition_on_edit: false,
            default_snap: SnapDivision::Sixteenth,
            show_waveform: false,
            show_inspector: true,
            follow_playhead: false,
            default_levels_dir: Some(PathBuf::from("/tmp/custom-levels")),
            check_updates_on_startup: false,
            include_prereleases: true,
        };

        save_settings_to(&path, &custom).expect("save settings");
        let loaded = load_settings_from(&path);
        assert_eq!(loaded, custom);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_missing_fields_fallback_to_defaults() {
        let dir = std::env::temp_dir().join("smt_settings_partial_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");

        fs::write(&path, r#"{"masterVolume": 0.5, "includePrereleases": true}"#).unwrap();
        let loaded = load_settings_from(&path);
        let defaults = AppSettings::default();
        assert!((loaded.master_volume - 0.5).abs() < f32::EPSILON);
        assert!(loaded.include_prereleases);
        assert_eq!(loaded.song_volume, defaults.song_volume);
        assert_eq!(loaded.default_snap, defaults.default_snap);
        assert_eq!(loaded.audition_on_edit, defaults.audition_on_edit);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_sanitizes_out_of_range_volumes() {
        let dirty = AppSettings {
            master_volume: 99.0,
            song_volume: -2.0,
            notes_volume: f32::NAN,
            metronome_volume: 5.0,
            preview_volume: f32::INFINITY,
            ..Default::default()
        };
        let clean = dirty.sanitized();
        assert!((clean.master_volume - 1.5).abs() < f32::EPSILON);
        assert!((clean.song_volume - 0.0).abs() < f32::EPSILON);
        assert!((clean.notes_volume - 0.85).abs() < f32::EPSILON);
        assert!((clean.metronome_volume - 1.25).abs() < f32::EPSILON);
        assert!((clean.preview_volume - 1.0).abs() < f32::EPSILON);
    }
}
