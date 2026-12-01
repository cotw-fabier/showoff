//! The settings: one JSON file under the data root.

use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use serde_json::Value;
use showoff_types::{CoreError, ErrorCode, Settings};

use crate::paths::DataPaths;

/// Settings in memory, backed by `settings.json`.
///
/// Opening never writes. The file and its directory are created by the first
/// change.
#[derive(Debug)]
pub struct SettingsStore {
    file: PathBuf,
    current: Mutex<Settings>,
}

impl SettingsStore {
    /// Read the file, or start from defaults if there is none. Keys the file
    /// lacks take their defaults; keys it has that this version does not know
    /// are ignored. A file that does not parse is logged and left alone until
    /// the next change replaces it.
    pub fn open(paths: &DataPaths) -> Self {
        let defaults = Settings::defaults(
            paths.default_export_dir().to_string_lossy(),
            paths.default_library_dir().to_string_lossy(),
        );
        let file = paths.settings_file();
        let current = match Self::read(&file, &defaults) {
            Ok(Some(settings)) => settings,
            Ok(None) => defaults,
            Err(message) => {
                log::warn!("settings: {}: {message}; using defaults", file.display());
                defaults
            }
        };
        Self {
            file,
            current: Mutex::new(current),
        }
    }

    fn read(file: &Path, defaults: &Settings) -> Result<Option<Settings>, String> {
        let bytes = match std::fs::read(file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let stored: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        defaults
            .patched(&stored, false)
            .map(Some)
            .map_err(|e| e.message)
    }

    /// The settings now.
    pub fn get(&self) -> Settings {
        self.current.lock().clone()
    }

    /// Replace the keys given in `patch` (a JSON object), persist, and return
    /// the new settings. On any error nothing changes.
    pub fn set(&self, patch: &Value) -> Result<Settings, CoreError> {
        let mut current = self.current.lock();
        let next = current.patched(patch, true)?;
        if next != *current {
            self.write(&next)?;
            *current = next.clone();
        }
        Ok(next)
    }

    /// Change the settings in code, persist, and return the new settings.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> Result<Settings, CoreError> {
        let mut current = self.current.lock();
        let mut next = current.clone();
        change(&mut next);
        next.validate()?;
        if next != *current {
            self.write(&next)?;
            *current = next.clone();
        }
        Ok(next)
    }

    /// Write to a temporary file beside the target, then rename over it.
    fn write(&self, settings: &Settings) -> Result<(), CoreError> {
        let io = |what: &str, e: std::io::Error| {
            CoreError::new(
                ErrorCode::Io,
                format!("settings: {what} {}: {e}", self.file.display()),
            )
        };
        let bytes = serde_json::to_vec_pretty(settings)
            .map_err(|e| CoreError::new(ErrorCode::Internal, format!("settings: {e}")))?;
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| io("create the directory of", e))?;
        }
        let temp = self.file.with_extension("json.tmp");
        std::fs::write(&temp, bytes).map_err(|e| io("write", e))?;
        std::fs::rename(&temp, &self.file).map_err(|e| io("replace", e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn paths(root: &Path) -> DataPaths {
        DataPaths::resolve_with(Some(root), None, None).unwrap()
    }

    #[test]
    fn opening_writes_nothing_and_gives_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let store = SettingsStore::open(&paths(&root));
        let settings = store.get();
        assert_eq!(settings.primary_shortcut, "cmd+shift+2");
        assert!(settings.copy_after_capture);
        assert!(!settings.save_after_capture);
        assert!(settings.show_thumbnail);
        assert_eq!(
            Path::new(&settings.library_dir),
            root.join("Pictures/Library")
        );
        assert_eq!(Path::new(&settings.export_dir), root.join("Pictures"));
        assert!(!root.exists());
    }

    #[test]
    fn a_change_persists_and_is_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(dir.path());
        let store = SettingsStore::open(&paths);
        let changed = store
            .set(&json!({"save_after_capture": true, "retention_days": 30}))
            .unwrap();
        assert!(changed.save_after_capture);
        assert!(paths.settings_file().is_file());
        assert!(!paths.settings_file().with_extension("json.tmp").exists());

        let reopened = SettingsStore::open(&paths);
        assert_eq!(reopened.get(), changed);

        let updated = reopened.update(|s| s.jpeg_quality = 70).unwrap();
        assert_eq!(SettingsStore::open(&paths).get(), updated);
    }

    #[test]
    fn a_bad_patch_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(dir.path());
        let store = SettingsStore::open(&paths);
        let before = store.get();
        let err = store.set(&json!({"jpeg_quality": 500})).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert_eq!(store.get(), before);
        assert!(!paths.settings_file().exists());
    }

    #[test]
    fn a_partial_or_newer_file_is_merged_over_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(dir.path());
        std::fs::write(
            paths.settings_file(),
            br#"{"show_thumbnail": false, "from_the_future": 1}"#,
        )
        .unwrap();
        let settings = SettingsStore::open(&paths).get();
        assert!(!settings.show_thumbnail);
        assert!(settings.copy_after_capture);
    }

    #[test]
    fn an_m1_file_gains_the_recording_defaults_and_keeps_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(dir.path());
        // Exactly what an M1 build writes: none of the recording keys.
        let m1 = br#"{
  "primary_shortcut": "cmd+shift+3",
  "copy_after_capture": false,
  "save_after_capture": true,
  "show_thumbnail": true,
  "still_format": "jpeg",
  "jpeg_quality": 80,
  "export_dir": "/e",
  "library_dir": "/e/Library",
  "retention_days": 30,
  "last_region": {"display": 1, "rect": {"x": 0.0, "y": 0.0, "w": 10.0, "h": 10.0}}
}"#;
        std::fs::write(paths.settings_file(), m1).unwrap();
        let store = SettingsStore::open(&paths);
        let settings = store.get();
        assert_eq!(settings.primary_shortcut, "cmd+shift+3");
        assert!(!settings.copy_after_capture);
        assert_eq!(settings.retention_days, Some(30));
        assert!(settings.last_region.is_some());
        assert_eq!(settings.record_codec, showoff_types::RecordCodec::Hevc);
        assert_eq!(settings.record_fps, 60);
        assert!(!settings.record_mic);
        assert_eq!(settings.record_mic_device, None);
        assert!(settings.record_system_audio);
        assert_eq!(settings.record_countdown_s, 0);
        assert!(settings.record_clicks);
        assert!(!settings.record_keys);
        assert_eq!(settings.shortcut_record_stop, None);
        assert_eq!(settings.shortcut_record_pause, None);
        assert_eq!(settings.shortcut_record_marker, None);
        // Reading changes nothing on disk; the next change writes every key.
        assert_eq!(std::fs::read(paths.settings_file()).unwrap(), m1);
        store.set(&json!({"record_fps": 30})).unwrap();
        let written: Value =
            serde_json::from_slice(&std::fs::read(paths.settings_file()).unwrap()).unwrap();
        for key in Settings::KEYS {
            assert!(written.get(*key).is_some(), "{key}");
        }
        assert_eq!(written["record_fps"], 30);
        assert_eq!(written["jpeg_quality"], 80);
    }

    #[test]
    fn a_corrupt_file_falls_back_to_defaults_and_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(dir.path());
        std::fs::write(paths.settings_file(), b"{ not json").unwrap();
        let store = SettingsStore::open(&paths);
        assert!(store.get().copy_after_capture);
        assert_eq!(std::fs::read(paths.settings_file()).unwrap(), b"{ not json");
    }

    #[test]
    fn a_write_failure_is_io_and_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        // The data root is a file, so its settings file cannot be created.
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, b"").unwrap();
        let store = SettingsStore::open(&paths(&blocker));
        let err = store.set(&json!({"show_thumbnail": false})).unwrap_err();
        assert_eq!(err.code, ErrorCode::Io);
        assert!(store.get().show_thumbnail);
    }
}
