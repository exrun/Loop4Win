# Loop4Win（Rust 移植版）

**语言：** [English](README.md) | **简体中文** | [繁體中文](README.zh-Hant.md) | [日本語](README.ja.md) | [한국어](README.ko.md) | [Deutsch](README.de.md) | [Français](README.fr.md) | [Español](README.es.md) | [Italiano](README.it.md) | [Português (Brasil)](README.pt-BR.md) | [Русский](README.ru.md) | [Polski](README.pl.md) | [Nederlands (België)](README.nl-BE.md) | [العربية](README.ar.md)

用 Rust 编写的 [MrKai77/Loop](https://github.com/MrKai77/Loop) Windows 移植版。
让窗口管理变得优雅：按住触发键，移动鼠标，排列窗口。
**仓库：** <https://github.com/exrun/Loop4Win> · **发布页：** <https://github.com/exrun/Loop4Win/releases>

> **上游 / GPL 源码归属。** Loop4Win 是对 [MrKai77/Loop](https://github.com/MrKai77/Loop)（macOS，GPL-3.0）的独立重新实现，面向 Windows；它不包含 Swift 原版的任何代码。上游采用 GPL-3.0 许可，本移植版同样以 **GPL-3.0-only** 发布（见 `LICENSE`）。每个发行版对应的源码均位于本 README 所在仓库。

## 功能特性

- **径向菜单 + 窗口操作** — 按住触发键（默认 `RAlt`），向某个方向或已保存的径向槽位移动鼠标，松开即可：半屏、四分之一屏、三分之一屏、最大化、居中、调整大小/循环、自定义窗口框架、暂存、上一/下一屏幕等。
- **预览叠加层** — 扁平半透明预览卡片，带实心强调色描边，支持内边距、圆角和边框设置，支持多显示器和每显示器 DPI 感知。
- **快捷键、手势与自动化** — 可配置快捷键、标题栏手势、循环模式、`loop://` URL 协议、命名管道自动化 API 以及 CLI（`loop.exe`）。
- **设置界面** — 扁平化视觉刷新、带有八个标签页的设置窗口，即时保存（`%APPDATA%\Loop4Win\settings.json`），包含 Loop 轨道标志和 SVG 导航图标、分组卡片、径向菜单与预览叠加层的实时预览、Windows 浅色/深色主题、校验与警告，以及首次运行引导向导。界面语言：跟随 Windows，或在“设置 → 关于”中选择 14 种语言之一（`language` 设置；简体中文、繁体中文和英文经过完整人工校对，其余语言表源自 macOS）。
- **可配置强调色** — `accentColorMode` 跟随 Windows 个性化强调色（`system`），或使用 7 种纯色自定义颜色之一（`red/orange/yellow/green/cyan/blue/purple`，`customAccentColor`）；驱动控件、选中扇区、预览边框、实时预览和运行时 Loop 图标。
- **扁平叠加层** — 干净的中性色径向圆环，带扇区分隔线、实心强调色选中扇区、每个动作的几何图标和扁平中心圆盘；预览卡片使用实心强调色边框和扁平填充；无模糊、重阴影或渐变。圆角/粗细滑块和高对比度模式仍然可用。
- **托盘图标、开机自启、窗口暂存、窗口吸附**、可配置触发延迟、排除应用等 — 完整支持上游应用的 `settings.json` 模型。
- **非提权自更新** — GitHub Releases 检查（`updatesEnabled`、`automaticallyUpdate`、`includeDevelopmentVersions`）、`sha256:` 校验，以及在 `%APPDATA%\Loop4Win\updates` 下分阶段自替换（无需管理员辅助程序）。

## 安装（安装器 exe 或发布压缩包）

从 [发布页](https://github.com/exrun/Loop4Win/releases) 下载 `Loop4WinSetup-<version>.exe` 或 `Loop4Win-<version>.zip`，然后任选其一：

1. 运行 `Loop4WinSetup-<version>.exe` — 单文件 GUI 安装器。安装到
   `%LOCALAPPDATA%\Programs\Loop4Win`（自动创建；`<user>` 始终是当前账户），
   创建开始菜单快捷方式，并可选择 PATH、`loop://` 和安装后启动选项。
2. 解压 `Loop4Win-<version>.zip` 并运行：

```powershell
pwsh -NoProfile -File install.ps1                    # 安装到 %LOCALAPPDATA%\Programs\Loop4Win 并创建开始菜单快捷方式
pwsh -NoProfile -File install.ps1 -AddToPath         # 同时把 %LOCALAPPDATA%\Programs\Loop4Win（loop.exe）加入用户 PATH
pwsh -NoProfile -File install.ps1 -RegisterProtocol  # 同时注册 loop:// URL
```

安装后的目录结构：

```text
%LOCALAPPDATA%\Programs\Loop4Win\   Loop4Win.exe, loop.exe, assets\icon.ico, README.txt,
│                               LICENSE, install.ps1, uninstall.ps1
%APPDATA%\Loop4Win\                 settings.json, ui-state.json, stash-state.json
%APPDATA%\Loop4Win\logs\            每日 loop*.log 日志
%APPDATA%\Loop4Win\updates\         暂存的自更新
```

安装器会把两个目录树都设置为 Medium 完整性级别（带继承），确保程序可以在任何 Windows
账户下保存配置；已有的 `settings.json` 永远不会被覆盖。`Loop4Win.exe` 是 GUI 子系统
程序：启动时**不会打开控制台窗口**。直接启动会在后台运行守护进程（托盘图标 + 触发键）；
`--settings` 打开设置窗口；开始菜单快捷方式传入 `--settings`。从托盘菜单选择退出会停止后台守护进程。

从 `%LOCALAPPDATA%\Programs\Loop4Win`（或 Windows“已安装的应用”）卸载：

```powershell
pwsh -NoProfile -File uninstall.ps1          # 移除程序、快捷方式、PATH 项、loop://、开机自启；保留 %APPDATA%\Loop4Win
pwsh -NoProfile -File uninstall.ps1 -Purge   # 同时移除设置/状态/日志/更新（以及旧版 %LOCALAPPDATA%\Loop）
```

支持从旧版本升级：安装器会停止旧的守护进程，把仍指向旧安装位置的 `loop://` 和登录自启项
（`%APPDATA%\Loop`、`%APPDATA%\Loop\app`、`%LOCALAPPDATA%\Programs\LoopWindows`、
`%LOCALAPPDATA%\Programs\Loop`）迁移到新路径，并保留现有设置。首次启动时，如果
`%APPDATA%\Loop4Win\settings.json` 尚不存在，应用会从旧的 `%APPDATA%\Loop` 根目录复制
`settings.json`、`ui-state.json` 和 `stash-state.json`，且不会覆盖已有文件；当新的 UI 状态
不存在时，也会一次性复制 `%LOCALAPPDATA%\Loop\ui-state.json`。旧目录本身会保留不动
（`uninstall.ps1 -Purge` 会移除旧的 `%LOCALAPPDATA%\Loop` 本地数据）。开发期间直接运行
`target\release\Loop4Win.exe` 仍使用同一个 `%APPDATA%\Loop4Win` 数据根；如果你的工作区从沙箱继承了
Low 完整性级别，请对项目/target 目录树设置一次 Medium 完整性级别
（`icacls . /setintegritylevel "(OI)(CI)M"` 和 `icacls target /setintegritylevel "(OI)(CI)M" /T`）。

## 一句话架构

`loop-core`（纯逻辑）+ `loop-win`（Win32 平台层）+ `loop-app`（`Loop4Win.exe`：守护进程/设置/引导/更新器）+ `loop-cli`（`loop.exe`）。

## 构建与运行

环境要求：Windows 10/11（x64）、Rust stable 1.85+（edition 2024；`rust-toolchain.toml` 会通过 rustup 自动安装）、用于安装/打包脚本的 PowerShell 7（`pwsh`）。Win32 层仅支持 Windows；`loop-core` 保持纯 Rust。

```powershell
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p loop-app -- --daemon --start-hidden   # 守护进程（GUI 子系统，无控制台）
cargo run -p loop-app -- --settings                # 设置界面
cargo run -p loop-cli -- list actions              # CLI
pwsh -NoProfile -File scripts/package.ps1          # dist/Loop4Win-<version>.zip + dist/Loop4WinSetup-<version>.exe
```

`scripts/package.ps1` 会构建 `loop-app`/`loop-cli`，在 `target/loop-setup-payload` 下准备负载，
并通过 `LOOP_PAYLOAD_DIR` 重新构建 `loop-setup`，使单文件安装器嵌入相同的二进制、脚本和文档。
没有 `dist/` 或 `target/` 的全新克隆也能正常构建和测试；在 `package.ps1` 准备负载之前，安装器 crate
会回退到一个会明确报告“payload missing”的占位版本。

## 更新

`crates/loop-app/src/updater.rs` 实现了 `docs/06-automation-cli.md` §12 所述的 Windows 更新器：

- 源：GitHub Releases（稳定版 `/releases/latest`，开发版 `/releases`；支持
  `LOOP_UPDATE_FEED_URL`；`LOOP_SKIP_UPDATE_CHECK=1` 禁用所有检查。默认源指向
  `https://api.github.com/repos/exrun/Loop4Win/releases`；fork 可在运行时覆盖源 URL）；
- 设置项：`updatesEnabled`、`automaticallyUpdate`、`includeDevelopmentVersions`
  （已属于 `settings.json`）；
- 校验：`.zip` 资产必须带有 `sha256:` 摘要；没有摘要的发行版会被跳过；下载内容在解压前
  会先按该摘要校验；
- 安装：压缩包解压到 `%APPDATA%\Loop4Win\updates\<version>\`，正在运行的可执行文件被重命名
  到一旁（`*.old`），新文件移入 — 无需提权；残留文件下次启动时清理。HTTP 通过薄 FFI
  封装的 WinHTTP 实现（`WinHttpClient`），因此不需要 TLS/HTTP crate。

## Windows 已知限制（UIPI）

非提权的 Loop 不能移动或聚焦以管理员身份运行的窗口。
如果需要管理提权窗口，请以管理员身份启动 Loop。

macOS → Windows 的差异（手势、权限、托盘/菜单栏行为、更新器等）记录在
`docs/02-architecture.md` §9（W-01…W-31）和 `docs/09-windows-ux-adaptation.md`
（U-01…U-21）的表格中。

## 配置

- 设置 / 状态：`%APPDATA%\Loop4Win\settings.json`、`ui-state.json`、`stash-state.json`
- 日志：`%APPDATA%\Loop4Win\logs\loop*.log`（可用 `LOOP_LOG_DIR` 覆盖）
- 更新暂存：`%APPDATA%\Loop4Win\updates`
- 程序目录（安装器默认）：`%LOCALAPPDATA%\Programs\Loop4Win`（配置根目录：`%APPDATA%\Loop4Win`）

## 文档

- `docs/00-README.md` — 索引、范围、ADR
- `docs/02-architecture.md` — 架构、接口、平台差异（W-01…W-31）
- `docs/06-automation-cli.md` — CLI、管道协议、更新器（§12）
- `docs/07-implementation-plan.md` — 复选框总计划与并行批次
- `docs/08-ai-runbook.md` — 执行手册
- `docs/09-windows-ux-adaptation.md` — Windows UX 适配（U-01…U-21）
- `docs/release-checklist.md` — 发布清单（M6-5）
- `docs/PUBLISHING.md` — GitHub 发布步骤、发布检查与克隆验证
- `CHANGELOG.md` — 发行说明

## 许可

GPL-3.0-only。见 `LICENSE`。上游项目：`MrKai77/Loop`（GPL-3.0）。

