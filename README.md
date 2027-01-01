# Loop4Win (Rust port)

**Languages:** **English** | [简体中文](README.zh-Hans.md) | [繁體中文](README.zh-Hant.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | [Deutsch](README.de.md) | [Français](README.fr.md) | [Español](README.es.md) | [Italiano](README.it.md) | [Português (Brasil)](README.pt-BR.md) | [Русский](README.ru.md) | [Polski](README.pl.md) | [Nederlands (België)](README.nl-BE.md) | [العربية](README.ar.md)

A Windows port of [MrKai77/Loop](https://github.com/MrKai77/Loop) written in Rust.
Window management made elegant: hold a trigger key, move the mouse, arrange windows.
**Repository:** <https://github.com/exrun/Loop4Win> · **Releases:** <https://github.com/exrun/Loop4Win/releases>

> **Upstream / GPL source attribution.** Loop4Win is an independent
> re-implementation of [MrKai77/Loop](https://github.com/MrKai77/Loop) (macOS, GPL-3.0)
> for Windows; it shares no code with the Swift original. Upstream is licensed under
> GPL-3.0 and this port is released under **GPL-3.0-only** as well (see `LICENSE`).
> The corresponding source of every release is the repository this README ships in.

## Features

- **Radial menu + window actions** — hold the trigger key (default `RAlt`), move the
  mouse towards a direction or a saved radial slot, release: halves, quarters, thirds,
  maximize, centre, size/cycle, custom frames, stash, next/previous screen, and more.
- **Preview overlay** — flat translucent preview card with a solid accent border,
  padding, corner radius and border settings, multi-monitor and per-monitor DPI aware.
- **Keybinds, gestures and automation** — configurable keybinds, title-bar gestures,
  cycle mode, `loop://` URL scheme, named pipe automation API and a CLI (`loop.exe`).
- **Settings UI** — flat visual-refresh eight-tab settings window with instant save
  (`%APPDATA%\Loop4Win\settings.json`), the Loop orbit mark and SVG navigation icons,
  grouped cards, live radial/preview previews, Windows light/dark theme, validation
  and warnings, plus a first-run onboarding wizard. Interface languages: follow
  Windows or pick one of 14 languages in Settings → About (`language` setting,
  Simplified/Traditional Chinese and English fully hand-checked; macOS-derived tables
  for the rest).
- **Configurable accent color** — `accentColorMode` follows the Windows
  personalization accent (`system`) or uses one of 7 solid custom colors
  (`red/orange/yellow/green/cyan/blue/purple`, `customAccentColor`); drives controls,
  selected sectors, preview border, live previews and the runtime Loop icon.
- **Flat overlays** — clean neutral radial ring with segment dividers, solid accent
  selected sector, geometric action glyphs for every action and a flat center disc;
  preview card with a solid accent border and flat fill; no blur, heavy shadows or
  gradients. Corner radius/thickness sliders and high-contrast mode still work.
- **Tray icon, autostart, stashing, window snapping**, configurable trigger delay,
  excluded apps and more — the full `settings.json` model of the upstream app.
- **Non-elevated self-update** — checks GitHub Releases 10 seconds after startup
  (manual or login launch), prompts **Yes** / **Cancel** in the UI language when a newer
  version exists, verifies `sha256:`, stages under `%APPDATA%\Loop4Win\updates`,
  replaces the running binaries without elevation and restarts into the new version.
  Both the feed check and the download probe direct, system-proxy, environment/local
  proxy and GitHub-accelerator channels in parallel, then use the fastest working route
  with verified fallback. Settings: `updatesEnabled`, `automaticallyUpdate` (install
  without asking), `includeDevelopmentVersions`.

## Install (installer exe or release archive)

Download `Loop4WinSetup-<version>.exe` or `Loop4Win-<version>.zip` from the [releases page](https://github.com/exrun/Loop4Win/releases) and follow one of:

1. Run `Loop4WinSetup-<version>.exe` — single-file GUI installer. It installs into
   `%LOCALAPPDATA%\Programs\Loop4Win` (created automatically; `<user>` is always the
   current account), creates the Start Menu shortcut and lets you choose PATH,
   `loop://` and launch-after-install options.
2. Unpack `Loop4Win-<version>.zip` and run:

```powershell
pwsh -NoProfile -File install.ps1                    # installs to %LOCALAPPDATA%\Programs\Loop4Win + Start Menu shortcut
pwsh -NoProfile -File install.ps1 -AddToPath         # also puts %LOCALAPPDATA%\Programs\Loop4Win (loop.exe) on the user PATH
pwsh -NoProfile -File install.ps1 -RegisterProtocol  # also registers loop:// URLs
```

Layout after install:

```
%LOCALAPPDATA%\Programs\Loop4Win\   Loop4Win.exe, loop.exe, assets\icon.ico, README.txt,
│                               LICENSE, install.ps1, uninstall.ps1
%APPDATA%\Loop4Win\                 settings.json, ui-state.json, stash-state.json
%APPDATA%\Loop4Win\logs\            daily loop*.log files
%APPDATA%\Loop4Win\updates\         staged self-updates
```

The installer sets both trees to Medium integrity (with inheritance) so the
program can always save its configuration on any Windows account; existing
`settings.json` files are never overwritten. `Loop4Win.exe` is a GUI-subsystem
application: launching it opens **no console window**. A plain launch starts the
daemon in the background (tray icon + trigger key); `--settings` opens the
settings window; the Start Menu shortcut passes `--settings`. Quit from the tray
menu stops the background daemon.

Uninstall from `%LOCALAPPDATA%\Programs\Loop4Win` (or Windows Installed apps):

```powershell
pwsh -NoProfile -File uninstall.ps1          # removes program, shortcut, PATH entry, loop://, autostart; keeps %APPDATA%\Loop4Win
pwsh -NoProfile -File uninstall.ps1 -Purge   # also removes settings/state/logs/updates (and legacy %LOCALAPPDATA%\Loop)
```

Upgrading from earlier builds is handled: the installer stops the old daemon, migrates
`loop://` and login-autostart entries that point into legacy install locations
(`%APPDATA%\Loop`, `%APPDATA%\Loop\app`, `%LOCALAPPDATA%\Programs\LoopWindows`,
`%LOCALAPPDATA%\Programs\Loop`), and preserves existing settings. On first launch, if
`%APPDATA%\Loop4Win\settings.json` does not exist yet, the app copies `settings.json`,
`ui-state.json` and `stash-state.json` from the legacy `%APPDATA%\Loop` root without
overwriting existing files; `%LOCALAPPDATA%\Loop\ui-state.json` is also copied once
when the new UI state is absent. The legacy directories themselves are left untouched
(`uninstall.ps1 -Purge` removes the legacy `%LOCALAPPDATA%\Loop` local data). Running
`target\release\Loop4Win.exe` directly during development still uses the same
`%APPDATA%\Loop4Win` data root; set Medium integrity on the project/target tree once
(`icacls . /setintegritylevel "(OI)(CI)M"` and `icacls target /setintegritylevel "(OI)(CI)M" /T`)
if your checkout inherited Low integrity from a sandbox.


## Architecture in one line

`loop-core` (pure logic) + `loop-win` (Win32 platform layer) + `loop-app` (`Loop4Win.exe`: daemon/settings/onboarding/updater) + `loop-cli` (`loop.exe`).

## Build & run

Requirements: Windows 10/11 (x64), Rust stable 1.85+ (edition 2024; installed automatically by `rust-toolchain.toml` via rustup), PowerShell 7 (`pwsh`) for the install/package scripts. The Win32 layer is Windows-only; `loop-core` stays pure Rust.

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p loop-app -- --daemon --start-hidden   # daemon (GUI subsystem, no console)
cargo run -p loop-app -- --settings                # settings UI
cargo run -p loop-cli -- list actions              # CLI
pwsh -NoProfile -File scripts/package.ps1          # dist/Loop4Win-<version>.zip + dist/Loop4WinSetup-<version>.exe
```

`scripts/package.ps1` builds `loop-app`/`loop-cli`, stages the payload under `target/loop-setup-payload` and rebuilds `loop-setup` with `LOOP_PAYLOAD_DIR` so the single-file installer embeds the same binaries, scripts and docs. A fresh clone without `dist/` or `target/` builds and tests normally; the installer crate falls back to a clearly reported "payload missing" placeholder until `package.ps1` stages the payload.

## Updates

`crates/loop-app/src/updater.rs` implements the Windows updater described in
`docs/06-automation-cli.md` §12:

- startup check: 10 seconds after the daemon starts (manual launch, `--settings` launch,
  and login autostart; a manual launch also triggers a new check in a resident daemon).
  No newer version or a failed check is ignored (logged only); Cancel does not persist
  a skip and asks again on the next trigger;
- multi-route speed selection: the feed check and the asset download each probe all
  channels in parallel and select the fastest working route:
  - direct connection (no proxy) and WinHTTP automatic proxy (`system-auto`);
  - the static Windows `Internet Settings` proxy (`ProxyEnable`/`ProxyServer`);
  - environment proxies (`HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, lower/upper case) and
    `LOOP_UPDATE_PROXIES`;
  - common local HTTP/mixed proxy ports (`127.0.0.1:7890`, `7897`, `10809`, `1087`, `8118`);
  - GitHub accelerator/mirror templates (`gh-proxy.com`, `ghfast.top`, `ghproxy.net`,
    `ghproxy.cc`, `gh.llkk.cc`), overridable with `LOOP_UPDATE_ACCELERATORS`
    (`{url}` placeholder or prefix; `none`/`off`/`0` disables);
  feed probes validate the release JSON for the selected channel; download probes send
  `Range: bytes=0-262143` and require a ZIP header;
- feed: GitHub Releases (`/releases/latest` for stable, `/releases` for development;
  with `LOOP_UPDATE_FEED_URL`; `LOOP_SKIP_UPDATE_CHECK=1` disables every check. The default feeds point at `https://api.github.com/repos/exrun/Loop4Win/releases`; forks can override the feed URL at runtime);
- settings: `updatesEnabled`, `automaticallyUpdate` (installs without prompting),
  `includeDevelopmentVersions` (prerelease channel); `LOOP_LANGUAGE` overrides the
  prompt language;
- prompt and install: a localized native Yes/Cancel prompt recommends the latest
  version. Yes downloads through the fastest probed route, verifies the `.zip` size and
  `sha256:` digest (releases without one are skipped), extracts to
  `%APPDATA%\Loop4Win\updates\<version>\`, replaces the running executables (`*.old`
  backups, no elevation) and restarts the daemon with `--wait-pid`; when the fastest
  route fails or returns a bad checksum, the next ranked/remaining route is tried;
- crash safety: startup cleanup promotes leftover `.new` files or restores `.old`
  backups if an update was interrupted, and removes stale leftovers. HTTP is WinHTTP
  via a thin FFI wrapper, so no TLS/HTTP crate is required.

## Known Windows limits (UIPI)

A non-elevated Loop cannot move or focus windows that are running as administrator.
Start Loop as administrator if you need to manage elevated windows.

The macOS → Windows differences (gestures, permissions, tray/menu-bar behaviour,
updater, …) are registered in the table in `docs/02-architecture.md` §9 (W-01…W-31)
and `docs/09-windows-ux-adaptation.md` (U-01…U-21).

## Configuration

- Settings / state: `%APPDATA%\Loop4Win\settings.json`, `ui-state.json`, `stash-state.json`
- Logs: `%APPDATA%\Loop4Win\logs\loop*.log` (`LOOP_LOG_DIR` override)
- Update staging: `%APPDATA%\Loop4Win\updates`
- Program directory (installer default): `%LOCALAPPDATA%\Programs\Loop4Win` (config root: `%APPDATA%\Loop4Win`)

## Docs

- `docs/00-README.md` — index, scope, ADR
- `docs/02-architecture.md` — architecture, interfaces, platform differences (W-01…W-31)
- `docs/06-automation-cli.md` — CLI, pipe protocol, updater (§12)
- `docs/07-implementation-plan.md` — checkbox master plan & parallel batches
- `docs/08-ai-runbook.md` — execution manual
- `docs/09-windows-ux-adaptation.md` — Windows UX adaptation (U-01…U-21)
- `docs/release-checklist.md` — release checklist (M6-5)
- `docs/PUBLISHING.md` — GitHub publishing steps, release checks and clone verification
- `CHANGELOG.md` — release notes

## License

GPL-3.0-only. See `LICENSE`. Upstream project: `MrKai77/Loop` (GPL-3.0).
