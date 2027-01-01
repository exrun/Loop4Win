//! Per-user data-directory layout (`docs/09` U-20 / U-21 / U-22).
//!
//! Loop4Win's data lives under `%APPDATA%\Loop4Win`:
//!
//! * `%APPDATA%\Loop4Win\settings.json`, `ui-state.json`, `stash-state.json` —
//!   user configuration and window/stash state.
//! * `%APPDATA%\Loop4Win\logs\` — daily rolling logs.
//! * `%APPDATA%\Loop4Win\updates\` — staged self-updates.
//!
//! The program itself is installed per-user under
//! `%LOCALAPPDATA%\Programs\Loop4Win` (see the installer); both trees are raised
//! to Medium integrity at install time so a normal user can run Loop4Win and
//! save settings without integrity mismatches.
//!
//! For upgrades from the pre-`Loop4Win` layout (`%APPDATA%\Loop`), the first
//! launch copies `settings.json` / `ui-state.json` over when the new root has no
//! configuration yet. The legacy directory itself is left untouched.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Name of the release/install root below `%APPDATA%`.
pub const ROOT_NAME: &str = "Loop4Win";
/// Pre-rename data root name (`%APPDATA%\Loop`), migrated once on first launch.
pub const LEGACY_ROOT_NAME: &str = "Loop";
/// Sub-directory holding daily logs inside the root.
pub const LOGS_DIR_NAME: &str = "logs";
/// Sub-directory holding staged updates inside the root.
pub const UPDATES_DIR_NAME: &str = "updates";

/// The release root inside a given `%APPDATA%` value; `None` when it is unset
/// or empty.
pub fn data_root_in(appdata: Option<&OsStr>) -> Option<PathBuf> {
    let base = appdata.filter(|value| !value.is_empty())?;
    Some(PathBuf::from(base).join(ROOT_NAME))
}

/// `%APPDATA%\Loop4Win`, falling back to `.\Loop4Win` when `APPDATA` is unset.
pub fn data_root() -> PathBuf {
    data_root_in(std::env::var_os("APPDATA").as_deref()).unwrap_or_else(|| PathBuf::from(ROOT_NAME))
}

/// `%APPDATA%\Loop4Win\settings.json` (also the directory for `stash-state.json`).
pub fn config_path() -> PathBuf {
    data_root().join("settings.json")
}

/// `LOOP_LOG_DIR` override, otherwise `%APPDATA%\Loop4Win\logs`.
pub fn logs_dir() -> PathBuf {
    match std::env::var_os("LOOP_LOG_DIR") {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => data_root().join(LOGS_DIR_NAME),
    }
}

/// `%APPDATA%\Loop4Win\updates`, falling back to `%TEMP%\Loop4Win\updates`.
pub fn updates_root() -> PathBuf {
    match data_root_in(std::env::var_os("APPDATA").as_deref()) {
        Some(root) => root.join(UPDATES_DIR_NAME),
        None => std::env::temp_dir().join(ROOT_NAME).join(UPDATES_DIR_NAME),
    }
}

/// Copies user config/state from the legacy `%APPDATA%\Loop` root into the
/// new `%APPDATA%\Loop4Win` root when the new `settings.json` does not exist
/// yet. Never overwrites existing files in the new root; errors are ignored
/// (best effort) so startup is never blocked by the migration.
pub fn migrate_legacy_data() {
    let Some(appdata) = std::env::var_os("APPDATA").filter(|value| !value.is_empty()) else {
        return;
    };
    let base = PathBuf::from(appdata);
    let new_root = base.join(ROOT_NAME);
    let old_root = base.join(LEGACY_ROOT_NAME);
    migrate_legacy_data_between(&new_root, &old_root);
}

/// Pure core of [`migrate_legacy_data`] (testable without touching `%APPDATA%`).
pub fn migrate_legacy_data_between(new_root: &Path, old_root: &Path) {
    if new_root.join("settings.json").exists() || !old_root.join("settings.json").is_file() {
        return;
    }
    if let Err(error) = std::fs::create_dir_all(new_root) {
        tracing::debug!(
            "could not create {} for the legacy data migration: {error}",
            new_root.display()
        );
        return;
    }
    for name in ["settings.json", "ui-state.json", "stash-state.json"] {
        let source = old_root.join(name);
        let target = new_root.join(name);
        if source.is_file() && !target.exists() {
            if let Err(error) = std::fs::copy(&source, &target) {
                tracing::debug!(
                    "could not migrate {} to {}: {error}",
                    source.display(),
                    target.display()
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_is_under_appdata_loop4win() {
        let root = data_root_in(Some(OsStr::new(r"C:\Users\me\AppData\Roaming")));
        assert_eq!(
            root,
            Some(PathBuf::from(r"C:\Users\me\AppData\Roaming\Loop4Win"))
        );
        assert_eq!(data_root_in(Some(OsStr::new(""))), None);
        assert_eq!(data_root_in(None), None);
    }

    #[test]
    fn fixed_subdirectories_follow_the_root_name() {
        let root = data_root_in(Some(OsStr::new(r"C:\Roaming"))).expect("root");
        assert_eq!(
            root.join(LOGS_DIR_NAME),
            PathBuf::from(r"C:\Roaming\Loop4Win\logs")
        );
        assert_eq!(
            root.join(UPDATES_DIR_NAME),
            PathBuf::from(r"C:\Roaming\Loop4Win\updates")
        );
    }

    #[test]
    fn legacy_loop_data_is_copied_once_without_overwriting() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("loop4win-paths-{}", std::process::id()));
        let old_root = base.join("Loop");
        let new_root = base.join("Loop4Win");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&old_root).expect("old root");
        std::fs::write(old_root.join("settings.json"), b"{\"version\":1}").expect("settings");
        std::fs::write(old_root.join("ui-state.json"), b"{}").expect("ui-state");
        std::fs::write(old_root.join("stash-state.json"), b"{}").expect("stash");

        migrate_legacy_data_between(&new_root, &old_root);
        assert_eq!(
            std::fs::read(new_root.join("settings.json")).expect("migrated settings"),
            b"{\"version\":1}"
        );
        assert!(new_root.join("ui-state.json").is_file());

        // A newer config in the new root is never overwritten by a later launch.
        std::fs::write(new_root.join("settings.json"), b"{\"version\":2}").expect("newer");
        migrate_legacy_data_between(&new_root, &old_root);
        assert_eq!(
            std::fs::read(new_root.join("settings.json")).expect("newer settings"),
            b"{\"version\":2}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
