//! M2-10 demo: exercises the autostart Run entry and the `loop://` URL scheme
//! round trip in `HKCU` (restoring any pre-existing values) and prints the
//! system accent color, light/dark theme and AltGr layout detection.

use anyhow::Result;
use loop_win::registry::{
    accent_color_argb, apps_use_light_theme, autostart_command, autostart_registered_command,
    clear_autostart, is_autostart_enabled, keyboard_is_altgr_layout, loop_url_scheme_command,
    register_loop_url_scheme, restore_loop_url_scheme, set_autostart, set_autostart_command,
};

fn main() -> Result<()> {
    let exe = std::env::current_exe()?;
    println!("exe = {}", exe.display());

    println!(
        "--- autostart: HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run (value Loop) ---"
    );
    let previous_autostart = autostart_registered_command();
    println!("previous Run value       = {previous_autostart:?}");
    println!("expected command         = {}", autostart_command(&exe));
    println!(
        "is_autostart_enabled     = {} (before)",
        is_autostart_enabled(&exe)
    );
    println!(
        "verify with: reg query \"HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\" /v Loop"
    );

    set_autostart(true, &exe)?;
    println!("after set_autostart(true):");
    println!(
        "  stored Run value       = {:?}",
        autostart_registered_command()
    );
    println!("  is_autostart_enabled   = {}", is_autostart_enabled(&exe));

    set_autostart(false, &exe)?;
    println!("after set_autostart(false):");
    println!(
        "  stored Run value       = {:?}",
        autostart_registered_command()
    );
    println!("  is_autostart_enabled   = {}", is_autostart_enabled(&exe));

    match previous_autostart.as_deref() {
        Some(command) => set_autostart_command(command)?,
        None => clear_autostart()?,
    }
    println!(
        "restored previous autostart value = {:?}",
        autostart_registered_command()
    );

    println!("--- loop:// URL scheme: HKCU\\Software\\Classes\\loop ---");
    let previous_url = loop_url_scheme_command();
    println!("previous command         = {previous_url:?}");
    println!("verify with: reg query \"HKCU\\Software\\Classes\\loop\" /s");

    register_loop_url_scheme(&exe)?;
    println!("registered command       = {:?}", loop_url_scheme_command());
    println!("expected command         = \"{}\" \"%1\"", exe.display());

    restore_loop_url_scheme(previous_url.as_deref())?;
    println!(
        "restored previous command = {:?}",
        loop_url_scheme_command()
    );

    println!("--- system integration ---");
    let accent = accent_color_argb();
    println!(
        "accent_color_argb        = 0x{accent:08X} (#{:06X})",
        accent & 0x00FF_FFFF
    );
    println!("apps_use_light_theme     = {}", apps_use_light_theme());
    println!("keyboard_is_altgr_layout = {}", keyboard_is_altgr_layout());
    println!("registry example done, exit 0");
    Ok(())
}
