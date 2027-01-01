# Loop4Win（Rust 移植版）

**語言：** [English](README.md) | [简体中文](README.zh-Hans.md) | **繁體中文** | [日本語](README.ja.md) | [한국어](README.ko.md) | [Deutsch](README.de.md) | [Français](README.fr.md) | [Español](README.es.md) | [Italiano](README.it.md) | [Português (Brasil)](README.pt-BR.md) | [Русский](README.ru.md) | [Polski](README.pl.md) | [Nederlands (België)](README.nl-BE.md) | [العربية](README.ar.md)

以 Rust 編寫的 [MrKai77/Loop](https://github.com/MrKai77/Loop) Windows 移植版。
讓視窗管理變得優雅：按住觸發鍵，移動滑鼠，排列視窗。
**儲存庫：** <https://github.com/exrun/Loop4Win> · **發行頁面：** <https://github.com/exrun/Loop4Win/releases>

> **上游 / GPL 原始碼歸屬。** Loop4Win 是 [MrKai77/Loop](https://github.com/MrKai77/Loop)（macOS，GPL-3.0）的獨立重新實作，面向 Windows；它不包含 Swift 原版的任何程式碼。上游採用 GPL-3.0 授權，本移植版同樣以 **GPL-3.0-only** 發佈（見 `LICENSE`）。每個發行版對應的原始碼均位於本 README 所在的儲存庫。

## 功能特色

- **放射狀選單 + 視窗操作** — 按住觸發鍵（預設 `RAlt`），將滑鼠移向某個方向或已儲存的放射狀槽位，放開即可：半螢幕、四分之一螢幕、三分之一螢幕、最大化、置中、調整大小/循環、自訂視窗框架、暫存、上/下一個螢幕等。
- **預覽疊加層** — 扁平半透明預覽卡片，帶實心強調色邊框，支援內距、圓角與邊框設定，支援多螢幕與各螢幕 DPI 感知。
- **快速鍵、手勢與自動化** — 可設定快速鍵、標題列手勢、循環模式、`loop://` URL 通訊協定、具名管道自動化 API 以及 CLI（`loop.exe`）。
- **設定介面** — 扁平化視覺刷新的八分頁設定視窗，即時儲存（`%APPDATA%\Loop4Win\settings.json`），包含 Loop 軌道標誌與 SVG 導覽圖示、分組卡片、放射狀選單與預覽疊加層的即時預覽、Windows 淺色/深色主題、驗證與警告，以及首次執行引導精靈。介面語言：跟隨 Windows，或在「設定 → 關於」中選擇 14 種語言之一（`language` 設定；简体中文、繁體中文與英文經過完整人工校對，其餘語言表源自 macOS）。
- **可設定強調色** — `accentColorMode` 跟隨 Windows 個人化強調色（`system`），或使用 7 種純色自訂顏色之一（`red/orange/yellow/green/cyan/blue/purple`，`customAccentColor`）；驅動控制項、選取扇區、預覽邊框、即時預覽與執行時 Loop 圖示。
- **扁平疊加層** — 乾淨的中性色放射狀圓環，帶扇區分隔線、實心強調色選取扇區、每個動作的幾何圖示與扁平中心圓盤；預覽卡片使用實心強調色邊框與扁平填色；無模糊、重陰影或漸層。圓角/粗細滑桿與高對比模式仍可使用。
- **系統匣圖示、開機自啟、視窗暫存、視窗貼齊**、可設定觸發延遲、排除應用程式等 — 完整支援上游應用程式的 `settings.json` 模型。
- **非提權自更新** — GitHub Releases 檢查（`updatesEnabled`、`automaticallyUpdate`、`includeDevelopmentVersions`）、`sha256:` 驗證，以及在 `%APPDATA%\Loop4Win\updates` 下分階段自替換（無需管理員協助程式）。

## 安裝（安裝程式 exe 或發行壓縮檔）

從 [發行頁面](https://github.com/exrun/Loop4Win/releases) 下載 `Loop4WinSetup-<version>.exe` 或 `Loop4Win-<version>.zip`，然後任選其一：

1. 執行 `Loop4WinSetup-<version>.exe` — 單一檔案 GUI 安裝程式。安裝到
   `%LOCALAPPDATA%\Programs\Loop4Win`（自動建立；`<user>` 一律是目前帳戶），
   建立開始功能表捷徑，並可選擇 PATH、`loop://` 與安裝後啟動選項。
2. 解壓縮 `Loop4Win-<version>.zip` 並執行：

```powershell
pwsh -NoProfile -File install.ps1                    # 安裝到 %LOCALAPPDATA%\Programs\Loop4Win 並建立開始功能表捷徑
pwsh -NoProfile -File install.ps1 -AddToPath         # 同時將 %LOCALAPPDATA%\Programs\Loop4Win（loop.exe）加入使用者 PATH
pwsh -NoProfile -File install.ps1 -RegisterProtocol  # 同時註冊 loop:// URL
```

安裝後的目錄結構：

```text
%LOCALAPPDATA%\Programs\Loop4Win\   Loop4Win.exe, loop.exe, assets\icon.ico, README.txt,
│                               LICENSE, install.ps1, uninstall.ps1
%APPDATA%\Loop4Win\                 settings.json, ui-state.json, stash-state.json
%APPDATA%\Loop4Win\logs\            每日 loop*.log 記錄
%APPDATA%\Loop4Win\updates\         暫存的自更新
```

安裝程式會將兩個目錄樹設為 Medium 完整性層級（含繼承），確保程式可以在任何 Windows
帳戶下儲存設定；既有的 `settings.json` 永遠不會被覆寫。`Loop4Win.exe` 是 GUI 子系統
程式：啟動時**不會開啟主控台視窗**。直接啟動會在背景下執行常駐程式（系統匣圖示 + 觸發鍵）；
`--settings` 開啟設定視窗；開始功能表捷徑會傳入 `--settings`。從系統匣選單選擇結束會停止背景常駐程式。

從 `%LOCALAPPDATA%\Programs\Loop4Win`（或 Windows「已安裝的應用程式」）解除安裝：

```powershell
pwsh -NoProfile -File uninstall.ps1          # 移除程式、捷徑、PATH 項目、loop://、開機自啟；保留 %APPDATA%\Loop4Win
pwsh -NoProfile -File uninstall.ps1 -Purge   # 同時移除設定/狀態/記錄/更新（以及舊版 %LOCALAPPDATA%\Loop）
```

支援從舊版本升級：安裝程式會停止舊的常駐程式，將仍指向舊安裝位置的 `loop://` 與登入自啟項目
（`%APPDATA%\Loop`、`%APPDATA%\Loop\app`、`%LOCALAPPDATA%\Programs\LoopWindows`、
`%LOCALAPPDATA%\Programs\Loop`）遷移到新路徑，並保留現有設定。首次啟動時，若
`%APPDATA%\Loop4Win\settings.json` 尚不存在，應用程式會從舊的 `%APPDATA%\Loop` 根目錄複製
`settings.json`、`ui-state.json` 與 `stash-state.json`，且不會覆寫既有檔案；當新的 UI 狀態
不存在時，也會一次性複製 `%LOCALAPPDATA%\Loop\ui-state.json`。舊目錄本身會保留不動
（`uninstall.ps1 -Purge` 會移除舊的 `%LOCALAPPDATA%\Loop` 本機資料）。開發期間直接執行
`target\release\Loop4Win.exe` 仍使用同一個 `%APPDATA%\Loop4Win` 資料根；如果你的工作區從沙箱繼承了
Low 完整性層級，請對專案/target 目錄樹設定一次 Medium 完整性層級
（`icacls . /setintegritylevel "(OI)(CI)M"` 與 `icacls target /setintegritylevel "(OI)(CI)M" /T`）。

## 一句話架構

`loop-core`（純邏輯）+ `loop-win`（Win32 平台層）+ `loop-app`（`Loop4Win.exe`：常駐程式/設定/引導/更新器）+ `loop-cli`（`loop.exe`）。

## 建置與執行

環境需求：Windows 10/11（x64）、Rust stable 1.85+（edition 2024；`rust-toolchain.toml` 會透過 rustup 自動安裝）、用於安裝/封裝指令碼的 PowerShell 7（`pwsh`）。Win32 層僅支援 Windows；`loop-core` 維持純 Rust。

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p loop-app -- --daemon --start-hidden   # 常駐程式（GUI 子系統，無主控台）
cargo run -p loop-app -- --settings                # 設定介面
cargo run -p loop-cli -- list actions              # CLI
pwsh -NoProfile -File scripts/package.ps1          # dist/Loop4Win-<version>.zip + dist/Loop4WinSetup-<version>.exe
```

`scripts/package.ps1` 會建置 `loop-app`/`loop-cli`，在 `target/loop-setup-payload` 準備酬載，
並透過 `LOOP_PAYLOAD_DIR` 重新建置 `loop-setup`，使單一檔案安裝程式嵌入相同的二進位檔、指令碼與文件。
沒有 `dist/` 或 `target/` 的全新複製也能正常建置與測試；在 `package.ps1` 準備酬載之前，安裝程式 crate
會退回一個會明確回報「payload missing」的預留版本。

## 更新

`crates/loop-app/src/updater.rs` 實作了 `docs/06-automation-cli.md` §12 所述的 Windows 更新器：

- 來源：GitHub Releases（穩定版 `/releases/latest`，開發版 `/releases`；支援
  `LOOP_UPDATE_FEED_URL`；`LOOP_SKIP_UPDATE_CHECK=1` 停用所有檢查。預設來源指向
  `https://api.github.com/repos/exrun/Loop4Win/releases`；fork 可在執行時覆寫來源 URL）；
- 設定項：`updatesEnabled`、`automaticallyUpdate`、`includeDevelopmentVersions`
  （已屬於 `settings.json`）；
- 驗證：`.zip` 資產必須帶有 `sha256:` 摘要；沒有摘要的發行版會被略過；下載內容在解壓縮前
  會先依該摘要驗證；
- 安裝：壓縮檔解壓縮到 `%APPDATA%\Loop4Win\updates\<version>\`，正在執行的可執行檔被重新命名
  到一旁（`*.old`），新檔案移入 — 無需提權；殘留檔案下次啟動時清理。HTTP 透過薄 FFI
  封裝的 WinHTTP 實作（`WinHttpClient`），因此不需要 TLS/HTTP crate。

## Windows 已知限制（UIPI）

非提權的 Loop 無法移動或聚焦以系統管理員身分執行的視窗。
若需要管理提權視窗，請以系統管理員身分啟動 Loop。

macOS → Windows 的差異（手勢、權限、系統匣/選單列行為、更新器等）記錄在
`docs/02-architecture.md` §9（W-01…W-31）與 `docs/09-windows-ux-adaptation.md`
（U-01…U-21）的表格中。

## 組態

- 設定 / 狀態：`%APPDATA%\Loop4Win\settings.json`、`ui-state.json`、`stash-state.json`
- 記錄：`%APPDATA%\Loop4Win\logs\loop*.log`（可用 `LOOP_LOG_DIR` 覆寫）
- 更新暫存：`%APPDATA%\Loop4Win\updates`
- 程式目錄（安裝程式預設）：`%LOCALAPPDATA%\Programs\Loop4Win`（設定根目錄：`%APPDATA%\Loop4Win`）

## 文件

- `docs/00-README.md` — 索引、範圍、ADR
- `docs/02-architecture.md` — 架構、介面、平台差異（W-01…W-31）
- `docs/06-automation-cli.md` — CLI、管道通訊協定、更新器（§12）
- `docs/07-implementation-plan.md` — 核取方塊總計畫與平行批次
- `docs/08-ai-runbook.md` — 執行手冊
- `docs/09-windows-ux-adaptation.md` — Windows UX 調適（U-01…U-21）
- `docs/release-checklist.md` — 發行檢查清單（M6-5）
- `docs/PUBLISHING.md` — GitHub 發佈步驟、發行檢查與複製驗證
- `CHANGELOG.md` — 發行說明

## 授權

GPL-3.0-only。見 `LICENSE`。上游專案：`MrKai77/Loop`（GPL-3.0）。

