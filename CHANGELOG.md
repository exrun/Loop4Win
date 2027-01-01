# Changelog

All notable changes to Loop4Win are documented in this file.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the
project uses [Semantic Versioning](https://semver.org/) (pre-1.0: minor bumps may
change behaviour).

## [0.3.0] - 2027-01-02

### Added

- **Multi-channel update routing**: both the GitHub release-feed check and the asset
  download now probe all available channels in parallel — direct connection, WinHTTP
  automatic proxy, the static Windows `Internet Settings` system proxy, environment
  proxies (`HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY`), common local proxy ports
  (`7890`, `7897`, `10809`, `1087`, `8118`) and GitHub accelerator mirrors
  (`gh-proxy.com`, `ghfast.top`, `ghproxy.net`, `ghproxy.cc`, `gh.llkk.cc`) — and select
  the fastest working channel by measured throughput. Feed probing validates the JSON
  for the selected channel; download probing uses a 256 KiB ranged request and requires
  a ZIP header.
- **Verified download fallback**: the full archive is downloaded through the fastest
  probed route, checked against the manifest size and `sha256:` digest, and retried on
  the next ranked/remaining route on HTTP error, timeout, size mismatch or checksum
  mismatch. A tampered mirror response is rejected before anything is extracted.
- **Route overrides**: `LOOP_UPDATE_PROXIES` adds explicit proxy candidates;
  `LOOP_UPDATE_ACCELERATORS` overrides the accelerator templates (`{url}` placeholder or
  prefix; `none`/`off`/`0` disables). `http_get_routed` supports direct, automatic and
  explicit proxy modes with per-request timeouts, and
  `loop_win::registry::system_proxy_server()` reads the Windows static system proxy.

### Changed

- WinHTTP timeouts are set on the session before connect/request creation, so dead
  mirrors and closed local proxy ports fail within the probe budget (3s/5s feed,
  4s/6s range probe) instead of waiting for the 21s WinHTTP default.
- Live route diagnostics (`#[ignore]` tests) verified on 2027-01-02: feed selected
  `accelerator:gh-proxy.com` (94ms) over direct (434ms); download selected an
  accelerator/direct route and the full 5,042,661-byte v0.2.0 ZIP matched its SHA-256.

[0.3.0]: https://github.com/exrun/Loop4Win/releases/tag/v0.3.0

## [0.2.0] - 2027-01-02

### Added

- **Interactive startup update flow**: the daemon checks GitHub Releases 10 seconds
  after launch (manual launch, `--settings` launch, and login autostart; a manual
  launch also asks a resident daemon to run the delayed check again). When a newer
  version exists, a localized native prompt recommends the latest version and offers
  **Yes** / **Cancel**: Yes downloads, verifies `sha256:`, stages and installs the
  update, then restarts into the new daemon; Cancel skips without persisting anything
  and asks again on the next trigger. No new version or a failed check is ignored
  (logged only). `automaticallyUpdate` opts into installing without the prompt;
  `includeDevelopmentVersions` keeps the prerelease channel. Prompt strings and
  button labels are localized for all 14 UI languages, and `LOOP_LANGUAGE` is honored.
- **Crash-safe update restart**: `--wait-pid` lets the replacement daemon wait for the
  old process to exit before acquiring the single-instance mutex. Startup cleanup
  promotes leftover `.new` files or restores `.old` backups when an update was
  interrupted, instead of deleting the only copy.

### Changed

- Enabled the three update switches in Settings → Advanced and replaced the
  "updates not enabled" note with the actual startup-check behavior description.
- Embedded a Common Controls v6 manifest resource and enabled rfd's
  `common-controls-v6` feature so the Yes/Cancel update dialog can use custom button
  labels (`rfd::MessageButtons::OkCancelCustom`).
- Same-version development builds are no longer re-offered when the running build has
  no build metadata (prevents an update loop on the development channel); setting the
  optional `LOOP_BUILD_NUMBER` compile-time environment variable supplies a build
  number for development builds.
- Stale `.old` / `.new` update leftovers are cleaned on every daemon startup with
  recovery, and install failures are logged distinctly from check failures.

[0.2.0]: https://github.com/exrun/Loop4Win/releases/tag/v0.2.0

## [0.1.0] - 2027-01-01

First public Windows port of [MrKai77/Loop](https://github.com/MrKai77/Loop) (GPL-3.0).
Version 0.1.0 is the release candidate of the P0/P1/P2 feature set described in
`docs/07-implementation-plan.md`.

### Added

- **loop-core** (pure logic): window actions, frame resolution, padding, keybinds,
  radial and gesture bindings, cycle mode, window stashing, screen order, snapping
  and the complete v1 `settings.json` model (`updatesEnabled`, `automaticallyUpdate`,
  `includeDevelopmentVersions` included).
- **loop-win** (Win32 layer): window/monitor enumeration (per-monitor DPI v2),
  window operations, input hooks, layered preview/radial overlays (tiny-skia),
  tray icon, named-pipe IPC, single instance, registry integration (autostart,
  `loop://`, accent colour) and virtual desktop support.
- **loop-app** (`Loop4Win.exe`): daemon coordinator, flat visual-refresh settings window
  (eight tabs, Loop orbit mark + SVG navigation icons, grouped cards, accent sidebar,
  live radial/preview previews, instant save, validation/warnings, recorder),
  14-language interface (system-following default + in-app picker on the About tab,
  runtime CJK font fallback), first-run onboarding wizard, tray menu, autostart,
  `loop://` command line, single-instance forwarding.
- **Visual refresh** (`design/loop-visual-refresh`): flat token palette and controls,
  new Loop brand mark (`assets/icon.ico` multi-size ICO + runtime tray/window icons),
  flat radial menu (segment dividers, solid accent sector, geometric glyphs, center
  disc) and flat preview card (solid accent border), no blur/heavy shadows/gradients;
  high-contrast black/white branch and corner-radius/thickness sliders preserved.
- **Configurable accent color**: `accentColorMode` (`system` follows the Windows
  personalization accent, `custom` uses one of 7 solid colors in `customAccentColor`:
  red/orange/yellow/green/cyan/blue/purple) with a live Accent color card in Settings
  → Radial Menu; applies to controls, live previews, overlays and tray/window icons.
- **loop-cli** (`loop.exe`): `list windows|screens|actions|keybinds|gestures|radial-menu`,
  `run <action>`, `launch`, JSON output, documented exit codes (64/69), daemon
  auto-start.
- **Updater** (`crates/loop-app/src/updater.rs`): GitHub Releases check for the
  stable and development channels, `sha256:` verification (pure-Rust SHA-256),
  stored/deflate ZIP extraction (no `zip` crate), non-elevated staged self-replace
  under `%APPDATA%\Loop4Win\updates` with `*.old` backups cleaned on the next start,
  and a WinHTTP-backed `HttpClient` (`WinHttpClient`).
- **Packaging** (`scripts/package.ps1`): builds `dist/Loop4Win-<version>.zip`
  with `Loop4Win.exe`, `loop.exe`, `assets\icon.ico`, `README.txt`, `LICENSE`,
  `install.ps1`, `uninstall.ps1`.
- **Clean-machine runtime**: `Loop4Win.exe`, `loop.exe` and `Loop4WinSetup.exe` link the
  MSVC C runtime statically (`.cargo/config.toml`: `-C target-feature=+crt-static`), so
  installing on a fresh Windows 10/11 system no longer fails with a missing
  `VCRUNTIME140.dll` (no Visual C++ Redistributable required). `scripts/package.ps1`
  fails the build if any packaged executable still references `VCRUNTIME140`/`MSVCP140`.
- **Executable icons**: `Loop4WinSetup.exe`, `Loop4Win.exe` and `loop.exe` embed
  `assets/icon.ico` (Loop brand mark, 16–256 px) as a Win32 icon resource via
  `embed-resource` and per-crate `app.rc` build scripts, so Explorer, the taskbar
  and Alt+Tab show the app icon instead of the generic executable icon.
- **Installers**: per-user program directory `%LOCALAPPDATA%\Programs\Loop4Win` (derived
  from the current account, no admin rights); data remains under `%APPDATA%\Loop4Win`
  (`settings.json`, state, `logs\`, `updates\`). Both `scripts/install.ps1` and the
  single-file GUI installer `dist/Loop4WinSetup-<version>.exe` (crate `loop-setup`,
  embedded payload) stop the old daemon, write the program files, raise both trees to
  Medium integrity, create the Start Menu shortcut, optionally add PATH / register
  `loop://`, migrate old protocol/autostart entries and register an Installed-apps
  uninstall entry. `uninstall.ps1` removes the program directory, shortcut, PATH
  entry, protocol and autostart (only when pointing into this install) and keeps
  settings/state/logs; `-Purge` removes `%APPDATA%\Loop4Win` and legacy local data too.
- **Background GUI app**: `Loop4Win.exe` is now a Windows GUI-subsystem executable, so
  launching it (shortcut, double-click, tray, daemon, autostart) never opens a
  console window. A plain launch ensures onboarding/daemon and stays in the tray
  silently; `--settings` opens the settings window; tray Quit stops the daemon.
  Fatal startup errors show a native message box.

### Known limitations

- A non-elevated Loop cannot move windows that run as administrator (UIPI).
- Upgrades are performed by the in-app updater, `Loop4WinSetup.exe` or by re-running
  `install.ps1`; there is no MSI/MSIX package and no code signing yet, so SmartScreen
  may warn about downloaded artifacts.

[0.1.0]: https://github.com/exrun/Loop4Win/releases/tag/v0.1.0
