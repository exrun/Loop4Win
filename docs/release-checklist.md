# Release checklist (docs/07 M6-5)

Release: **Loop4Win 0.3.0** (`dist/Loop4Win-0.3.0.zip`).
Tick every item before publishing a release; items marked *(pending)* are completed
by the batch gate owner.

## 1. Version and metadata

- [x] Version `0.3.0` in `Cargo.toml` (`[workspace.package] version`), inherited by
      `loop-core`, `loop-win`, `loop-app`, `loop-cli`, `loop-setup`; `loop.exe --version`
      prints `loop 0.3.0`.
- [x] `Cargo.lock` is present at the repository root and pinned to the workspace
      versions (no stray `[[package]]` for path crates).
- [x] `CHANGELOG.md` has the `0.3.0` entry (multi-channel routing, verified fallback)
      plus the `0.2.0`/`0.1.0` history.
- [x] `LICENSE` (GPL-3.0-only) is present and referenced from `README.md` and
      `Cargo.toml`.
- [x] `README.md` documents features, install/uninstall, updates, configuration,
      the differences table (`docs/02-architecture.md` §9, W-01…W-31) and the GPL
      upstream attribution (`MrKai77/Loop`, GPL-3.0).
- [x] `assets/icon.ico` is a valid 16×16 32-bit icon (loaded by
      `System.Drawing.Icon`, used for the Start Menu shortcut and packaged).
- [x] No secrets, tokens or local-only paths in tracked files; `.gitignore` excludes
      `/target`, `dist/` and `*.pdb`.

## 2. Code quality gate

- [x] Updater & startup-flow tests: `loop-app` has 429 passing tests (+2 ignored live
      network diagnostics), including feed parsing/checksums/ZIP recovery, interactive
      startup flow, multi-channel route building/probing/ranking/fallback, coordinator
      scheduling/restart, proxy normalization and system-proxy parsing.
- [x] `cargo build --workspace` — clean.
- [x] `cargo test --workspace` — 429 passed / 2 ignored (`loop-app`) + 14 (`loop-cli`)
      + 244 (`loop-core`) + 16 (`loop-setup`) + 110 passed / 1 ignored (`loop-win`), 0 failed.
- [x] `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- [x] `cargo fmt --check` — clean.
- [x] Updater settings keys `updatesEnabled`, `automaticallyUpdate`,
      `includeDevelopmentVersions` exist in `loop_core::config::Settings` with the
      upstream defaults (`true` / `false` / `false`).

## 3. Packaging

- [x] `pwsh -NoProfile -File scripts/package.ps1` produces
      `dist/Loop4Win-0.3.0.zip` and prints the archive SHA-256 (usable as the
      GitHub asset `digest`).
- [x] Archive contents: `Loop4Win.exe`, `loop.exe`, `assets/icon.ico`, `README.txt`,
      `LICENSE`, `install.ps1`, `uninstall.ps1`; entry names use forward slashes.
- [x] `Expand-Archive` of the produced zip yields a runnable folder
      (`Loop4Win.exe --<unknown>` prints usage, `loop.exe --version` prints
      `loop 0.3.0`).
- [x] Release-profile artifacts: `cargo build --release -p loop-app -p loop-cli`
      followed by `pwsh -NoProfile -File scripts/package.ps1 -SkipBuild` produced
      `dist/Loop4Win-0.3.0.zip` (5,095,637 bytes, SHA-256
      `6bdc5ae879516dfd6aed7a04b72eb06fb329a4971ab3e7c2d7fc2a41f3b13744`) and
      `dist/Loop4WinSetup-0.3.0.exe` (17,684,992 bytes, SHA-256
      `bf5b0be0730a134a2d7bba4a68ee666c3a2e23ae203e4ec8e98c01b05247ef62`).
      PE subsystem check: `Loop4Win.exe` = 2 (GUI), `Loop4WinSetup.exe` = 2 (GUI),
      `loop.exe` = 3 (console). The zip and the embedded installer payload both
      carry the same `Loop4Win.exe` / `loop.exe` / scripts; scratch install/uninstall
      cycles were repeated against both.
- [x] Static C runtime (clean-machine install): `.cargo/config.toml` sets
      `-C target-feature=+crt-static` for the MSVC targets and `scripts/package.ps1`
      rejects any built `Loop4Win.exe` / `loop.exe` / `Loop4WinSetup.exe` that still
      references `VCRUNTIME140` / `MSVCP140`. `dumpbin /dependents` on the shipped
      installer and on the zip payload lists only Windows inbox DLLs (kernel32,
      user32, gdi32, shell32, ole32, advapi32, ntdll, dwmapi, opengl32, uxtheme,
      imm32, shlwapi, oleaut32, bcryptprimitives, api-ms-win-*), so Windows 10/11
      needs no Visual C++ Redistributable. The installer launches to its UI
      (`Loop4Win 安装程序`) and `loop.exe --version` prints `loop 0.3.0` from the
      extracted zip.
- [x] Executable icon resources: `crates/loop-setup/app.rc`, `crates/loop-app/app.rc`
      and `crates/loop-cli/app.rc` embed `assets/icon.ico` (Loop brand mark,
      16–256 px) via `embed-resource` in each crate's `build.rs`. `dumpbin
      /headers` shows a `.rsrc` section and `ExtractAssociatedIcon` returns the
      lilac `#B65CEB` mark for `Loop4WinSetup.exe`, `Loop4Win.exe` and `loop.exe`.
      `app.manifest` adds an RT_MANIFEST resource (Common Controls v6 dependency only;
      UAC/DPI behaviour unchanged) for the custom-label Yes/Cancel TaskDialog.

## 4. Install / upgrade / uninstall (scratch user directory)

Performed with isolated temporary `APPDATA` / `LOCALAPPDATA` folders and `-StartMenuPrograms`; the real `%LOCALAPPDATA%\Programs\Loop4Win` did
not exist and the real `%APPDATA%\Loop4Win` config was untouched. The live `loop://`
command and user PATH entry were temporarily seeded/updated and restored to their
original values afterwards.

- [x] New layout (U-21): program directory default is
      `%LOCALAPPDATA%\Programs\Loop4Win` (`LOCALAPPDATA` env, never a hardcoded user
      name); files are copied directly there (no `app\` subdir). Data root stays
      `%APPDATA%\Loop4Win` with `settings.json`, state, `logs\` and `updates\`.
- [x] Integrity: both the program directory and the data root become `Medium
      Mandatory Level` with `(OI)(CI)` inheritance via `icacls`, so execution and
      config writes cannot hit the Low-IL `os error 5`.
- [x] Script installer (`install.ps1 -AddToPath`, migration test): seeded minimal
      `settings.json` (`language: zh-Hans`) preserved; shortcut targets
      `%LOCALAPPDATA%\Programs\Loop4Win\Loop4Win.exe --settings` with packaged icon;
      PATH gets the program dir once; legacy `loop://` + autostart entries pointing
      at `%APPDATA%\Loop4Win\app` / `%LOCALAPPDATA%\Programs\Loop4Win` are rewritten;
      uninstall removes program dir, shortcut, PATH entry, protocol, Run value and
      data stays; reinstall + `-Purge` removes `%APPDATA%\Loop4Win` and legacy
      `%LOCALAPPDATA%\Loop4Win`. `-RegisterProtocol` path also verified.
- [x] Single-file GUI installer `Loop4WinSetup-0.1.0.exe`: launched with scratch env,
      showed `%LOCALAPPDATA%\Programs\Loop4Win` path with Chinese UI; clicking 安装
      embedded-copied all 7 payload files (hashes equal release binaries), preserved
      the pre-existing `settings.json` (`language: zh-Hans`), created data root +
      `logs\`/`updates\`, set Medium integrity on both trees, created the Start Menu
      shortcut, registered `loop://` and the Installed-apps entry under
      `HKCU\...\Uninstall\Loop4Win`, reported success/warnings in a scrollable
      status banner, and `安装后启动 Loop` launched the installed `Loop4Win.exe --settings`
      plus daemon from the scratch directory.
- [x] Installed `uninstall.ps1` removes program dir, shortcut, `loop://`, autostart
      Run value, Installed-apps entry and reports no remaining processes; keeps
      `%APPDATA%\Loop4Win` (settings, ui-state, logs, updates). `-Purge` also removes
      `%APPDATA%\Loop4Win` and legacy `%LOCALAPPDATA%\Loop4Win`.
- [x] Background behavior (PE subsystem + live check): plain launch of `Loop4Win.exe`
      (GUI subsystem) exits quickly after starting `--daemon --start-hidden`; no Loop
      settings window or console appears (only the tray daemon remains). Launching
      `Loop4Win.exe --settings` opens the settings window (`Loop4Win Settings`), writes
      logs under `%APPDATA%\Loop4Win\logs` and no console is attached; killing/Quit exits
      the daemon.
- [x] `loop.exe` copied alone (no sibling `Loop4Win.exe`) with scratch `APPDATA` /
      `LOCALAPPDATA` finds `%LOCALAPPDATA%\Programs\Loop4Win\Loop4Win.exe`, auto-starts the
      daemon from there and returns the actions list (exit 0).
- [x] Registry/PATH failures are warnings, not fatal errors (sandbox-friendly).

## 5. Updater readiness

- [x] Feed contract: stable = `/releases/latest` (single object), development =
      `/releases` (first `prerelease == true`); releases without a `.zip` asset or
      without a `sha256:` digest are skipped (`UpdateCheck::NoAsset`), not errors.
- [x] `LOOP_SKIP_UPDATE_CHECK=1|true|yes` and `updatesEnabled = false` disable every
      check without an HTTP request; `LOOP_UPDATE_FEED_URL` overrides the feed URL.
- [x] Download is rejected when it is smaller than 1024 bytes, when its size differs
      from the asset size, or when the SHA-256 does not match; nothing is replaced on
      failure.
- [x] Staging stays in `%APPDATA%\Loop4Win\updates\<version>\extract` (U-20); replacement
      renames the current executables (in `%LOCALAPPDATA%\Programs\Loop4Win`) to `*.old`
      (works for a running image) and moves the new ones in; `cleanup_stale_backups`
      removes leftovers on the next start.
- [x] Interactive startup flow (0.2.0): daemon schedules the update check 10 seconds
      after startup (manual launch, `--settings` launch, and login autostart); a manual
      launch sends `internal/update-check` so a resident daemon checks again. The
      localized prompt recommends the latest version; Yes downloads/verifies/stages/
      applies and restarts via `--wait-pid`; Cancel skips without persisting a skip.
      Disabled / up-to-date / no-asset / check errors show no dialog. All 14 languages
      have non-empty prompt strings/placeholders; `LOOP_LANGUAGE` is honored.
- [x] Update safety (0.2.0): Common Controls v6 manifest embedded in `Loop4Win.exe`
      (394 bytes, standard `6595b64144ccf1df` token verified); startup cleanup
      recovers an interrupted swap by promoting `.new` or restoring `.old`; update thread
      handle joined when finished and daemon shutdown is non-blocking; replacement daemon
      retries the single-instance mutex for 30s after waiting for the old PID.
- [x] End-to-end check against the real GitHub Releases API (2027-01-02): live ignored
      tests probed direct/system/static-system/env/local/accelerator routes; the feed
      selected `accelerator:gh-proxy.com` (94ms) over direct (434ms); a full
      5,042,661-byte v0.2.0 ZIP downloaded through the selected route matched SHA-256.
- [x] Multi-channel routing (0.3.0): feed and download probe all channels in parallel
      (direct, WinHTTP auto proxy, static Windows proxy, env proxies, local proxy ports,
      GitHub accelerators), select fastest; download range-probes ZIP magic, verifies
      size + `sha256:` and falls back through remaining routes on error/tamper;
      `LOOP_UPDATE_PROXIES` / `LOOP_UPDATE_ACCELERATORS` override candidates; WinHTTP
      timeouts set before connect (3s/5s feed, 4s/6s range probe).

## 6. Publication

- [x] Create/push repository `https://github.com/exrun/Loop4Win` (default branch `main`), with `Cargo.lock`, `CHANGELOG.md`, `README.md`, `docs/`, `assets/icon.ico`, `scripts/`, `crates/` committed and `target/`, `dist/`, `.pi/` ignored.
- [x] Tag `v0.3.0` and publish a GitHub Release; upload both
      `Loop4Win-0.3.0.zip` and `Loop4WinSetup-0.3.0.exe` and confirm the GitHub-computed
      `sha256:` asset digests:
      zip `sha256:6bdc5ae879516dfd6aed7a04b72eb06fb329a4971ab3e7c2d7fc2a41f3b13744`,
      exe `sha256:bf5b0be0730a134a2d7bba4a68ee666c3a2e23ae203e4ec8e98c01b05247ef62`.
- [x] Confirm the update feed default points at `exrun/Loop4Win`
      (`crates/loop-app/src/updater.rs`), or override `LOOP_UPDATE_FEED_URL` for forks.
- [ ] After pushing, verify a fresh `git clone` on Windows passes
      `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
      `cargo test --workspace`, and `pwsh -NoProfile -File scripts/package.ps1`.
