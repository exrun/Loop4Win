//! First-run onboarding wizard (`M5-8`, `docs/09` U-13): four steps — Welcome,
//! Trigger key, Options, Done.
//!
//! * [`needs_onboarding`] decides whether the wizard has to run: `settings.json`
//!   is missing or `--first-run` is on the command line.
//! * [`run_onboarding`] opens the eframe window (`Welcome to Loop4Win`).
//! * The step, answer and config logic is pure and lives in [`wizard`]; the
//!   egui rendering lives in the private `ui` module.

mod ui;
pub mod wizard;

use std::path::Path;

/// `--first-run`: forces the wizard even when `settings.json` exists
/// (`docs/09` U-13).
pub const FIRST_RUN_ARG: &str = "--first-run";

/// Whether the first-run wizard has to run (`docs/09` U-13): `settings.json`
/// does not exist yet, or `--first-run` was passed.
pub fn needs_onboarding(settings_path: &Path) -> bool {
    !settings_path.exists() || first_run_requested(std::env::args())
}

/// Whether `args` contain `--first-run`.
pub fn first_run_requested(args: impl IntoIterator<Item = String>) -> bool {
    args.into_iter().any(|arg| arg == FIRST_RUN_ARG)
}

/// Opens the wizard window (`Welcome to Loop4Win`) and blocks until it closes.
///
/// Finishing or `Skip` writes `settings.json` and starts the daemon
/// (`docs/09` U-13 step 4); cancelling the window leaves the settings file
/// untouched, so the wizard offers itself again next time.
pub fn run_onboarding(settings_path: &Path) -> anyhow::Result<()> {
    // Follow the settings of an existing `settings.json` (language and
    // accent); the defaults are used when there is none yet.
    let settings = loop_core::config::load_settings(settings_path);
    crate::i18n::init(&settings.language);
    let altgr_layout = loop_win::keyboard_is_altgr_layout();
    let title = crate::i18n::t(wizard::ONBOARDING_TITLE);
    let dark = !crate::settings::theme::system_is_light();
    let accent_argb = crate::settings::theme::accent_argb_for_settings(&settings, dark);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(title.clone())
            .with_inner_size([620.0, 540.0])
            .with_min_inner_size([520.0, 460.0])
            .with_icon(eframe::egui::IconData {
                rgba: loop_win::brand::loop_mark_rgba(64, accent_argb),
                width: 64,
                height: 64,
            }),
        ..Default::default()
    };
    let path = settings_path.to_path_buf();
    eframe::run_native(
        &title,
        options,
        Box::new(move |creation| {
            // The wizard uses the same design system as the settings window.
            crate::settings::theme::apply(&creation.egui_ctx);
            crate::i18n::fonts::install(&creation.egui_ctx);
            Ok(Box::new(ui::OnboardingApp::new(path, altgr_layout)))
        }),
    )
    .map_err(|error| anyhow::anyhow!("failed to run the onboarding window: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!(
                "loop-onboarding-{name}-{}-{nanos}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn needs_onboarding_when_settings_json_is_missing() {
        let dir = temp_dir("missing");
        let path = dir.join("settings.json");
        assert!(!path.exists());
        assert!(needs_onboarding(&path));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn completed_onboarding_is_recognised_by_the_settings_file() {
        let dir = temp_dir("done");
        let path = dir.join("settings.json");
        assert!(std::fs::write(&path, "{}").is_ok());
        assert!(!needs_onboarding(&path));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn first_run_argument_forces_the_wizard() {
        assert!(first_run_requested([
            "Loop4Win.exe".to_owned(),
            "--first-run".to_owned()
        ]));
        assert!(!first_run_requested([
            "Loop4Win.exe".to_owned(),
            "--settings".to_owned()
        ]));
        assert!(!first_run_requested(Vec::new()));
        assert_eq!(FIRST_RUN_ARG, "--first-run");
    }
}
