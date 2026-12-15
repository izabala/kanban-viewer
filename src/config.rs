//! User preferences persistence and configuration module.
//!
//! Saves and loads the last opened board path, recent files history,
//! and visual/language preferences in the OS canonical config directory.

use crate::i18n::Language;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Maximum number of recent file paths kept in history.
pub const MAX_RECENT_FILES: usize = 10;

/// Default zoom percentage (1.0x scale).
pub const DEFAULT_ZOOM_PERCENT: u16 = 100;

/// Minimum allowed zoom percentage (0.7x scale).
pub const MIN_ZOOM_PERCENT: u16 = 70;

/// Maximum allowed zoom percentage (1.6x scale).
pub const MAX_ZOOM_PERCENT: u16 = 160;

/// Step increment/decrement for each zoom adjustment.
pub const ZOOM_STEP_PERCENT: u16 = 10;

/// Default UI scale percentage (1.0x scale).
pub const DEFAULT_UI_SCALE_PERCENT: u16 = 100;

/// Minimum allowed UI scale percentage (0.8x scale).
pub const MIN_UI_SCALE_PERCENT: u16 = 80;

/// Maximum allowed UI scale percentage (1.5x scale).
pub const MAX_UI_SCALE_PERCENT: u16 = 150;

/// Step increment/decrement for each UI scale adjustment.
pub const UI_SCALE_STEP_PERCENT: u16 = 10;

/// Helper required by `#[serde(default = "...")]` for non-zero defaults.
fn default_zoom_percent() -> u16 {
    DEFAULT_ZOOM_PERCENT
}

/// Helper required by `#[serde(default = "...")]` for backward compatibility of `ui_scale_percent`.
fn default_ui_scale_percent() -> u16 {
    DEFAULT_UI_SCALE_PERCENT
}

/// Normalizes a path to its canonical/absolute form when possible for consistent deduplication.
pub fn normalize_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = fs::canonicalize(path) {
        // On Windows, fs::canonicalize may prepend the UNC prefix `\\?\`. Strip it if present.
        let s = canonical.to_string_lossy();
        if let Some(stripped) = s.strip_prefix(r#"\\?\"#) {
            return PathBuf::from(stripped);
        }
        return canonical;
    }

    if path.is_relative()
        && let Ok(current) = std::env::current_dir()
    {
        return current.join(path);
    }

    path.to_path_buf()
}

/// Typed errors that can occur when reading or writing configuration.
#[derive(Debug)]
pub enum ConfigError {
    /// Filesystem I/O error.
    Io(io::Error),
    /// JSON serialization/deserialization error.
    Json(serde_json::Error),
    /// Could not determine the OS user configuration directory.
    NoConfigDir,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Io(err) => write!(f, "Configuration I/O error: {err}"),
            ConfigError::Json(err) => write!(f, "Configuration JSON format error: {err}"),
            ConfigError::NoConfigDir => {
                write!(f, "Could not locate OS user configuration directory")
            }
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConfigError::Io(err) => Some(err),
            ConfigError::Json(err) => Some(err),
            ConfigError::NoConfigDir => None,
        }
    }
}

impl From<io::Error> for ConfigError {
    fn from(err: io::Error) -> Self {
        ConfigError::Io(err)
    }
}

impl From<serde_json::Error> for ConfigError {
    fn from(err: serde_json::Error) -> Self {
        ConfigError::Json(err)
    }
}

/// Persisted user configuration structure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    /// Last successfully opened board file path.
    pub last_opened_file: Option<PathBuf>,
    /// History of recent board paths.
    #[serde(default)]
    pub recent_files: Vec<PathBuf>,
    /// Visual zoom level of the board (columns and cards), in integer percent (70..=160).
    #[serde(default = "default_zoom_percent")]
    pub zoom_percent: u16,
    /// Visual scale of the user interface (toolbars, buttons, modals) in integer percent (80..=150).
    #[serde(default = "default_ui_scale_percent")]
    pub ui_scale_percent: u16,
    /// Preferred UI and CLI language (`en` by default).
    #[serde(default)]
    pub language: Language,
    /// Whether the GUI card editor allows writing `[/]` (In Progress) checkboxes.
    /// Disabled by default for strict Obsidian / Unified Kanban compatibility (`[ ]` and `[x]`).
    #[serde(default)]
    pub allow_in_progress_checkbox: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            last_opened_file: None,
            recent_files: Vec::new(),
            zoom_percent: DEFAULT_ZOOM_PERCENT,
            ui_scale_percent: DEFAULT_UI_SCALE_PERCENT,
            language: Language::En,
            allow_in_progress_checkbox: false,
        }
    }
}

impl AppConfig {
    /// Returns the zoom percentage clamped to `[MIN_ZOOM_PERCENT, MAX_ZOOM_PERCENT]`.
    pub fn normalized_zoom_percent(&self) -> u16 {
        self.zoom_percent.clamp(MIN_ZOOM_PERCENT, MAX_ZOOM_PERCENT)
    }

    /// Converts the integer zoom percentage to a floating-point GUI scale factor (e.g. `100` -> `1.0`).
    pub fn zoom_factor(&self) -> f32 {
        f32::from(self.normalized_zoom_percent()) / 100.0
    }

    /// Increases zoom by `ZOOM_STEP_PERCENT` up to `MAX_ZOOM_PERCENT` and returns the new value.
    pub fn zoom_in(&mut self) -> u16 {
        let next = self
            .normalized_zoom_percent()
            .saturating_add(ZOOM_STEP_PERCENT)
            .min(MAX_ZOOM_PERCENT);
        self.zoom_percent = next;
        next
    }

    /// Decreases zoom by `ZOOM_STEP_PERCENT` down to `MIN_ZOOM_PERCENT` and returns the new value.
    pub fn zoom_out(&mut self) -> u16 {
        let next = self
            .normalized_zoom_percent()
            .saturating_sub(ZOOM_STEP_PERCENT)
            .max(MIN_ZOOM_PERCENT);
        self.zoom_percent = next;
        next
    }

    /// Resets zoom to the default (`100%`) and returns it.
    pub fn reset_zoom(&mut self) -> u16 {
        self.zoom_percent = DEFAULT_ZOOM_PERCENT;
        DEFAULT_ZOOM_PERCENT
    }

    /// Returns the UI scale percentage clamped to `[MIN_UI_SCALE_PERCENT, MAX_UI_SCALE_PERCENT]`.
    pub fn normalized_ui_scale_percent(&self) -> u16 {
        self.ui_scale_percent
            .clamp(MIN_UI_SCALE_PERCENT, MAX_UI_SCALE_PERCENT)
    }

    /// Converts the integer UI scale percentage to a floating-point factor (e.g. `100` -> `1.0`).
    pub fn ui_scale_factor(&self) -> f32 {
        f32::from(self.normalized_ui_scale_percent()) / 100.0
    }

    /// Increases UI scale by `UI_SCALE_STEP_PERCENT` up to `MAX_UI_SCALE_PERCENT` and returns the new value.
    pub fn ui_scale_in(&mut self) -> u16 {
        let next = self
            .normalized_ui_scale_percent()
            .saturating_add(UI_SCALE_STEP_PERCENT)
            .min(MAX_UI_SCALE_PERCENT);
        self.ui_scale_percent = next;
        next
    }

    /// Decreases UI scale by `UI_SCALE_STEP_PERCENT` down to `MIN_UI_SCALE_PERCENT` and returns the new value.
    pub fn ui_scale_out(&mut self) -> u16 {
        let next = self
            .normalized_ui_scale_percent()
            .saturating_sub(UI_SCALE_STEP_PERCENT)
            .max(MIN_UI_SCALE_PERCENT);
        self.ui_scale_percent = next;
        next
    }

    /// Resets UI scale to the default (`100%`) and returns it.
    pub fn reset_ui_scale(&mut self) -> u16 {
        self.ui_scale_percent = DEFAULT_UI_SCALE_PERCENT;
        DEFAULT_UI_SCALE_PERCENT
    }

    /// Records a newly opened file path in recent history and sets it as `last_opened_file`.
    ///
    /// Normalizes the path to avoid duplicate relative/absolute entries, places it at the
    /// front, and caps history length at `MAX_RECENT_FILES`.
    pub fn add_recent(&mut self, path: PathBuf) {
        let normalized = normalize_path(&path);

        // Remove if already present to move it to the first position
        self.recent_files
            .retain(|p| normalize_path(p) != normalized);
        self.recent_files.insert(0, normalized.clone());

        if self.recent_files.len() > MAX_RECENT_FILES {
            self.recent_files.truncate(MAX_RECENT_FILES);
        }

        self.last_opened_file = Some(normalized);
    }

    /// Returns the most recent board path that still exists on disk.
    ///
    /// Scans `recent_files` in recency order (index 0 is most recent) and falls back
    /// to `last_opened_file` if none exists or the list is empty.
    #[must_use]
    pub fn latest_existing_recent(&self) -> Option<PathBuf> {
        self.recent_files
            .iter()
            .find(|path| path.exists())
            .cloned()
            .or_else(|| {
                self.last_opened_file
                    .as_ref()
                    .filter(|path| path.exists())
                    .cloned()
            })
    }

    /// Loads configuration from an arbitrary file path.
    ///
    /// Returns a clean default configuration if the file does not exist.
    /// Clamps `zoom_percent` and `ui_scale_percent` if manually edited out of range.
    pub fn load_from_path(path: &Path) -> Result<Self, ConfigError> {
        if !path.exists() {
            return Ok(Self::default());
        }

        let content = fs::read_to_string(path)?;
        let mut config: AppConfig = serde_json::from_str(&content)?;
        config.zoom_percent = config.normalized_zoom_percent();
        config.ui_scale_percent = config.normalized_ui_scale_percent();
        Ok(config)
    }

    /// Atomically saves the current configuration as pretty JSON to the given path.
    ///
    /// Creates intermediate directories if missing, writes to a sibling temporary file
    /// tagged with the current PID, and atomically replaces the target via `fs::rename`.
    pub fn save_to_path(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && !parent.exists()
        {
            fs::create_dir_all(parent)?;
        }

        let json = serde_json::to_string_pretty(self)?;
        let tmp_path = match path.file_name() {
            Some(name) => {
                let mut tmp_name = name.to_os_string();
                tmp_name.push(format!(".{}.tmp", std::process::id()));
                path.with_file_name(tmp_name)
            }
            None => path.with_extension("tmp"),
        };

        fs::write(&tmp_path, json)?;
        if let Err(err) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(ConfigError::Io(err));
        }

        Ok(())
    }

    /// Synchronizes recent files by reloading the on-disk config, adding the new path,
    /// and persisting atomically to prevent lost updates in multi-instance setups.
    pub fn record_recent_and_save_to_path(
        &mut self,
        path: PathBuf,
        config_path: &Path,
    ) -> Result<(), ConfigError> {
        let mut fresh = Self::load_from_path(config_path).unwrap_or_default();

        fresh.zoom_percent = self.normalized_zoom_percent();
        fresh.ui_scale_percent = self.normalized_ui_scale_percent();
        fresh.language = self.language;
        fresh.add_recent(path);
        fresh.save_to_path(config_path)?;

        *self = fresh;
        Ok(())
    }

    /// Synchronizes recent files and persists atomically at the user's canonical config path.
    pub fn record_recent_and_save(&mut self, path: PathBuf) -> Result<(), ConfigError> {
        match Self::default_config_path() {
            Some(path_buf) => self.record_recent_and_save_to_path(path, &path_buf),
            None => Err(ConfigError::NoConfigDir),
        }
    }

    /// Returns the canonical path for the user's configuration file.
    ///
    /// - Windows: `%APPDATA%\kanban_viewer\config.json`
    /// - Linux: `~/.config/kanban_viewer/config.json`
    pub fn default_config_path() -> Option<PathBuf> {
        dirs::config_dir().map(|p| p.join("kanban_viewer").join("config.json"))
    }

    /// Loads configuration from the user's canonical location, falling back to defaults on error.
    pub fn load() -> Self {
        Self::default_config_path()
            .and_then(|p| Self::load_from_path(&p).ok())
            .unwrap_or_default()
    }

    /// Saves the current configuration to the user's canonical location.
    pub fn save(&self) -> Result<(), ConfigError> {
        match Self::default_config_path() {
            Some(path) => self.save_to_path(&path),
            None => Err(ConfigError::NoConfigDir),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::{NamedTempFile, tempdir};

    #[test]
    fn test_default_config() {
        let config = AppConfig::default();
        assert_eq!(config.last_opened_file, None);
        assert!(config.recent_files.is_empty());
        assert_eq!(config.zoom_percent, DEFAULT_ZOOM_PERCENT);
        assert!((config.zoom_factor() - 1.0).abs() < f32::EPSILON);
        assert_eq!(config.ui_scale_percent, DEFAULT_UI_SCALE_PERCENT);
        assert!((config.ui_scale_factor() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_add_recent_deduplication_and_limit() {
        let mut config = AppConfig::default();

        let path1 = PathBuf::from("path1.md");
        let path2 = PathBuf::from("path2.md");

        config.add_recent(path1.clone());
        let norm1 = normalize_path(&path1);
        let norm2 = normalize_path(&path2);

        assert_eq!(config.last_opened_file, Some(norm1.clone()));
        assert_eq!(config.recent_files, vec![norm1.clone()]);

        config.add_recent(path2.clone());
        assert_eq!(config.last_opened_file, Some(norm2.clone()));
        assert_eq!(config.recent_files, vec![norm2.clone(), norm1.clone()]);

        // Re-adding path1 should move it to the front without duplicating
        config.add_recent(path1.clone());
        assert_eq!(config.last_opened_file, Some(norm1.clone()));
        assert_eq!(config.recent_files, vec![norm1.clone(), norm2.clone()]);

        // Verify the maximum limit of 10 entries
        for i in 3..=15 {
            config.add_recent(PathBuf::from(format!("path{i}.md")));
        }
        assert_eq!(config.recent_files.len(), MAX_RECENT_FILES);
        assert_eq!(
            config.recent_files[0],
            normalize_path(&PathBuf::from("path15.md"))
        );
    }

    #[test]
    fn test_add_recent_relative_and_absolute_deduplication() {
        let mut config = AppConfig::default();
        let relative = PathBuf::from("BACKLOG.md");
        let absolute = std::env::current_dir().unwrap().join("BACKLOG.md");

        config.add_recent(relative);
        assert_eq!(config.recent_files.len(), 1);

        // Adding the same path in absolute form should not duplicate the entry
        config.add_recent(absolute);
        assert_eq!(config.recent_files.len(), 1);
    }

    #[test]
    fn test_save_and_load_roundtrip() {
        let temp_dir = tempdir().expect("Failed to create temporary directory");
        let path = temp_dir.path().join("config.json");

        let mut config = AppConfig::default();
        config.add_recent(PathBuf::from("/docs/sprint.md"));
        config.add_recent(PathBuf::from("/docs/backlog.md"));
        config.zoom_in();
        config.zoom_in();
        config.ui_scale_in();

        config.save_to_path(&path).expect("Failed to save config");

        let loaded = AppConfig::load_from_path(&path).expect("Failed to load config");
        assert_eq!(config, loaded);
        assert_eq!(loaded.zoom_percent, 120);
        assert_eq!(loaded.ui_scale_percent, 110);

        // Verify no residual temporary files remain
        let entries = fs::read_dir(temp_dir.path()).expect("Failed to read temp dir");
        let tmp_files: Vec<_> = entries
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(
            tmp_files.is_empty(),
            "No deben quedar archivos .tmp residuales"
        );
    }

    #[test]
    fn test_record_recent_multi_instance_merge() {
        let temp_dir = tempdir().expect("Failed to create temporary directory");
        let path = temp_dir.path().join("config.json");

        let mut instance_a = AppConfig::default();
        let mut instance_b = AppConfig::default();
        instance_b.ui_scale_in();

        instance_a
            .record_recent_and_save_to_path(PathBuf::from("tablero_a.md"), &path)
            .expect("Instance A debe guardar tablero_a");

        instance_b
            .record_recent_and_save_to_path(PathBuf::from("tablero_b.md"), &path)
            .expect("Instance B debe guardar tablero_b");

        let loaded = AppConfig::load_from_path(&path).expect("Debe cargar config fusionada");
        assert_eq!(loaded.recent_files.len(), 2);
        assert_eq!(
            loaded.recent_files[0],
            normalize_path(&PathBuf::from("tablero_b.md"))
        );
        assert_eq!(
            loaded.recent_files[1],
            normalize_path(&PathBuf::from("tablero_a.md"))
        );
        assert_eq!(
            loaded.last_opened_file,
            Some(normalize_path(&PathBuf::from("tablero_b.md")))
        );
        assert_eq!(loaded.ui_scale_percent, 110);
    }

    #[test]
    fn test_load_non_existent_returns_default() {
        let temp_dir = tempdir().expect("Failed to create temporary directory");
        let non_existent = temp_dir.path().join("sub").join("non_existent_config.json");

        let loaded = AppConfig::load_from_path(&non_existent).expect("Debe retornar Ok(default)");
        assert_eq!(loaded, AppConfig::default());
    }

    #[test]
    fn test_load_corrupted_json_returns_error() {
        let temp_file = NamedTempFile::new().expect("No se pudo crear archivo temporal");
        let path = temp_file.path();

        fs::write(path, "{ corrupted json").expect("Error escribiendo archivo corrupto");

        let result = AppConfig::load_from_path(path);
        assert!(matches!(result, Err(ConfigError::Json(_))));
    }

    #[test]
    fn test_zoom_steps_bounds_and_reset() {
        let mut config = AppConfig::default();

        // Incrementar hasta superar el tope
        for _ in 0..10 {
            config.zoom_in();
        }
        assert_eq!(config.zoom_percent, MAX_ZOOM_PERCENT);
        assert!((config.zoom_factor() - 1.6).abs() < f32::EPSILON);

        // Reducir hasta superar el piso
        for _ in 0..15 {
            config.zoom_out();
        }
        assert_eq!(config.zoom_percent, MIN_ZOOM_PERCENT);
        assert!((config.zoom_factor() - 0.7).abs() < f32::EPSILON);

        // Reset devuelve a 100%
        assert_eq!(config.reset_zoom(), DEFAULT_ZOOM_PERCENT);
        assert_eq!(config.zoom_percent, 100);
        assert!((config.zoom_factor() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_ui_scale_steps_bounds_and_reset() {
        let mut config = AppConfig::default();

        // Incrementar hasta superar el tope
        for _ in 0..10 {
            config.ui_scale_in();
        }
        assert_eq!(config.ui_scale_percent, MAX_UI_SCALE_PERCENT);
        assert!((config.ui_scale_factor() - 1.5).abs() < f32::EPSILON);

        // Reducir hasta superar el piso
        for _ in 0..15 {
            config.ui_scale_out();
        }
        assert_eq!(config.ui_scale_percent, MIN_UI_SCALE_PERCENT);
        assert!((config.ui_scale_factor() - 0.8).abs() < f32::EPSILON);

        // Reset devuelve a 100%
        assert_eq!(config.reset_ui_scale(), DEFAULT_UI_SCALE_PERCENT);
        assert_eq!(config.ui_scale_percent, 100);
        assert!((config.ui_scale_factor() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn test_load_legacy_json_without_zoom_or_ui_scale_defaults_to_100() {
        let temp_file = NamedTempFile::new().expect("No se pudo crear archivo temporal");
        let path = temp_file.path();

        let legacy_json = r#"{
  "last_opened_file": "BACKLOG.md",
  "recent_files": ["BACKLOG.md"]
}"#;
        fs::write(path, legacy_json).expect("Error escribiendo JSON legado");

        let loaded = AppConfig::load_from_path(path).expect("Debe deserializar config legado");
        assert_eq!(loaded.zoom_percent, DEFAULT_ZOOM_PERCENT);
        assert_eq!(loaded.ui_scale_percent, DEFAULT_UI_SCALE_PERCENT);
        assert_eq!(loaded.last_opened_file, Some(PathBuf::from("BACKLOG.md")));
    }

    #[test]
    fn test_load_out_of_bounds_zoom_and_ui_scale_are_clamped() {
        let temp_file = NamedTempFile::new().expect("No se pudo crear archivo temporal");
        let path = temp_file.path();

        fs::write(
            path,
            r#"{"last_opened_file": null, "zoom_percent": 10, "ui_scale_percent": 20}"#,
        )
        .expect("Error escribiendo JSON bajo");
        let low = AppConfig::load_from_path(path).expect("Debe sanear valores bajos");
        assert_eq!(low.zoom_percent, MIN_ZOOM_PERCENT);
        assert_eq!(low.ui_scale_percent, MIN_UI_SCALE_PERCENT);

        fs::write(
            path,
            r#"{"last_opened_file": null, "zoom_percent": 500, "ui_scale_percent": 400}"#,
        )
        .expect("Error escribiendo JSON alto");
        let high = AppConfig::load_from_path(path).expect("Debe sanear valores altos");
        assert_eq!(high.zoom_percent, MAX_ZOOM_PERCENT);
        assert_eq!(high.ui_scale_percent, MAX_UI_SCALE_PERCENT);
    }

    #[test]
    fn test_latest_existing_recent_skips_missing_and_falls_back() {
        let dir = tempdir().expect("No se pudo crear directorio temporal");
        let existing_old = dir.path().join("old.md");
        let existing_new = dir.path().join("new.md");
        let missing = dir.path().join("deleted.md");

        fs::write(&existing_old, "# Old").expect("Escribir old.md");
        fs::write(&existing_new, "# New").expect("Escribir new.md");

        let config = AppConfig {
            last_opened_file: Some(missing.clone()),
            recent_files: vec![missing.clone(), existing_new.clone(), existing_old],
            ..Default::default()
        };
        assert_eq!(config.latest_existing_recent(), Some(existing_new));

        // Fallback to last_opened_file when recent_files is empty
        let fallback_file = dir.path().join("fallback.md");
        fs::write(&fallback_file, "# Fallback").expect("Failed to write fallback.md");
        let legacy_config = AppConfig {
            last_opened_file: Some(fallback_file.clone()),
            recent_files: Vec::new(),
            ..Default::default()
        };
        assert_eq!(legacy_config.latest_existing_recent(), Some(fallback_file));

        // Retorna None si nada existe
        let empty_config = AppConfig {
            last_opened_file: Some(missing.clone()),
            recent_files: vec![missing],
            ..Default::default()
        };
        assert_eq!(empty_config.latest_existing_recent(), None);
    }

    #[test]
    fn test_language_default_roundtrip_and_legacy_fallback() {
        let dir = tempdir().expect("Failed to create temp dir");
        let path = dir.path().join("config.json");

        let default_cfg = AppConfig::default();
        assert_eq!(default_cfg.language, Language::En);

        let mut es_cfg = default_cfg;
        es_cfg.language = Language::Es;
        es_cfg.save_to_path(&path).expect("Save config with Es");

        let loaded = AppConfig::load_from_path(&path).expect("Load config");
        assert_eq!(loaded.language, Language::Es);

        // Legacy JSON without `language` field must default to `Language::En`.
        fs::write(&path, r#"{"last_opened_file": null, "zoom_percent": 100}"#)
            .expect("Write legacy JSON");
        let legacy = AppConfig::load_from_path(&path).expect("Load legacy JSON");
        assert_eq!(legacy.language, Language::En);
    }
}
