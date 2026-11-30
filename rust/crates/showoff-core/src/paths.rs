//! Where ShowOff keeps things (wave 20261130153507, decision 3).
//!
//! Two layouts:
//!
//! - **Default.** Settings and the index in
//!   `~/Library/Application Support/app.fabier.showoff/`; captures and saved
//!   exports under `~/Pictures/ShowOff/`.
//! - **Under a data root**, when `SHOWOFF_DATA_DIR` is set or the host passes
//!   a `data_dir` at init: settings and the index in the root itself, captures
//!   and saved exports under `<root>/Pictures/`. Nothing is written outside
//!   the root. Tests and development runs always use this.
//!
//! The environment variable wins over the host's `data_dir`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use showoff_types::{CoreError, ErrorCode};

/// The environment variable that puts everything under one directory.
pub const DATA_DIR_ENV: &str = "SHOWOFF_DATA_DIR";

/// The bundle id, which names the Application Support directory.
const APP_ID: &str = "app.fabier.showoff";

/// The resolved locations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataPaths {
    /// Settings and the library index.
    pub data_dir: PathBuf,
    /// Saved exports at the top level, capture bundles under `Library/`.
    pub pictures_dir: PathBuf,
    /// Whether this is a data root (a test or development run) rather than
    /// the user's real locations.
    pub rooted: bool,
}

impl DataPaths {
    /// Resolve for this process: `SHOWOFF_DATA_DIR`, then `configured`, then
    /// the default locations.
    pub fn resolve(configured: Option<&Path>) -> Result<Self, CoreError> {
        Self::resolve_with(
            configured,
            std::env::var_os(DATA_DIR_ENV),
            std::env::home_dir(),
        )
    }

    /// [`DataPaths::resolve`] with the environment passed in.
    pub fn resolve_with(
        configured: Option<&Path>,
        env: Option<OsString>,
        home: Option<PathBuf>,
    ) -> Result<Self, CoreError> {
        let root = env
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                configured
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(Path::to_path_buf)
            });
        if let Some(root) = root {
            let root = std::path::absolute(&root).map_err(|e| {
                CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("data dir {}: {e}", root.display()),
                )
            })?;
            return Ok(Self {
                pictures_dir: root.join("Pictures"),
                data_dir: root,
                rooted: true,
            });
        }
        let home = home.filter(|p| p.is_absolute()).ok_or_else(|| {
            CoreError::new(
                ErrorCode::Platform,
                format!("no home directory; set {DATA_DIR_ENV}"),
            )
        })?;
        Ok(Self {
            data_dir: home
                .join("Library")
                .join("Application Support")
                .join(APP_ID),
            pictures_dir: home.join("Pictures").join("ShowOff"),
            rooted: false,
        })
    }

    /// The settings file.
    pub fn settings_file(&self) -> PathBuf {
        self.data_dir.join("settings.json")
    }

    /// The library index: a cache, rebuilt from the bundles when missing.
    pub fn index_file(&self) -> PathBuf {
        self.data_dir.join("library-index.sqlite3")
    }

    /// The default `Settings::library_dir`.
    pub fn default_library_dir(&self) -> PathBuf {
        self.pictures_dir.join("Library")
    }

    /// The default `Settings::export_dir`.
    pub fn default_export_dir(&self) -> PathBuf {
        self.pictures_dir.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_layout_is_decision_3() {
        let paths = DataPaths::resolve_with(None, None, Some("/Users/u".into())).unwrap();
        assert_eq!(
            paths.data_dir,
            Path::new("/Users/u/Library/Application Support/app.fabier.showoff")
        );
        assert_eq!(
            paths.default_library_dir(),
            Path::new("/Users/u/Pictures/ShowOff/Library")
        );
        assert_eq!(
            paths.default_export_dir(),
            Path::new("/Users/u/Pictures/ShowOff")
        );
        assert_eq!(
            paths.settings_file(),
            Path::new("/Users/u/Library/Application Support/app.fabier.showoff/settings.json")
        );
        assert_eq!(
            paths.index_file(),
            Path::new(
                "/Users/u/Library/Application Support/app.fabier.showoff/library-index.sqlite3"
            )
        );
        assert!(!paths.rooted);
    }

    #[test]
    fn a_data_root_holds_everything() {
        let paths =
            DataPaths::resolve_with(Some(Path::new("/tmp/root")), None, Some("/Users/u".into()))
                .unwrap();
        assert_eq!(paths.data_dir, Path::new("/tmp/root"));
        assert_eq!(paths.settings_file(), Path::new("/tmp/root/settings.json"));
        assert_eq!(
            paths.default_library_dir(),
            Path::new("/tmp/root/Pictures/Library")
        );
        assert_eq!(paths.default_export_dir(), Path::new("/tmp/root/Pictures"));
        assert_eq!(
            paths.index_file(),
            Path::new("/tmp/root/library-index.sqlite3")
        );
        assert!(paths.rooted);
    }

    #[test]
    fn the_environment_wins_and_an_empty_value_is_ignored() {
        let configured = Some(Path::new("/tmp/configured"));
        let paths = DataPaths::resolve_with(configured, Some("/tmp/env".into()), None).unwrap();
        assert_eq!(paths.data_dir, Path::new("/tmp/env"));
        let paths = DataPaths::resolve_with(configured, Some("".into()), None).unwrap();
        assert_eq!(paths.data_dir, Path::new("/tmp/configured"));
    }

    #[test]
    fn no_home_and_no_root_is_an_error() {
        let err = DataPaths::resolve_with(None, None, None).unwrap_err();
        assert_eq!(err.code, ErrorCode::Platform);
    }
}
