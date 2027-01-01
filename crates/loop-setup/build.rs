//! Build script: embeds the staged installer payload into `Loop4WinSetup.exe`.
//!
//! The payload directory is read from `LOOP_PAYLOAD_DIR` (set by
//! `scripts\package.ps1`), defaulting to
//! `<workspace>\target\loop-setup-payload`. When every required payload file
//! exists, `$OUT_DIR/payload.rs` lists them with `include_bytes!`; otherwise a
//! placeholder with `PAYLOAD_AVAILABLE = false` is written so the crate still
//! builds and `cargo test` works without a staged payload. The installer built
//! from the placeholder shows a readable payload-missing error in its window.

use std::fmt::Write as _;
use std::path::PathBuf;

/// Payload files staged by `scripts\package.ps1`, relative to the payload
/// directory, in the order they are embedded.
const PAYLOAD_FILES: &[&str] = &[
    "Loop4Win.exe",
    "loop.exe",
    "assets/icon.ico",
    "README.txt",
    "LICENSE",
    "install.ps1",
    "uninstall.ps1",
];

/// Generated when the payload is missing: the crate compiles, and the GUI
/// reports the missing payload instead of failing to build.
const PLACEHOLDER: &str = "\
pub const PAYLOAD_AVAILABLE: bool = false;
pub const PAYLOAD_FILES: &[(&str, &[u8])] = &[];
";

fn main() {
    println!("cargo:rerun-if-env-changed=LOOP_PAYLOAD_DIR");
    println!("cargo:rerun-if-changed=build.rs");
    embed_icon_resource();

    let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let default_dir = manifest_dir
        .join("..")
        .join("..")
        .join("target")
        .join("loop-setup-payload");
    let explicit = std::env::var_os("LOOP_PAYLOAD_DIR").filter(|value| !value.is_empty());
    let requested = match &explicit {
        Some(value) => PathBuf::from(value),
        None => default_dir,
    };

    // Absolute path whether or not the directory exists yet, so
    // `rerun-if-changed` and the generated `include_bytes!` stay stable.
    let requested = if requested.is_absolute() {
        requested
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(&requested),
            Err(_) => requested,
        }
    };
    let payload_dir = requested.canonicalize().unwrap_or(requested);
    // Also reruns the build script if the directory is created later.
    println!("cargo:rerun-if-changed={}", payload_dir.display());

    let files: Vec<(&str, PathBuf)> = PAYLOAD_FILES
        .iter()
        .map(|name| (*name, payload_dir.join(name)))
        .collect();
    let missing: Vec<&str> = files
        .iter()
        .filter(|(_, path)| !path.is_file())
        .map(|(name, _)| *name)
        .collect();

    let body = if missing.is_empty() {
        for (_, path) in &files {
            println!("cargo:rerun-if-changed={}", path.display());
        }
        render_available(&files)
    } else {
        if explicit.is_some() {
            println!(
                "cargo:warning=loop-setup payload is incomplete in {} (missing: {}); \
                 Loop4WinSetup.exe will be built without an embedded payload",
                payload_dir.display(),
                missing.join(", ")
            );
        }
        PLACEHOLDER.to_string()
    };

    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default());
    let out_file = out_dir.join("payload.rs");
    if let Err(error) = std::fs::write(&out_file, body) {
        panic!("failed to write {}: {error}", out_file.display());
    }
}

/// `payload.rs` listing every payload file as `(relative name, embedded bytes)`.
fn render_available(files: &[(&str, PathBuf)]) -> String {
    let mut out = String::new();
    out.push_str("pub const PAYLOAD_AVAILABLE: bool = true;\n");
    out.push_str("pub const PAYLOAD_FILES: &[(&str, &[u8])] = &[\n");
    for (name, path) in files {
        let _ = writeln!(
            out,
            "    ({name:?}, include_bytes!(r\"{}\")),",
            path.display()
        );
    }
    out.push_str("];\n");
    out
}

/// Embeds `app.rc` (the Loop brand icon) as `Loop4WinSetup.exe`'s Win32 icon
/// resource so Explorer, the taskbar and Alt+Tab show the app mark. Fails the
/// build when no resource compiler or the icon file is available.
fn embed_icon_resource() {
    // `compile` emits no `rerun-if-changed`, so declare the inputs explicitly.
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    let result = embed_resource::compile("app.rc", embed_resource::NONE).manifest_required();
    if let Err(error) = result {
        panic!("failed to embed app.rc icon resource: {error}");
    }
}
