# Publishing to GitHub

Repository: `https://github.com/exrun/Loop4Win` (default branch `main`).
This file describes the reproducible steps for publishing the source and release
artifacts. The repository is already scrubbed of local usernames, machine paths and
agent scratch directories; `.pi/`, `target/`, `dist/` and temporary logs are ignored.

## 0. Prerequisites (maintainer machine)

- Windows 10/11 x64, Rust stable via `rustup` (the workspace uses edition 2024 and
  `rust-toolchain.toml` installs `rustfmt` + `clippy`), PowerShell 7 (`pwsh`).
- Git and optionally GitHub CLI (`gh`) authenticated as `exrun` (`gh auth login`).
- No secrets or tokens are required by CI or the build.

## 1. Refresh the release artifacts (if source changed)

```powershell
cd <repo-root>
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p loop-app -p loop-cli
pwsh -NoProfile -File scripts/package.ps1 -SkipBuild
```

`scripts/package.ps1` writes and prints the SHA-256 of:

- `dist/Loop4Win-0.2.0.zip` — portable archive with `install.ps1` / `uninstall.ps1`.
- `dist/Loop4WinSetup-0.2.0.exe` — single-file GUI installer with the same payload embedded.

Current artifacts:

| Artifact | Size | SHA-256 |
|---|---|---|
| `Loop4Win-0.2.0.zip` | 5,042,661 bytes | `1fa2a6730214b3c8cb811567bef613ed4c9a7a61ddcba4fb66492ca9c89ef5b5` |
| `Loop4WinSetup-0.2.0.exe` | 17,561,600 bytes | `b0066421f5d409b28b3320c2e54cf86e1f4aaf009978aebd876b9b96735f131d` |

All three executables (`Loop4Win.exe`, `loop.exe`, `Loop4WinSetup.exe`) are built with
the MSVC C runtime linked statically (`.cargo/config.toml` sets
`-C target-feature=+crt-static`), so they run on a clean Windows 10/11 install without
the Visual C++ Redistributable (`VCRUNTIME140.dll` / `MSVCP140.dll`). `scripts/package.ps1`
verifies the built binaries no longer reference those DLLs and fails the build otherwise.

Each executable also carries `assets/icon.ico` as its Win32 icon resource (crate
`app.rc` compiled by `embed-resource` from the crate `build.rs`), so Explorer,
the taskbar and Alt+Tab show the Loop brand mark for `Loop4WinSetup.exe`,
`Loop4Win.exe` and `loop.exe`.

## 2. Create the repository and push the source

### Option A — GitHub CLI (recommended)

```powershell
cd <repo-root>
git init -b main
git add .
git status --short                # verify no target/, dist/, .pi/, binaries or logs
git commit -m "Loop4Win 0.2.0"
gh repo create exrun/Loop4Win --public --source=. --remote=origin --push
```

### Option B — GitHub web UI

1. Create a public repository `exrun/Loop4Win` (no README/license template).
2. Push the local commit:

```powershell
cd <repo-root>
git init -b main
git add .
git commit -m "Loop4Win 0.2.0"
git remote add origin https://github.com/exrun/Loop4Win.git
git push -u origin main
```

If the repository name is not `Loop4Win`, update these references before pushing:
`Cargo.toml` (`workspace.package.repository`), `README.md`, `CHANGELOG.md`,
`docs/release-checklist.md`, `crates/loop-app/src/settings/tabs/about.rs` (`PROJECT_URL`)
and `crates/loop-app/src/updater.rs` (`STABLE_FEED_URL`, `DEVELOPMENT_FEED_URL`, test path).
For forks, the updater feed can also be overridden at runtime with
`LOOP_UPDATE_FEED_URL`.

## 3. Confirm CI is green

`.github/workflows/ci.yml` runs on `windows-latest`:

- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- `cargo build --workspace`

No secrets or environment setup are needed (the installer crate compiles with a
placeholder payload on a fresh clone; `scripts/package.ps1` embeds the real payload).

## 4. Tag and publish a GitHub Release

```powershell
git tag -a v0.2.0 -m "Loop4Win 0.2.0"
git push origin v0.2.0

gh release create v0.2.0 `
  dist/Loop4Win-0.2.0.zip `
  dist/Loop4WinSetup-0.2.0.exe `
  --title "Loop4Win 0.2.0" `
  --notes-file CHANGELOG.md
```

Verify the release assets and their digests (the in-app updater requires a
`sha256:` digest on the `.zip` asset):

```powershell
gh api repos/exrun/Loop4Win/releases/tags/v0.2.0 --jq '.assets[] | {name, size, digest}'
```

Both artifacts should report `sha256:` values matching the table above. If you
rebuild, copy the new values into the release notes/table and re-upload.

## 5. Verify a fresh clone (other-user compatibility)

```powershell
git clone https://github.com/exrun/Loop4Win.git <fresh-dir>
cd <fresh-dir>
cargo test --workspace
cargo build --release -p loop-app -p loop-cli
pwsh -NoProfile -File scripts/package.ps1 -SkipBuild
```

Notes for other users:

- Installers are per-user and read `%LOCALAPPDATA%` / `%APPDATA%` at runtime;
  nothing depends on a particular Windows username or machine path.
- `Loop4Win.exe` is a GUI-subsystem app (no console); `Loop4WinSetup.exe` installs to
  `%LOCALAPPDATA%\Programs\Loop4Win` and keeps data in `%APPDATA%\Loop4Win`.
- Windows may show a SmartScreen prompt because the binaries are not code-signed.
- The project targets Windows only; Linux/macOS cannot build the `loop-win` layer.
- `scripts/package.ps1` honors `CARGO_TARGET_DIR` (default `target/` under the
  repository root), and a missing `target/loop-setup-payload` in a fresh clone only
  produces a placeholder installer until `package.ps1` stages the payload.

## 6. Licence / attribution

Loop4Win is GPL-3.0-only. Keep `LICENSE`, the upstream attribution to
`MrKai77/Loop` (`https://github.com/MrKai77/Loop`) and the corresponding source of every
release available in this repository.
