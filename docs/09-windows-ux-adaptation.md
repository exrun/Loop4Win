# 09 — Windows 操作习惯适配与体验优化（UX SPEC）

> 定位：在 `01`–`06` 的行为规格之上，回答「**移植到 Windows 后，怎么用起来像个 Windows 原生应用，而不是把 macOS 的交互硬搬过来**」。
> 每条决策编号 `U-nn`，带实现要点、落地任务（`07` 中的任务 ID）与可打勾验收项。
> 若与 `02` 差异表冲突：本文件为最新，并在 `02` §9 追加对应 W 项。

---

## 0. 五条设计原则

1. **不抢占系统**：Loop 默认不占用任何 `Win+*` 系统快捷键、不拦截 Win11 Snap/Snap Layouts、不做全局鼠标劫持。
2. **键盘布局无关**：键位匹配基于物理扫描码（scanCode + extended），不依赖当前输入语言/IME。
3. **最小惊讶**：默认值要「不打扰」；危险/冲突设置必须提示；所有改动可逆（退出恢复窗口、配置可重置）。
4. **渐进披露**：首次运行向导（Onboarding）只讲三件事：触发键怎么按、怎么选窗口方向、自启要不要开。
5. **跟随 Windows 原生观感**：系统强调色、系统明暗主题、系统动画；不引入自行绘制的模糊/阴影特效。

---

## 1. macOS → Windows 体验差异总览

| 维度 | macOS Loop | Windows 原生习惯 | 本移植的适配 |
|---|---|---|---|
| 默认触发键 | `fn` | 无 fn 扫描码；`LeftAlt` 会与菜单/`Alt+Space`/`Alt+←` 冲突；`AltGr` 布局占用 `RightAlt` | 默认 **`RAlt`**；AltGr 布局检测 → 向导建议 `F24` 或自定义；可由用户一键更换 |
| 修饰键 | Command/Option | Win/Ctrl/Alt | 配置里用 Windows 键名（`LControl/RControl/LShift/RShift/LMenu/RMenu/LWin/RWin`） |
| 键位捕获 | CGEventTap | 低级键盘钩子 + IME | **扫描码匹配**（`MapVirtualKey`/`KBDLLHOOKSTRUCT.scanCode`）；VK 仅作显示名 |
| 系统贴靠 | 无 | Win11 Snap / Win+方向 | 不拦截 Win+方向；Loop 动作与 Snap 共存（`Maximize` 在 padding=0 时用 `SW_MAXIMIZE`） |
| 全屏 | 原生全屏 Space | F11 / 游戏全屏 | F11 风格无边框全屏，保存 placement/style/exStyle/topmost 并原样恢复 |
| 虚拟桌面 | Mission Control Spaces | 任务视图 / Win+Ctrl+←→ | next/previous = 模拟系统热键；指定编号桌面按 `02 §8` 降级并在 UI 标注 |
| 隐藏应用 | `app.hide()` | 最小化窗口 | `.hide` = 最小化该进程所有顶层窗口（W-01） |
| 托盘 | 菜单栏图标 | 系统托盘（可能被 Win11 折叠） | 左键单击打开设置、右键菜单、首次运行 NIF_INFO 一次气泡 |
| 设置窗口 | SwiftUI 10 页签 | WinUI/设置应用，即时保存 | 8 页签（去 Icon/Accent Color）；跟随系统明暗；即时保存；记住窗口位置 |
| 首次启动 | 权限引导 | 无权限概念 | 首次运行向导（选择触发键 + 手势演练 + 自启选项） |
| 权限 | Accessibility 授权 | UIPI | 失败时日志 + 一次气泡提示；不自动提权 |
| 鼠标手势 | 触控板多指 | 触控板手势多被系统占用；鼠标手势工具常见 | P2：Precision Touchpad（默认关）+ 可选右键拖拽径向手势（默认关） |

---

## 2. U 项规范（每项含验收 checkbox）

### U-01 默认触发键 = `RAlt` + AltGr 布局检测 + 可改

- **决策**：默认 `triggerKey = ["RAlt"]`（右 Alt 单键）。首次运行向导可改为 `F24` 或自定义录制。
- **理由**：`F24` 安全但多数键盘没有独立 F24；`LeftAlt` 与菜单激活、`Alt+Space`、`Alt+←/→` 冲突；`RAlt` 不干扰文字输入（除 AltGr 布局）。
- **AltGr 检测**：读取 `HKCU\Keyboard Layout\Preload` 当前语言列表 + `GetKeyboardLayout(0)` 的 KLID；对使用 AltGr 的布局（常见：波兰/捷克/匈牙利/土耳其/德语瑞士等；实现为 `klid` 的 langid 属于列表 `{0x0405,0x0407,0x0408,0x040e,0x040f,0x0415,0x041a,0x041b,0x041e,0x041f,0x0422,0x0424,0x0426,0x0427,0x0429,0x042a,0x042b,0x042c,0x042d,0x0439,0x043f,0x0440}` 的近似表）→ 向导默认改为 `F24`，并提示原因。
- **冲突提示**：若用户把 trigger 设为包含 `LWin/RWin` 或单键 `F12`（常见截图/录屏占用）等，设置页给出警告（不阻止保存）。
- **验收**：
  - [x] 新建配置默认 `triggerKey == ["RAlt"]`，`Loop4Win.exe` 首次启动可用（按住右 Alt + Space 最大化）
  - [x] AltGr 布局下向导默认 `F24` 并显示提示文案
  - [x] 向导录制的新触发键立即生效并写回 `settings.json`
  - [x] 设置页对 LWin/RWin 触发给出警告

**落地任务**：M1-4（默认）、M5-8（向导）、M5-10（冲突提示）。

### U-02 不抢占系统快捷键

- **决策**：默认键位不含任何 `Win+` 组合；`keybinds` 默认 10 条沿用源（Space/Return/↑↓←→ 均需配合 trigger）。设置页在保存前对以下情况警告：keybind 含 `Win+L/E/D/I/R/S/Tab/V/…`（系统保留）、keybind 与系统快捷键（`RegisterHotKey` 查询不可用 → 维护固定保留表 `Win+L/E/D/I/R/S_TAB/CTRL+ESC` 等）、trigger 是单侧修饰键且 keybind 使用同侧修饰键。
- **验收**：
  - [x] 默认配置下 Win+←/→/↑/↓ 仍由系统处理（Loop 不触发）
  - [x] 设置页把 `LWin+A` 的 keybind 标记为「与系统快捷键/may conflict」并在列表显示警告徽标
  - [x] 保留表与警告逻辑有单测

**落地任务**：M1-6（冲突逻辑）、M5-10（设置页警告）。

### U-03 物理键位匹配（扫描码 + extended），IME/布局无关

- **决策**：`KeyCode` 同时携带 `(scan_code, extended)` 作为主匹配键；`vk` 只作为无扫描码时的兜底与显示名（美式布局）。钩子（`WH_KEYBOARD_LL`）产生 `Key { scan, extended, vk, down }`；`HookSnapshot` 里的 keybind 匹配表按 `(scan|0x100 if extended)` 建索引。`MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX)` 用于把配置键名映射为扫描码（默认美式布局）。
- **理由**：微软拼音/输入法激活时 `vkCode` 可能为 `VK_PROCESSKEY`（229），按 VK 匹配会失效；扫描码在键盘布局切换时仍对应物理键。
- **验收**：
  - [x] 启用微软拼音输入法后，按住 `RAlt` + 方向键仍触发对应动作
  - [x] 切换到其他键盘布局（如英语/中文切换后）Space/方向键触发不变
  - [x] 扫描码为 0 的异常事件（`SendInput` 注入被过滤；虚拟键）回退 VK 匹配
  - [x] `keycode.rs` 有美式扫描码表 + 往返单测（覆盖 A–Z、0–9、F1–F24、方向、修饰键分左右）
  - [x] `LoopTestHook`（示例）打印的 scan/extended 与 `KeyboardTester` 工具一致

**落地任务**：M1-15（scan 码表与匹配函数）、M2-7（钩子携带 scan/extended）、M3-3（匹配用 scan）。

### U-04 鼠标手势：默认不劫持；提供可选增强（P2）

- **决策**：
  - 中键径向菜单保持默认 **false**（避免与浏览器/应用的「中键自动滚动/新标签」冲突）；仅在向导第 3 步提供勾选「启用中键点击呼出径向菜单」。
  - P2（M6-6）：可选「右键拖拽径向手势」（默认关）：按住右键移动 ≥ 16px → 打开径向选择 → 松开应用；移动 < 16px 视为普通右键点击（放行）。设置项 `rightDragGesture`（默认 false）。
- **验收**：
  - [x] 默认配置下中键点击不触发 Loop；勾选后有效
  - [x] （P2）开启右键手势后，右键短按仍弹正常右键菜单；右键拖拽 ≥16px 打开径向菜单并在松开时应用
  - [x] （P2）设置页关闭该项时完全不挂钩右键事件

**落地任务**：M3-4（中键）、M5-8（向导勾选）、M6-6（P2 右键手势）。

### U-05 Windows 原生最大化与 Win11 Snap 共存

- **决策**：
  - padding 全 0（`enablePadding == false` 或 padding 全 0）且动作为 `Maximize` 时：调用 `ShowWindow(SW_MAXIMIZE)`（保持系统动画、任务栏行为和 Snap 记忆），而不是 SetWindowPos 到 rcWork；
  - padding 非 0 或 `AlmostMaximize`/`MaximizeWidth/Height`/`FillAvailableSpace`/半屏等仍用 SetWindowPos 计算帧。
  - 若窗口处于系统的 Snap 布局（Win11 Snap Layout），`SetWindowPos` 前先 `ShowWindow(SW_RESTORE)`（已有）。
  - Loop 不注册 `Win+方向` 钩子，不拦截系统贴靠。
- **验收**：
  - [x] 默认配置 `run maximize` → 窗口进入系统最大化（`IsZoomed == true`）
  - [x] `enablePadding=true` 且 padding>0 时 `run maximize` → 窗口填满 rcWork 内缩 padding 区域且 `IsZoomed == false`
  - [x] Win+← 仍由系统 Snap 到左半屏（Loop 未拦截）
  - [x] 已 Snap 的窗口执行 Loop 动作（如 left-half）位置尺寸正确（先 RESTORE 再设置）
- **落地任务**：M3-6（apply 分支逻辑）、M4-3（padding 生效）。

### U-06 无边框全屏（替代 macOS fullscreen）

- **决策**：`Fullscreen` 动作：记录 `WINDOWPLACEMENT`（`GetWindowPlacement`）+ `GetWindowLongPtrW(GWL_STYLE/GWL_EXSTYLE)` + 当前 monitor；`ShowWindow(SW_RESTORE)` → `SetWindowLongPtrW` 去掉 `WS_OVERLAPPEDWINDOW`/`WS_CAPTION`/`WS_THICKFRAME` 添加 `WS_POPUP` → `SetWindowPos(HWND_TOPMOST, monitor.rcMonitor, SWP_FRAMECHANGED|SWP_NOACTIVATE|SWP_SHOWWINDOW)`。再次触发（或窗口销毁、分辨率变化）→ 恢复为 `HWND_NOTOPMOST`、原 style/exStyle → `SetWindowPlacement(原值)`（保留最大化状态）。状态存在 daemon 内存表 + `WindowDestroyed` 清理。
- **验收**：
  - [x] 资源管理器/记事本执行 `run fullscreen` → 覆盖主显示器全屏（含任务栏之上）
  - [x] 再次 `run fullscreen` → 恢复原位置/尺寸/最大化状态/边框
  - [x] 切换显示器或 `next-screen` 后执行 fullscreen 使用新显示器
  - [x] 全屏期间 Loop 的 overlay 仍显示在最上层，关闭时窗口恢复
- **落地任务**：M2-4（win_ops）、M3-6（apply 调用）。

### U-07 虚拟桌面（Spaces）降级与标注

- **决策**：
  - `switchToNextSpace`/`switchToPreviousSpace`：用 SendInput 发 `Win+Ctrl+→/←`（用户现有的系统手势不变）。
  - `moveToNextSpace`/`moveToPreviousSpace`（窗口移动到相邻桌面）：`IVirtualDesktopManager::MoveWindowToDesktop`（若取得 GUID），否则 SendInput `Win+Ctrl+Shift+→/←`。
  - `switchToSpaceN`/`moveToSpaceN`（N=1..16）：需要枚举桌面 COM 接口；不可用时自动化返回 `failed` + `message "Virtual desktop enumeration unavailable on this Windows build"`，快捷键路径 no-op 并写日志。
  - 设置页动作选择器给这些动作标注 `(virtual desktop; may be unavailable)`；`list actions` 保持全量（key 兼容）。
- **验收**：
  - [x] `loop run switch-to-next-space` 使虚拟桌面切到下一个（手动确认）
  - [x] `loop run switch-to-space-2 --json` 在未启用 COM 时返回 `success:false, error.code:"failed"` 与说明；启用后正确切换
  - [x] 动作选择器有标注文案
- **落地任务**：M2-6、M4-2、M5-1（标注）。

### U-08 托盘交互（Win 习惯）

- **决策**：托盘图标：**左键单击 = 打开设置窗口**；**双击/右键** 弹菜单，顺序固定：
  `Open Settings` / `Pause`（切换为 `Resume` 且图标菜单项文字变化）/ `Reload Config` / `Open Config Folder` / `Quit Loop`。
  首次 daemon 启动成功后发一次 `NIF_INFO` 气泡（标题 `Loop is running`，正文 `Hold RAlt and drag to choose a window action. Right-click the tray icon for settings.`；`hideMenuBarIcon=true` 时不显示托盘但仍发一次？否，无托盘则跳过）。
- **验收**：
  - [x] 左键托盘图标 → 设置窗口出现并前台
  - [x] 右键菜单 5 项全部有效（Reload 立即重读配置；Open Config Folder 打开 `%APPDATA%\Loop4Win`）
  - [x] 首次运行出现气泡（无托盘配置时不崩）
  - [x] 退出菜单项后托盘图标立即消失（NIM_DELETE）
- **落地任务**：M2-9（tray 基础）、M5-2（完整菜单/左键/气泡）、M5-1（Open Config Folder 用 ShellExecute）。

### U-09 UIPI / 权限失败提示

- **决策**：`SetWindowPos`/`SetForegroundWindow` 等返回 `ERROR_ACCESS_DENIED`（提权窗口）时：写日志（`tracing::warn`，含 hwnd/exe），并且**每个 daemon 进程生命周期最多一次**托盘 `NIF_INFO` 提示：「Loop cannot control windows running as administrator unless Loop is started as administrator.」；不自动提权、不弹模态框。
- **验收**：
  - [x] 以管理员启动记事本；普通权限 daemon 触发动作 → 日志含 access denied 记录，窗口不变，CLI `run` 返回 `error.code:"failed"`（或 daemon 返回失败）
  - [x] 托盘气泡只出现一次（重复操作不再弹）
- **落地任务**：M3-6、M4-9（气泡计数状态）。

### U-10 设置页校验与冲突提示

- **决策**：保存前校验（即时校验，不通过则不写盘并标红）：
  - triggerKey 不得为空且必须含至少一个修饰键或 F13–F24 类安全键？（**允许任意键**，但若 trigger 是普通字母/数字 → 警告「会拦截正常输入」）；
  - windowing 组合冲突（按 03 §4 conflictKey）；
  - Win 系统保留组合警告表：`LWin/RWin + {L,E,D,I,R,S,Tab,V,X,A,Print,方向键}`、`Ctrl+Shift+Esc`、`Ctrl+Alt+Del`（无法拦截，提示）；
  - AltGr 布局下 trigger 含 `RAlt` → 提示（见 U-01）。
- **验收**：
  - [x] 冲突 keybind 在列表中标红并显示 note（与 06 的 `isActive:false`+`note` 语义一致）
  - [x] 尝试保存含 `LWin+L` 的键位 → 出现警告但可保存；保存含空的 trigger → 拒绝并给出原因
  - [x] 单测覆盖保留表匹配
- **落地任务**：M5-10。

### U-11 观感：跟随系统、不要自绘特效

- **决策**：
  - 系统强调色：`DwmGetColorizationColor`（Win10/11 注册表 `HKCU\Software\Microsoft\Windows\DWM\AccentColor` 备用）；overlay 用该色做选中高亮与边框；不做壁纸取色（P2 不做）。
  - 深色/浅色：设置窗口读取 `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme`，egui 设为对应 `Light/Dark`；变化仅在下次启动生效（或 1s 轮询可选）。
  - overlay：**不使用**自绘阴影/模糊；`previewBackgroundEnableBlur` 键保留但忽略并日志一次；圆角用配置 `previewCornerRadius`（默认 10）；预览 `system` 背景=半透明黑（`rgba(0,0,0,0.15)`）；`custom` = 强调色 × `previewBackgroundAccentOpacity`。
  - 动画：不自行补间（P2 除外），跟随系统「显示动画」设置（`SystemParametersInfo(SPI_GETCLIENTAREAANIMATION)` 为 false 时禁用径向菜单淡入/角度动画）。
- **验收**：
  - [x] 托盘/overlay 颜色随系统强调色变化（重启 daemon 后生效）
  - [x] 浅色主题下设置窗口为浅色，深色下为深色
  - [x] `previewBackgroundEnableBlur=true` 不崩且日志记录「ignored」
  - [x] 关闭系统动画时径向菜单立即显示（无淡入）
- **落地任务**：M2-12（overlay 样式读取）、M3-7（bridge）、M5-1（主题）。

### U-12 设置窗口信息架构（8 页签、即时保存）

- **决策**：页签（顺序）：
  1. `Radial Menu`（radialMenuVisibility/CornerRadius/Thickness/actions 列表编辑）
  2. `Preview`（previewVisibility/Padding/CornerRadius/BorderThickness/UseWindowCornerRadius/BackgroundStyle/BackgroundAccentOpacity/StartingPosition）
  3. `Behavior`（animationConfiguration、windowSnapping、restoreWindowFrameOnDrag、enablePadding + Padding 六项、useScreenWithCursor、resizeWindowUnderCursor、focusWindowOnResize、animateStashedWindows、stashedWindowVisiblePadding、shiftFocusWhenStashed、cycleModeRestartEnabled、launchAtLogin）
  4. `Keybinds`（trigger 录制、sideDependentTriggerKey、triggerDelay、doubleClickToTrigger、middleClickTriggersLoop、enableTriggerDelayOnMiddleClick、cycleBackwardsOnShiftPressed、keybinds 列表 + 录制器 + ActionPicker + custom/cycle/stash 编辑）
  5. `Gestures`（enableGestures、gestures 列表；P0/P1 标注「Touchpad gestures: coming in a later milestone」，开关与列表可保存但无运行时效果）
  6. `Advanced`（animateWindowResizes、disableCursorInteraction、ignoreFullscreen、hideOnNoSelectionForKeybinds、hideOnNoSelectionForGestures、lockRadialMenuToCenter、hapticFeedback 空实现标注、enableRadialMenuCustomization、sizeIncrement、screenOrder、triggerKeyTimeout、gestureTitlebarHeight、snapThreshold、paddingMinimumScreenSize、updatesEnabled/automaticallyUpdate/includeDevelopmentVersions 已启用：启动（手动/自启）后延迟 10 秒检查 GitHub Releases，有新版本时弹出本地化 Yes/Cancel 提示；Yes 自动下载/校验/替换并重启，Cancel 跳过且下次触发再询问；检测与下载均并行探测直连/系统代理/环境与本地代理/加速镜像并按实测速度选最快通道，下载校验失败自动回退）
  7. `Excluded Apps`（excludedApps 列表 + 文件选择 `rfd` 选 exe）
  8. `About`（版本、GPL-3.0 来源声明、链接到 README/docs、Reset to defaults、Open Config Folder、config path 显示）
  - 无 `Icon`、`Accent Color` 页签（图标/壁纸取色不移植，见 09 §1）。
  - 所有编辑**即时写盘**（原子替换）并通知 daemon 重载（管道 `loop://internal/reload`；失败则依赖文件监听）；无「Apply」按钮。
  - 窗口标题 `Loop4Win Settings`，窗口类名 `Loop4WinSettingsWindow`（供单实例激活）；记住尺寸/位置（存在 `%APPDATA%\Loop4Win\ui-state.json`；U-20 覆盖旧 `%LOCALAPPDATA%` 路径，旧文件首次运行复制迁移）。
  - 「Reset to defaults」二次确认后删除 `settings.json` 并让 daemon 写默认配置。
- **验收**：
  - [x] 8 个页签齐全且每项编辑立即反映到 `settings.json`
  - [x] 关闭再打开设置窗口保持上次尺寸/位置
  - [x] 无 Icon/Accent Color 页签（与 05 §9 的差异已在 05 §13 标注）
  - [x] Reset to defaults 后回到默认配置且 daemon 生效
  - [x] 浅/深主题跟随系统
- **落地任务**：M5-1、M5-7。

### U-13 首次运行向导（Onboarding）

- **触发**：`%APPDATA%\Loop4Win\settings.json` 不存在（`--first-run` 强制）。无参 `Loop4Win.exe` 在向导未完成时打开向导；完成后才进入设置窗口。
- **步骤**（窗口标题 `Welcome to Loop`，egui，4 步 + 按钮）：
  1. **Welcome**：一句话说明（`Hold the trigger key and move the mouse to arrange windows.`）+ UIPI 说明；按钮 `Get Started` / `Skip`。
  2. **Trigger key**：三选一：`Right Alt (Recommended)` / `F24` / `Record…`（录制器复用 Keycorder）；若 AltGr 布局则把推荐改为 `F24` 并显示原因；显示冲突警告；按钮 `Next`。
  3. **Try it / options**：勾选项（默认值）：`Enable middle-click radial menu`(false)、`Launch Loop at login`(false)、`Use Loop's default keybinds`(true)；按钮 `Next`。
  4. **Done**：写入配置 + 注册 `loop://` + 若勾选自启写 Run 键 + 启动 daemon（若尚未运行）+ 显示「Hold RAlt + drag」提示；按钮 `Finish` → 打开设置窗口或直接留在托盘。
- **验收**：
  - [x] 删除 settings.json 后运行 `Loop4Win.exe` → 出现向导；四步可完成；完成后 settings.json 含所选 triggerKey 与选项
  - [x] 向导中录制触发键立即测试可用（按下时 daemon 快照更新）
  - [x] AltGr 布局分支出现；Skip 后使用默认配置（RAlt）并启动 daemon
  - [x] 完成后托盘气泡（U-08）出现
- **落地任务**：M5-8。

### U-14 Pause / Resume 与退出

- **决策**：托盘 `Pause`：daemon 进入 paused（钩子回调立即放行、不处理、不显示浮层；正在显示的浮层隐藏）；菜单项文字变为 `Resume`；`settings.json` 不记录 paused（重启恢复运行）。`Quit Loop`：`restoreAllStashedWindows` → 注销钩子 → 删除托盘 → 写日志 → 退出 0。
- **验收**：
  - [x] Pause 后按住触发键无任何反应；Resume 后恢复
  - [x] Quit 后所有 stash 窗口回到初始位置，托盘图标消失，进程退出
- **落地任务**：M5-2（菜单）、M4-1（恢复 stash）。

### U-15 自身窗口输入隔离

- **决策**：daemon 收到钩子事件时，若当前前台窗口（或光标下窗口）属于 `Loop4Win.exe` 自身进程（设置窗口/向导），忽略触发逻辑（键放行）。`edge case`：全屏/overlay 属于自身进程但不抢焦点，不影响。
- **验收**：
  - [x] 设置窗口中按 `RAlt+Space` 只输入/操作设置窗口，不触发窗口动作
  - [x] 后台（前台是记事本）时正常触发
- **落地任务**：M3-3。

### U-16 配置版本与降级保护

- **决策**：`settings.json` 顶层 `version: 1`。读到 `version > 1` → 不加载、备份为 `settings.json.unsupported-<ts>`、以默认配置启动并在日志/托盘提示；读到 `version < 1` 或缺失 → 按 v1 解析并补全。写盘始终带 `version: 1`。
- **验收**：
  - [x] 手改 `version: 2` → daemon 以默认配置启动且原文件被备份
  - [x] 删除 version 字段 → 正常加载并补写 `version: 1`
- **落地任务**：M1-5、M4-6。

### U-17 可访问性/高对比度（基础）

- **决策**：设置窗口全部控件支持键盘焦点与 Tab 切换（egui 默认）；高对比度开关（`SystemParametersInfo(SPI_GETHIGHCONTRAST)` 的 `HIGHCONTRASTW_FLAGS` 含 HCF_HIGHCONTRASTON）时：overlay 预览背景 alpha 提高到 0.35、选中槽描边加粗为 3px；不对色盲做完整适配。
- **验收**：
  - [x] 开关高对比度后预览/径向菜单在纯色背景上可辨识
  - [x] 设置窗口可全程键盘操作完成一次「改 trigger + 改一个开关 + 保存」
- **落地任务**：M3-7（overlay）、M5-1。

### U-18 多语言界面（Windows 适配）

- **决策**：macOS 无应用内语言选择器（仅跟随系统 `AppleLanguages`），Windows 在保留「跟随系统（`system`）」默认的同时，于 Settings → About 提供显式语言选择器（`system` + 14 种语言：ar/de/en/es/fr/it/ja/ko/nl-BE/pl/pt-BR/ru/zh-Hans/zh-Hant），改动即时生效并写入 `settings.json` 的 `language` 键；未知/非法值回退 `system`。翻译资源以 macOS `Localizable.xcstrings` 抽取的 14 份 JSON 嵌入（`crates/loop-app/assets/locales/`），另加 `windows.json` 补充 Windows 专属文案（zh-Hans 完整、zh-Hant 常用界面，其余语言回退对应 macOS 表或英文）。界面文字全部经 `i18n::t/tf` 输出，英文输出保持原样；动作/自动化键名、CLI JSON、`Tab::key()` 等稳定标识不翻译。egui 运行时加载 Windows 自带 CJK 字体作为回退（不打包字体文件）。
- **验收**：
  - [x] About 页切换 简体中文/English/System default 即时刷新设置窗口文案并持久化，重启后保持
  - [x] 中文界面无豆腐块（CJK 字体回退生效），英文界面文案与既有测试一致
  - [x] `settings.json` 缺省/非法 `language` 时回退系统语言且不重置其余配置
- **落地任务**：Windows 多语言迭代（`crates/loop-app/src/i18n/**`、`assets/locales/**`、`settings/tabs/about.rs`）。

### U-19 设置页与叠加层视觉升级（Luminare 风格适配）

- **决策**：设置窗口引入主题调色板/卡片/强调色渐变徽章/分组侧栏/强调色开关与滑杆/状态栏；Radial Menu 与 Preview 页顶部用现有软件渲染器提供实时预览；首次向导改为居中卡片+分段进度。径向叠加层新增柔和阴影、环形光泽与高光、全 113 种 WindowDirection 的几何图标、选中扇区光晕、中心圆盘；预览叠加层新增阴影、渐变描边与内高光；`radialMenuThickness`（10–35）与 `radialMenuCornerRadius`（30–50，50=正圆）真正接入渲染（此前只存值）。不移植 macOS 流量灯、录屏点击标记、录屏背景；保留原生 Windows 标题栏/边框与高对比度纯黑白分支。
- **验收**：
  - [x] 径向圆角/厚度滑块实时改变圆环形状与厚度，默认 50/22 与既有像素一致
  - [x] 预览边框为强调色渐变并含高光/阴影，高对比度保持纯黑白
  - [x] 设置页明/暗主题、8 页签、语言切换、实时预览与向导可正常显示
- **落地任务**：`render_radial.rs`/`render_preview.rs`/`overlay.rs`/`overlay_bridge.rs`、`settings/{theme,widgets,live_preview}.rs`、`settings/tabs/**`、`onboarding/ui.rs`。

### U-20 安装与数据目录统一（`%APPDATA%\Loop4Win`）

- **决策**：新安装默认使用单一每用户根目录 `%APPDATA%\Loop4Win`（Roaming），程序与配置位于同一根之下并继承同一 Medium 完整性标签，避免 Low-IL 可执行文件写不了 Medium 配置（os error 5）：
  ```
  %APPDATA%\Loop4Win\
  ├─ app\              Loop4Win.exe、loop.exe、assets\icon.ico、README.txt、LICENSE、install.ps1、uninstall.ps1
  ├─ settings.json     用户配置
  ├─ ui-state.json     设置窗口尺寸/位置/页签
  ├─ stash-state.json  Stash 恢复状态
  ├─ logs\             每日滚动日志 loop*.log（`LOOP_LOG_DIR` 仍可覆盖）
  └─ updates\          自更新暂存 <version>\extract
  ```
  `install.ps1` 默认 `-InstallDir = %APPDATA%\Loop4Win\app`，复制程序后对整个 `%APPDATA%\Loop4Win` 树执行 `icacls /setintegritylevel "(OI)(CI)M" /T`，保证程序、配置、日志、更新均为 Medium 且新文件继承；不会覆盖已有 `settings.json`。升级时停止新/旧默认安装目录的进程，迁移指向旧目录的 `loop://` 注册与登录自启项；旧日志/旧 ui-state 不强制搬移（新版本首次运行把 `%LOCALAPPDATA%\Loop4Win\ui-state.json` 复制到新根，旧 `updates\` 不再使用）。`loop.exe` 按「同目录 → `%APPDATA%\Loop4Win\app` → `%APPDATA%\Loop4Win` → 旧 `%LOCALAPPDATA%\Programs\Loop4Win`」查找 `Loop4Win.exe`。`uninstall.ps1` 删除 `app\`、快捷方式、PATH 项与指向本安装的 `loop://`，保留 `%APPDATA%\Loop4Win` 数据；`-Purge` 额外删除 `%APPDATA%\Loop4Win` 与旧 `%LOCALAPPDATA%\Loop4Win`。旧 `%LOCALAPPDATA%\Programs\Loop4Win` 安装仍可运行，但新安装不再使用该位置或 `%LOCALAPPDATA%\Loop4Win` 作为日志/状态/更新目录。
- **验收**：
  - [x] 全新安装（隔离 APPDATA）文件全部落在 `%APPDATA%\Loop4Win\app`，`settings.json` 等数据在 `%APPDATA%\Loop4Win`，整树 Medium IL
  - [x] 安装后的 `app\Loop4Win.exe` 启动能写入 `settings.json`、`ui-state.json` 与 `logs\loop*.log`，无拒绝访问；已有 `settings.json` 保持不变
  - [x] `uninstall.ps1` 保留配置/状态/日志，`-Purge` 清理整个根；旧 `ui-state.json` 一次性迁移且不覆盖新文件
- **落地任务**：`crates/loop-app/src/paths.rs`、`main.rs`（日志/配置）、`settings/state.rs`、`updater.rs`、`crates/loop-cli/src/main.rs`、`scripts/{install,uninstall,package}.ps1`。该决策覆盖 02 §6/§10、06 §12/§15、07 M6-4 中旧的 `%LOCALAPPDATA%\Programs\Loop4Win`、`%LOCALAPPDATA%\Loop4Win\logs`、`%LOCALAPPDATA%\Loop4Win\ui-state.json`、`%LOCALAPPDATA%\Loop4Win\updates` 路径。

### U-21 安装到 Local\Programs\Loop4Win、无控制台后台运行、单文件安装器

- **决策**（修订 U-20 的程序安装位置；数据根仍为 `%APPDATA%\Loop4Win`）：
  - **程序安装位置**：`%LOCALAPPDATA%\Programs\Loop4Win`（如 `C:\Users\<当前用户>\AppData\Local\Programs\Loop4Win`）。安装器一律读取 `$env:LOCALAPPDATA` / 进程环境，绝不硬编码用户名；`Loop` 文件夹由安装器创建，`Loop4Win.exe`、`loop.exe`、`assets\icon.ico`、`README.txt`、`LICENSE`、`install.ps1`、`uninstall.ps1` 直接放入该文件夹。
  - **数据位置**：保持 `%APPDATA%\Loop4Win`（`settings.json`、`ui-state.json`、`stash-state.json`、`logs\`、`updates\`）。安装时对程序目录与数据根都执行 `icacls /setintegritylevel "(OI)(CI)M" /T /C`，保证两者同为 Medium 完整性并继承，不覆盖已有配置。
  - **单文件安装器**：新增 `loop-setup` crate → `Loop4WinSetup.exe`（GUI 子系统 + CJK 字体回退 + egui 界面），构建时由 `scripts/package.ps1` 把 `Loop4Win.exe`、`loop.exe`、`assets\icon.ico`、`README.txt`、`LICENSE`、`install.ps1`、`uninstall.ps1` 嵌入二进制。安装流程：停止运行中的 `Loop4Win.exe` → 写入 `%LOCALAPPDATA%\Programs\Loop4Win` → 创建数据目录 → 提升完整性 → 开始菜单快捷方式（`--settings`）→ 可选 PATH / `loop://` → 迁移指向旧目录的 `loop://` 与登录自启 → 写 `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Loop4Win`（Installed apps 卸载入口）；可选 "安装后启动 Loop"（`--settings`）。已有设置永不覆盖。
  - **脚本安装器**：`scripts/install.ps1` 默认 `-InstallDir = %LOCALAPPDATA%\Programs\Loop4Win`，`uninstall.ps1` 默认同路径；停止旧默认目录（`%APPDATA%\Loop4Win\app`、`%LOCALAPPDATA%\Programs\Loop4Win`）进程并迁移旧 `loop://`/自启项。
  - **后台运行无控制台**：`Loop4Win.exe` 使用 Windows GUI 子系统（`#![cfg_attr(not(test), windows_subsystem = "windows")]`），直接双击、开始菜单 `--settings`、托盘打开设置、daemon、登录自启均不再出现命令行窗口；致命错误用原生 `MessageBoxW` 提示而不是 stderr。无参数启动：必要时先显示首次向导，随后确保 daemon（托盘 + 触发钩子）在后台运行并静默退出，不打开设置窗口；`--settings`/`--first-run` 打开向导/设置窗口；托盘菜单 Quit 关闭 daemon（后台进程随之退出）。
  - **CLI 定位**：`loop.exe` 查找 `Loop4Win.exe` 顺序：同目录 → `%LOCALAPPDATA%\Programs\Loop4Win\Loop4Win.exe` → `%LOCALAPPDATA%\Programs\Loop4Win\Loop4Win.exe` → `%APPDATA%\Loop4Win\app\Loop4Win.exe` → `%APPDATA%\Loop4Win\Loop4Win.exe`。
- **验收**：
  - [x] `Loop4WinSetup.exe` / `install.ps1` 使用当前用户 `%LOCALAPPDATA%\Programs\Loop4Win`（隔离环境模拟其他用户 APPDATA/LOCALAPPDATA 即落到对应用户名路径），无需管理员权限
  - [x] 安装/卸载脚本与安装器的隔离实测覆盖：程序目录、数据根、Medium 完整性、快捷方式、PATH/协议/自启、旧版迁移、卸载保留数据、`-Purge`
  - [x] `Loop4Win.exe` PE 子系统为 GUI（无控制台），无参数启动静默驻留后台（托盘），`--settings` 只出现设置窗口，托盘 Quit 关闭 daemon
  - [x] 生成 `dist/Loop4Win-<version>.zip` 与 `dist/Loop4WinSetup-<version>.exe`，安装器内嵌负载与 zip 使用的二进制一致
- **落地任务**：`crates/loop-setup/**`、`crates/loop-app/src/main.rs`、`crates/loop-win/src/lib.rs`（错误对话框）、`crates/loop-cli/src/main.rs`、`scripts/{install,uninstall,package}.ps1`。

### U-22 视觉刷新（design/loop-visual-refresh）与可修改强调色

- **决策**：按 `design/loop-visual-refresh` 的扁平设计重构界面、图标与叠加层：
  - **设计 token**：沿用 `design-tokens.json` 调色板（深色 page `#17191D` / sidebar `#111316` / surface `#202228` / elevated `#272A31` / border `#2E323A` / text `#F0F2F6` & `#9AA3B2`；浅色对应 `#F3F4F7` / `#EAECF1` / `#FFFFFF` / `#F7F8FA` / `#E2E5EB` / `#1C1E23` & `#6B7280`；状态色 success `#4AD07B`/`#1E8E3E`、warning `#E8A04D`/`#B45F06`、danger `#F06B5E`/`#C0392B`），8px 间距基准、卡片圆角 12、控件圆角 8、侧栏项圆角 10、正文 14 / 页面标题 30。
  - **设置窗口**：侧栏宽 230px，按 `Radial Menu → Preview → Behavior → Keybinds → Gestures → Advanced → Excluded Apps → About` 纵向排列（无分组小标题），选中项为扁平强调色胶囊；页面头部为扁平强调色圆角方形徽章 + 白色页图标 + 30px 标题；卡片/按钮/输入/滑杆/开关/下拉全部扁平化，去掉渐变、重阴影与发光；底部状态栏使用薄荷绿圆点 + 自动保存文案；保留 Windows 原生标题栏、即时保存、键盘焦点与全部 8 页功能/本地化。
  - **图标**：导航图标按 `icons/settings-navigation.svg` 的 24 单位画布/1.8 线宽/圆端圆角几何用绘制路径实现（选中/强调细节使用当前强调色）；Loop 标志按 `icons/loop-mark.svg`（圆角深色底 `#21172B`、八段圆端轨道环、四窗格 `#F4EFF8`）实现为矢量绘制与 `assets/icon.ico` 多尺寸图标（16/20/24/32/48/64/128/256），用于设置页/关于页/安装器头部、托盘图标与快捷方式图标。
  - **叠加层（扁平）**：径向菜单去掉投影、光泽、渐变、光晕，改为中性扁平环带 + 动作槽分隔线 + 实心强调色选中扇区 + 白色几何动作符号 + 带强调色描边的中心圆盘；预览框为实心强调色描边、扁平填充，去掉阴影/高光/渐变描边；保留透明度语义、圆角/厚度设置、高对比度纯黑白分支与模糊忽略策略；关闭系统动画的立即切换行为不变。
  - **可修改强调色**：`Settings` 新增 `accentColorMode`（`system` 默认 / `custom`）与 `customAccentColor`（`red, orange, yellow, green, cyan, blue, purple`，默认 `purple`；深色 `#B65CEB` / 浅色 `#8B35BD`，其余 6 色为纯色 `#E5484D/#F76B15/#EAB308/#30A46C/#12A594/#3B82F6`）。`system` 以 Windows 个性化颜色为准（`HKCU\Software\Microsoft\Windows\DWM\AccentColor`，回退 `DwmGetColorizationColor`/系统高亮色）；`custom` 使用 7 种纯色。设置窗口在 Radial Menu 顶部提供「Accent color」卡片（模式选择 + 系统色说明/预览 + 自定义 7 色块），修改即时保存并刷新设置主题、实时预览、叠加层、托盘/窗口图标；`Loop4WinSetup.exe` 保持设计默认紫色品牌标志。
- **验收**：
  - [x] 设置窗口按设计稿实现扁平侧栏/页头/卡片/控件与 8 个 SVG 几何导航图标，深浅主题/中英文无截断
  - [x] `assets/icon.ico` 为新 Loop 标志的多尺寸 ICO；托盘/设置窗口/关于页/安装器显示新标志
  - [x] 径向/预览渲染为扁平设计（无阴影/光泽/渐变/光晕），圆角/厚度/高对比度仍正确
  - [x] 设置中选择跟随 Windows 系统颜色或 7 种自定义纯色即时生效；`settings.json` 保存/重载与叠加层/实时预览一致
- **落地任务**：`design/loop-visual-refresh/**`、`crates/loop-core/src/config.rs`、`crates/loop-app/src/settings/**`、`crates/loop-app/src/daemon/overlay_bridge.rs`、`crates/loop-win/src/{render_radial,render_preview,brand,tray}.rs`、`assets/icon.ico`、`crates/loop-setup/src/ui.rs`。

---

## 3. Windows 默认键位预设（替代 03 §9 的 trigger 默认）

- `triggerKey` 默认 **`["RAlt"]`**（覆盖 03 §9.1 裁决 10 的 `F24`；F24 仍作为向导备选）。
- `keybinds` 默认 10 条保持源映射（配合 trigger 使用）：`Space→maximize`、`Return→center`、`↑→top-cycle`、`↓→bottom-cycle`、`→→right-cycle`、`←→left-cycle`、`↑+←→topLeftQuarter`、`↑+→→topRightQuarter`、`↓+→→bottomRightQuarter`、`↓+←→bottomLeftQuarter`。
- 首次向导「Use Loop's default keybinds」= true 时写入上述；false 时写空数组。
- 设置值不因预设而变（预设只是向导里的快捷写入）。

---

## 4. 与既有裁决的冲突处理（生效顺序）

| 原裁决 | 新裁决（本文件优先） |
|---|---|
| 03 §9.1-10 / 02 W-05：`triggerKey=["F24"]` | 默认 **`["RAlt"]`**；F24 为向导备选。03/02 已同步修改 |
| 05 §9：设置窗口 10 页签 | **8 页签**（去 Icon/Accent Color）；05 §13 修订 |
| 05 §1：按 VK 匹配键位 | 以**扫描码 + extended** 为主匹配，VK 兜底/显示；U-03 / 05 §13 |
| 04 §4/§6：`Maximize` 一律 SetWindowPos 到工作区 | padding 全 0 时用 **`SW_MAXIMIZE`**；否则 SetWindowPos（04 §16） |
| 04 §11：fullscreen 只写「去边框覆盖显示器」 | 补全 placement/style/exStyle/topmost 的保存与恢复（U-06 / 04 §16） |
| 02 §7.4：钩子按 VK | 钩子事件携带 scan/extended，匹配用 scan（U-03） |

---

## 5. 新增差异表项（追加到 02 §9，编号 W-23 起）

| ID | 项 | macOS | Windows | 原因 |
|---|---|---|---|---|
| W-23 | 键位匹配主键 | CGKeyCode/VK | 物理扫描码 + extended；VK 兜底 | IME/布局无关（U-03） |
| W-24 | 默认 trigger + 首次向导 | fn；无向导 | `RAlt`；Onboarding 4 步 | Win 习惯（U-01/U-13） |
| W-25 | 设置窗口页签 | 10 页签（Icon/Accent） | 8 页签（图标/强调色不移植） | U-12 |
| W-26 | `previewBackgroundEnableBlur` | 支持毛玻璃 | 忽略（日志一次） | 分层窗口限制（U-11） |
| W-27 | 系统动画关闭 | 无对应 | 径向菜单/预览动作立即 | U-11 |
| W-28 | 鼠标右键拖拽手势 | 无 | P2 可选，默认关 | U-04 |
| W-29 | 系统快捷键冲突提示 | 无 | Windows 保留组合表警告 | U-02/U-10 |
| W-30 | 全屏恢复 | 系统空间自动 | 自存 placement/style/exStyle/topmost 并恢复 | U-06 |
| W-31 | 高对比度 | 无 | 提高预览 alpha / 加粗描边 | U-17 |

---

## 6. UX 项 → 07 任务映射（供并行验收）

| U 项 | 里程碑任务 |
|---|---|
| U-01 | M1-4, M5-8, M5-10 |
| U-02 | M1-6, M5-10 |
| U-03 | M1-15, M2-7, M3-3 |
| U-04 | M3-4, M5-8, M6-6 |
| U-05 | M3-6, M4-3 |
| U-06 | M2-4, M3-6 |
| U-07 | M2-6, M4-2, M5-1 |
| U-08 | M2-9, M5-2 |
| U-09 | M3-6, M4-9 |
| U-10 | M5-10 |
| U-11 | M2-12, M3-7, M5-1 |
| U-12 | M5-1, M5-7 |
| U-13 | M5-8 |
| U-14 | M5-2, M4-1 |
| U-15 | M3-3 |
| U-16 | M1-5, M4-6 |
| U-17 | M3-7, M5-1 |
