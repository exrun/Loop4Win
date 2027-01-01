//! Runtime CJK font installation for egui.
//!
//! egui's built-in fonts only cover Latin, so Chinese labels would render as
//! empty boxes. [`install`] reads a Windows system CJK font file from
//! `%WINDIR%\Fonts` and appends it to the `Proportional` and `Monospace`
//! families as a fallback behind the built-in Latin fonts. No font data is
//! embedded in the installer.
//!
//! Every file is optional: when none of the candidates exists (or the folder
//! is unreadable) [`install`] leaves the default fonts alone instead of
//! panicking.

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Windows system font files tried for CJK coverage, in priority order:
/// Microsoft YaHei (Simplified Chinese), Microsoft JhengHei (Traditional
/// Chinese), SimSun, SimHei, MS Gothic (Japanese), Yu Gothic, Meiryo and
/// Malgun Gothic (Korean).
pub const CJK_FONT_FILES: &[&str] = &[
    "msyh.ttc",
    "msyh.ttf",
    "msjh.ttc",
    "simsun.ttc",
    "simhei.ttf",
    "msgothic.ttc",
    "YuGothM.ttc",
    "meiryo.ttc",
    "malgun.ttf",
];

/// The `Fonts` folder: `%WINDIR%\Fonts`, falling back to `C:\Windows\Fonts`.
pub fn fonts_dir() -> PathBuf {
    let windows = std::env::var_os("WINDIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    windows.join("Fonts")
}

/// The font files of [`CJK_FONT_FILES`] that exist in `dir`, in priority
/// order, as `(font name, path)` pairs. Pure: only reads the file system.
pub fn existing_fonts(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    for file in CJK_FONT_FILES {
        let path = dir.join(file);
        if !path.is_file() {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        found.push((format!("{stem}-cjk"), path));
    }
    found
}

/// Reads the bytes of every font file [`existing_fonts`] finds. Files that
/// cannot be read are skipped.
fn read_fonts(dir: &Path) -> Vec<(String, Vec<u8>)> {
    existing_fonts(dir)
        .into_iter()
        .filter_map(|(name, path)| match std::fs::read(&path) {
            Ok(bytes) => Some((name, bytes)),
            Err(_) => None,
        })
        .collect()
}

/// Loads the system CJK fonts from `dir` and installs them on `ctx`.
///
/// Returns whether at least one font was installed; a missing folder or no
/// candidate fonts leaves the default fonts untouched.
pub fn install_from(ctx: &egui::Context, dir: &Path) -> bool {
    let fonts = read_fonts(dir);
    if fonts.is_empty() {
        return false;
    }
    let mut definitions = FontDefinitions::default();
    for (name, bytes) in fonts {
        let data = FontData::from_owned(bytes);
        definitions.font_data.insert(name.clone(), Arc::new(data));
        // Built-in Latin fonts stay first; the CJK font is a fallback for
        // glyphs they do not have.
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            let list = definitions.families.entry(family).or_default();
            if !list.contains(&name) {
                list.push(name.clone());
            }
        }
    }
    ctx.set_fonts(definitions);
    true
}

/// Installs the Windows system CJK fonts on `ctx`; a no-op when Windows has
/// none of the fonts [`CJK_FONT_FILES`] names.
pub fn install(ctx: &egui::Context) -> bool {
    install_from(ctx, &fonts_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_font_folder_has_no_fonts_and_never_panics() {
        let dir = Path::new(r"C:\LoopDoesNotExist\Fonts");
        assert!(existing_fonts(dir).is_empty());
        assert!(read_fonts(dir).is_empty());
    }

    #[test]
    fn candidate_files_are_ordered_and_unique() {
        let mut seen: Vec<&str> = CJK_FONT_FILES.to_vec();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), CJK_FONT_FILES.len());
        assert_eq!(CJK_FONT_FILES[0], "msyh.ttc");
        assert!(CJK_FONT_FILES.contains(&"malgun.ttf"));
        assert!(fonts_dir().ends_with("Fonts"));
    }

    #[test]
    fn existing_fonts_only_lists_files_that_exist() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("test-tmp");
        let dir = base.join(format!("loop-setup-fonts-{}", std::process::id()));
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let _ = std::fs::write(dir.join("meiryo.ttc"), b"not a real font");
        let _ = std::fs::write(dir.join("msyh.ttc"), b"not a real font");
        let _ = std::fs::write(dir.join("unrelated.ttf"), b"ignored");
        let found = existing_fonts(&dir);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0].0, "msyh-cjk");
        assert_eq!(found[1].0, "meiryo-cjk");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
