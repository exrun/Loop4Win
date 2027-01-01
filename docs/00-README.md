# Loop4Win（Rust 移植）— 文档总览（SPEC v1）

> 本目录是「把 macOS 窗口管理器 **Loop**（MrKai77/Loop）移植为 Windows 原生应用」的完整工程文档。
> 执行者（人类或 AI）**只能**按本目录文档中的规范实现；遇到文档未规定的细节，按 `08-ai-runbook.md` 的仲裁规则处理，不得自行扩大范围。

---

## 0. 一句话目标

用 Rust 重写 Loop 的窗口管理能力（径向菜单、键绑定、循环动作、预览框、窗口记录/撤销、Stash、自动化 CLI/URL），以 `MrKai77/Loop` 为行为参考，在 Windows 上做成一个单用户桌面应用（进程名 `Loop4Win.exe` + CLI `loop.exe`），配置目录 `%APPDATA%\Loop4Win\`。

## 1. 源项目信息（分析基线）

| 项 | 值 |
|---|---|
| 上游仓库 | [MrKai77/Loop](https://github.com/MrKai77/Loop)（GPL-3.0） |
| 语言 | Swift（264 个 `.swift`，约 37,800 行），SwiftUI + AppKit + CoreGraphics/AX/SkyLight 私有 API |
| 最低系统 | macOS 13.0 |
| 许可证 | **GNU GPL v3**（移植产物必须同为 GPL-3.0，并保留来源声明） |
| 最新提交 | `8e391f5` “🐞 Recheck the selected update channel before offering a release (#1242)” |
| Xcode 版本号 | `MARKETING_VERSION = 1.0`，`CURRENT_PROJECT_VERSION = 1`（Xcode 工程占位值，以 git tag 为准） |

## 2. 文档地图（按顺序阅读 / 执行）

| 文件 | 内容 | 读者 |
|---|---|---|
| `01-source-analysis.md` | Loop 源码全貌：模块地图、数据模型、算法、输入系统、UI、配置项、自动化协议、许可证边界 | 所有人 |
| `02-architecture.md` | Windows 移植目标架构：进程/线程模型、crate 划分、依赖表、目录树、Win32 API 映射、平台差异决策 | 所有人 |
| `03-data-model.md` | Rust 类型定义、配置 JSON schema、默认配置全文、动作枚举、键码表、绑定/循环/链接语义 | 实现者 |
| `04-core-engine.md` | 帧解析算法（逐分支公式）、窗口适配/尺寸约束补偿、记录与撤销、循环进度、Stash 状态机、测试向量 | 实现者 |
| `05-input-ui.md` | 低级键盘/鼠标钩子、触发器判定、径向菜单交互与绘制、预览框、拖拽吸附、设置窗口、托盘 | 实现者 |
| `06-automation-cli.md` | 命名管道协议、JSON 响应、CLI 子命令、`loop://` URL 协议、退出码 | 实现者 |
| `07-implementation-plan.md` | **可打勾验收主清单**：B0–B6 批次 + 并行泳道（文件所有权/门禁）、每任务 checkbox、测试计划、风险登记 | 项目经理 / Coordinator / Worker |
| `08-ai-runbook.md` | **执行手册（checkbox 版）**：开工必读、并行批次流程（Coordinator/Worker）、命令速查、DoD、故障速查 | 执行 AI |
| `09-windows-ux-adaptation.md` | Windows 操作习惯适配与体验优化（U-01…U-17，含可打勾验收项） | 所有人 |

## 3. 范围裁决（Scope Matrix）

### P0 — 首个可用版本（M0–M4）必须完成

1. 配置加载/保存（JSON，`%APPDATA%\Loop4Win\settings.json`），缺省即默认配置，热重载（文件修改后 500ms 内生效）。
2. 窗口目标判定（前台窗口 / 光标下窗口），排除自身、隐藏、最小化（视动作而定）、cloaked、无标题工具窗、排除列表。
3. 动作集：`Maximize / AlmostMaximize / Fullscreen / MaximizeHeight / MaximizeWidth / FillAvailableSpace / Center / MacOSCenter / Undo / InitialFrame / Hide / Close / Minimize / MinimizeOthers`，全部半屏/四分之一/三分/四分动作，`Larger / Smaller / ScaleUp / ScaleDown`，`Shrink* / Grow* / Move*`，`Custom`，`Cycle`，`Stash / Unstash`（最小可用），`NextScreen / PreviousScreen / LeftScreen / RightScreen / TopScreen / BottomScreen`，`Focus*`，桌面切换（模拟热键）。
4. 帧解析：工作区、内边距、外边缘 padding、多显示器、DPI（物理像素）、`undo` 递归、`initialFrame`、`fillAvailableSpace` 障碍算法、`macOSCenter` 偏移。
5. 执行引擎：SetWindowPos + 最大化还原 + 约束补偿（`anchoredFrame`）+ size-first 判定 + 重复设置收敛。
6. 键绑定：trigger key 组合模型、左右修饰键区分、`bypassTriggerKey`、冲突检测、默认键位（与源一致，macOS 键码映射为 Windows 虚拟键）。
7. 触发通道（P0 子集）：低级键盘钩子（trigger + keybind）、中键点击触发、光标径向菜单选择（移动方向 + 左键推进循环）。
8. 径向菜单浮层（分层窗口，纯 Rust 渲染）+ 预览浮层。
9. 窗口记录：首次帧 + 动作栈 + undo/initialFrame 行为。
10. 自动化：命名管道服务 + `loop.exe list/run/launch` + 完整 JSON schema v1（与源项目字段一致）。

### P1 — 第二个里程碑（M5）

1. 设置窗口（egui/eframe，独立进程）：行为、按键、径向菜单、预览、手势（占位）、高级、排除应用、关于。
2. 托盘图标与菜单（设置… / 暂停 / 退出）。
3. 拖拽吸附（`windowSnapping`）+ 拖拽还原（`restoreWindowFrameOnDrag`）。
4. 全功能 Stash（贴边隐藏、peek、hover 显示、每桌面限制一个 revealed）。
5. `loop://` URL 协议注册与单实例转发。
6. 启动自启（注册表 Run 键）。

### P2 — 已知但暂缓

1. 触控板手势（Precision Touchpad Raw Input，HID 解析）。
2. 补间动画（`animateWindowResizes` 的逐帧插值）。
3. 自动更新器（GitHub Releases 检查 + 下载 + 自替换；参考 `Loop/Updater/*`）。
4. 壁纸取色 / 图标解锁 / 强调色主题（Windows 用 `DwmGetColorizationColor` 或壁纸取色替代）。
5. 从 macOS Loop 的 `keybinds.json` 导入（需要 `keybinds` 文件格式，见源 `KeybindsFileTests.swift`）。

### 明确「不做 / 以 Windows 语义替代」

| macOS 特性 | Windows 处理 |
|---|---|
| Accessibility 权限 / AXUIElement | 不需要；Win32 直接操作。UIPI 限制：未提权进程无法操作提权窗口，文档如实记录 |
| NSRunningApplication.hide（隐藏整个 App） | `.hide` 动作 = 最小化该进程所有顶层可见窗口（`ShowWindow(SW_MINIMIZE)`）。DOM 差异写入文档 |
| `fullscreen`（NSWindow 原生全屏） | 无边框全屏：记录原 style/rect → 去 `WS_OVERLAPPEDWINDOW` 覆盖整个显示器；再次触发还原 |
| Mission Control / Space | 虚拟桌面（`Win+Ctrl+←/→` 模拟切换，`IVirtualDesktopManager::MoveWindowToDesktop` 移动窗口，见 02 与 06） |
| SkyLight/私有 API（Dock swipe 移动窗口、窗口圆角、Space 枚举） | 删除。窗口圆角用 `DwmGetWindowAttribute(DWMWA_WINDOW_CORNER_RADIUS)` 可选读取 |
| 触控板手势（MultitouchSupport 私有框架） | P2：Precision Touchpad Raw Input；P0 不做手势 |
| haptic feedback | 无对应硬件；触发 `MessageBeep`？不做，配置项保留但空实现 |
| 菜单栏图标 | Windows 系统托盘 `Shell_NotifyIconW` |
| 更新器 | P2；P0 只保留配置字段 |
| iCloud 同步 | 删除 |
| 多语言 .strings | P0 仅英文 UI 文案；中文可后续加（文档中的文案只用英文 key） |

## 4. 关键设计决策（ADR 摘要）

| # | 决策 | 理由 |
|---|---|---|
| D1 | 纯 Rust 实现；平台层用 `windows` crate（windows-rs），不引入 C++/C# | 用户要求 Rust；windows-rs 覆盖全部所需 Win32 |
| D2 | 守护进程与设置 UI **分进程**：`Loop4Win.exe --daemon`（托盘、钩子、浮层、管道）与 `Loop4Win.exe --settings`（eframe 窗口，改配置后通知 daemon 重载） | winit/eframe 事件循环必须跑在主线程；daemon 需要长期持有消息循环与钩子。分进程彻底避免线程/事件循环冲突 |
| D3 | 浮层（径向菜单 / 预览）用**原生 Win32 分层窗口 + tiny-skia 软件光栅化 + UpdateLayeredWindow**，不用 egui 做浮层 | 需要 `WS_EX_TRANSPARENT` 穿透点击、`WS_EX_NOACTIVATE` 不抢焦点、字节级精确对齐；egui 透明/点击穿透在 Windows 上不可靠 |
| D4 | 坐标统一为**物理像素、Y 轴向下**（与源项目 CG 坐标一致） | 进程启动即 `SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)`，避免 DPI 虚拟化；公式可逐行搬源 |
| D5 | 窗口可见矩形用 `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)`；设置位置时用 `GetWindowRect` 差值换算 | Win10/11 的 `GetWindowRect` 含不可见缩放边框（约 7px），直接用会偏 |
| D6 | 手势 Phase 2 用 Raw Input；P0 仅鼠标径向菜单 + 中键 + 键盘 | 成本/收益；不阻塞核心 |
| D7 | 配置格式为自有 JSON（camelCase 键与源 Defaults 同名），**不保证**与 macOS 文件字节兼容；结构同构 | macOS 用 Defaults/iCloud 存储 + 嵌套 BindingLink 编码；另定义干净 schema 更利于实现和手改，同时保留导入路径 |
| D8 | 自动化通过**命名管道** `\\.\pipe\loop4win`，协议 = 单连接单请求（写请求、`shutdown(SD_SEND)`、读响应到 EOF），与源 socket 语义一致；JSON 结构照抄 `LoopAutomationModels.swift` | 便于 CLI 与脚本迁移 |
| D9 | 键码用 Windows 虚拟键（含左右修饰键 LWIN/RCONTROL…），名称字符串序列化 | 配置可读；低级钩子天然给出 VK + scanCode，区分左右键 |
| D10 | 全部状态归一个「协调器线程」所有，其他线程经 `mpsc` 发消息；**无共享可变状态** | 源项目大量 `@MainActor` + actor 的语义在单线程状态机下等价且无锁 |
| D11 | 许可证跟随 GPL-3.0；每个源文件顶部注释注明「移植自 MrKai77/Loop 的 xxx.swift」 | 合规且可追溯 |
| D12 | 键位匹配以物理扫描码 + extended 为主，VK 仅兜底/显示（09 U-03） | 输入法/键盘布局无关 |
| D13 | 默认 trigger = RAlt，首次运行向导可改；设置窗口 8 页签、即时保存 | 符合 Windows 习惯（09） |
| D14 | 验收主清单采用 checkbox（ 7），分批次 + 并行泳道（B0–B6），文件所有权隔离 | 支持多智能体并行与分批验收 |
| D15 | Windows 体验优化优先于逐字照抄 macOS 交互（09 覆盖 03/04/05 中冲突处） | 见 09 §4 |

## 5. 验收总则（每个里程碑）

- `cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings` 零告警。
- `cargo test --workspace` 全绿；纯逻辑 crate `loop-core` 覆盖率 ≥ 80%（`cargo llvm-cov`）。
- 手动验收清单（`07-implementation-plan.md` 的 checkbox 主清单）逐条打勾才算完成；`07` 按批次 B0–B6 + 并行泳道组织（`07 §1`），`09` 的 U 项验收 checkbox 同步勾选。
- 任何行为与源项目不一致之处，必须在本目录 `02-architecture.md` 的「平台差异表」登记。

## 6. 如何确认

用户确认本套文档后，执行 AI 从 `08-ai-runbook.md` 的 **Step 0** 开始执行；未确认前不创建任何工程代码。

> 注：`03`–`06` 每份正式文件末尾均附有**主代理裁决**附录（对源码悬疑点/草稿待确认项的最终决定），裁决优先于该文件正文与 `docs/drafts/` 来源草稿。
