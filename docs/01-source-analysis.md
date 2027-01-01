# 01 — Loop 源码深度分析（移植基线）

> 基线：`MrKai77/Loop`，HEAD `8e391f5`。所有「源文件」路径相对仓库根。
> 本文只记录**对移植有约束力**的事实与算法；不做泛泛介绍。

---

## 1. 仓库结构

```
Loop/
├─ Loop/                     主应用（SwiftUI + AppKit）
│  ├─ App/                   LoopApp（MenuBarExtra）、AppDelegate、LaunchAtLogin、LaunchMode、DataPatcher
│  ├─ Core/                  LoopManager、TargetWindow、WindowDragManager
│  │  ├─ Observers/          KeybindTrigger、MiddleClickTrigger、MouseInteractionObserver、Helpers/
│  │  └─ Multitouch/         MultitouchTrigger(+Swipe,+Magnify)、RecognizerRegistry、TargetResolver、SystemGestureFilter、Blocker、Debug/
│  ├─ Window Management/
│  │  ├─ Window/             Window.swift（AX 封装、setFrame、动画）、WindowUtility（窗口列表/拒绝）、WindowUtility+FocusNavigation
│  │  ├─ Window Action/      WindowDirection(+LocalizedString,+Snapping)、WindowAction(+Image)、WindowActionCache、CycleActionCoordinator、CycleProgressStore、IconView、Custom Window Sizes/
│  │  │  └─ Bindings/        Keybind、GestureBinding、RadialMenuBinding、BindingLink（BindingTarget/BindingLinkResolver）、BindingStore、CycleStep
│  │  └─ Window Manipulation/ WindowFrameResolver、ResizeContext、WindowEngine、WindowActionEngine、WindowRecords、PaddingConfiguration、WindowTransformAnimation
│  ├─ Window Action Indicators/  Radial Menu/（Controller/View/ViewModel/DirectionSelector*/RadialLayout）、Preview Window/（Controller/View/ViewModel/PreviewStartingPosition/PreviewBackgroundStyle）、ActivePanel、Service
│  ├─ Stashing/              StashManager、StashedWindowStore、StashedWindowInfo、StashDirection、StashSpaceMatcher
│  ├─ Spaces/                SpaceSwitcher、DockWindowMover、DockSwipePayload、SpaceDestination
│  ├─ Settings Window/       SettingsTab（10 个页签）、各 Configuration 视图、Keycorder、ActionPickerView
│  ├─ Automation/            AutomationQueue/Runner/Request、LoopAutomationCatalog、LoopAutomationIdentity、LoopSocketManager、LegacyRoutes、URLSchemePresenter、CommandLineTool*
│  ├─ CLI/                   LoopCLI、ListCommand、RunCommand、LaunchCommand、LoopSocketClient、CLIOutputFormatter、AutoStartPolicy
│  ├─ Updater/               Updater、UpdateChecker/Downloader/Installer、ChangelogParser、ChecksumVerifier…
│  ├─ Private APIs/          SkyLightToolBelt、CoreDockToolBelt（私有框架；不移植）
│  ├─ Extensions/            Defaults+Extensions（**全部设置项**）、CGGeometry+Extensions、NSScreen+Extensions、CGKeyCode+Extensions…
│  ├─ Icon/、Accent Color/、Permission Guide/、Migration/
├─ Shared/                   Automation/（LoopRoute、LoopTarget、LoopTargetOptions、LoopAutomationModels、LoopSocketIO、LoopSocketPath、formatter、JSON）、PrivilegedHelper/
├─ LoopPrivilegedHelper/     提权助手（安装 CLI 符号链接/更新器用；Windows 不需要）
├─ LoopDockTile/             Dock 磁贴插件（不移植）
├─ LoopTests/                31 个测试文件（行为契约来源，重点见 §9）
├─ Scripts/                  RenderAppIcon.swift
├─ assets/                   图标/截图/演示视频（图形资产可复用，需转换）
├─ Loop.xcodeproj/、.github/、README.md、LICENSE(GPL-3.0)、CONTRIBUTING.md
```

**规模**：264 个 `.swift`，约 37,800 行。移植不追求 1:1 行数，追求行为等价（P0 范围内）。

---

## 2. 核心数据流（一次触发的完整路径）

```
[键盘钩子 KeybindTrigger]  [中键 MiddleClickTrigger]  [手势 MultitouchTrigger]  [鼠标移动 MouseInteractionObserver]
        │                        │                        │                          │
        └───────────── openLoop(startingAction[, target]) ┘                          │
                                   │                                                │
                         LoopManager.openLoop ──确定目标窗口（前台/光标下，拒绝规则）
                                   │ 构造 ResizeContext（window, screen, padding, action, initialMousePosition）
                                   │ isLoopActive=true
                                   ▼
                     changeAction(newAction, ...)
                        ├─ cycle 解析（CycleActionCoordinator）
                        ├─ 若动作是 stash：找到已 stash 窗口 → 切换为目标窗口
                        ├─ 若 willChangeScreen：换 screen，按比例迁移 frame
                        ├─ resizeContext.setAction(...)
                        ├─ indicatorService.openAndUpdate(context) → 径向菜单 + 预览刷新
                        └─ 若 !previewVisibility：立即 WindowActionEngine.apply(context)
                                   │
                     （触发键松开 / 超时 / 左键点击确认）
                                   ▼
                         closeLoop(forceClose=false)
                        └─ 若 previewVisibility==true：WindowActionEngine.apply(context)
                                   │
                           WindowActionEngine.apply
                             ├─ noOp/cycle → 返回
                             ├─ focus → 找方向窗口并 focus
                             ├─ switchDesktop / throwWindow（Space）
                             ├─ stash → StashManager.toggleStashedWindow
                             ├─ quick actions: hide/close/minimize/fullscreen/minimizeOthers
                             └─ 其余 → WindowEngine.performResize(context)
                                          ├─ 记录 initialFrame（首次）
                                          ├─ 若动作需存「最终帧」→ resize 后记录；否则 resize 前记录
                                          ├─ targetFrame = context.getTargetFrame().padded
                                          ├─ setFrame（可能动画、多次收敛、跨屏重试）
                                          ├─ handleSizeConstrainedWindow → anchoredFrame 复位
                                          ├─ 记录/移除记录（undo）
                                          ├─ context.lastAppliedFrame = finalFrame
                                          └─ StashManager.onWindowResized(action, window, screen)
```

关键语义（必须保留）：

- **预览开启时**动作在「关闭 Loop」时才应用；预览关闭时每次 `changeAction` 立即应用。
- 触发后 `LoopManager` 保存 `ResizeContext`（含 `lastAppliedFrame`、缓存的 target frame、`sidesToAdjust`），同一会话里连续 `changeAction` 共享该上下文（`larger` 反复按、cycle 连续按都依赖它）。
- 动作的 `id` 用于「同一动作不重复触发」判定与循环/径向菜单选中：`if newAction != context.action || newAction.allowsRepeatedSelection`。
- `allowsRepeat`: `willManipulateExistingWindowFrame || willFocusWindow`（larger/smaller/scale/grow/shrink/move/focus），另 `allowsRepeatedSelection = allowsRepeat || undo || stash`。

---

## 3. `WindowDirection` 动作全集（`WindowAction.swift` / `WindowDirection.swift`）

源枚举（rawValue 即存储值，`Codable`）：

- 空动作：`noAction`, `noSelection`
- 通用：`maximize`, `almostMaximize`, `fullscreen`, `maximizeHeight`, `maximizeWidth`, `fillAvailableSpace`, `undo`, `initialFrame`, `hide`, `close`, `minimize`, `minimizeOthers`, `macOSCenter`, `center`
- 半屏：`topHalf`, `rightHalf`, `bottomHalf`, `leftHalf`, `horizontalCenterHalf`, `verticalCenterHalf`
- 四分之一：`topLeftQuarter`, `topRightQuarter`, `bottomRightQuarter`, `bottomLeftQuarter`
- 水平三分：`rightThird`, `rightTwoThirds`, `horizontalCenterThird`, `leftThird`, `leftTwoThirds`
- 水平四分：`firstFourth`, `secondFourth`, `thirdFourth`, `fourthFourth`, `leftThreeFourths`, `rightThreeFourths`
- 垂直三分：`topThird`, `topTwoThirds`, `verticalCenterThird`, `bottomThird`, `bottomTwoThirds`
- 屏幕切换：`nextScreen`, `previousScreen`, `leftScreen`, `rightScreen`, `topScreen`, `bottomScreen`
- 空间移动：`nextSpace`, `previousSpace`, `moveToSpace1..16`
- 空间切换：`switchToPreviousSpace`, `switchToNextSpace`, `switchToSpace1..16`
- 尺寸：`larger`, `smaller`, `scaleUp`, `scaleDown`
- Shrink：`shrinkTop/Bottom/Right/Left/Horizontal/Vertical`
- Grow：`growTop/Bottom/Right/Left/Horizontal/Vertical`
- Move：`moveUp/Down/Right/Left`
- Focus：`focusUp/Down/Right/Left`, `focusNextInStack`
- Stash：`stash`, `unstash`
- 自定义：`custom`, `cycle`

判定性质（必须照抄，见 `WindowDirection.swift`）：

| 性质 | 定义 |
|---|---|
| `frameMultiplyValues` | `maximize` (0,0,1,1)、`almostMaximize` (.05,.05,.9,.9)、`fullscreen` (0,0,1,1)、各半点/四分/三分/四分位（见 04 表） |
| `willAdjustSize` | `larger/smaller/scaleUp/scaleDown` |
| `willShrink` / `willGrow` | shrink* / grow* |
| `willMove` | move* |
| `willFocusWindow` | focus*（含 focusNextInStack） |
| `willChangeScreen` | screenSwitching 组 |
| `switchesDesktop` | rawValue 以 `SwitchTo` 开头 |
| `willChangeSpace` | spaceSwitching 组（desktopMoves+desktopSwitches） |
| `needsWindow` | `!(noSelection \|\| willFocusWindow \|\| willChangeScreen \|\| switchesDesktop)` |
| `isCustomizable` | `custom`, `stash` |
| `opposite` | larger↔smaller、scaleUp↔scaleDown、shrinkX↔growX、moveUp↔moveDown、moveLeft↔moveRight、focusUp↔focusDown、focusLeft↔focusRight；其他 nil |
| `hasTargetFrame` | `!(noAction,noSelection,cycle,minimize,minimizeOthers,hide,close \|\| willFocusWindow \|\| willChangeSpace \|\| willChangeScreen)` |
| `hasRadialMenuAngle` | `!(noAction,noSelection,minimize,minimizeOthers,hide,close,initialFrame,undo,cycle \|\| shouldFillRadialMenu \|\| willChangeScreen \|\| willChangeSpace \|\| willAdjustSize \|\| willShrink \|\| willGrow \|\| willMove \|\| willFocusWindow)` |
| `shouldFillRadialMenu` | `(fullscreen,maximize,almostMaximize,maximizeHeight,maximizeWidth,fillAvailableSpace) \|\| willCenter(center,macOSCenter,verticalCenterHalf,horizontalCenterHalf)` |
| `willCenter` | center, macOSCenter, verticalCenterHalf, horizontalCenterHalf |

`WindowAction`（`WindowAction.swift`）字段：`id(UUID)`、`direction`、`name?`、`unit?`、`anchor?`、`sizeMode?`、`width?`、`height?`、`positionMode?`、`xPoint?`、`yPoint?`、`cycle?[CycleStep]`、`linkedStashID?`（由 link 派生，不是存储字段）。语义方法：

- `getName()`：自定义名字（仅 `custom/stash/cycle` 可自定义）→ cycle 步骤名拼接（`"A & N more"`）→ `direction.name`。
- `fillDefaults()`：`custom/stash` 补 `unit=percentage, sizeMode=custom, width=80, height=80, positionMode=generic, anchor=center`（stash 用 `topLeft`）；`cycle` 补空数组。
- `isInnerPaddingApplicable`：`undo/initialFrame` → false；`willManipulateExistingWindowFrame(willAdjustSize\|willShrink\|willGrow\|willMove)` → false；`isCustomizable && sizeMode∈{initialSize,preserveSize}` → false；其余 true。
- `radialMenuAngle(context)`：目标帧归一化到 1×1 后，中心 `(0.5,0.5)` 到目标帧中心的角度，取反并归一化。

自定义动作枚举（`Custom Window Sizes/`）：

- `Unit`：`pixels=0`, `percentage=1`
- `Anchor`：`none=-1, topLeft=0, top=1, topRight=2, right=3, bottomRight=4, bottom=5, bottomLeft=6, left=7, center=8, macOSCenter=9`
- `SizeMode`：`custom=0, preserveSize=1, initialSize=2`
- `PositionMode`：`generic=0, coordinates=1`

---

## 4. 帧解析与执行（详见 04 的完整规范）

源：`WindowFrameResolver.swift`、`ResizeContext.swift`、`PaddingConfiguration.swift`、`WindowEngine.swift`。

- `ResizeContext` 缓存 `ComputedFrame { raw, normalized, padded }`；`recomputeTargetFrame` 递归保护：先把 `needsRecompute=false` 再计算（防止 undo→递归 getTargetFrame 无限递归）；无目标帧动作不覆盖缓存。
- `padding.applyToBounds`：从屏幕可用区减去 `left/right/bottom/(top+externalBar)`；`paddedBounds` 是所有公式的基准。
- 内边距 `applyInnerPadding`：先 `intersection(paddedBounds)`；`macOSCenter` 且 frame 高度 ≥ 可用高时贴顶；`center/macOSCenter` 不加内边距；不贴边的边各 inset `window/2`。
- `WindowEngine`：直接 `setFrame`，不等结果；再读 frame，若与目标不一致重设一次；跨屏再多等 25ms 再重试；尺寸受约束（app 最小/最大/比例）时用 `anchoredFrame` 把结果按「贴到哪些边」重新定位，并再写一次位置。
- `shouldSizeFirst`：跨屏 true；尺寸近似相等 false；当前帧越界 true；否则比较「先改尺寸再移动」与「先移动再改尺寸」各自溢出屏幕的像素和，取小者。
- 记录（`WindowRecords`）：`Record{initialFrame, actions}`，`actions[0]` 是最近动作；`getLastAction = actions[1]`（供 undo）；`getCurrentAction = actions[0]`；`undo` 本身不记录，执行后 `removeFirst`（不会删到只剩 0，`count>1` 才删）。需要存「最终帧」的动作（`willChangeScreen || willManipulateExistingWindowFrame`）在 resize 后把最终帧转成 `autogenerated_record_<name>` 的 custom 百分比动作记录。
- `WindowEngine.handleSizeConstrainedWindow` 与 `anchoredFrame` 公式见 04。

---

## 5. 循环（Cycle）语义（`CycleActionCoordinator.swift` + `CycleProgressStore.swift`）

- `cycle` 动作含 `cycle: [CycleStep]`；`cycleActions` = 各步骤解析后的 `WindowAction`。
- `proposeAction(for windowID, in cycleAction, currentAction, currentParentAction, recordedAction, restartAtBeginningWhenInterrupted, mode)`：
  - `isInsideCycle` = 当前动作属于该 cycle（`parentAction.id == cycleAction.id && cycleActions 含当前 id`）或「长键位重复」场景。
  - `origin`：inside → session 进度（fallback 当前动作）；外部 resumeCurrent → session；否则 `recordedAction`（若 restartAtBeginning 则 nil=从头）。
  - `direction`：`advance(forward|backward)` 照给；`selectCurrent` 外部进入按 forward；`resumeCurrent` 不动。
  - 返回 `Proposal{action, selection}`；commit 才写入进度（`CycleProgressStore::commit` 以 (windowID, parentCycleActionID) 为 key、记录 `childActionID`, `lastKnownIndex`）。
- 反向：仅当 `cycleBackwardsOnShiftPressed && Shift 不在该动作键位 && Shift 不在 triggerKey`，且当前按着 Shift。
- `changeAction` 末尾：若新动作与当前相同且不允许重复选择，则只更新 parent 不重放。

---

## 6. 记录/撤销与 Stash

- `WindowRecords` key = `CGWindowID`；窗口销毁即清理（Win：`EVENT_OBJECT_DESTROY`）。
- Stash（`StashManager.swift`，~773 行）：`StashManager` 用 `StashedWindowsStore` 持久化 `[windowID: WindowAction]`（配置键 `stashManagerStashed`），每项 `StashedWindowInfo{window, screen, action, restoreFrame, revealedFrame, stashedFrame, ...}`。
  - stash 边缘由 `action.stashEdge`（据 anchor：topLeft→left？/ anchor 枚举语义见 `StashDirection.swift`）确定 left/right/bottom。
  - `getStashedFrame`（`WindowFrameResolver`）：left/right 边缘用 `peekSize = min(max(1, stashedWindowVisiblePadding), frame.width*0.2)`，x = `bounds.minX - frame.width + peek`（左）或 `bounds.maxX - peek`（右）；bottom：`bounds.maxY - peek`。`revealedFrame` = 目标动作帧（已带 padding）。
  - `toggleStashedWindow`：已 revealed → hideWindow；否则 revealWindow。
  - 同一桌面只保留一个 revealed；鼠标移动监听（`PassiveEventMonitor`）与前台应用变化触发 hide/reveal；`revealThrottleInterval` 节流；`shouldThrottle`。
  - `shiftFocusWhenStashed`：隐藏时把焦点交给同屏最顶层其他窗口。
  - 窗口被其他动作调整时 `onWindowResized` 更新或解除管理（非 stash 类动作 → `unmanage`）。
  - `restoreAllStashedWindows`（退出时）：全部恢复初始帧并清管理。

---

## 7. 输入系统

### 7.1 键（`KeybindTrigger.swift`、`Helpers/KeybindResolver.swift`、`FnKeyState`、`TriggerDelayTimer`、`TriggerKeyTimeoutTimer`、`DoubleClickTimer`）

- `triggerKey: Set<CGKeyCode>`（默认 `[fn]`）；`sideDependentTriggerKey`（默认 true，区分左右修饰键）。
- `Keybind{id, configID?, keys: Set<CGKeyCode>, bypassTriggerKey: Bool, target}`；`effectiveKeys = bypass ? keys : triggerKey ∪ keys`；`isAssigned = 含非修饰键`。
- 冲突判定 `conflictingIDs`：按 `conflictKey` 归组（同键组 >1 → 全冲突、不触发）。
- 触发判定（`KeybindResolver.resolve`）：按下/抬起事件维护 pressedKeys；匹配：
  - 已分配的 keybind 中找 `effectiveKeys ⊆ 当前按下键集`，且（不要求严格相等？源用最具体匹配优先，即键最多的匹配）。
  - trigger 未按住但某 keybind `bypassTriggerKey` 且匹配 → 触发。
  - Loop 打开时：匹配到同一/其他 keybind → `openLoop` 复用 `changeAction`；没有匹配且动作已应用 → 关闭（`close(force)` 由 key-up 触发）。
  - `triggerDelay`（秒，默认 0）延迟打开；`doubleClickToTrigger` 需连按两次；`middleClickTriggersLoop` 中键触发；`enableTriggerDelayOnMiddleClick`。
  - `triggerKeyTimeout`（隐藏设置，默认 0=禁用）：Loop 打开后无操作超时自动关闭。
  - `hideOnNoSelectionForKeybinds`（默认 false）。
  - 特殊键透传逻辑（emoji 键等 macOS 特有）→ 不移植。

### 7.2 鼠标径向（`MouseInteractionObserver.swift`）

常量：`directionalActionDistance = 50`、`noActionDistance = 10`。

- 打开 Loop 后启动监听（`disableCursorInteraction` 为 true 则跳过）。
- 每次鼠标移动：`angleToMouse = initialMouse.angle(to: currentMouse) + 90°`（屏幕 y 向下时 source 用 `+ π/2`），`distanceToMouse`。
- 距离 < `noActionDistance` → 选中区域为 nil（noSelection）。
- 否则按径向菜单槽位角度分扇区：`actions = radialMenuActions.dropLast()`（最后一项是中心槽）；`span = 360/n`；`index = floor((angle.normalized().degrees + span/2) / span) % n`。
- 距离 ≥ `directionalActionDistance` 时允许方向动作；靠近屏幕边缘时按绝对鼠标位置（`shouldAccountForAbsoluteMousePosition`）。
- 鼠标移动触发 `changeAction(newAction, canAdvanceCycle:false)`。
- 左键点击（`leftClickMonitor`）：若有 selectedAction 且 `id` 未变 → `advanceSelectedAction`（推进 cycle）；无 selectedAction 且存在 parent cycle → 切回 parent 并推进。点击后关闭 Loop（除非仍在循环）。
- 径向菜单角度选择范围以「当前屏幕」bounds 为准（`screenBounds` = 初始鼠标所在屏幕）。

### 7.3 中键（`MiddleClickTrigger.swift`）

`middleClickTriggersLoop` 开启后，中键点击 = 以 `.noSelection` 打开 Loop（可走 delay）。

### 7.4 手势（`Core/Multitouch/*`，P2）

`MultitouchTrigger` 监听触控板原始触摸（macOS MultitouchSupport）；`GestureBinding{fingerCount, kind∈{radialMenu, swipeUp/Down/Left/Right, magnifyOut/magnifyIn}, action, activationZone∈{titlebar, anywhere}}`；启用条件 `enableGestures`（默认 false），默认只有 2 指 radialMenu 手势（需 titlebar 区域，`gestureTitlebarHeight = 50`）。冲突：同 fingerCount 且同 kind；方向 swipe/magnify 覆盖同指数的 radialMenu 对应方向。Windows 上 P2 用 Precision Touchpad Raw Input 实现同语义，本文档 05 给设计约束，不要求 P0 实现。

### 7.5 拖拽吸附（`WindowDragManager.swift`，P1）

- `windowSnapping`（默认 false）：左键拖动窗口（需能判定「正在拖动某窗口」；mac 靠 AX；Win 用 `WM_ENTERSIZEMOVE` 窗口消息或鼠标拖动探测）移动中，鼠标离开 `ignoredFrame`（屏幕工作区向内缩 `snapThreshold=2`，顶边 inset `max(标题栏高/2, snapThreshold)`）则按 `WindowDirection.getSnapDirection` 计算吸附动作，打开预览；松开时应用动作。
- 边缘分区（`WindowDirection+Snapping.swift`）：沿边方向按鼠标坐标划分 8 区；阈值用 95 分数：`<1/95` 近角、`<6/95` 半区、`<1/3` 三分区、`<2/3` 中心（edgeHalf 或 centerThird 由 currentDirection 决定循环/切换）、`<89/95` 远三分、`<94/95` 远半、其余远角；`simpleMode`（短轴）只保留角+边缘半屏。近方屏（0.75≤w/h≤4/3）两轴都用三分；否则仅长轴。
- `restoreWindowFrameOnDrag`（默认 false）：拖动已最大化窗口时恢复其尺寸并保持鼠标在标题栏比例位置。

---

## 8. 指示器（径向菜单 / 预览）与设置窗口

### 8.1 径向菜单（`RadialMenuController.swift` / `RadialMenuViewModel` / `RadialMenuView` / `RadialLayout` / `DirectionSelector*`）

- 无边框非激活面板（`ActivePanel`，`level = .screenSaver`，`ignoresMouseEvents=true`，`canJoinAllSpaces`，无阴影，透明背景）。
- 窗口尺寸 = `100 + 80 = 180`（常量），中心在初始鼠标位置（`lockRadialMenuToCenter` 则为屏幕中心）。
- 槽位角度：第 `i` 个方向槽（`i < slots.count-1`，最后一项中心槽）= `i * (360/(slots.count-1)) - 90` 度（从正上方顺时针）。
- 绘制参数：`radialMenuVisibility`（默认 true）、`radialMenuCornerRadius=50`、`radialMenuThickness=22`；颜色由强调色主题决定。
- 显示内容：方向选择环（8 槽时 SquareSegment，否则 CircleSegment）、选中动作图标与名称（`currentAction.image`）、无窗口且 `needsWindow` 时 warning 图标、`shouldFillRadialMenu` 时整个菜单填充。
- 动画：由 `animationConfiguration` 决定（appear 时长 0.1 / close 0.15 硬编码；角度/尺寸曲线见 `AnimationConfiguration.swift`）。
- 配置：`radialMenuActions` 默认 9 槽（8 方向 + 中心）：
  1. `top-cycle`（cycle: topHalf→topThird→topTwoThirds）
  2. `top-right-quarter`
  3. `right-cycle`（rightHalf→rightThird→rightTwoThirds）
  4. `bottom-right-quarter`
  5. `bottom-cycle`（bottomHalf→bottomThird→bottomTwoThirds）
  6. `bottom-left-quarter`
  7. `left-cycle`（leftHalf→leftThird→leftTwoThirds）
  8. `top-left-quarter`
  9. `maximize-macos-center`（cycle: maximize→macOSCenter）— 中心槽
  `enableRadialMenuCustomization` 默认 false → 用默认槽位，忽略用户配置数组。

### 8.2 预览（`PreviewController` / `PreviewViewModel` / `PreviewView`）

- 属性：`previewVisibility=true`、`previewPadding=10`、`previewCornerRadius=10`、`previewBorderThickness=4`、`previewUseWindowCornerRadius=true`、`previewBackgroundStyle∈{system, custom}`（默认 system=半透明黑）、`previewBackgroundEnableBlur=false`、`previewBackgroundAccentOpacity=0.1`、`previewStartingPosition∈{screenCenter, radialMenu, actionCenter}`（默认 actionCenter）。
- 帧来源：`context.getTargetFrame().padded`；无目标帧/预览不可用 → 隐藏（不可残留上一动作）。
- 起始帧（首次显示）：screenCenter → 屏幕中心、尺寸 0；radialMenu → 初始鼠标点、尺寸 0；actionCenter → 目标帧中心、尺寸 = 目标 80%。
- 显示条件：`hasTargetFrame`；设置页预览时 `willManipulateExistingWindowFrame` 不显示。
- 预览框绘制：圆角矩形（radius=previewCornerRadius，或窗口自身圆角），描边宽度 previewBorderThickness，背景=半透明黑（system）或强调色（custom，opacity 配置）；默认透明处不填。

### 8.3 设置窗口（`Settings Window/`）

页签（`SettingsTab.swift`）：`icon, accentColor, radialMenu, preview, behavior, keybinds, gestures, advanced, excludedApps, about`（顺序即侧栏顺序）。
关键编辑器：`ActionPickerView`（动作选择，分节：general/halves/quarters/thirds/fourths/screens/desktop/size/move/focus/more/custom…见 `PickerSection`）、`Keycorder`（按键录入）、`TriggerKeycorder`、`CustomActionConfigurationView`（名称/单位/宽高/锚点/坐标/sizeMode）、`StashActionConfigurationView`、`CycleActionConfigurationView`、`RadialMenuConfigurationView`（拖拽排序槽位）。

---

## 9. 测试文件中的行为契约（改移植时作对照）

`LoopTests/` 31 个文件，最相关的：
- `KeybindResolverTests.swift`、`KeybindConflictTests.swift`、`OverlappingKeybindCycleTests.swift`、`KeybindsFileTests.swift`、`BindingLinkTests.swift`、`CycleActionCoordinatorTests.swift`、`CycleProgressStoreTests.swift`、`WindowEngineSizeFirstTests.swift`、`MultitouchGestureActivationTests.swift`、`RadialMenuGestureOverrideTests.swift`、`LoopAutomationTests.swift`、`AutomationExecutionTests.swift`、`ScreenOrderTests.swift`、`SpaceSwitchingTests.swift`、`StashSpaceTests.swift`、`ActionPickerSearchTests.swift`、`NativeShortcutTests.swift`、`AutomaticUpdateTests.swift`、`UpdateChannelTests.swift`、`UpdateSwapTests.swift`、`FnKeyStateTests.swift`、`AppLocationTests.swift`、`AutoStartTests.swift`、`CommandLineToolLinkTests.swift`、`LaunchModeTests.swift`、`PermissionGuideTests.swift`、`SystemGestureFilterTests.swift`、`IconImageTests.swift`、`BundleUtilitiesTests.swift`、`CycleActionCoordinatorTests.swift`。

移植时**至少**为这些契约各写等价 Rust 单测：KeybindResolver、Keybind 冲突、Cycle 协调/进度、WindowEngine size-first、屏幕排序、Binding 链接、自动化路由/JSON、径向菜单手势覆盖（P2）。

---

## 10. 设置项全表（`Loop/Extensions/Defaults+Extensions.swift`）

> Windows 配置 JSON 使用**同名 camelCase 键**（见 03）。表内列出源默认值。

| 键 | 类型 | 默认 |
|---|---|---|
| `currentIcon` | String | `"AppIcon-Classic"` |
| `timesLooped` | Int | 0 |
| `showDockIcon` | Bool | false |
| `notificationWhenIconUnlocked` | Bool | true |
| `accentColorMode` | enum(system/custom/wallpaper?) | `.system` |
| `customAccentColor` | Color | `.teal` |
| `useGradient` | Bool | false |
| `gradientColor` | Color | `.blue` |
| `radialMenuVisibility` | Bool | true |
| `radialMenuCornerRadius` | Double | 50 |
| `radialMenuThickness` | Double | 22 |
| `radialMenuActions` | `[RadialMenuBinding]` | 见 §8.1 |
| `previewVisibility` | Bool | true |
| `previewPadding` | Double | 10 |
| `previewCornerRadius` | Double | 10 |
| `previewBorderThickness` | Double | 4 |
| `previewUseWindowCornerRadius` | Bool | true |
| `previewBackgroundStyle` | enum(system/custom) | `.system` |
| `previewBackgroundEnableBlur` | Bool | false |
| `previewBackgroundAccentOpacity` | Double | 0.1 |
| `launchAtLogin` | Bool | false |
| `animationConfiguration` | Int(0..4: fluid/relaxed/snappy/brisk/instant) | `.snappy(2)` |
| `windowSnapping` | Bool | false |
| `suppressMissionControlOnTopDrag` | Bool | true（不移植） |
| `restoreWindowFrameOnDrag` | Bool | false |
| `enablePadding` | Bool | false |
| `padding` | PaddingConfiguration | 全 0 |
| `useScreenWithCursor` | Bool | true |
| `resizeWindowUnderCursor` | Bool | false |
| `focusWindowOnResize` | Bool | true |
| `respectStageManager` | Bool | true（不移植） |
| `stageStripSize` | Double | 150（不移植） |
| `animateStashedWindows` | Bool | true |
| `stashedWindowVisiblePadding` | Double | 20 |
| `shiftFocusWhenStashed` | Bool | true |
| `cycleModeRestartEnabled` | Bool | false |
| `triggerKey` | `[CGKeyCode]` | `[fn]` → Win 默认 `["F24"]`？见 03 的说明（推荐默认 `["RAlt"]` 或 `["F24"]`，本文档取 `["F24"]`，可改） |
| `sideDependentTriggerKey` | Bool | true |
| `triggerDelay` | Double | 0 |
| `doubleClickToTrigger` | Bool | false |
| `middleClickTriggersLoop` | Bool | false |
| `enableTriggerDelayOnMiddleClick` | Bool | false |
| `cycleBackwardsOnShiftPressed` | Bool | true |
| `keybinds` | `[Keybind]` | 见 §10.1 |
| `enableGestures` | Bool | false |
| `gestures` | `[GestureBinding]` | `[{fingerCount:2, kind:radialMenu, action:radialMenuActions, zone:titlebar}]` |
| `useSystemWindowManagerWhenAvailable` | Bool | false（不移植） |
| `animateWindowResizes` | Bool | false（P2） |
| `disableCursorInteraction` | Bool | false |
| `ignoreFullscreen` | Bool | false |
| `hideOnNoSelectionForKeybinds` | Bool | false |
| `hapticFeedback` | Bool | true（空实现） |
| `enableRadialMenuCustomization` | Bool | false |
| `sizeIncrement` | Double | 20 |
| `screenOrder` | enum(zShaped/clockwise) | `.zShaped` |
| `excludedApps` | `[URL]` | `[]` |
| `includeDevelopmentVersions` | Bool | 依构建 |
| `automaticallyUpdate` | Bool | false |
| **隐藏** `hideOnNoSelectionForGestures` | Bool | true |
| `lockRadialMenuToCenter` | Bool | false |
| `startHidden` | Bool | false |
| `hideMenuBarIcon` | Bool | false |
| `moveCursorWithWindow` | Bool | false |
| `paddingMinimumScreenSize` | Double(对角英寸) | 0 |
| `ignoreNotch` | Bool | false（不适用，忽略） |
| `snapThreshold` | Double | 2 |
| `ignoreLowPowerMode` | Bool | false |
| `previewStartingPosition` | enum | `.actionCenter` |
| `updatesEnabled` | Bool | true |
| `triggerKeyTimeout` | Double(秒) | 0 |
| `gestureTitlebarHeight` | Double | 50 |
| `enableiCloudSync` | Bool | true（不移植，删除） |
| `stashManagerStashed` | `[CGWindowID: WindowAction]` | `{}`（运行时状态） |
| `patchesApplied`、`lastMigratorURL` 等 | — | 不移植（旧版迁移机制） |

`PaddingConfiguration`：`window, externalBar, top, bottom, right, left: Double, configureScreenPadding: Bool`。`totalTopPadding = top + externalBar`。

### 10.1 默认键位（`Keybind.swift`，trigger 触发键之外的部分）

| configID | keys（macOS） | 动作 |
|---|---|---|
| `maximize` | Space | maximize |
| `center` | Return | center |
| `top-cycle` | ↑ | cycle[topHalf, topThird, topTwoThirds] |
| `bottom-cycle` | ↓ | cycle[bottomHalf, bottomThird, bottomTwoThirds] |
| `right-cycle` | → | cycle[rightHalf, rightThird, rightTwoThirds] |
| `left-cycle` | ← | cycle[leftHalf, leftThird, leftTwoThirds] |
| `top-left-quarter` | ↑+← | topLeftQuarter |
| `top-right-quarter` | ↑+→ | topRightQuarter |
| `bottom-right-quarter` | ↓+→ | bottomRightQuarter |
| `bottom-left-quarter` | ↓+← | bottomLeftQuarter |

### 10.2 屏幕排序（`Utilities/ScreenOrder.swift` + `ScreenUtility.swift`）

- `screenOrder`：`zShaped`（按行：y 接近（阈值内）视为同一行，行内 x 升序，行间 y 升序）或 `clockwise`（外圈顺时针）。
- `ScreenUtility.screenContaining(window)`：与窗口 frame 交集面积最大的屏幕。
- `targetScreen(for direction, from screen)`：`next/previous` 沿排序循环；`left/right/top/bottom` 用 `directionalScreen`（沿对应方向找最近屏幕）。
- 切换屏幕时若当前动作是 noOp 或 `willManipulateExistingWindowFrame` → 按原比例迁移帧（`actionAfterScreenSwitch`），否则保持当前动作。

---

## 11. 自动化（CLI / URL / socket）

源：`Shared/Automation/*`、`Loop/Automation/*`、`Loop/CLI/*`。

- 路由：`LoopRoute` = `list <subject>` 或 `run <target>`；`subject ∈ {windows, screens, actions, keybinds, gestures, radial-menu}`。
- `LoopTarget`：内置动作 kebab key（`left-half`，大小写/连字符不敏感匹配），或 `keybind:<id>` / `gesture:<id>` / `radial-menu:<id>`。
- `LoopTargetOptions`（query）：`windowID`(u32)、`bundleID`(string)、`screenID`(u32)；windowID 与 bundleID 互斥；未知参数报 `invalidRequest`；bundleID 空报错。
- 响应信封：`{version:1, success, result|null, error|null}`；`result.kind ∈ {windowList, screenList, actionList, bindingList, run}`（payload 字段与 `kind` 平铺）；字段永远存在，缺失为 `null`；错误码 `{invalidRequest, notFound, noWindow, excludedApp, fullscreenWindow, unavailable, timeout, failed}`，退出码：invalidRequest=64(EX_USAGE), unavailable=69, timeout=75, 其他=1。
- 数据结构见 `LoopAutomationModels.swift`：`LoopRect{x,y,width,height}`、`LoopWindowSummary{id,bundleID,appName,title,frame}`、`LoopScreenSummary{id,name,frame,isMain}`、`LoopActionSummary{key,name,category}`、`LoopBoundAction{key,name}`、`LoopBindingSummary{kind,id,target,action,linkedTarget,trigger,isActive,note}`、`LoopWindowListResult{windows}`、`LoopScreenListResult{screens}`、`LoopActionListResult{actions}`、`LoopBindingListResult{bindingKind,bindings}`、`LoopRunResult{target,action,window}`。
- kebab 规则（`kebabCase`）：ASCII 字母数字，遇非字母数字分词；大写字母后紧跟小写字母时断词；数字↔字母切换处断词；小写化，`-` 连接。`HTTPServer`→`http-server`，`macOSCenter`→`macos-center`。动作 key 特殊：`noAction`→`none`。
- socket/管道载荷：请求是 `loop://…` URL 文本（不是 JSON）；`LoopSocketIO` 单请求单响应：客户端写请求后 `shutdown(SHUT_WR)`，服务端读到 EOF → 写响应 → 关闭；双向超时。路径：macOS 在每用户临时目录（`LoopSocketPath.swift`）；Windows 用命名管道 `\\.\pipe\loop4win`（同协议，见 06 §15.1）。
- 请求解析产物 `AutomationRequest` = `route` + `options`，不是从 JSON 反序列化；`noLaunch` 只是 CLI 本地选项，不进入请求（见 06 §1）。
- CLI：`loop list <subject> [--json] [--no-launch]`、`loop run <target> [--window-id N|--bundle-id ID] [--screen-id N] [--json] [--no-launch]`（`--app` 仅作隐藏别名）、`loop launch`（无选项）；表格输出、管道 tab 分隔、`--json` 原样 JSON；连不上 daemon 时按 `AutoStartPolicy` 自动启动（`--no-launch` 则直接失败 69）。
- `loop://` URL：`loop://list/windows`、`loop://run/keybind:portrait?windowID=…`；legacy：`loop://right-half`、按 keybind 名称。
- `loop` 动作清单：内置可运行动作 = 非 noOp、非 customizable、非 cycle 的全部 `WindowDirection`；动作 key = `automationKey`；分类标题来自 `PickerSection.windowDirections(allDesktops: true)`。

---

## 12. 其他模块（移植决策）

- **权限引导**（`Permission Guide/`，`.swift` 11 个）：macOS Accessibility 引导 GUI → 删除。Windows 无需授权 UI。
- **Updater**：`UpdateChecker/Downloader/Installer` + `LoopPrivilegedHelper`（30K 行级提权安装）→ 改为非提权自更新（GitHub Releases 检查 → `sha256:` 校验 → 解压至 `%APPDATA%\Loop4Win\updates\<version>\extract` → 重命名旧 exe 为 `*.old` 并移入新文件 → `--wait-pid` 重启）。0.2.0 起 `updatesEnabled/automaticallyUpdate/includeDevelopmentVersions` 均已启用：手动启动、`--settings` 启动或登录自启后延迟 10 秒检查；有新版时本地化 Yes/Cancel 提示，Yes 自动更新并重启，Cancel 跳过且下次触发再询问；崩溃中断由启动清理恢复 `.new`/`.old`。0.3.0 起检测与下载均先并行探测直连/系统代理/环境与本地代理/GitHub 加速镜像并按实测速度选最快通道，下载始终校验 `sha256:` 且失败自动回退。
- **提权助手 / CLI 符号链接**：删除；Windows CLI 直接同目录 `loop.exe` 或 `%LOCALAPPDATA%\Loop4Win\bin` 加入 PATH（安装器负责）。
- **Migration/DataPatcher**：旧版本配置迁移 → 不移植（v1 新装）。
- **Accent Color / WallpaperProcessor / Icon**：壁纸取色、图标解锁系统 → P2。P0 强调色取 `DwmGetColorizationColor`（注册表 `HKCU\Software\Microsoft\Windows\DWM\AccentColor` 备用）。
- **App/LaunchMode/LaunchAtLogin**：Windows 用注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 写 `"Loop" = "<path>\Loop4Win.exe" --daemon --start-hidden`（`launchAtLogin`）。
- **DataPatcher / notify**：无。

---

## 13. 移植时必须注意的源实现细节（“坑”清单）

1. **坐标系**：源是顶层左原点、y 向下（CG）；Windows 屏幕坐标同样是左原点、y 向下（物理像素）。可直接套公式；但所有屏幕/窗口矩形必须用同一来源（DWM extended bounds vs monitor rcMonitor/rcWork）。
2. **`WindowFrameResolver` 的 undo 递归**：`undo` 动作通过 `derivedContext(action: lastAction)` 再算一遍上一动作的帧；不要在 Rust 里把 `cachedTargetFrame` 存进一个不可重入的全局；`ResizeContext` 需支持 `refCell`-like 缓存 + 重入保护。
3. **grow/shrink/move 的基准帧**：用 `lastAppliedFrame ?? cachedTargetFrame.raw`，不是窗口当前真实帧（避免尺寸受限窗口的抖动）。
4. **`sizeIncrement` 步长方向**：`larger/scaleUp/grow*` 时 `step = -sizeIncrement`，其他为 `+sizeIncrement`。`inset(by: step)` 的语义见 04。
5. **最小尺寸**：`previewPadding + 100`（宽高各）。`scaleUp/Down` 等比缩放失败（宽/高为 0 或缩放因子非正）时退回逐边 inset。
6. **`calculateSizeAdjustment` 的 `approximatelyEqual(tolerance: 2)`**：结果与基准帧尺寸差 ≤2 时返回基准帧。
7. **`getMaximizeHeightFrame`**：`x = window.frame.minX - padding.window/2`，`width = frame.width + padding.window`（注意它基于未加 padded 的 raw frame 与 raw padding）。
8. **`fillAvailableSpace`**：以窗口当前所在屏的 `cgSafeScreenFrame` 为界，取与当前窗口不相交的其它窗口帧 → 6×6 边界组合 → 过滤不重叠 → 面积最大。
9. **`macOSCenter` 的 Y 偏移**：`(0.5 * windowHeightPercent - 0.5) * (screenHeight/2)`，其中 `windowHeightPercent = windowHeight / screenHeight`。
10. **`center`**：只移动不缩放（窗口尺寸保持）。
11. **动作后窗口最大化的还原**：源通过 AX 设 frame；Windows 必须先 `ShowWindow(SW_RESTORE)`，否则 `SetWindowPos` 对最大化窗口无效。
12. **内边距应用顺序**：先 `paddedBounds = padding.applyToBounds(screen)`，所有公式用 paddedBounds；最后 `applyToWindow` 做 `intersection(paddedBounds)` + 内边距修正；结果为最终 `targetFrame.padded`。
13. **窗口排除**：`isOwnWindow` 必须排除自身进程所有窗口（含浮层、设置窗口、托盘隐藏窗口）。
14. **屏幕坐标返回给自动化**：源 `LoopScreenSummary.frame` 是屏幕完整 frame（`NSScreen.frame`），`id` 是 display id（u32）；Windows `id` 用 `HMONITOR` 值转 u32；`isMain` 用主显示器判定（`MONITORINFO.dwFlags & MONITORINFOF_PRIMARY`）。
15. **Action 键的匹配**：`left-half`、`lefthalf`、`LeftHalf` 都应接受（忽略大小写与 `-`）。`no-action`→`none`？源 `automationKey` 对 `noAction` 返回 `"none"`；`WindowDirection.matching` 里 `compact=="noaction"` 返回 `.noAction`。
16. **灰区**：`hide` 必须映射为最小化（Windows 没有应用级隐藏），在平台差异表登记。
17. **UIPI**：普通权限 daemon 无法 `SetWindowPos` 提权窗口，也收不到其输入；`loop.exe` 若自身提权则可操作提权窗口；文档必须在 README 注明。
18. **`.github` 无关**：CI workflow 是 macOS 专用，不复制。
