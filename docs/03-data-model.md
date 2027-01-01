# 03 — 数据模型与配置（正式版 · 经主代理审阅）

> 来源：源码分析员 A 的草稿 `docs/drafts/03-data-model.md`（975 行：113 个 WindowDirection 变体全表、WindowAction、自定义枚举、绑定与链接、Windows 键码建议、默认配置、屏幕排序、待确认项）。主代理审阅后固化。
> **重要**：文末 **§9 主代理裁决** 覆盖草稿 §2.5 的 JSON 示例（不再照搬 Swift 合成 Codable）、草稿 §5 的 trigger 建议、草稿 §8 的 14 条待确认项。实现以裁决为准；裁决未覆盖处照正文。

# 03 - 数据模型与配置规格草稿（源码分析员 A）

> 来源仓库：`MrKai77/Loop`（只读）。下文路径均为该仓库根相对路径，`路径:行号` 指向源码。
> 约定：**事实**一律带源文件行号；标 **【移植建议】** 的章节是给 Rust 侧的建议，不逐字对应源码；未知/歧义统一收进第 8 节，不臆造。
> 几何类型统一记作 `Rect { minX, minY, width, height }`（含 `maxX/maxY/center`），**y 轴向上**（与 `NSScreen.frame` 及 `ScreenOrder` 的注释一致，`Loop/Utilities/ScreenOrder.swift:44`）。

本稿覆盖的源文件：

| 文件 | 作用 |
|---|---|
| `Loop/Window Management/Window Action/WindowDirection.swift` | 动作枚举全表 + 性质判定 |
| `Loop/Window Management/Window Action/WindowDirection+LocalizedString.swift` | 动作显示名 |
| `Loop/Window Management/Window Action/WindowAction.swift` | 动作结构/编码/身份 |
| `Loop/Window Management/Window Action/Bindings/{Keybind,GestureBinding,RadialMenuBinding,CycleStep,BindingLink,BindingStore}.swift` | 绑定模型与链接解析 |
| `Loop/Window Management/Window Action/Custom Window Sizes/*.swift`（4 个） | 自定义动作枚举（Int 码） |
| `Loop/Window Management/Window Action/WindowActionCache.swift` | 触发器缓存快照字段 |
| `Loop/Extensions/Defaults+Extensions.swift` | 全部设置键与默认值 |
| `Loop/Extensions/CGKeyCode+Extensions.swift` | 键码常量/修饰键判定/键名 |
| `Loop/Core/Observers/Helpers/KeybindResolver.swift` | 触发器匹配决策 |
| `Loop/Automation/LoopAutomationIdentity.swift`、`Loop/Automation/LoopAutomationCatalog.swift`、`Shared/Automation/LoopTarget.swift` | automation key / CLI ID |
| `Loop/Stashing/{StashDirection,StashedWindowInfo}.swift` | 侧边隐藏锚点 |
| `Loop/Utilities/{ScreenOrder,ScreenUtility,DirectionalNavigationUtility}.swift` | 屏幕排序/方向导航 |
| `Loop/Utilities/PickerList.swift`、`Loop/Settings Window/Settings/ActionPickerView.swift` | 动作分组（PickerSection） |

---

## 1. `WindowDirection` 全表

### 1.1 枚举定义与 JSON 值

`enum WindowDirection: String, CaseIterable, Identifiable, Codable`（`Loop/.../WindowDirection.swift:12`）。**JSON 值是 `rawValue`（首字母大写的驼峰串），不是 case 名**——唯一明显不一致的一处是 case `macOSCenter` 的 rawValue 是 `"MacOSCenter"`（`:24`）。`id: Self { self }`（`:13`），`debugDescription == rawValue`（`:265-269`）。

共 **113** 个变体。下表列顺序 = 源码声明顺序。

列说明：
- **Rust 名**：`UpperCamel`（= case 名首字母大写；与 rawValue 一致）。
- **automationKey**：按 `kebabCase(rawValue)` 计算，特例 `noAction → "none"`（`Loop/Automation/LoopAutomationCatalog.swift:239-241`），算法见 §4.5。
- **分组**：`PickerSection.windowDirections` 的分区（`Loop/Utilities/PickerList.swift:201-217`）+ `ActionPickerView.moreSection`（`Loop/Settings Window/Settings/ActionPickerView.swift:50-55`）。缩写：G=General、Hx=Halves、Q=Quarters、HT=Horizontal Thirds、VT=Vertical Thirds、HF=Horizontal Fourths、SS=Screen Switching、MD=Move Window to Desktop、SD=Switch Desktop、SA=Size Adjustment、SH=Shrink、GR=Grow、MV=Move、FO=Focus、ST=Stash、GB=Go Back、MO=More、—=不在选择器内。
- **frameMultiply**：`frameMultiplyValues`（`WindowDirection.swift:189-227`），归一化 `x,y,w,h`；`—` = 返回 `nil`。
- **显示名(en)**：`WindowDirection.name`（`WindowDirection+LocalizedString.swift:20-190`），是本地化 key 的英文原文。

### 1.2 全表

| # | Rust 名 | rawValue (JSON) | automationKey | 分组 | frameMultiply (x,y,w,h) | 显示名(en) |
|---|---|---|---|---|---|---|
| 1 | `NoAction` | `NoAction` | `none` | — | — | No Action |
| 2 | `NoSelection` | `NoSelection` | `no-selection` | — | — | No Action |
| 3 | `Maximize` | `Maximize` | `maximize` | G | 0, 0, 1, 1 | Maximize |
| 4 | `AlmostMaximize` | `AlmostMaximize` | `almost-maximize` | G | 0.05, 0.05, 0.9, 0.9 | Almost Maximize |
| 5 | `Fullscreen` | `Fullscreen` | `fullscreen` | G | 0, 0, 1, 1 | Full Screen |
| 6 | `MaximizeHeight` | `MaximizeHeight` | `maximize-height` | G | — | Maximize Height |
| 7 | `MaximizeWidth` | `MaximizeWidth` | `maximize-width` | G | — | Maximize Width |
| 8 | `FillAvailableSpace` | `FillAvailableSpace` | `fill-available-space` | G | — | Fill Available Space |
| 9 | `Undo` | `Undo` | `undo` | GB | — | Undo |
| 10 | `InitialFrame` | `InitialFrame` | `initial-frame` | GB | — | Initial Frame |
| 11 | `Hide` | `Hide` | `hide` | G | — | Hide |
| 12 | `Close` | `Close` | `close` | G | — | Close Window |
| 13 | `Minimize` | `Minimize` | `minimize` | G | — | Minimize |
| 14 | `MinimizeOthers` | `MinimizeOthers` | `minimize-others` | G | — | Minimize Others |
| 15 | `MacOSCenter` | `MacOSCenter` | `macos-center` | G | — | macOS Center |
| 16 | `Center` | `Center` | `center` | G | — | Center |
| 17 | `TopHalf` | `TopHalf` | `top-half` | Hx | 0, 0, 1, 1/2 | Top Half |
| 18 | `RightHalf` | `RightHalf` | `right-half` | Hx | 1/2, 0, 1/2, 1 | Right Half |
| 19 | `BottomHalf` | `BottomHalf` | `bottom-half` | Hx | 0, 1/2, 1, 1/2 | Bottom Half |
| 20 | `LeftHalf` | `LeftHalf` | `left-half` | Hx | 0, 0, 1/2, 1 | Left Half |
| 21 | `HorizontalCenterHalf` | `HorizontalCenterHalf` | `horizontal-center-half` | Hx | 1/4, 0, 1/2, 1 | Horizontal Center Half |
| 22 | `VerticalCenterHalf` | `VerticalCenterHalf` | `vertical-center-half` | Hx | 0, 1/4, 1, 1/2 | Vertical Center Half |
| 23 | `TopLeftQuarter` | `TopLeftQuarter` | `top-left-quarter` | Q | 0, 0, 1/2, 1/2 | Top Left Quarter |
| 24 | `TopRightQuarter` | `TopRightQuarter` | `top-right-quarter` | Q | 1/2, 0, 1/2, 1/2 | Top Right Quarter |
| 25 | `BottomRightQuarter` | `BottomRightQuarter` | `bottom-right-quarter` | Q | 1/2, 1/2, 1/2, 1/2 | Bottom Right Quarter |
| 26 | `BottomLeftQuarter` | `BottomLeftQuarter` | `bottom-left-quarter` | Q | 0, 1/2, 1/2, 1/2 | Bottom Left Quarter |
| 27 | `RightThird` | `RightThird` | `right-third` | HT | 2/3, 0, 1/3, 1 | Right Third |
| 28 | `RightTwoThirds` | `RightTwoThirds` | `right-two-thirds` | HT | 1/3, 0, 2/3, 1 | Right Two Thirds |
| 29 | `HorizontalCenterThird` | `HorizontalCenterThird` | `horizontal-center-third` | HT | 1/3, 0, 1/3, 1 | Horizontal Center Third |
| 30 | `LeftThird` | `LeftThird` | `left-third` | HT | 0, 0, 1/3, 1 | Left Third |
| 31 | `LeftTwoThirds` | `LeftTwoThirds` | `left-two-thirds` | HT | 0, 0, 2/3, 1 | Left Two Thirds |
| 32 | `FirstFourth` | `FirstFourth` | `first-fourth` | HF | 0, 0, 1/4, 1 | First Fourth |
| 33 | `SecondFourth` | `SecondFourth` | `second-fourth` | HF | 1/4, 0, 1/4, 1 | Second Fourth |
| 34 | `ThirdFourth` | `ThirdFourth` | `third-fourth` | HF | 2/4, 0, 1/4, 1 | Third Fourth |
| 35 | `FourthFourth` | `FourthFourth` | `fourth-fourth` | HF | 3/4, 0, 1/4, 1 | Fourth Fourth |
| 36 | `LeftThreeFourths` | `LeftThreeFourths` | `left-three-fourths` | HF | 0, 0, 3/4, 1 | Left Three Fourths |
| 37 | `RightThreeFourths` | `RightThreeFourths` | `right-three-fourths` | HF | 1/4, 0, 3/4, 1 | Right Three Fourths |
| 38 | `TopThird` | `TopThird` | `top-third` | VT | 0, 0, 1, 1/3 | Top Third |
| 39 | `TopTwoThirds` | `TopTwoThirds` | `top-two-thirds` | VT | 0, 0, 1, 2/3 | Top Two Thirds |
| 40 | `VerticalCenterThird` | `VerticalCenterThird` | `vertical-center-third` | VT | 0, 1/3, 1, 1/3 | Vertical Center Third |
| 41 | `BottomThird` | `BottomThird` | `bottom-third` | VT | 0, 2/3, 1, 1/3 | Bottom Third |
| 42 | `BottomTwoThirds` | `BottomTwoThirds` | `bottom-two-thirds` | VT | 0, 1/3, 1, 2/3 | Bottom Two Thirds |
| 43 | `NextScreen` | `NextScreen` | `next-screen` | SS | — | Next Screen |
| 44 | `PreviousScreen` | `PreviousScreen` | `previous-screen` | SS | — | Previous Screen |
| 45 | `LeftScreen` | `LeftScreen` | `left-screen` | SS | — | Left Screen |
| 46 | `RightScreen` | `RightScreen` | `right-screen` | SS | — | Right Screen |
| 47 | `TopScreen` | `TopScreen` | `top-screen` | SS | — | Top Screen |
| 48 | `BottomScreen` | `BottomScreen` | `bottom-screen` | SS | — | Bottom Screen |
| 49 | `NextSpace` | `NextSpace` | `next-space` | MD | — | Move Window to Next Desktop |
| 50 | `PreviousSpace` | `PreviousSpace` | `previous-space` | MD | — | Move Window to Previous Desktop |
| 51 | `MoveToSpace1` | `MoveToSpace1` | `move-to-space-1` | MD | — | Move Window to Desktop 1 |
| 52 | `MoveToSpace2` | `MoveToSpace2` | `move-to-space-2` | MD | — | Move Window to Desktop 2 |
| 53 | `MoveToSpace3` | `MoveToSpace3` | `move-to-space-3` | MD | — | Move Window to Desktop 3 |
| 54 | `MoveToSpace4` | `MoveToSpace4` | `move-to-space-4` | MD | — | Move Window to Desktop 4 |
| 55 | `MoveToSpace5` | `MoveToSpace5` | `move-to-space-5` | MD | — | Move Window to Desktop 5 |
| 56 | `MoveToSpace6` | `MoveToSpace6` | `move-to-space-6` | MD | — | Move Window to Desktop 6 |
| 57 | `MoveToSpace7` | `MoveToSpace7` | `move-to-space-7` | MD | — | Move Window to Desktop 7 |
| 58 | `MoveToSpace8` | `MoveToSpace8` | `move-to-space-8` | MD | — | Move Window to Desktop 8 |
| 59 | `MoveToSpace9` | `MoveToSpace9` | `move-to-space-9` | MD | — | Move Window to Desktop 9 |
| 60 | `MoveToSpace10` | `MoveToSpace10` | `move-to-space-10` | MD | — | Move Window to Desktop 10 |
| 61 | `MoveToSpace11` | `MoveToSpace11` | `move-to-space-11` | MD | — | Move Window to Desktop 11 |
| 62 | `MoveToSpace12` | `MoveToSpace12` | `move-to-space-12` | MD | — | Move Window to Desktop 12 |
| 63 | `MoveToSpace13` | `MoveToSpace13` | `move-to-space-13` | MD | — | Move Window to Desktop 13 |
| 64 | `MoveToSpace14` | `MoveToSpace14` | `move-to-space-14` | MD | — | Move Window to Desktop 14 |
| 65 | `MoveToSpace15` | `MoveToSpace15` | `move-to-space-15` | MD | — | Move Window to Desktop 15 |
| 66 | `MoveToSpace16` | `MoveToSpace16` | `move-to-space-16` | MD | — | Move Window to Desktop 16 |
| 67 | `SwitchToPreviousSpace` | `SwitchToPreviousSpace` | `switch-to-previous-space` | SD | — | Switch to Previous Desktop |
| 68 | `SwitchToNextSpace` | `SwitchToNextSpace` | `switch-to-next-space` | SD | — | Switch to Next Desktop |
| 69 | `SwitchToSpace1` | `SwitchToSpace1` | `switch-to-space-1` | SD | — | Switch to Desktop 1 |
| 70 | `SwitchToSpace2` | `SwitchToSpace2` | `switch-to-space-2` | SD | — | Switch to Desktop 2 |
| 71 | `SwitchToSpace3` | `SwitchToSpace3` | `switch-to-space-3` | SD | — | Switch to Desktop 3 |
| 72 | `SwitchToSpace4` | `SwitchToSpace4` | `switch-to-space-4` | SD | — | Switch to Desktop 4 |
| 73 | `SwitchToSpace5` | `SwitchToSpace5` | `switch-to-space-5` | SD | — | Switch to Desktop 5 |
| 74 | `SwitchToSpace6` | `SwitchToSpace6` | `switch-to-space-6` | SD | — | Switch to Desktop 6 |
| 75 | `SwitchToSpace7` | `SwitchToSpace7` | `switch-to-space-7` | SD | — | Switch to Desktop 7 |
| 76 | `SwitchToSpace8` | `SwitchToSpace8` | `switch-to-space-8` | SD | — | Switch to Desktop 8 |
| 77 | `SwitchToSpace9` | `SwitchToSpace9` | `switch-to-space-9` | SD | — | Switch to Desktop 9 |
| 78 | `SwitchToSpace10` | `SwitchToSpace10` | `switch-to-space-10` | SD | — | Switch to Desktop 10 |
| 79 | `SwitchToSpace11` | `SwitchToSpace11` | `switch-to-space-11` | SD | — | Switch to Desktop 11 |
| 80 | `SwitchToSpace12` | `SwitchToSpace12` | `switch-to-space-12` | SD | — | Switch to Desktop 12 |
| 81 | `SwitchToSpace13` | `SwitchToSpace13` | `switch-to-space-13` | SD | — | Switch to Desktop 13 |
| 82 | `SwitchToSpace14` | `SwitchToSpace14` | `switch-to-space-14` | SD | — | Switch to Desktop 14 |
| 83 | `SwitchToSpace15` | `SwitchToSpace15` | `switch-to-space-15` | SD | — | Switch to Desktop 15 |
| 84 | `SwitchToSpace16` | `SwitchToSpace16` | `switch-to-space-16` | SD | — | Switch to Desktop 16 |
| 85 | `Larger` | `Larger` | `larger` | SA | — | Larger |
| 86 | `Smaller` | `Smaller` | `smaller` | SA | — | Smaller |
| 87 | `ScaleUp` | `ScaleUp` | `scale-up` | SA | — | Larger (Proportional) |
| 88 | `ScaleDown` | `ScaleDown` | `scale-down` | SA | — | Smaller (Proportional) |
| 89 | `ShrinkTop` | `ShrinkTop` | `shrink-top` | SH | — | Shrink Top |
| 90 | `ShrinkBottom` | `ShrinkBottom` | `shrink-bottom` | SH | — | Shrink Bottom |
| 91 | `ShrinkRight` | `ShrinkRight` | `shrink-right` | SH | — | Shrink Right |
| 92 | `ShrinkLeft` | `ShrinkLeft` | `shrink-left` | SH | — | Shrink Left |
| 93 | `ShrinkHorizontal` | `ShrinkHorizontal` | `shrink-horizontal` | SH | — | Shrink Horizontally |
| 94 | `ShrinkVertical` | `ShrinkVertical` | `shrink-vertical` | SH | — | Shrink Vertically |
| 95 | `GrowTop` | `GrowTop` | `grow-top` | GR | — | Grow Top |
| 96 | `GrowBottom` | `GrowBottom` | `grow-bottom` | GR | — | Grow Bottom |
| 97 | `GrowRight` | `GrowRight` | `grow-right` | GR | — | Grow Right |
| 98 | `GrowLeft` | `GrowLeft` | `grow-left` | GR | — | Grow Left |
| 99 | `GrowHorizontal` | `GrowHorizontal` | `grow-horizontal` | GR | — | Grow Horizontally |
| 100 | `GrowVertical` | `GrowVertical` | `grow-vertical` | GR | — | Grow Vertically |
| 101 | `MoveUp` | `MoveUp` | `move-up` | MV | — | Move Up |
| 102 | `MoveDown` | `MoveDown` | `move-down` | MV | — | Move Down |
| 103 | `MoveRight` | `MoveRight` | `move-right` | MV | — | Move Right |
| 104 | `MoveLeft` | `MoveLeft` | `move-left` | MV | — | Move Left |
| 105 | `FocusUp` | `FocusUp` | `focus-up` | FO | — | Focus Up |
| 106 | `FocusDown` | `FocusDown` | `focus-down` | FO | — | Focus Down |
| 107 | `FocusRight` | `FocusRight` | `focus-right` | FO | — | Focus Right |
| 108 | `FocusLeft` | `FocusLeft` | `focus-left` | FO | — | Focus Left |
| 109 | `FocusNextInStack` | `FocusNextInStack` | `focus-next-in-stack` | FO | — | Focus Next in Stack |
| 110 | `Stash` | `Stash` | `stash` | ST | — | Stash |
| 111 | `Unstash` | `Unstash` | `unstash` | ST | — | Unstash |
| 112 | `Custom` | `Custom` | `custom` | MO | — | Custom |
| 113 | `Cycle` | `Cycle` | `cycle` | MO | — | Cycle |

备注（均有源码依据）：
- `noAction` 与 `noSelection` 共用显示名 "No Action"（`WindowDirection+LocalizedString.swift:22-23`），但语义不同：`noAction` 是用户显式选择/绑定的空动作，`noSelection` 是径向菜单选中前的初始态（`WindowDirection.swift:15-18`）。实现里两者不可合并（`noSelection` 有共享的固定 UUID，见 §2.4）。
- `MoveToSpace*` 在 macOS 需要 14.0+（`PickerList.swift:187-191`）；编号动作还会按当前桌面数裁剪（`PickerList.swift:221-225`）。Windows 无 Mission Control/Spaces 语义，见 §8。
- `infoText` 仅 `macOSCenter` 与 `stash` 有（`WindowDirection+LocalizedString.swift:12-18`）；`stash` 的文案里插值了 `name`（即 "Stash"）。

### 1.3 分组静态属性（与 PickerSection 的差别）

`WindowDirection` 自带静态数组（`WindowDirection.swift:88-122`）：

- `general` = [fullscreen, maximize, almostMaximize, maximizeHeight, maximizeWidth, fillAvailableSpace, center, macOSCenter, minimize, minimizeOthers, hide, close]（`:88`）
- `halves` = [topHalf, verticalCenterHalf, bottomHalf, leftHalf, horizontalCenterHalf, rightHalf]（`:89`）——**注意顺序**：`halves` 是 [top, verticalCenter, bottom, left, horizontalCenter, right]，与声明顺序不同，也与表格 #17-#22 的顺序不同。
- `quarters` = [topLeftQuarter, topRightQuarter, bottomLeftQuarter, bottomRightQuarter]（`:90`）
- `horizontalThirds` = [rightThird, rightTwoThirds, horizontalCenterThird, leftTwoThirds, leftThird]（`:91`）
- `verticalThirds` = [topThird, topTwoThirds, verticalCenterThird, bottomTwoThirds, bottomThird]（`:92`）
- `horizontalFourths` = [firstFourth, secondFourth, thirdFourth, fourthFourth, leftThreeFourths, rightThreeFourths]（`:93`）
- `screenSwitching` = [nextScreen, previousScreen, leftScreen, rightScreen, topScreen, bottomScreen]（`:94`）
- `desktopMoves` = [nextSpace, previousSpace, moveToSpace1…16]（`:95-103`）
- `desktopSwitches` = [switchToNextSpace, switchToPreviousSpace, switchToSpace1…16]（`:105-113`；next 在 previous 之前，与 `desktopMoves` 相反）
- `spaceSwitching` = `desktopMoves + desktopSwitches`（`:115`）
- `sizeAdjustment` = [larger, smaller, scaleUp, scaleDown]（`:117`）；`shrink`（`:118`）；`grow`（`:119`）；`move`（`:120`）；`focus`（`:121`）；`more` = [initialFrame, undo, custom, cycle]（`:122`）

选择器实际用它拼装（`PickerList.swift:201-217`）：General / Halves / Quarters / Horizontal Thirds / Vertical Thirds / Horizontal Fourths / Screen Switching /（Move Window to Desktop）/（Switch Desktop）/ Size Adjustment / Shrink / Grow / Move / Focus / Stash（[stash, unstash]）/ Go Back（[initialFrame, undo]）；`ActionPickerView` 再追加 More = [custom]（在 cycle 内时）或 [custom, cycle]（`ActionPickerView.swift:50-55`）。`more` 静态属性（含 initialFrame/undo）只用于菜单栏子菜单（`WindowDirection.swift:87` 注释），**不要**照它生成选择器分组。

### 1.4 性质判定集合（逐个落到变体）

来源：`WindowDirection.swift:125-137`（基础集合）、`:141-169`（opposite）、`:175-187`（无帧/径向角）、`:229-237`（focusDirection）、`:240-262`（spaceDestination）、`Loop/Automation/LoopAutomationCatalog.swift:254-256`（isRunnableOnItsOwn）。

| 性质 | 定义为真的变体（其余为假） | 源 |
|---|---|---|
| `isNoOp` | `noSelection`, `noAction` | `:125` |
| `willChangeScreen` | `nextScreen`, `previousScreen`, `leftScreen`, `rightScreen`, `topScreen`, `bottomScreen` | `:126` |
| `switchesDesktop` | `rawValue.hasPrefix("SwitchTo")` → `switchToPreviousSpace`, `switchToNextSpace`, `switchToSpace1…16`（共 18） | `:127` |
| `willChangeSpace` | `nextSpace`, `previousSpace`, `moveToSpace1…16`, `switchToNextSpace`, `switchToPreviousSpace`, `switchToSpace1…16`（共 36） | `:128` + `:95-115` |
| `willAdjustSize` | `larger`, `smaller`, `scaleUp`, `scaleDown` | `:129` |
| `willShrink` | `shrinkTop/Bottom/Right/Left/Horizontal/Vertical` | `:130` |
| `willGrow` | `growTop/Bottom/Right/Left/Horizontal/Vertical` | `:131` |
| `willMove` | `moveUp/Down/Right/Left` | `:132` |
| `willFocusWindow` | `focusUp`, `focusDown`, `focusRight`, `focusLeft`, `focusNextInStack` | `:133` |
| `needsWindow` | `!(noSelection \|\| willFocusWindow \|\| willChangeScreen \|\| switchesDesktop)` → 除 `noSelection`、5 个 focus、6 个 screen、18 个 `switchTo*` 外全部为真（含 `noAction`、`custom`、`cycle`、`moveToSpace*`） | `:135` |
| `willCenter` | `center`, `macOSCenter`, `verticalCenterHalf`, `horizontalCenterHalf` | `:136` |
| `isCustomizable` | `custom`, `stash` | `:137` |
| `opposite` | 互为反向的 14 对（不为 nil 的）：`larger↔smaller`、`scaleUp↔scaleDown`、`shrinkTop↔growTop`、`shrinkBottom↔growBottom`、`shrinkRight↔growRight`、`shrinkLeft↔growLeft`、`shrinkHorizontal↔growHorizontal`、`shrinkVertical↔growVertical`、`moveUp↔moveDown`、`moveRight↔moveLeft`、`focusUp↔focusDown`、`focusRight↔focusLeft`（源为对称 28 个 case + `default: nil`） | `:141-169` |
| `hasTargetFrame` | `!(in [noAction, noSelection, cycle, minimize, minimizeOthers, hide, close] \|\| willFocusWindow \|\| willChangeSpace \|\| willChangeScreen)` → 假集共 7+5+36+6=54 个；**`undo`/`initialFrame`/`stash`/`unstash`/`custom` 以及所有 frame/size/shrink/grow/move 为真** | `:175-178` |
| `shouldFillRadialMenu` | `fullscreen`, `maximize`, `almostMaximize`, `maximizeHeight`, `maximizeWidth`, `fillAvailableSpace` ∪ `willCenter`（= `center`, `macOSCenter`, `verticalCenterHalf`, `horizontalCenterHalf`），共 10 个 | `:185-187` |
| `hasRadialMenuAngle` | `!(in [noAction, noSelection, minimize, minimizeOthers, hide, close, initialFrame, undo, cycle] \|\| shouldFillRadialMenu \|\| willChangeScreen \|\| willChangeSpace \|\| willAdjustSize \|\| willShrink \|\| willGrow \|\| willMove \|\| willFocusWindow)` → 真集恰为 27 个：`topHalf`,`rightHalf`,`bottomHalf`,`leftHalf`（4）、4 个 quarter、`rightThird`,`rightTwoThirds`,`horizontalCenterThird`,`leftThird`,`leftTwoThirds`（5）、`topThird`,`topTwoThirds`,`verticalCenterThird`,`bottomThird`,`bottomTwoThirds`（5）、6 个 fourth、`stash`,`unstash`,`custom`（3） | `:180-183` |
| `focusDirection` | `focusLeft→left`, `focusRight→right`, `focusUp→top`, `focusDown→bottom`；其余 nil（含 `focusNextInStack`） | `:229-237` |
| `spaceDestination` | `nextSpace`/`switchToNextSpace → .nextSpace`；`previousSpace`/`switchToPreviousSpace → .previousSpace`；`moveToSpaceN`/`switchToSpaceN → .desktop(N)`（N=1…16）；其余 nil | `:240-262` |
| `isRunnableOnItsOwn` | `!isNoOp && !isCustomizable && self != .cycle` → 排除 `noAction`,`noSelection`,`custom`,`stash`,`cycle` 共 5 个（`unstash` **是** 可真接运行） | `LoopAutomationCatalog.swift:254-256` |

配套类型：
- `NavigationDirection { top, bottom, right, left }`，带 `flipped` 与 `axis`（left/right → horizontal，其余 vertical）（`Loop/Utilities/DirectionalNavigationUtility.swift:10-31`）。
- `SpaceDestination { previousSpace, nextSpace, desktop(UInt) }`，`desktopNumber` 仅在 `.desktop(n)` 时返回 n（`Loop/Spaces/SpaceDestination.swift:8-26`）。

### 1.5 动作图标（供参考）

`WindowAction.image`（`Loop/.../WindowAction+Image.swift:73-142`）先看 `spaceDestination?.desktopNumber` → `.number(n)`，再按 direction 给 SF Symbol；`backupImage` 给 `custom→slider.horizontal.3`、`cycle→repeat`、`stash→archivebox.fill`、`unstash→arrow.uturn.backward`（`:146-159`）。Windows 端需替换图标资源，名称层面只需保持"按 direction + desktopNumber 选图标"的优先级。

---

## 2. `WindowAction`

`struct WindowAction: Codable, Identifiable, Hashable, Equatable, Defaults.Serializable`（`WindowAction.swift:15`）。它是"一条可运行动作"的唯一载体：内置动作只是 `direction` 非 custom/cycle 的 `WindowAction`。

### 2.1 字段表

| 字段 | 类型 | JSON 键 | 说明 | 源 |
|---|---|---|---|---|
| `id` | `UUID`（`private(set)`） | `id` | 动作身份。keybind / cycle step 持有它时会被强制改成绑定/步骤的 id（见 §2.4） | `:16`, `:283`, `:307` |
| `linkedStashID` | `UUID?`（`private`） | **不编码** | 经 `linked(as:)` 复制的 stash 动作记住"原始 stash 的 id"，用于找到它隐藏过的窗口 | `:18`, `:390-394` |
| `stashID` | `UUID`（计算） | — | `linkedStashID ?? id` | `:19` |
| `direction` | `WindowDirection` | `direction` | **必填**，解码失败即抛错 | `:92`, `:284`, `:310` |
| `name` | `String?` | `name` | 自定义名；仅 `custom`/`stash`/`cycle` 会被 `getName()` 采用 | `:95`, `:285`, `:311` |
| `unit` | `CustomWindowActionUnit?` | `unit` | 尺寸单位（Int 码，§3） | `:96` |
| `anchor` | `CustomWindowActionAnchor?` | `anchor` | `positionMode == .generic` 时的锚点（Int 码） | `:97` |
| `sizeMode` | `CustomWindowActionSizeMode?` | `sizeMode` | 尺寸模式（Int 码） | `:98` |
| `width` | `Double?` | `width` | 宽（百分比 0…100 或点） | `:99` |
| `height` | `Double?` | `height` | 高 | `:100` |
| `positionMode` | `CustomWindowActionPositionMode?` | `positionMode` | generic（锚点）或 coordinates（xPoint/yPoint） | `:101` |
| `xPoint` | `Double?` | `xPoint` | coordinates 模式的 x 原点 | `:102` |
| `yPoint` | `Double?` | `yPoint` | coordinates 模式的 y 原点 | `:103` |
| `cycle` | `[CycleStep]?` | `cycle` | 仅 `direction == .cycle` 时有意义 | `:106`, `:294`, `:320` |
| `cycleActions` | `[WindowAction]?`（计算） | — | `cycle?.compactMap(\.target.action)`：**只取直接动作，不含 link 步骤**（link 要等 `BindingLinkResolver` 解析） | `:109-111` |
| `semanticKey` | `SemanticKey`（计算） | — | 用于判断两个动作"语义相等"（比较 direction/name/所有自定义字段/cycle 的 `CycleStepKey{action(SemanticKey), link(BindingLink)}`），不看 id | `:123-161` |
| `iconResolvedAction` | `WindowAction`（计算） | — | cycle 且首步为直接动作时返回首步，否则返回 self | `:115-121` |

`CodingKeys`：`id, direction, keybind, name, unit, anchor, sizeMode, width, height, positionMode, xPoint, yPoint, cycle`（`:277`）。其中 `keybind` 只写不读（解码时被忽略，由 `Keybind` 自己读），见 §2.5。

### 2.2 方法规则

- **`getName()`**（`:165-173`）：
  1. 若 `name` 非 nil 且非空 **且** `hasCustomizableName` 为真 → 返回 `name`；
  2. 否则若 `direction == .cycle` 且 `cycleStepsName` 非 nil → 返回它；
  3. 否则返回 `direction.name`（本地化显示名）。
  - `hasCustomizableName` = `direction ∈ {custom, stash, cycle}`（`:186-188`）。**注意**：给 `maximize` 之类写 `name` 也不会被 `getName()` 采用（数据保留，显示忽略）。
  - `cycleStepsName`（`:175-183`）：取 `cycleActions` 各步 `getName()`：0 步 → nil；1 步 → 该名；≥2 步 → `"<首个名> & <n-1> more"`（本地化 key，例 "Maximize & 2 more"）。**link 步骤不参与命名**（因为 `cycleActions` 不含 link）。
- **`fillDefaults()`**（`:329-344`，可变更）：
  - `custom` / `stash`：`unit ?? .percentage`、`sizeMode ?? .custom`、`width ?? 80`、`height ?? 80`、`positionMode ?? .generic`、`anchor ?? (stash ? .topLeft : .center)`；
  - `cycle`：`cycle ?? []`；
  - 其他 direction：不动。
- **`pick(_ direction:)`**（`:347-350`）：只改 `direction` 后 `fillDefaults()`（保留其余字段，便于切回 custom/cycle 时恢复）。
- **`applyingFrameEdits(from previous:to edited:)`**（`:353-375`）：仅当三方 `id` 与 `previous/edited` 的 `direction` 一致时，把 `name/unit/anchor/sizeMode/width/height/positionMode/xPoint/yPoint` 中"变了"的字段拷过来；`cycle` 不参与。**冲突时返回 self（丢弃编辑）**。
- **`willManipulateExistingWindowFrame`**（`:191-200`）= `direction.willAdjustSize || willShrink || willGrow || willMove`（即 larger/smaller/scaleUp/scaleDown、全部 shrink/grow/move）。
- **`allowsRapidRepeat`**（`:206-208`）= `willManipulateExistingWindowFrame || direction.willFocusWindow`。
- **`allowsRepeatedSelection`**（`:214-216`）= `allowsRapidRepeat || direction == .undo || direction == .stash`。
- **`forceProportionalFrameOnScreenChange`**（`:218-220`）= `direction.willCenter || willManipulateExistingWindowFrame`（注意与 `allowsRapidRepeat` 不同：前者用 `willCenter`，后者用 `willFocusWindow`）。
- **`isInnerPaddingApplicable`**（`:223-239`）按序短路：
  1. `direction == .undo || direction == .initialFrame` → false；
  2. `willManipulateExistingWindowFrame` → false（避免每次再缩一圈内边距）；
  3. `direction.isCustomizable && (sizeMode == .initialSize || sizeMode == .preserveSize)` → false；
  4. 否则 true。
- 重复触发时的决策（`KeybindResolver.swift:145-161`）：`shouldActivate = !isRepeat || (direction != .cycle && allowsRapidRepeat)`；`cycle` 永远不因 key repeat 重复激活。

### 2.3 `radialMenuAngle(context:)` 公式

`WindowAction.swift:250-260`：

1. `guard direction.hasRadialMenuAngle` 否则返回 nil；
2. `frame = context.getTargetFrame().normalized`——归一化帧是在 **bounds** 里的 0…1 坐标：`x=(frame.minX−bounds.minX)/bounds.width`、`y`、`w`、`h` 同式（`Loop/Window Management/Window Manipulation/ResizeContext.swift:244-249`；`ComputedFrame.normalized` 注释 "frame inside a 1x1 frame, used for radial menu angle calculations"，`:276-277`）；
3. `p = (frame.minX + frame.width/2, frame.minY + frame.height/2)`（`CGRect.center`）；
4. `originX = p.x − 0.5`、`originY = p.y − 0.5`；`bearing = −atan2(originY, originX)`（`CGPoint.angle(to:)`，**用 `atan2f` 的 Float 精度**，`Loop/Extensions/CGGeometry+Extensions.swift:17-22`）；
5. `result = Angle(radians: bearing) * −1` → 即 `degrees = +atan2(originY, originX)·180/π`；
6. `result.normalized()` → `((d mod 360) + 360) mod 360`（`Loop/Extensions/Angle+Extensions.swift:11-16`）。

等价式：`angle_deg = normalize360( degrees(atan2(cy − 0.5, cx − 0.5)) )`，其中 `(cx, cy)` 是归一化目标帧中心。符号约定问题见 §8（`GestureBinding.Kind.radialMenuAngle` 用的是 swipeRight=0、swipeUp=−90）。

### 2.4 身份语义（`id` 的唯一性与派生）

段落在 `WindowAction.swift:378-428` 及 `Bindings/*`：

- **`withID(_ id: UUID)`**（`:382-386`）：复制后替换 `id`，其他字段（含 `cycle` 内步骤的 id）不变。
- **`linked(as id: UUID)`**（`:390-403`）：复制 → `withID(id)`；若自身 `direction == .stash` 则 `linkedStashID = 原 stashID`（让"经 link 运行的 stash"仍能找到它隐藏的那个窗口）；然后把 `cycle` 的每一步重建为：`stepID = step.id.combined(with: id)`；若该步是直接动作则 `CycleStep(action.linked(as: stepID))`（递归），否则 `CycleStep(id: stepID, target: 原 target)`。
- **`detached()`**（`:406-412`）：`id = 新 UUID`、`linkedStashID = nil`、`cycle` 每步递归 `detached()`（"从此不再共享 cycle 进度或径向菜单选中态"）。
- **`UUID.combined(with:)`**（`:415-428`）：**逐字节 XOR** 两边 UUID 的 16 字节，得到确定性 UUID —— 同一个 (step.id, 外部 id) 永远得到同一个值，所以重新解析 link 后 cycle 步骤的进度不丢。Rust 侧注意：XOR 的是 UUID 的**规范 16 字节**（`uuid` 元组），小端/大端不影响 XOR 对称性，但必须两端一致（建议按 16 字节大端序）。
- `WindowAction(_ direction:)` 构造器对 `.noSelection` 使用进程级共享常量 `sharedNoSelectionId`（`:20`, `:64-72`），保证"每个 noSelection 动作 id 相同"（径向菜单无选中态可被识别）。其他构造器每次新建 UUID（`:48`, `:68`, `:79`）。

`sharingID`（`BindingLink.swift:78-83`）：`.action(a)` 且 `a.id != id` 时返回 `.action(a.withID(id))`；`.link` 原样返回。被三处调用：`Keybind.target` 的 `didSet` 与 `init`（`Keybind.swift:22`, `:36`）、`CycleStep.target` 的 `didSet` 与 `init`（`CycleStep.swift:16`, `:21`）。**结论：keybind 的 id === 它的动作 id；cycle 步骤的 id === 该步动作 id**。`RadialMenuBinding` 与 `GestureBinding` **不做** `sharingID`（`RadialMenuBinding.swift:20-24`、`GestureBinding.swift:22-36`），它们的内部动作保留自己的 UUID。

### 2.5 Codable 与「内联编码」的 JSON 形态

关键机制：**一条 keybind / 一个 cycle step 与它的动作在磁盘上是同一个 JSON 对象**（`Keybind.swift:51` 注释、`WindowAction.swift:271-272`）。

- `WindowAction.encode(to:)` → `encode(to:keybind: nil)`（`WindowAction.swift:297-299`）；`encode(to:keybind:)`（`:302-321`）：
  - 若 `encoder.userInfo["isKeybindsExport"] == true`（导出文件）：`keybind` 用 `encodeIfPresent`（nil 则不写），**不写 `id`**；
  - 否则（设置文件）：**写 `id`**，且 `keybind` 写 `keybind ?? []`（所以 cycle 步骤里会看到 `"keybind": []`）；
  - 其余字段一律 `encodeIfPresent`（nil 省略）。
- `BindingTarget` 的内联编码（`BindingLink.swift:444-467`）：
  - `.action(a)` → 直接 `a.encode(to:keybind:)`；
  - `.link(link)` → 先写一个 `WindowAction(.noAction).withID(id)`（**这样老版本读到一个 noAction 动作**），再在**同一对象**上加 `"link": "<kind>:<id>"`（`BindingLink` 是单值字符串编码，`:26-41`，串形如 `keybind:portrait`、`gesture:swipe-up`、`radial-menu:slot-2`，`Shared/Automation/LoopTarget.swift:60-67`）。
- `BindingTarget` 作为**独立字段**（径向菜单的 `type`、手势的 `action`）时的编码（`BindingLink.swift:402-440`）：
  - `.link` 且 `kind == .keybind` 且 `link.id` 是合法 UUID → `{"keybindReference": {"_0": "<uuid-str>"}}`（兼容旧版；解码时也**强制**要求 UUID，`:414-421`）；
  - 其余 → `{"custom": {"_0": <内联编码对象>}}`。
- `Keybind` 自身（`Keybind.swift:67-95`）：键 `id, keybind, bypassTriggerKey, configID`；`encode` 只额外写 `bypassTriggerKey`（为 true 才写）和 `configID`（存在才写）；`id` 由内联动作写出。解码时 `id` 缺省新建 UUID、`bypassTriggerKey` 缺省 false；若 `userInfo["requireKeybindKeys"] == true` 则 `keybind` 必填，否则缺省 `[]`（`:53-77`）。
- `CycleStep`（`CycleStep.swift:40-52`）：`encode` 就是 `target.encodeInline(id: step.id)`；解码时 `id` 可缺省（新建 UUID），然后 `BindingTarget(inlineFrom:)`（先看有无 `"link"`，否则当 `WindowAction` 解，`BindingLink.swift:449-455`）。

**真实形态 JSON 示例**（`<...>` 为占位；Swift `Set<CGKeyCode>` → 数字数组；非 Codable 枚举的 Int 码按 §3）：

示例 1 — 普通 keybind（默认 `maximize`，键 = Space(49)）：

```json
{
  "id": "3E1B0C8A-5A0E-4C1E-9B7F-1D2E3F4A5B6C",
  "keybind": [49],
  "direction": "Maximize",
  "configID": "maximize"
}
```

示例 2 — 自定义动作 keybind（坐标模式，百分比）：

```json
{
  "id": "8C1D2E3F-4A5B-4C6D-8E7F-9A0B1C2D3E4F",
  "keybind": [0, 17],
  "direction": "Custom",
  "name": "Portrait",
  "unit": 1,
  "sizeMode": 1,
  "width": 50,
  "height": 80,
  "positionMode": 1,
  "xPoint": 25,
  "yPoint": 10,
  "configID": "portrait"
}
```

示例 3 — keybind 的 cycle，第 2 步是 link 步骤（步骤对象带 `"keybind": []` 和 `"link"`）：

```json
{
  "id": "A1B2C3D4-0000-4000-8000-000000000001",
  "keybind": [126],
  "direction": "Cycle",
  "name": "Top Cycle",
  "cycle": [
    { "id": "A1B2C3D4-0000-4000-8000-000000000011", "keybind": [], "direction": "TopHalf" },
    { "id": "A1B2C3D4-0000-4000-8000-000000000012", "keybind": [], "direction": "NoAction", "link": "keybind:portrait" },
    { "id": "A1B2C3D4-0000-4000-8000-000000000013", "keybind": [], "direction": "NoAction", "link": "gesture:swipe-up" }
  ],
  "configID": "top-cycle"
}
```

示例 4 — 径向菜单槽（target 的键是 **`type`**，值为 `{"custom":{"_0":…}}`；注意内层 `id` 与绑定自身 `id` 不同）：

```json
{
  "id": "B7C8D9E0-0000-4000-8000-000000000001",
  "type": {
    "custom": {
      "_0": {
        "id": "B7C8D9E0-0000-4000-8000-0000000000AA",
        "keybind": [],
        "direction": "Cycle",
        "name": "Top Cycle",
        "cycle": [
          { "id": "B7C8D9E0-0000-4000-8000-0000000000A1", "keybind": [], "direction": "TopHalf" },
          { "id": "B7C8D9E0-0000-4000-8000-0000000000A2", "keybind": [], "direction": "TopThird" },
          { "id": "B7C8D9E0-0000-4000-8000-0000000000A3", "keybind": [], "direction": "TopTwoThirds" }
        ]
      }
    }
  },
  "configID": "top-cycle"
}
```

示例 5 — 手势绑定：旧式「链接到 keybind」用 `keybindReference`，其他 link 走 `custom`；默认手势用 `{"radialMenu":{}}` / `{"radialMenuActions":{}}`（Swift 合成 Codable，见 §8）：

```json
{
  "id": "C0C1C2C3-0000-4000-8000-000000000001",
  "fingerCount": 3,
  "kind": { "swipeUp": {} },
  "action": { "singleAction": { "_0": { "keybindReference": { "_0": "8C1D2E3F-4A5B-4C6D-8E7F-9A0B1C2D3E4F" } } } },
  "activationZone": "anywhere"
}
```

```json
{
  "id": "C0C1C2C3-0000-4000-8000-000000000002",
  "fingerCount": 2,
  "kind": { "radialMenu": {} },
  "action": { "radialMenuActions": {} },
  "activationZone": "titlebar"
}
```

导出文件形态（`isKeybindsExport = true`，见 `Keybind.fileEncoder()`，`Keybind.swift:61-65`）：同上但**无 `id`**，cycle 步骤的 `"keybind"` 键也被省略；`{"keybind":[...],"direction":"Maximize","configID":"maximize"}`。

---

## 3. 自定义动作枚举（Int 码）

四个枚举都是 `Int, Codable`，**JSON 值是整数**（不是字符串名）。

| 枚举 | 源 | 码值 |
|---|---|---|
| `CustomWindowActionUnit` | `Custom Window Sizes/CustomWindowActionUnit.swift:10-22` | `pixels = 0`、`percentage = 1`。显示层把 pixels 映到 "points"、percentage 映到 "percent"（`:17-22`）；**磁盘上仍叫 pixels** |
| `CustomWindowActionSizeMode` | `CustomWindowActionSizeMode.swift:10-37` | `custom = 0`、`preserveSize = 1`、`initialSize = 2`；显示名 Custom / Preserve Size / Initial Size |
| `CustomWindowActionPositionMode` | `CustomWindowActionPositionMode.swift:10-15` | `generic = 0`（用 anchor）、`coordinates = 1`（用 xPoint/yPoint） |
| `CustomWindowActionAnchor` | `CustomWindowActionAnchor.swift:11-29` | `none = -1`、`topLeft = 0`、`top = 1`、`topRight = 2`、`right = 3`、`bottomRight = 4`、`bottom = 5`、`bottomLeft = 6`、`left = 7`、`center = 8`、`macOSCenter = 9`（顺时针环 + center/macOSCenter；`isSelectable` = `self != .none`） |

**anchor → `WindowDirection` 的翻译**（`anchor.iconAction`，`CustomWindowActionAnchor.swift:34-56`；用于锚点选择器的图标，也是"anchor 对应哪个内置方向"的唯一权威映射）：

| anchor | 对应 direction |
|---|---|
| `none` | nil |
| `topLeft` | `TopLeftQuarter` |
| `top` | `TopHalf` |
| `topRight` | `TopRightQuarter` |
| `right` | `RightHalf` |
| `bottomRight` | `BottomRightQuarter` |
| `bottom` | `BottomHalf` |
| `bottomLeft` | `BottomLeftQuarter` |
| `left` | `LeftHalf` |
| `center` | `Center` |
| `macOSCenter` | `MacOSCenter` |

其余与"翻译"有关的规则：
- 默认值来自 `fillDefaults()`（§2.2）：stash 的默认 anchor 是 `topLeft`，custom 是 `center`；`width/height` 默认 80（百分比）。编辑器里 `center` 与 `macOSCenter` 共用一个锚点图标，另配一个 "Use macOS center" 开关把 anchor 在 `center(8)` / `macOSCenter(9)` 间切换（`Loop/Settings Window/Settings/Keybinds/Modal Views/CustomActionConfigurationView.swift:186-232`）；`positionMode` 开关在 `coordinates(1)` / `generic(0)` 间切换（`:172-184`）。
- 百分比模式的坐标/尺寸滑杆范围 0…100（`:244`, `:264`）。
- **stash 的 anchor → 边缘**（`Loop/Stashing/StashDirection.swift:27-55`）：
  1. `stashAnchor = normalize(anchor ?? .topLeft)`：`.top`、`.center`、`.macOSCenter`、`.none` 全部归一到 `.topLeft`，其余原样（`:28-33`）——"stashed 窗口贴屏幕边隐藏，所以没有 center 锚点"（`WindowAction.swift:337`）。
  2. `stashEdge`：仅当 `direction == .stash`；`left`→Left、`right`→Right、`bottom`→Bottom、`topLeft`→Left、`topRight`→Right、`bottomLeft`→Left、`bottomRight`→Right、其他（含 `top`）→ nil（`:35-55`）。
  3. `StashEdge { left, right, bottom }`（String rawValue），`isHorizontal = left || right`（`:11-23`）。
- 自定义动作 → 具体帧的换算在 `WindowFrameResolver`（不在本稿范围，见 §8）。

`StashedWindowInfo`（运行期结构，`Loop/Stashing/StashedWindowInfo.swift:13-19`，非 Codable）字段：`window: Window`、`screen`、`action: WindowAction`、`restoreFrame`、`revealedFrame`、`stashedFrame`；`create(...)` 用 `WindowRecords.getInitialFrame(for:)` 取 restoreFrame（`?? window.frame`）、`WindowFrameResolver.getRevealedFrame/getStashedFrame(peekSize:)` 取另两帧（`:23-36`）。**"标识字段"结论**：一个被 stash 的窗口靠 `WindowAction.stashID`（= `linkedStashID ?? id`）区分是哪条 stash 动作隐藏了它；持久表是 `Defaults.Key<[CGWindowID: WindowAction]>("stashManagerStashed")`（`Defaults+Extensions.swift:189`）。

---

## 4. 绑定模型与链接

### 4.1 字段与 JSON 键

公共协议 `ActionBinding`（`BindingLink.swift:202-214`）：`static bindingKind: LoopBindingKind`、`id: UUID`、`configID: String?`（links 与 CLI 的稳定手柄，缺省 nil，首次被引用时才落盘）、`bindingTarget: BindingTarget?`（手势开径向菜单时为 nil）、`mutating setTarget(_:) -> Bool`。

`LoopBindingKind: String`（`Shared/Automation/LoopTarget.swift:11-32`）：`keybind`、`gesture`、`radialMenu = "radial-menu"`（**连字符**）；`noun` 分别是 keybind / gesture / radial menu action。

| 结构 | 字段（JSON 键同名，camelCase） | 源 |
|---|---|---|
| `Keybind` | `id: UUID`、`configID: String?`、`keys: Set<CGKeyCode>`（JSON 数字数组）、`bypassTriggerKey: Bool`（仅 true 时写）、`target: BindingTarget`（**内联**，无外层键） | `Keybind.swift:13-47`, `:67-95` |
| `GestureBinding` | `id`、`configID?`、`fingerCount: Int`（默认 2）、`kind: Kind?`、`action: Action`、`activationZone: ActivationZone`（String rawValue `titlebar`/`anywhere`，默认 `.titlebar`） | `GestureBinding.swift:11-36`, `:92-115` |
| `GestureBinding.Kind` | `radialMenu`、`swipeUp`、`swipeDown`、`swipeLeft`、`swipeRight`、`magnifyOut`（Pinch）、`magnifyIn`（Spread）；`radialMenuAngle`：swipeUp −90、swipeRight 0、swipeDown 90、swipeLeft 180，其余 nil；`isDirectionalSwipe` | `:38-90` |
| `GestureBinding.Action` | `radialMenuActions`（用 `RadialMenuBinding.userConfigured`）或 `singleAction(BindingTarget)` | `:92-96` |
| `RadialMenuBinding` | `id`、`configID?`、`target: BindingTarget`（JSON 键 **`type`**） | `RadialMenuBinding.swift:13-45` |
| `CycleStep` | `id: UUID`、`target: BindingTarget`（内联） | `CycleStep.swift:12-34`, `:40-52` |
| `BindingTarget` | `.action(WindowAction)` \| `.link(BindingLink)`；`action`/`link` 取对应值（互斥）；`sharingID`、`resolvedAction(with:)`、`editableAction(with:)`、`unlink(with:)`、`removingLinks`、`detachingCycleSteps`、`relinking`、`isLink(toAny:with:)` | `BindingLink.swift:58-198` |
| `BindingLink` | `kind: LoopBindingKind`、`id: String`（被链绑定的 `configID`，或旧数据的 UUID）；**单值 JSON 字符串** `"<kind>:<id>"` | `BindingLink.swift:14-41` |
| `BindingIdentity` | `kind` + `id: UUID`（运行期身份，依赖 `ActionBinding.identity`） | `:52-55`, `:216-219` |
| `LinksToRemovedBindings` | `unlink`（保留为独立动作）/ `remove`（连持有者一起删） | `:44-49` |

`GestureBinding` 派生：`effectiveActivationZone = fingerCount <= 2 ? .titlebar : activationZone`（`:137-139`）；`isAssigned = kind != nil`（`:142-144`）；`displayName` 为 nil（无 kind）/`"N-finger Swipe or Magnify"`（radialMenu）/`"N-finger <kind 显示名>"`（`:147-162`）；`setTarget` 仅在 `action == .singleAction` 时生效，`radialMenuActions` 返回 false（`:128-135`）。

### 4.2 `isAssigned` / `effectiveKeys`

- `Keybind.isAssigned`（`Keybind.swift:102-104`）= `keys` 中存在**非修饰键**（`!$0.isModifier`）——只有修饰键不算已绑定。
- `Keybind.effectiveKeys(triggerKey:)`（`:106-108`）= `bypassTriggerKey ? keys : triggerKey ∪ keys`。
- `GestureBinding.isAssigned` = `kind != nil`（见上）。

### 4.3 `isMatchable` / `conflictKey` / `conflictingIDs` 逐步算法

**`Keybind.isMatchable(triggerKey:isTriggerSideDependent:)`**（`Keybind.swift:127-131`）：
1. `!isAssigned` → false；
2. `bypassTriggerKey` → 仅当 `keys == keys.baseModifiers`（即不含任何修饰键）时为 true；
3. 否则交给 `TriggerConfiguration(keys: triggerKey, isSideDependent:).canMatch(keys)`（`KeybindResolver.swift:32-43`）：
   a. `guard actionKeys == actionKeys.baseModifiers else false` —— 动作键里**不允许**出现右修饰键（必须先归一到 base）；
   b. 若 `!isSideDependent` → `actionKeys.isDisjoint(with: triggerKey.baseModifiers)`（动作键不得与触发器键重合）；
   c. 若 `isSideDependent` → 对 `actionKeys` 每个 key，若 `trigger.keys` 含该 key 且（`pairs[key]` 不存在，或 `trigger.keys` 也含其配对键）则拒绝。配对表：`Shift↔RightShift`、`Control↔RightControl`、`Option↔RightOption`、`Command↔RightCommand`（`KeybindResolver.swift:36-39`）。⇒ 非修饰键与触发器键重合一定拒绝；修饰键只有在触发器"两边都按"时才拒绝（**副作用见 §8 第 5 条**）。

**`Keybind.conflictKey(triggerKey:isTriggerSideDependent:) -> ConflictKey?`**（`Keybind.swift:115-125`）：
1. `guard isMatchable(...)` 否则返回 nil（未绑定的 keybind 不参与冲突）；
2. `t = isTriggerSideDependent ? triggerKey : triggerKey.baseModifiers`；
3. `hasTwoSidedModifier = t 中存在某键，其 baseModifier ∈ {Shift, Control, Option, Command}`（**不含 Fn/Function**）；
4. `distinguishesTriggerSide = isTriggerSideDependent && hasTwoSidedModifier`；
5. 返回 `ConflictKey{ keys: distinguishesTriggerSide ? 自身 keys : effectiveKeys(triggerKey: t), bypassesSideDependentTrigger: bypassTriggerKey && distinguishesTriggerSide }`。

**`Keybind.conflictingIDs(in:triggerKey:isTriggerSideDependent:)`**（`:168-178`）：
1. 对每个 keybind 求 `conflictKey`，得到 `(key, id)` 列表（nil 丢弃）；
2. 按 `ConflictKey` 分组；
3. 任何组内元素数 > 1 时，该组**所有** id 进结果集；
4. **语义**：这些 keybind 全部不生效（"None of them run, so nothing depends on their order"，`:167`），`WindowActionCache` 构建时直接过滤掉（`WindowActionCache.swift:101-105`）。

**触发器匹配决策**（`KeybindResolver.resolve(_:)`，`KeybindResolver.swift:85-143`，要点）：
- `allPressedKeys = pressed ∪ (isSideDependent ? modifiers : modifiers.baseModifiers)`；`triggerKeys = isSideDependent ? trigger : trigger.baseModifiers`；`containsTrigger = allPressedKeys ⊇ triggerKeys`；`actionKeys = (allPressedKeys − triggerKeys).baseModifiers`。
- **Escape**：Loop 已打开（或正由 keybind 打开）且按下 Escape → `close(force: true)` + `consume`（`:92-97`）。
- **keyUp 一律不匹配动作**（"releasing a chord cannot trigger its subset"，`:84`, `:101-103`），只回报 `notifyDoubleClickKeyUp`。
- Loop 打开且非 keyDown 且触发器已松开 → `close(force: false)` + `forward`（`:105-107`）。
- `eventType != .modifierUp` 且 `containsTrigger` 且 `actionsByKeybind[actionKeys]` 命中 → `actionDecision`（`:109-114`）。
- `eventType != .modifierUp` 且 `bypassedActionsByKeybind[allPressedKeys.baseModifiers]` 命中 → `actionDecision(isBypassedKeybind: true)`（`:116-122`）。
- `containsTrigger` 且 `allPressedKeys == triggerKeys`（只按住触发器）→ `open(.noSelection, overrideExistingTriggerDelayAction: !isRepeat)` + `opening`（`:124-133`）。
- 有键按下但触发器不全 → `close(force: false)` + `forward`（`:134-140`）。
- 兜底 → `effect: none, handling: forward`（`:142`）。
- `actionDecision`（`:145-161`）：`shouldActivate = !isRepeat || (direction != .cycle && allowsRapidRepeat)`；激活则 `open(action, overrideExistingTriggerDelayAction: true)`，否则 `effect: none`；`handling` 两种都是 `consumeIfLoopOpens`。
- 枚举：`EventType { keyDown, keyUp, flagsChanged, modifierUp }`、`Effect { none, open(action:overrideExistingTriggerDelayAction:), close(force:) }`、`Handling { forward, consume, opening, consumeIfLoopOpens }`、`Decision { effect, handling, isBypassedKeybind = false, notifyDoubleClickKeyUp = false }`（`:12-80`）。`TriggerConfiguration.pressedKeys(_:modifiers:)` 与 `normalizedKeys`（`:23-29`）。

**`WindowActionCache.Snapshot` 字段**（`WindowActionCache.swift:21-30`，事件线程只读快照）：

| 字段 | 含义 |
|---|---|
| `triggerKey: Set<CGKeyCode>` | 找到冲突时所用的触发器键（保证按键匹配用同一套） |
| `isTriggerSideDependent: Bool` | 同上 |
| `actionsByKeybind: [Set<CGKeyCode>: WindowAction]` | 普通 keybind：**动作键（不含触发器）→ 动作** |
| `bypassedActionsByKeybind: [Set<CGKeyCode>: WindowAction]` | `bypassTriggerKey` 的 keybind：**完整键集（base 归一）→ 动作** |
| `backwardCycleKeys: Set<Set<CGKeyCode>>` | `cycleBackwardsOnShiftPressed` 生成的 `keys+Shift` 集合（反向 cycle） |
| `keysByActionID: [UUID: Set<CGKeyCode>]` | 动作 id → 该 keybind 的 keys（用于 `keys(for:)` 反查） |
| `linkResolver: BindingLinkResolver` | 构建快照时的链接解析器快照 |

构建细节（`:90-142`）：过滤掉冲突与不可匹配的 keybind；动作取 `keybind.resolvedAction(with: resolver) ?? WindowAction(.noAction).withID(keybind.id)`（**断裂的 link 退化成 noAction**）；`actionsByKeybind` 用 `uniquingKeysWith: first`（先到先得）；若 `cycleBackwardsOnShiftPressed` 且触发器不含 Shift，则为每个 `direction == .cycle` 的普通 keybind 追加 `keys ∪ {Shift}` 条目，且**已显式绑定的键位优先**（`:122-134`）。观察的键：`keybinds, trigger, sideDependentTriggerKey, cycleBackwardsOnShiftPressed, gestures, radialMenuActions, enableRadialMenuCustomization`（`:55-63`）。

### 4.4 `BindingLinkResolver` 核心规则

构造（`BindingLink.swift:261-284`）：`keybinds`、`gestures`、`radialMenuActions`（**Loop 当前显示的**径向菜单）、`savedRadialMenuActions`（设置里保存的；缺省同 `radialMenuActions`）。`current` 用 `Defaults[.keybinds] / Defaults[.gestures] / RadialMenuBinding.userConfigured / Defaults[.radialMenuActions]`；`RadialMenuBinding.userConfigured` = `enableRadialMenuCustomization ? Defaults[.radialMenuActions] : defaults`（`RadialMenuBinding.swift:77-79`）。**因此"Loop 显示的 vs 设置里保存的"可能不同**，且链接永远解析到 `savedRadialMenuActions`（`bindings(of:)`，`:389-395`）。

- **`identity(of link:)`**（`:286-292`）按序：
  1. 该 kind 中 `configID == link.id` 的绑定；
  2. 若 `link.id` 可解析为 UUID，且该 kind 中 `id == uuid` 的绑定；
  3. 该 kind 中第一个 `isLinked(by: link)` 为真的绑定（`isLinked` 见 `:247-255`：kind 必须相同；`link.id == configID`；或 `link.id` 是 UUID 且等于 `id`，或 `configID` 的 UUID 化等于该 UUID）。
  - 返回 `BindingIdentity(kind, 该绑定 id)`；找不到返回 nil（断链）。
  - 注意 `bindings(of: .gesture)` 包含"开径向菜单"的手势（`bindingTarget == nil`），它们能被 identity 找到但 `target(of:)` 会返回 nil。
- **`target(of identity:)`**（`:341-343`）：按 kind + `id` 找绑定，返回其 `bindingTarget`（开径向菜单的手势为 nil；被链绑定自身是 link 时返回 `.link`）。
- **equality/身份**：`BindingIdentity` = (kind, UUID)，**不是** configID（`configID` 可变、可空）。`BindingTarget.sharingID` 保证"keybind / cycle step 的动作 id == 持有者 id"（`RadialMenuBinding` / `GestureBinding` 不适用，见 §2.4），而 `.link` 保持链接对象自身。
- **`editableAction(for link:)`**（`:301-303`）= `identity(of:) → target(of:)?.action`：**只有目标绑定持有"自己的动作"时非 nil**；目标绑定断链 / 是手势开径向菜单 / 自身也是 link 时返回 nil。这是"编辑穿透 link 改到源头"的落点（`BindingStore.save(_:through:)`，`BindingStore.swift:23-30`）。
- **`resolvedAction(for link:)`**（`:296-298`）= `editableAction(for:).map(resolvingCycle)`；三元注释（`:294-295`）：绑定已删除、开径向菜单、或本身是 link → nil。
- **`resolvingCycle(of action:)`**（`:307-325`）：若 `action.cycle` 中没有 link 步骤 → 原样返回；否则重建 cycle：非 link 步骤保留；link 步骤 → 取 `editableAction(for: link)`，若 `canUseAsCycleStep(linked)` 则为 `CycleStep(id: 原 step.id, target: .action(linked.linked(as: step.id)))`（保住步骤 id 与进度），否则**整步丢弃**（"Steps that lead nowhere or to a cycle are left out, as cycles don't nest"）。
- **`canUseAsCycleStep(action)`**（`:332-334`）= `direction != .cycle && !allowsRapidRepeat`；`canBeLinked(fromCycle identity:)`（`:328-330`）= 目标绑定持有动作且满足上面条件。
- **`canBeLinked(identity)`**（`:337-339`）= `target(of:)?.action != nil` ⇒ **links don't chain**：被链的绑定必须持有 `.action`，因此"链到链"永不成立，也不会成环。同理 `relinking`（`:164-197`）在目标不可链时把 link 转成"它原来运行的动作"的 `detached()` 副本。
- **`BindingTarget.resolvedAction(with:)`**（`:71-76`）：`.action` → `resolver.resolvingCycle(of:)`；`.link` → `resolver.resolvedAction(for:)`。
- **`ActionBinding.resolvedAction(with:)`**（`:222-228`）：`.link(link)` → `resolver.resolvedAction(for: link)?.linked(as: id)`（**换成该绑定自己的 id**，使键位/cycle 进度/径向选中态仍属于自己）；`.action(target)` → `target.resolvedAction(with:)`；nil（开径向菜单）→ nil。
- **`ActionBinding.runs(_:with:)`**（`:231-241`）：`resolvedAction?.id == action.id`，或经 link 的身份匹配（`identity.id == action.id` 或 `target(of: identity)?.action?.id == action.id`）——判断"这个被编辑的动作是否来自本绑定"。
- **`hasLinks(to:)`**（`:350-358`）遍历 `savedBindings`（keybind + gesture + savedRadialMenu），**不含内置径向菜单**（`:385-387`）——内置菜单不需要改写。
- **`wouldUnlinkCycleSteps(picking:for:owner:)`**（`:360-373`）：把某绑定改成"不能当 cycle 步骤"的动作（如 cycle 或可快速重复动作）前，检查是否有 cycle 步骤正 link 到它。
- **`linkedIDs(of kind:)`**（`:376-382`）：收集 `savedBindings` 顶层 target 与 cycle 步骤里的全部 link id（**含断链**），用于保留 CLI/configID 命名空间。
- `BindingStore`（`BindingStore.swift`）实现落盘：`relink`（`:51-54`）、`detachCycleSteps`（`:57-64`）、`unlinkBindings`（`:67-70`）、`unlinkBeforeReplacing`（`:73-83`）、`remove(_:linksToThem:)`（`:86-91`, `:159-182`，`.remove` 时把持有 link 的绑定/步骤一起删掉）、`rewriteTargets`（`:136-157`）只在值变化时写回 Defaults。

### 4.5 automation key / configID / CLI ID 生成规则

**`kebabCase(_:)`**（`LoopAutomationIdentity.swift:14-43`）逐步：
1. `characters = text.folding(options: .diacriticInsensitive)`（去音标；纯 ASCII 名字无影响）；
2. 逐字符（带下标）：
   - 若字符不是 ASCII 或既非字母也非数字 → 若当前 word 非空则压入 words，清空 word，跳过该字符；
   - `startsLowercaseRun` = 存在下一字符且下一字符是 ASCII 小写；
   - `changesBetweenDigitsAndLetters` = （word 最后一个字符是数字）≠（当前字符是数字）；word 为空时为 false；
   - 若 `((当前字符是大写 && startsLowercaseRun) || changesBetweenDigitsAndLetters) && word 非空` → 把 word 压入 words 并清空；
   - 把 `当前字符.lowercased()` 追加进 word；
3. 末尾若 word 非空则压入；`words.joined("-")`。
   例：`HTTPServer → http-server`、`macOSCenter → macos-center`、`moveToSpace10 → move-to-space-10`、`Portrait 4x5 → portrait-4-x-5`、`NoSelection → no-selection`。
   **特例**：`WindowDirection.automationKey`（`LoopAutomationCatalog.swift:239-241`）= `self == .noAction ? "none" : kebabCase(rawValue)`。
   **容错匹配**：`WindowDirection.matching(_ name:)`（`:244-251`）把输入 lower + 去 `-`，`"noaction"` 特判为 `.noAction`，否则与 `automationKey` 去 `-` 后比较 → `left-half`/`lefthalf`/`LeftHalf` 都能匹配。

**`isValidID`**（`LoopAutomationIdentity.swift:46-48`）：非空且全部字符 ∈ ASCII 字母/数字/`-`/`_`（"as Loop's settings file allows"）。

**`nextFreeID(_:taken:)`**（`:51-61`）：未被占用返回原 id；否则从后缀 2 开始找第一个 `"{id}-{n}"` 不在 taken 中。

**`cliIDs(of kind:in:)`**（`:64-71`）：
- `reserved = resolver.linkedIDs(of: kind)`（断链引用到的 id 全被预订）；
- `keybind` → `resolver.keybinds`；`gesture` → `resolver.gestures.filter { $0.bindingTarget != nil }`（**开径向菜单的手势没有 CLI id**）；`radialMenu` → `resolver.radialMenuActions`（注意用的是"显示中的"那一组）；
- 结果 `[UUID: String]`。

**`ids(for:reserving:)`**（`:78-89`）：`taken = reserved ∪ 所有已有 configID`；对每个绑定：已有 configID 就用它；否则 `nextFreeID(idStem(binding.bindingTarget), taken)`，并立刻加入 taken（先到先得）。

**`idStem(_ target:)`**（`:92-105`）：
1. target 不是 `.action` → `"link"`；
2. direction ∈ {custom, stash, cycle} 且 `name` 非 nil、`kebabCase(name)` 非空 → 用它；
3. 否则 → `action.direction.automationKey`。

**`configID` 与 `id` 的关系**：`id` 是永不变的主键（UUID，决定键位映射、cycle 进度、径向选中态、stash 归属）；`configID` 是**可选、懒写、人类可读且跨改名稳定**的手柄，links 与 CLI 用它寻址（`BindingLink.swift:206-208`："How links and the CLI find the binding after it's renamed. nil until either refers to it"）。

**`BindingStore.configID(for:)`**（`BindingStore.swift:98-111`）：已有 configID 直接返回；否则从 `cliIDs` 查；查不到（绑定已删除等）返回 `identity.id.uuidString`；查到则 `keep(_:for:)`（`:114-122`：仅当"尚无 configID + 绑定存在 + 该 id 不被任何断链占用"时写入）。⇒ **落盘时机**：首次被 link 或 CLI 引用。

### 4.6 断链（link 断裂）后的展示与运行语义

| 场景 | 行为 | 源 |
|---|---|---|
| 选择器里展示 | `pickerItem(with:)`：断链 → `.direction(.noAction)`，即显示为 "No Action" | `BindingStore.swift:216-222` |
| keybind 运行 | `resolvedAction` 为 nil → 缓存里放入 `WindowAction(.noAction).withID(keybind.id)`：**键照旧匹配**，运行一个空动作 | `WindowActionCache.swift:106` |
| cycle 步骤 | `resolvingCycle` 把该步整步丢掉（`compactMap` 返回 nil） | `BindingLink.swift:313-323` |
| 编辑 | `BindingTarget.saveEdited`：写回源头失败（源已不存在）时，**编辑结果变成本绑定自己的动作** `.action(action)`（自动固定） | `BindingStore.swift:208-214` |
| 选择器里挑方向 | 若 link 能解析 → `pick(direction)` 应用到源头并保存；否则落到本地动作 | `BindingStore.swift:235-251` |
| 查不到 identity 时的 CLI/诊断文案 | "Links to a keybind that was removed" / "…gesture that was removed" / "…radial menu action that was removed"；能解析但无动作时为 "Links to a gesture that opens the radial menu" / "Links to something that doesn't run an action" | `LoopAutomationCatalog.swift:184-195` |
| 删除绑定 | 按 `LinksToRemovedBindings`：`.unlink` → 持有者改为"它所运行的动作"的 `detached()` 副本（断链也返回 noAction 的 detached）；`.remove` → 持有者/步骤一并删除 | `BindingLink.swift:94-138`, `BindingStore.swift:159-182` |
| 保留 id | 断链引用的 id 记入 `reserved`，永不被新绑定复用 | `LoopAutomationIdentity.swift:65`, `BindingStore.swift:118` |

**手势冲突/覆盖**（`GestureBinding.swift:167-207`）：`conflicts(with:)` = 不同 id、两者 `isAssigned`、`fingerCount` 相同、`kind` 相同（`nil` 与 `nil` 相同也算）；`conflictingIDs(in:)` 用 O(n²) 两两比对收集；`activeGestures(in:)` = 已分配且不在冲突集；`radialMenuOverrideIDs(in:)` = 活跃的非 radialMenu 手势，其 `fingerCount` 落在某个活跃 radialMenu 手势的 fingerCount 集合内（"A swipe or magnify sharing a radial menu's finger count overrides that direction instead"，`:175`）。

---

## 5. Windows 移植建议

> 本节整体为 **【移植建议】**，不是源码事实；与源码的差异已在 §8 标注。

### 5.1 `KeyCode` 枚举设计【移植建议】

**不要**照搬 macOS 的 `CGKeyCode` 数字（它们与 Windows 虚拟键码完全不同，且是 HID 层布局无关码）。建议：

```rust
// 建议（示意，不落实现）
enum KeyCode {
    // 字母 / 数字
    A, B, ... Z, Digit0, ... Digit9,
    // 功能键
    F1, ... F24,
    // 方向
    Up, Down, Left, Right,
    // 导航 / 编辑
    Home, End, PageUp, PageDown, Insert, Delete, Escape, Tab, Return, Backspace, Space,
    // 修饰键（分左右）
    LeftShift, RightShift, LeftControl, RightControl, LeftAlt, RightAlt, LeftWin, RightWin, CapsLock,
    // OEM / 符号
    Minus, Equal, LeftBracket, RightBracket, Backslash, Semicolon, Quote, Grave, Comma, Period, Slash,
    // 小键盘
    Numpad0, ... Numpad9, NumpadMultiply, NumpadAdd, NumpadSubtract, NumpadDecimal, NumpadDivide, NumpadEnter, NumpadClear,
    // 预留
    Unknown(u16),
}
```

要点：
- **序列化为字符串名**（`serde` rename 成 `"A"`/`"LeftAlt"`/`"F13"`/`"Numpad5"`），因为 JSON 里 `keybind` 是键集数组，用字符串比 Win32 VK 数字更可读、可跨布局、也不受 0xFFFF 级占位值影响。`Unknown(vk)` 用 `"VK_XX"` 形式兜底（保证前向兼容）。
- 每个 `KeyCode` 需要三个派生能力（对应 `CGKeyCode+Extensions.swift:160-199` 与 `:361-366`）：`base_modifier()`（右修饰 → 左修饰，Windows 的 `VK_RSHIFT 0xA1→VK_LSHIFT 0xA0`、`VK_RCONTROL 0xA3→VK_LCONTROL 0xA2`、`VK_RMENU 0xA5→VK_LMENU 0xA4`、`VK_RWIN 0x5C→VK_LWIN 0x5B`）、`is_modifier()`、`is_right_side()`。
- **建议显式定义"修饰键集合"**，代替 macOS 用 `kVK_RightCommand(0x36) … kVK_Function(0x3F)` 这个**连续码区间**判断 `isModifier` 的写法（`:192-194`）——Windows VK 里修饰键不连续（0x10–0x12 是通用 Shift/Ctrl/Alt，0xA0–0xA5 是分左右），照搬区间会错。
- macOS 的 `kVK_Function`(Fn/Globe, 0x3F) 与 `kVK_Placeholder`(0xFFFF) 在 Windows 无等价物；`baseKey(isFnPressed:)`（`:160-174`）的 Fn 改写键码问题也不存在（Windows 的 Fn 由硬件/固件处理，不进 VK 流），**整段可删**。
- 键名显示：`humanReadable`（`:285-328`）依赖 macOS 的 TIS/`UCKeyTranslate` 布局翻译；Windows 侧建议用 `MapVirtualKeyW(vk, MAPVK_VK_TO_CHAR)` + 固定表，符号键走固定名（`↩`/`⌫`/`␣`/方向箭头等特殊符号表见 `:206-265`，可直接复用 ASCII 版本如 `"Return"`, `"Space"`, `"Up"`）。
- 修饰键展示顺序沿用源码语义（`Keybind.swift:134-156`）：fn → ⌃ → ⌥ → ⇧ → ⌘；Windows 建议 `Win → Ctrl → Alt → Shift` 顺序，并把 `modifierSystemImage` 换成文本标签 W/C/A/S。

### 5.2 macOS → Windows 默认键位映射表【移植建议】

源默认 10 条 keybind（`Keybind.swift:184-227`）与默认触发器（`Defaults+Extensions.swift:63`，`trigger = [.kVK_Function]`）：

| configID | 源 keys（macOS） | 建议 Win32 VK | 建议 KeyCode 名 |
|---|---|---|---|
| `maximize` | `kVK_Space` (0x31) | `VK_SPACE` 0x20 | `Space` |
| `center` | `kVK_Return` (0x24) | `VK_RETURN` 0x0D | `Return` |
| `top-cycle` | `kVK_UpArrow` (0x7E) | `VK_UP` 0x26 | `Up` |
| `bottom-cycle` | `kVK_DownArrow` (0x7D) | `VK_DOWN` 0x28 | `Down` |
| `right-cycle` | `kVK_RightArrow` (0x7C) | `VK_RIGHT` 0x27 | `Right` |
| `left-cycle` | `kVK_LeftArrow` (0x7B) | `VK_LEFT` 0x25 | `Left` |
| `top-left-quarter` | Up + Left | `VK_UP` + `VK_LEFT` | `Up, Left` |
| `top-right-quarter` | Up + Right | `VK_UP` + `VK_RIGHT` | `Up, Right` |
| `bottom-right-quarter` | Down + Right | `VK_DOWN` + `VK_RIGHT` | `Down, Right` |
| `bottom-left-quarter` | Down + Left | `VK_DOWN` + `VK_LEFT` | `Down, Left` |
| `trigger` | `kVK_Function` (0x3F) | 见下 | 见下 |

**触发器默认值建议**：`trigger = [LeftAlt]`，`sideDependentTriggerKey = true`。

理由：
1. 框架要求触发器是"可长按的纯修饰键"——`TriggerConfiguration.canMatch` 要求动作键与触发器键不重合（`KeybindResolver.swift:32-43`），且"只按住触发器 → 打开 Loop"（`:124-133`），所以需要一个"单独按下无副作用"的键。Windows 里 `Win`、`Ctrl`、`Shift`、`Alt` 都会单独产生系统行为（开始菜单 / 菜单激活），但 `LeftAlt` 单独按下只激活窗口菜单焦点，最接近 macOS `fn`。
2. `sideDependentTriggerKey = true`（源默认，`Defaults+Extensions.swift:64`）配合"右 Alt 常被 AltGr 占用"的键盘布局，可以只用 LeftAlt 触发，避开 AltGr 组合（`VK_RMENU` 在多数西欧/中文布局下参与 AltGr 输入）。
3. **已知冲突需在实现里处理**（诚实记录，不建议悄悄忽略）：
   - `LeftAlt + Space`（`maximize`）在 Windows 上是**窗口系统菜单**快捷键，全局钩子若放行会与系统菜单互抢；建议要么消费掉该组合，要么把 `maximize` 的默认键改掉。
   - `LeftAlt + Left/Right` 在资源管理器/浏览器里是"后退/前进"，`Alt+Up` 是"上级目录"。
   - `LeftAlt + Return`（`center`）在部分应用是属性/全屏切换。
   - 备选方案：`trigger = [LeftShift]`（冲突更少但与大写输入冲突），或双键触发器 `[LeftWin, LeftShift]`（更安全但"只按触发器打开 Loop"的手感差）。**默认值属产品决策，列入 §8**。

### 5.3 JSON 决定【移植建议】

- **采用 camelCase 同名键**（`direction`、`keybind`、`bypassTriggerKey`、`configID`、`fingerCount`、`activationZone`、`cycle`、`trigger`、`sideDependentTriggerKey`、`radialMenuActions`、`keybinds`、`gestures` 等），字段名、枚举 rawValue（`WindowDirection` 用 rawValue 字符串；四个自定义枚举用 Int 码）、内联编码规则（keybind/cycle step 与动作同对象；`BindingTarget` 的 `{"custom":{"_0":…}}` / `{"keybindReference":{"_0":"…"}}`；径向菜单用 `"type"` 键；`BindingLink` 单值字符串）**全部照搬**——成本极低，且以后若要支持导入 macOS 的配置/CLI 串（`left-half`、`keybind:portrait`）几乎零改动。
- **但不做字节级兼容**：不承诺 `JSONEncoder` 的键顺序、`Set` 的元素顺序、`UUID` 大小写，也不承诺 Swift 合成 Codable 的边角形态（如 `{"radialMenu":{}}` 这种"空对象枚举"，见 §8）。我们的读取器对未知键宽容（忽略），对缺失键用源码默认值，写出时键顺序固定（便于 diff 与测试）。
- keybind 的 `keybind` 数组元素由**数字**改为**字符串 KeyCode 名**（§5.1）；这一条是唯一有意破坏字节兼容的地方，因为 macOS 键码在 Windows 上无意义。**建议**在配置里加 `schemaVersion` 字段并在读取时按有无该字段区分（macOS 没有这个键 → 视为旧版/不兼容并给出迁移提示），而不是尝试把 macOS 键码换算过来。
- 其余 macOS 专属键（见 §6 省略表）不进 Windows 配置；`Defaults` 的 plist 语义（iCloud 同步、`Defaults.Serializable` 的桥接）完全摒弃，改为单个 JSON 文件。

---

## 6. 默认配置完整 JSON

严格照 `Defaults+Extensions.swift` 的**键名字符串**（注意第一行键叫 `"trigger"` 而不是 `"triggerKey"`，`:63`）与默认值；枚举按各自的序列化形态（`WindowDirection` 字符串 rawValue；`uint`/Int 枚举用整数：`animationConfiguration = 2 (.snappy)`、`screenOrder = 0 (.zShaped)`；`previewBackgroundStyle = "system"`、`previewStartingPosition = "actionCenter"`）。`keybinds` 的 `keybind` 数组此处按 macOS 忠实给出**数字键码**（Space=49、Return=36、Up=126、Down=125、Left=123、Right=124），Windows 版改为字符串（§5.3）。`<uuid>` 是每次安装随机生成的占位。

```json
{
  "radialMenuVisibility": true,
  "radialMenuCornerRadius": 50,
  "radialMenuThickness": 22,
  "radialMenuActions": [
    { "id": "<uuid-1>", "type": { "custom": { "_0": {
        "id": "<uuid-1a>", "keybind": [], "direction": "Cycle", "name": "Top Cycle",
        "cycle": [
          { "id": "<uuid-1a-1>", "keybind": [], "direction": "TopHalf" },
          { "id": "<uuid-1a-2>", "keybind": [], "direction": "TopThird" },
          { "id": "<uuid-1a-3>", "keybind": [], "direction": "TopTwoThirds" }
        ] } } }, "configID": "top-cycle" },
    { "id": "<uuid-2>", "type": { "custom": { "_0": {
        "id": "<uuid-2a>", "keybind": [], "direction": "TopRightQuarter" } } }, "configID": "top-right-quarter" },
    { "id": "<uuid-3>", "type": { "custom": { "_0": {
        "id": "<uuid-3a>", "keybind": [], "direction": "Cycle", "name": "Right Cycle",
        "cycle": [
          { "id": "<uuid-3a-1>", "keybind": [], "direction": "RightHalf" },
          { "id": "<uuid-3a-2>", "keybind": [], "direction": "RightThird" },
          { "id": "<uuid-3a-3>", "keybind": [], "direction": "RightTwoThirds" }
        ] } } }, "configID": "right-cycle" },
    { "id": "<uuid-4>", "type": { "custom": { "_0": {
        "id": "<uuid-4a>", "keybind": [], "direction": "BottomRightQuarter" } } }, "configID": "bottom-right-quarter" },
    { "id": "<uuid-5>", "type": { "custom": { "_0": {
        "id": "<uuid-5a>", "keybind": [], "direction": "Cycle", "name": "Bottom Cycle",
        "cycle": [
          { "id": "<uuid-5a-1>", "keybind": [], "direction": "BottomHalf" },
          { "id": "<uuid-5a-2>", "keybind": [], "direction": "BottomThird" },
          { "id": "<uuid-5a-3>", "keybind": [], "direction": "BottomTwoThirds" }
        ] } } }, "configID": "bottom-cycle" },
    { "id": "<uuid-6>", "type": { "custom": { "_0": {
        "id": "<uuid-6a>", "keybind": [], "direction": "BottomLeftQuarter" } } }, "configID": "bottom-left-quarter" },
    { "id": "<uuid-7>", "type": { "custom": { "_0": {
        "id": "<uuid-7a>", "keybind": [], "direction": "Cycle", "name": "Left Cycle",
        "cycle": [
          { "id": "<uuid-7a-1>", "keybind": [], "direction": "LeftHalf" },
          { "id": "<uuid-7a-2>", "keybind": [], "direction": "LeftThird" },
          { "id": "<uuid-7a-3>", "keybind": [], "direction": "LeftTwoThirds" }
        ] } } }, "configID": "left-cycle" },
    { "id": "<uuid-8>", "type": { "custom": { "_0": {
        "id": "<uuid-8a>", "keybind": [], "direction": "TopLeftQuarter" } } }, "configID": "top-left-quarter" },
    { "id": "<uuid-9>", "type": { "custom": { "_0": {
        "id": "<uuid-9a>", "keybind": [], "direction": "Cycle", "name": "Maximize + macOS Center",
        "cycle": [
          { "id": "<uuid-9a-1>", "keybind": [], "direction": "Maximize" },
          { "id": "<uuid-9a-2>", "keybind": [], "direction": "MacOSCenter" }
        ] } } }, "configID": "maximize-macos-center" }
  ],

  "previewVisibility": true,
  "previewPadding": 10,
  "previewCornerRadius": 10,
  "previewBorderThickness": 4,
  "previewUseWindowCornerRadius": true,
  "previewBackgroundStyle": "system",
  "previewBackgroundEnableBlur": false,
  "previewBackgroundAccentOpacity": 0.1,

  "launchAtLogin": false,
  "animationConfiguration": 2,
  "windowSnapping": false,
  "restoreWindowFrameOnDrag": false,
  "enablePadding": false,
  "padding": {
    "window": 0, "externalBar": 0, "top": 0, "bottom": 0, "right": 0, "left": 0,
    "configureScreenPadding": false
  },
  "useScreenWithCursor": true,
  "resizeWindowUnderCursor": false,
  "focusWindowOnResize": true,
  "animateStashedWindows": true,
  "stashedWindowVisiblePadding": 20,
  "shiftFocusWhenStashed": true,
  "cycleModeRestartEnabled": false,

  "trigger": [63],
  "sideDependentTriggerKey": true,
  "triggerDelay": 0,
  "doubleClickToTrigger": false,
  "middleClickTriggersLoop": false,
  "enableTriggerDelayOnMiddleClick": false,
  "cycleBackwardsOnShiftPressed": true,
  "keybinds": [
    { "id": "<uuid-k1>", "keybind": [49], "direction": "Maximize", "configID": "maximize" },
    { "id": "<uuid-k2>", "keybind": [36], "direction": "Center", "configID": "center" },
    { "id": "<uuid-k3>", "keybind": [126], "direction": "Cycle", "name": "Top Cycle",
      "cycle": [
        { "id": "<uuid-k3-1>", "keybind": [], "direction": "TopHalf" },
        { "id": "<uuid-k3-2>", "keybind": [], "direction": "TopThird" },
        { "id": "<uuid-k3-3>", "keybind": [], "direction": "TopTwoThirds" }
      ], "configID": "top-cycle" },
    { "id": "<uuid-k4>", "keybind": [125], "direction": "Cycle", "name": "Bottom Cycle",
      "cycle": [
        { "id": "<uuid-k4-1>", "keybind": [], "direction": "BottomHalf" },
        { "id": "<uuid-k4-2>", "keybind": [], "direction": "BottomThird" },
        { "id": "<uuid-k4-3>", "keybind": [], "direction": "BottomTwoThirds" }
      ], "configID": "bottom-cycle" },
    { "id": "<uuid-k5>", "keybind": [124], "direction": "Cycle", "name": "Right Cycle",
      "cycle": [
        { "id": "<uuid-k5-1>", "keybind": [], "direction": "RightHalf" },
        { "id": "<uuid-k5-2>", "keybind": [], "direction": "RightThird" },
        { "id": "<uuid-k5-3>", "keybind": [], "direction": "RightTwoThirds" }
      ], "configID": "right-cycle" },
    { "id": "<uuid-k6>", "keybind": [123], "direction": "Cycle", "name": "Left Cycle",
      "cycle": [
        { "id": "<uuid-k6-1>", "keybind": [], "direction": "LeftHalf" },
        { "id": "<uuid-k6-2>", "keybind": [], "direction": "LeftThird" },
        { "id": "<uuid-k6-3>", "keybind": [], "direction": "LeftTwoThirds" }
      ], "configID": "left-cycle" },
    { "id": "<uuid-k7>", "keybind": [126, 123], "direction": "TopLeftQuarter", "configID": "top-left-quarter" },
    { "id": "<uuid-k8>", "keybind": [126, 124], "direction": "TopRightQuarter", "configID": "top-right-quarter" },
    { "id": "<uuid-k9>", "keybind": [125, 124], "direction": "BottomRightQuarter", "configID": "bottom-right-quarter" },
    { "id": "<uuid-k10>", "keybind": [125, 123], "direction": "BottomLeftQuarter", "configID": "bottom-left-quarter" }
  ],

  "enableGestures": false,
  "gestures": [
    { "id": "<uuid-g1>", "fingerCount": 2, "kind": { "radialMenu": {} },
      "action": { "radialMenuActions": {} }, "activationZone": "titlebar" }
  ],

  "useSystemWindowManagerWhenAvailable": false,
  "animateWindowResizes": false,
  "disableCursorInteraction": false,
  "ignoreFullscreen": false,
  "hideOnNoSelectionForKeybinds": false,
  "enableRadialMenuCustomization": false,
  "sizeIncrement": 20,
  "screenOrder": 0,
  "excludedApps": [],

  "hideOnNoSelectionForGestures": true,
  "lockRadialMenuToCenter": false,
  "startHidden": false,
  "moveCursorWithWindow": false,
  "snapThreshold": 2,
  "ignoreLowPowerMode": false,
  "previewStartingPosition": "actionCenter",
  "updatesEnabled": true,
  "triggerKeyTimeout": 0,
  "gestureTitlebarHeight": 50,
  "showSettingsInspector": true
}
```

**默认值逐字核对要点**（易错项）：
- `radialMenuActions` 默认 9 槽，**顺序与名称**逐字取自 `RadialMenuBinding.swift:50-75`：`top-cycle`(Top Cycle) / `top-right-quarter` / `right-cycle`(Right Cycle) / `bottom-right-quarter` / `bottom-cycle`(Bottom Cycle) / `bottom-left-quarter` / `left-cycle`(Left Cycle) / `top-left-quarter` / `maximize-macos-center`(名称由 `WindowDirection.maximize.name` 与 `WindowDirection.macOSCenter.name` 拼成 `"Maximize + macOS Center"`，`:71-74`)；每槽 3 步或 1 步如上。**注意第 9 槽是 cycle(maximize, macOSCenter)**，不是单动作。
- `keybinds` 默认 10 条，顺序见 `Keybind.swift:184-227`；4 个 cycle 都带显式 `name`（"Top Cycle" 等，源码用 `.init(localized:)` 传入，`:190`, `:195`, `:200`, `:205`）。
- `gestures` 默认 1 条（`GestureBinding.swift:212-220`）：`fingerCount 2`、`kind .radialMenu`、`action .radialMenuActions`、`activationZone .titlebar`（`effectiveActivationZone` 因 `fingerCount <= 2` 恒为 titlebar）。
- `triggerDelay` 是 `Double`（0）、`sizeIncrement` 是 `CGFloat`（20）、`snapThreshold` `CGFloat`（2）；`triggerKeyTimeout` `Double`（0，0 表示禁用，`Defaults+Extensions.swift:162-166`）。

**未写入 JSON 的键（省略原因）**：

| 键 | 默认值 | 省略原因 | 源行 |
|---|---|---|---|
| `currentIcon` | `"AppIcon-Classic"` | macOS 图标风格（状态栏/应用图标） | `:17` |
| `timesLooped` | `0` | 统计计数，运行期状态 | `:18` |
| `showDockIcon` / `hideMenuBarIcon` | `false` / `false` | macOS Dock/菜单栏专属，Windows 对应托盘需另定 | `:19`, `:121` |
| `notificationWhenIconUnlocked` | `true` | 彩蛋通知 | `:20` |
| `accentColorMode` / `customAccentColor` / `useGradient` / `gradientColor` | `.system` / `.teal` / `false` / `.blue` | SwiftUI `Color` 的序列化形态未确认（§8），Windows 配色另定 | `:23-26` |
| `suppressMissionControlOnTopDrag` | `true` | Mission Control/拖到顶边，macOS 专有 | `:48` |
| `respectStageManager` / `stageStripSize` | `true` / `150` | Stage Manager，macOS 专有 | `:55-56` |
| `hapticFeedback` | `true` | 无触觉反馈硬件 | `:82` |
| `paddingMinimumScreenSize` | `0` | 依赖屏幕对角线英寸（EDID），暂不移植 | `:131` |
| `ignoreNotch` | `false` | 刘海屏 | `:137` |
| `enableiCloudSync` | `true` | iCloud 同步机制 | `:177` |
| `automaticallyUpdate` / `includeDevelopmentVersions` / `updatesEnabled` | `false` / `false`(RELEASE) / `true` | Sparkle 更新器 | `:92`, `:95`, `:97`, `:160` |
| `lastMigratorURL` / `patchesApplied` | `nil` / `[]` | 一次性迁移/补丁记录（内部簿记） | `:185`, `:198` |
| `stashManagerStashed` | `{}` | 运行期"窗口 id → stash 动作"映射，不进配置 | `:189` |
| `lastUsedAccentColor1` / `lastUsedAccentColor2` | `.black` | 配色内部状态 | `:193-194` |

---

## 7. 屏幕排序与方向导航算法

坐标约定：所有帧在 **y 轴向上**的 `Rect` 中（`ScreenOrder.swift:44`）。Rust/Windows 的屏幕矩形是 y 向下，**必须先翻转**（例如 `y_up = -y_down - height`，或整体用 `-y`），否则 zShaped 的"上下"和 clockwise 的绕向会反（见 §8）。

### 7.1 `ScreenOrder`（`Loop/Utilities/ScreenOrder.swift:12-54`）

`enum ScreenOrder: Int`：`zShaped = 0`、`clockwise = 1`；显示名 "Z-shaped" / "Clockwise"。`sorted(_:frame:)`：zShaped → 用 `zShapedOrder` 比较器排序；clockwise → `clockwiseOrder`。

**7.1.1 zShaped（`:60-70`）** —— 比较器 `zShapedOrder(a, b)`：

1. 若 `b.maxY <= a.minY` → true（a 整块在 b 之上 ⇒ a 在前）；
2. 若 `a.maxY <= b.minY` → false（a 整块在 b 之下 ⇒ a 在后）；
3. 否则（两者纵向有重叠）→ `a.minX < b.minX`（左者在前）。

无其他阈值常量。**注意**：交错（staggered）排列下这不是全序（源码注释 `:311-315` 明确承认"zShapedOrder can't pick it, as it contradicts itself for staggered screens"），因此结果取决于排序算法本身；移植时应固定一个确定性实现（建议**稳定**排序并写测试样例），不可依赖 Swift `sorted` 的具体实现 —— 列入 §8。

**7.1.2 clockwise（`:88-115`）** —— 逐环取"最外圈"：

1. 若元素数 `<= 2` → 直接用 zShaped 排序（"Two screens cycle the same way whatever order they're in"，`:89-92`）；
2. `remaining = 全部下标`；循环直到 remaining 为空：
   a. `ring = outermostRing(of: remaining, frames:)`；
   b. 若 ring 为空（理论上不会）→ 把剩余按**给定顺序**追加并跳出循环（防死循环，`:101-106`）；
   c. 结果追加 `ring`（按 ring 顺序）；把 ring 内下标从 remaining 移除。

**7.1.3 `outermostRing(of:frames:)`（`:148-342`）**：

1. `screens.count <= 1` → 原样返回；
2. 网格切分：`xs = 这些屏幕全部 minX/maxX 去重后升序`；`ys` 同理；`columns = xs.count − 1`，`rows = ys.count − 1`；
3. `owners[c][r]`：取该格**中点** `((xs[c]+xs[c+1])/2, (ys[r]+ys[r+1])/2)`，返回**第一个**包含该中点的屏幕下标（`screens` 顺序决定归属，重叠时先到先得），没有则 nil；
4. `isSolid[c][r] = owners != nil`；然后**填隙**：反复扫全部空格，若（同 row 左侧有实心**且**右侧有实心）或（同 column 下方有实心**且**上方有实心）→ 标为实心；直到本轮无变化（`:169-188`）。⇒ 轮廓"直跨"屏幕之间的缝隙，不绕进凹口；
5. `screen(behind:of:column,row)`（`:200-236`）：从该格朝给定方向的内侧走，遇到第一个 `owners != nil` 的格时计算"深度"与"尺寸"：
   - `.right`：`outline = ys[row+1]`，深度 = `outline − ys[row+1]`，尺寸 = 该 owner 的 `height`，向内步进 `row -= 1`；
   - `.down`：`outline = xs[column+1]`，深度 = `outline − xs[column+1]`，尺寸 = `width`，步进 `column -= 1`；
   - `.left`：`outline = ys[row]`，深度 = `ys[row] − outline`，尺寸 = `height`，步进 `row += 1`；
   - `.up`：`outline = xs[column]`，深度 = `xs[column] − outline`，尺寸 = `width`，步进 `column += 1`；
   - 若 `深度 < 尺寸 / 2` → 返回该 owner；否则返回 nil（"缝隙小于屏幕该方向尺寸的一半就算只是没对齐，超过就是真缝隙"）。走到边界外返回 nil。
6. 建边：对每个实心格，检查四条边是否邻格为空心，是则生成一条顺时针 `OutlineEdge{from, to, direction, screen: screen(behind:direction, of: c, r)}`：上边 `(c, r+1)→(c+1, r+1)` 方向 `.right`；右边 `(c+1, r+1)→(c+1, r)` 方向 `.down`；下边 `(c+1, r)→(c, r)` 方向 `.left`；左边 `(c, r)→(c, r+1)` 方向 `.up`（`:242-279`）。`Direction.rawValue`：right=0, down=1, left=2, up=3（`:128-130`）。
7. 起点：找**最上面一行**（`row == rows-1`）第一个实心列 `column`，取 `outgoing[Vertex(column, rows)]` 中方向为 `.right` 的边（`:282-287`）；找不到则退化为"原样返回 screens"。
8. 绕行（`:292-309`）：反复 `outline.append(edge)`，在 `edge.to` 处按**右转(1)→直行(0)→左转(3)** 的顺序找下一条出边（`direction = (edge.direction.rawValue + turn) % 4`）；找不到就停；回到起点或 `outline.count > edgeCount` 时停。⇒ 优先右转，保证轮廓贴着单块屏幕走（对角相接时不会跑进另一块）。
9. 起点屏（`first`）：`bounds = 这些屏幕的并集`；`distanceFromTopLeft(s) = (hypot(f.minX − bounds.minX, f.maxY − bounds.maxY), f.minX, −f.maxY)`，取**元组最小**的 `outline` 上屏（`:316-325`）——即离并集左上角最近的屏（同距离比 minX，再比 −maxY，越靠上越小）。
10. `startIndex`（`:327-331`）：先找 `screen == first && direction == .right` 的边中 `from.column` **最小**者；否则找第一条 `screen == first` 的边；否则 0。
11. `ring`：从 `startIndex` 起按 `(startIndex + offset) % outline.count` 遍历整个 outline，把非 nil 且尚未入 ring 的 screen 依次加入（`:333-339`）。⇒ 一块屏即使轮廓经过两次也只出现一次。
12. 返回 `ring`（`frames` 下标数组）。

### 7.2 `ScreenUtility`（`Loop/Utilities/ScreenUtility.swift`）

**7.2.1 `screenContaining(_ window:)`（`:21-64`）**：

1. 只有一个屏幕 → 直接返回该屏（`:24-26`）；
2. 否则 `findScreen(with:screens)`：
   - 遍历屏幕，`screenFrame = screen.displayBounds`；
   - 若 `screenFrame.contains(windowFrame)`（完全包含）→ 立刻返回该屏；
   - 否则求 `intersection` 面积，记下面积最大者（严格 `>`，并列取先出现者）；
3. `findScreen` 为 nil → 返回 `screens.first`（`:28-30`）。

**7.2.2 `nextScreen` / `previousScreen`（`:73-94`）**：

1. `screens = Defaults[.screenOrder].sorted(NSScreen.screens) { $0.frame }`（`:97-99`）；
2. `next`：找当前屏下标 → `index+1` 若越界则 `canRestartCycle ? screens.first : nil`（默认 `canRestartCycle = true`）；
3. `previous`：`index−1` 若越界则 `canRestartCycle ? screens.last : nil`。
   （`Array.next/previous` 用 `firstIndex(of:)`，找不到元素返回 nil，`:196-219`。）

**7.2.3 `targetScreen(for:from:)`（`:102-119`）**：`nextScreen→nextScreen(from:)`、`previousScreen→previousScreen(from:)`、`leftScreen→directionalScreen(.left)`、`rightScreen→.right`、`topScreen→.top`、`bottomScreen→.bottom`、其余 → nil。

**7.2.4 `screen(for action:window:)`（`:121-129`）**：若 `action.direction.willChangeScreen` 且有窗口且 `screenContaining(window)` 成功 → **用窗口自己的屏**（"so where they go doesn't depend on the cursor"）；否则 `useScreenWithCursor ? screenWithMouse : main`。

**7.2.5 `directionalScreen(from:direction:canWrap:)`（`:179-193`）** 委托 `DirectionalNavigationUtility`，参数：`minDirectionalSpan = .points(1)`、`minStackedArea = .percentage(100)`（屏幕永不堆叠，此项不生效）、`frameProvider = \.frame`（`:12-16`）；候选集 `others = 所有 displayID ≠ 当前屏的屏幕`（`:184-185`）。算法（`DirectionalNavigationUtility.swift:69-100`）：

1. `itemsInSpan = filterItemsBySharedSpan(others, axis: direction.axis, currentFrame)`：
   - `axis`：`.left/.right → horizontal`（比较纵向重叠 = Y 交集），`.top/.bottom → vertical`（比较横向重叠 = X 交集）（`:25-30`）；
   - `sharedSpan = min(cur.maxY, other.maxY) − max(cur.minY, other.minY)`（horizontal）或 X 版（vertical）（`:139-144`）；
   - 若 `sharedSpan == other 在该轴的长度` → 保留（完全包含，`:146-155`）；
   - 否则 `minDirectionalSpan` 为 `.points(p)` → 保留条件 `sharedSpan > p`（即 > 1 点）（`:157-165`）；`.percentage` 分支此处不适用。
2. **直接邻居**：在 `itemsInSpan` 中保留"中心点确实在目标方向"的项（`.left: otherCenter.x < curCenter.x`、`.right: >`、`.top: otherCenter.y < curCenter.y`、`.bottom: >`），取**中心欧氏距离最小**者（`:206-237`）；
3. 若没有直接邻居：`canWrap == false` → nil；否则**环绕**：`furthestItemInDirection(in: itemsInSpan.isEmpty ? others : itemsInSpan, direction: direction.flipped)`（`:92-99`）：
   - flipped `.left` → `items.min { $0.minX < $1.minX }`（最左）；flipped `.right` → `items.max { $0.maxX < $1.maxX }`（最右）；flipped `.top` → `min { $0.minY < $1.minY }`（最下）；flipped `.bottom` → `max { $0.maxY < $1.maxY }`（最上）（`:244-258`）。
   - 例：想往右但没有右侧屏 → flipped 为 `.left` → 取最左屏（实现"绕一圈"）。
   - 注意：整个 `others` 集合为空时 `furthestItemInDirection` 返回 nil（单屏情形）。

**7.2.6 `actionAfterScreenSwitch(for:from:)`（`:131-169`）**：

1. 常量 `screenSwitchingCustomActionName = "autogenerated_screen_switching_action"`（`:134`）；
2. 条件（三条全满足才复用旧动作，`:136-140`）：
   - `WindowRecords.getCurrentAction(for: window)` 非 nil（窗口有记录的上一个动作）；
   - 该动作 `getName() != "autogenerated_screen_switching_action"`（不是自动生成的占位动作）；
   - 该动作 `!forceProportionalFrameOnScreenChange`（即：`!willCenter && !willManipulateExistingWindowFrame`，见 §2.2）。
   → 满足则**原样返回该动作**；
3. 否则按比例重建：
   - `currentFrame = window.frame`；
   - `windowScreen = screenContaining(window) ?? currentScreen`（"测量在窗口实际所在的屏上"，`:144-146`）；
   - `adjustedBounds = PaddingConfiguration.getConfiguredPadding(for: windowScreen).applyToBounds(windowScreen.cgSafeScreenFrame, screen: windowScreen)`（含外边距与（除非 `ignoreNotch`）刘海扣减，`PaddingConfiguration.swift:39-55`）；
   - 比例：`px = (cur.minX − bounds.minX)/bounds.width`、`py = (cur.minY − bounds.minY)/bounds.height`、`pw = cur.width/bounds.width`、`ph = cur.height/bounds.height`；
   - 返回 `WindowAction(.custom, name: screenSwitchingCustomActionName, unit: .percentage, width: pw*100, height: ph*100, xPoint: px*100, yPoint: py*100, positionMode: .coordinates, sizeMode: .custom)`（`anchor` 与 `cycle` 为 nil）。
4. 该动作的英文显示名不会出现在 UI（`getName()` 返回 name 字段因为我们显式设了 name 且 `hasCustomizableName` 对 custom 为真）。

---

## 8. 待确认问题清单

1. **y 轴方向**：本文所有几何算法（`ScreenOrder`、`ScreenUtility`、`DirectionalNavigationUtility`）都假定 y 向上的 `Rect`（`ScreenOrder.swift:44` 注释）；Windows 的 `RECT`/`MONITORINFO.rcMonitor` 是 y 向下。必须明确"翻转发生在哪一层"（建议在读取监视器信息时一次性翻成 y 向上，`Window.frame` 的语义与 macOS 保持一致），否则 zShaped 上下与 clockwise 绕向都会反。**需拍板**。
2. **`radialMenuAngle` 的角度符号**：§2.3 推出的式子在 y 向上的归一化空间里 `0°=右、+90°=上`；但 `GestureBinding.Kind.radialMenuAngle` 是 `swipeRight=0、swipeUp=−90、swipeDown=90、swipeLeft=180`（`GestureBinding.swift:72-80`），两者符号约定相反。需对照 `Radial Menu/` 的绘制代码（`DirectionSelectorSquareSegment.swift:19-27` 用 `angle ± 22.5°`）确认究竟哪套是"UI 角度"，并确认 `ComputedFrame.normalized` 所在 bounds 的 y 方向（`ResizeContext.bounds` 未在本稿范围内核实）。
3. **Swift 合成 Codable 的枚举 JSON 形态**：`GestureBinding.kind == .radialMenu` 写成 `{"radialMenu":{}}`、`action == .radialMenuActions` 写成 `{"radialMenuActions":{}}`、`action == .singleAction(t)` 写成 `{"singleAction":{"_0":t}}` 是按 Swift 5.5+ 合成规则推断的，**未在本仓库内找到实测样本**（`RadialMenuBinding` 用自定义 `CodingKeys` 是确定的）。建议实现前先跑一次 macOS 侧 JSON dump 核对，再定 Rust 的 serde 形态。
4. **`Defaults.Serializable` 的实际落盘形态**：`animationConfiguration`、`screenOrder`、`accentColorMode` 是 `Int + Defaults.Serializable`（非 `Codable`），`previewBackgroundStyle`、`previewStartingPosition`、`stash…` 是 `String + Defaults.Serializable`，`Color` 类值（`customAccentColor`、`gradientColor`、`lastUsedAccentColor*`）走 Defaults 的 Color 桥接。它们在 UserDefaults 里的**确切编码**（rawValue vs JSON data vs plist）本稿按"Int/String 用 rawValue"假设；`Color` 的形态完全未知 → 已从 §6 的 JSON 中省略。需确认。
5. **`TriggerConfiguration.canMatch` 的修饰键判定**（`KeybindResolver.swift:36-42`）：按代码字面，当 `sideDependent == true` 且触发器只含**单侧**修饰键（如仅 `LeftShift`）时，动作键里出现**同侧**该修饰键（如 `[LeftShift, A]`）仍会通过 `canMatch`（因为 `pairs[key]` = `RightShift` 不在触发器里）。但运行时 `actionKeys = pressed − triggerKeys` 会把它剥掉，该键位实际永远匹配不到。这可能是遗漏/有意，**需确认是否按字面实现**（建议实现字面 + 加测试锁定，而不是"顺手修"）。
6. **`zShapedOrder` 非全序时的确定顺序**：交错排列下比较器自相矛盾（`ScreenOrder.swift:311-315` 承认），Swift `sorted` 不稳定 → 无法复现特定顺序。需决定我们的稳定实现（建议：稳定排序 + 文档化 + 固定测试数据），并确认"多屏交错时 Next/Previous Screen 的顺序"是否需要与 macOS 完全一致（若需要，得在 macOS 上采样本）。
7. **clockwise 环起始屏的平局**：`distanceFromTopLeft` 用 `(距离, minX, −maxY)` 元组比较（`:318-321`），完全相同的两屏（不可能但可构造）时依赖遍历顺序；另外 `startIndex` 的 `min { from.column < }` 只在"filter 后前缀"上比较 `from.column`（`:327-331`），若同一屏在轮廓上有多条 `.right` 边，取的是列号最小者而非索引最小者——按字面实现即可，但建议加单测锁定。
8. **`RadialMenuBinding.id` 与内部动作 `id` 不一致**（`RadialMenuBinding.swift:20-24` 不调用 `sharingID`，而 `Keybind.swift:21-36` 会）：影响"同一动作在径向菜单里的 cycle 进度与选中态"，`ActionPickerView` 也因此要用"按名字找重复 + 按槽位加副标题"来区分（`ActionPickerView.swift:157-178`）。需确认这是有意（每槽有独立 id，注释 `RadialMenuBinding.swift:11-13`）还是历史遗留；Rust 侧建议**照抄**（径向槽不共享动作 id），但要写进测试。
9. **Space/Desktop 动作在 Windows 的映射**：`MoveToSpace*` / `SwitchToSpace*` / `nextSpace` / `previousSpace`（共 36 个变体）依赖 Mission Control 桌面与私有 SkyLight API（`DockWindowMover.swift:116-119`、`SkyLightToolBelt.swift:513-514`，编号范围写死 `1...16`）。Windows 的对应物（虚拟桌面 COM API / `IVirtualDesktopManager`）能力有限且不支持"移动窗口到指定编号桌面"。需决定：保留变体但运行时报错、映射到虚拟桌面、还是从选择器隐藏。本稿保留全部 113 个变体的数据模型。
10. **`trigger` 默认值**（§5.2）：`LeftAlt` 与 Windows 系统快捷键（Alt+Space 系统菜单、Alt+Left/Right 导航）冲突；备选 `LeftShift` / 组合触发器。需产品决策，同时决定是否顺带改默认 `maximize` 的键位。
11. **`excludedApps` 的值类型是 `[URL]`**（`Defaults+Extensions.swift:88`），macOS 用文件 URL 表示应用；Windows 应改用什么标识（可执行文件绝对路径 / AUMID / 进程名）需确认，本稿在 JSON 中给了空数组。
12. **`F13`–`F20`、`kVK_MissionControl/Dictation/Spotlight/DoNotDisturb/Globe_Emoji/Placeholder`（`CGKeyCode+Extensions.swift:97-141`）**：Windows 只有 F1–F24 与无等价物；若沿用"默认键位表以外的功能键要能被捕获"，需确认是否把 F21–F24 也纳入（已按 F24 建议）。
13. **`useScreenWithCursor` / `screenWithMouse` / `main` 的 Windows 定义**（`ScreenUtility.swift:128`）：Windows 没有"主屏"的强概念（有 `MONITORINFOF_PRIMARY`），需确认 `main` 映射到主监视器、`screenWithMouse` 映射到光标所在监视器，以及 `cgSafeScreenFrame`（工作区 vs 全屏）在 Windows 上取 `rcWork` 还是 `rcMonitor`。
14. **未核实项**：`ResizeContext.bounds` / `getTargetFrame()` 的具体定义（§2.3 只用到 `normalized` 的构造式）、`WindowFrameResolver` 如何把 custom 动作（anchor/coordinates/sizeMode/unit）翻成帧——属核心引擎分析员范围，本稿只覆盖枚举与默认值。

---

## 9. 主代理裁决（对 §8 待确认问题 1–14 + 编码取舍的规范决定）

### 9.1 裁决表

| # | 裁决 | 落地要求 |
|---|---|---|
| 1 | **全程 y 向下**（04 §0.2）。`loop-core::geom::Rect` 一律 CG 约定（原点左上、y 向下、物理像素）。`screen_order` / `directional_screen` 用 y 向下重写 03 §7 算法：zShaped = 先按屏幕顶边 y 升序分「行」（同一行阈值沿用源），行内按 x 升序，行间按 y 升序；clockwise = 从最左上屏开始沿外圈视觉顺时针（上边左→右、右边上→下、下边右→左、左边下→上）；directional 用中心向量 + 轴向重叠（无重叠取最近）选择。禁止引入第二套坐标或 flipY 层 | `screen_order.rs` 单测用 5 屏布局（主 (0,0,1920,1080)、右 (1920,0,…)、下 (0,1080,…)、上 (0,-1080,…)、左 (-1920,0,…)）锁定 next/previous/left/right/top/bottom 结果；差异 W-22 |
| 2 | 角度统一以 **05 §3 的鼠标/扇区公式**为准（上方=0°、顺时针增、`index = floor((deg+span/2)/span) mod n`）；`WindowAction::radial_menu_angle` 与 `GestureBinding.kind.radialMenuAngle` 的符号差仅影响 UI 提示，P2 手势实现时再对齐，不阻塞 P0 | `input.rs` 四方向单测（见 05 §12 第 21 条） |
| 3 | **不照搬 Swift 合成 Codable**。v1 使用 02 D7 的干净 schema：显式 `{"type":…}` 标签（见 §9.2）。忽略未知字段（前向兼容），缺失 `id` 时生成 UUID 并回写（04 B-10） | `action.rs`/`bindings.rs` serde 实现；用 §9.2 示例做往返测试 |
| 4 | `Defaults.Serializable` 的枚举：`animationConfiguration` 用 Int 0–4（默认 2）；`screenOrder`/`previewBackgroundStyle`/`previewStartingPosition` 用 camelCase 字符串；`updatesEnabled/automaticallyUpdate/includeDevelopmentVersions` 保留 bool。**颜色/图标/壁纸类键不进 v1 JSON**（`accentColorMode/customAccentColor/useGradient/gradientColor/currentIcon/timesLooped/showDockIcon/notificationWhenIconUnlocked` 省略）；强调色运行时取自 `DwmGetColorizationColor` | `config.rs` 字段清单按 §9.3 |
| 5 | `TriggerConfiguration::can_match` **按源字面实现**（单侧 trigger 修饰键场景的放行照旧），写测试锁定；不做「顺手修」 | `keycode.rs`/`bindings.rs` 单测 |
| 6 | `zShaped` 非全序：用 **稳定排序**（Rust `sort_by` 稳定）+ 固定测试数据 + 文档化；多屏交错时以稳定排序结果为准，不追求与 macOS 采样一致 | `screen_order.rs` 测试 |
| 7 | `clockwise` 平局：严格按 03 §7 算法；最终完全平局时以 `(min_x, min_y, monitor 名字)` 升序打破（确定性） | 单测 |
| 8 | `RadialMenuBinding.id` 与内部动作 id 不共享（**照抄源**：每槽独立 id）；`Keybind` 的 target 共享 keybind id | `bindings.rs` 测试 |
| 9 | 保留全部 113 个 `WindowDirection` 变体（含 `MoveToSpace1..16`/`SwitchToSpace1..16`）。运行时映射按 02 §8：next/previous space 用热键模拟；指定序号按 COM 或返回 `failed`。选择器/`list actions` 照源全部列出（`isRunnableOnItsOwn`） | `direction.rs` 113 变体穷举 |
| 10 | **默认 `triggerKey = ["RAlt"]`**（见 `09 U-01`，覆盖本文件早前的 F24 决定）；默认键位 10 条照源（Space / Return / 方向键 + 方向组合）；不使用 `LeftAlt`，不改 maximize 键位 | `config.rs` 默认值 + 单测断言 `triggerKey==["RAlt"]` |
| 11 | `excludedApps`: `Vec<String>`，元素为**小写 exe 绝对路径**；匹配时也接受仅文件名的条目（大小写不敏感，补 `.exe`） | `config.rs` + `window_list.rs` |
| 12 | 键码集合：字母 A–Z、数字 0–9、F1–F24、方向键、修饰键分左右（LCONTROL/RCONTROL/LSHIFT/RSHIFT/LMENU/RMENU/LWIN/RWIN）、Space/Enter/Tab/Esc/Backspace/Insert/Delete/Home/End/PageUp/PageDown、OEM 标点（`-,`.`/`,`;`,`'`,`[`,`]`,`\`,`=` 及小键盘 0–9/操作符）。不含 macOS 特有键（fn/Globe/MissionControl 等） | `keycode.rs` 全表 + 名称往返测试 |
| 13 | `main` = 主监视器（`MONITORINFOF_PRIMARY`）；`screenWithMouse` = 光标所在监视器；屏幕可用区 `cgSafeScreenFrame` ≡ Windows **`rcWork`**；屏幕完整矩形 ≡ `rcMonitor` | `monitor.rs`/`coordinator.rs` |
| 14 | `ResizeContext`/帧换算以 `04` 为准；03 只负责枚举/默认值/排序 | 不重复实现 |

### 9.2 v1 配置 JSON 形状（覆盖草稿 §2.5 示例；实现必须逐字对齐）

```jsonc
// WindowAction（Option 字段为 null 时省略）
{ "id": "<uuid>", "direction": "RightHalf",
  "name": null, "unit": null, "anchor": null, "sizeMode": null,
  "width": null, "height": null, "positionMode": null, "xPoint": null, "yPoint": null,
  "cycle": null }
// custom 示例
{ "id": "<uuid>", "direction": "Custom", "name": "Portrait",
  "unit": 1, "anchor": 8, "sizeMode": 0, "width": 50.0, "height": 80.0,
  "positionMode": 0, "xPoint": null, "yPoint": null, "cycle": null }
// BindingTarget（tag = "type"）
{ "type": "action", "action": { /* WindowAction */ } }
{ "type": "link", "link": { "kind": "keybind", "ref": "maximize" } }   // kind: keybind | gesture | radialMenu；ref = configID 或 UUID 字符串
// CycleStep
{ "id": "<uuid>", "target": { "type": "action", "action": { "direction": "TopHalf", ... } } }
// WindowAction.cycle 元素即 CycleStep；cycle 为 null 或数组
// Keybind
{ "id": "<uuid>", "configID": "maximize", "keys": ["Space"], "bypassTriggerKey": false,
  "target": { "type": "action", "action": { "id": "<uuid>", "direction": "Maximize", ... } } }
// RadialMenuBinding
{ "id": "<uuid>", "configID": "top-cycle", "target": { "type": "action", "action": { ... } } }
// GestureBinding
{ "id": "<uuid>", "configID": null, "fingerCount": 2, "kind": "radialMenu",
  "action": { "type": "radialMenuActions" }, "activationZone": "titlebar" }
{ "id": "<uuid>", "fingerCount": 3, "kind": "swipeLeft",
  "action": { "type": "singleAction", "target": { "type": "action", "action": { ... } } },
  "activationZone": "anywhere" }
// kind 取值：radialMenu | swipeUp | swipeDown | swipeLeft | swipeRight | magnifyOut | magnifyIn
// activationZone：titlebar | anywhere ；keys/triggerKey 均为 §9.1-12 的 KeyCode 名字符串数组
```
- `BindingTarget` 用 `#[serde(tag = "type", rename_all = "camelCase")]`（serde 邻接/内部标签任选但与上例一致）。
- `GestureBinding.action` 同法：`#[serde(tag = "type", rename_all = "camelCase")]`，`RadialMenuActions` 单元变体、`SingleAction { target }`。
- `WindowAction` 未知字段忽略；四个自定义枚举用 Int 码（照 03 §3）。
- 链接解析规则照 03 §4（不链式：A→B 且 B→C 时 A 只解析到 B 自身持有的 action；ref 同时匹配 configID 与 UUID 字符串，大小写不敏感；断链 → 不可运行，`note` 文案按 06 §5）。

### 9.3 v1 `settings.json` 顶层键全集（= `Settings` 结构体字段，顺序随 JSON 对象不限；默认值见 03 §6）

```
version: 1
radialMenuVisibility, radialMenuCornerRadius, radialMenuThickness, radialMenuActions
previewVisibility, previewPadding, previewCornerRadius, previewBorderThickness,
previewUseWindowCornerRadius, previewBackgroundStyle, previewBackgroundEnableBlur,
previewBackgroundAccentOpacity, previewStartingPosition
launchAtLogin, animationConfiguration, windowSnapping, restoreWindowFrameOnDrag,
enablePadding, padding{window,externalBar,top,bottom,right,left,configureScreenPadding},
useScreenWithCursor, resizeWindowUnderCursor, focusWindowOnResize,
animateStashedWindows, stashedWindowVisiblePadding, shiftFocusWhenStashed,
cycleModeRestartEnabled
triggerKey, sideDependentTriggerKey, triggerDelay, doubleClickToTrigger,
middleClickTriggersLoop, enableTriggerDelayOnMiddleClick, cycleBackwardsOnShiftPressed, keybinds
enableGestures, gestures
animateWindowResizes, disableCursorInteraction, ignoreFullscreen,
hideOnNoSelectionForKeybinds, hapticFeedback, enableRadialMenuCustomization,
sizeIncrement, screenOrder, excludedApps
hideOnNoSelectionForGestures, lockRadialMenuToCenter, startHidden, hideMenuBarIcon,
moveCursorWithWindow, paddingMinimumScreenSize, snapThreshold, triggerKeyTimeout,
gestureTitlebarHeight, updatesEnabled, automaticallyUpdate, includeDevelopmentVersions
rightDragGesture（可选 P2 键，09 §U-04 / M6-6；默认 false，缺省按 false 读取）
language（可选 Windows 多语言键，09 §U-12/§U-18；默认 "system"，取值 system 或 14 种语言码；未知值读为 "system"，不重置其余配置）
accentColorMode（可选 Windows 视觉刷新键，09 §U-22；默认 "system"，取值 system / custom）
customAccentColor（可选 Windows 视觉刷新键；默认 "purple"，取值 red / orange / yellow / green / cyan / blue / purple）
```
- `padding` 默认全 0、`configureScreenPadding:false`；`triggerKey:["RAlt"]（09 §3；F24 为向导备选）`；`keybinds` 默认 10 条（03 §6/§10.1 表）；`radialMenuActions` 默认 9 槽（03 §6 / 01 §8.1）；`gestures` 默认 1 条（`fingerCount:2, kind:"radialMenu", action:{"type":"radialMenuActions"}, activationZone:"titlebar"`）。
- `rightDragGesture`（默认 `false`）为 P2 可选增强（09 §U-04）：按住右键移动 ≥ 16px 打开径向菜单、松开应用；< 16px 视为普通右键点击放行；`false` 时不挂钩右键事件（`docs/03` §10 已记）。
- `language`（默认 `"system"`）为 Windows 设置窗口/首次向导的界面语言（`system, ar, de, en, es, fr, it, ja, ko, nl-BE, pl, pt-BR, ru, zh-Hans, zh-Hant`）；`system` 跟随 Windows 默认 UI 语言（`GetUserDefaultUILanguage`），无法匹配时回退英文；缺失/非法值不会触发整份配置重置。daemon 仅透传保存该键，不参与核心动作与自动化输出（`docs/06` 的 JSON/CLI 仍使用英文稳定键名）。
- `accentColorMode`（默认 `"system"`）与 `customAccentColor`（默认 `"purple"`）驱动设置界面、径向菜单/预览叠加层、实时预览与托盘/窗口图标的强调色（09 §U-22）：`system` 读取 Windows 个性化强调色（`HKCU\Software\Microsoft\Windows\DWM\AccentColor`，回退 `DwmGetColorizationColor`/系统高亮色）；`custom` 使用 7 种纯色之一（`red #E5484D`、`orange #F76B15`、`yellow #EAB308`、`green #30A46C`、`cyan #12A594`、`blue #3B82F6`、`purple` 深色 `#B65CEB` / 浅色 `#8B35BD`）。缺失/非法值按各自默认值宽松读取，不重置其余配置；daemon 在设置重载时刷新叠加层强调色。
- **默认 UUID 规则**：`Settings::default()` 为所有默认 id 用固定 UUID 字面量（建议 `00000000-0000-4000-8000-<12 位十进制序号>`，序号按出现顺序自 001 递增；顶层 keybind/radial 用 001–019，cycle 步骤用 101+）。测试需断言默认 keybind/radial 数量与 configID 列表。
- 写盘：默认配置首次运行即写成完整文件（全部键）；之后缺键按默认补全并写回；未知键保留不删除（写回时丢弃并日志，或保留？→ **丢弃并日志**）。

---

## 10. Windows 操作习惯适配修订（以 `09-windows-ux-adaptation.md` 为准）

- **trigger 默认改 `["RAlt"]`**（覆盖 §9.1-10 的 F24 决定）；首次运行向导可选 F24/自定义（09 U-01、U-13）。
- 键位匹配主键改为 **扫描码 + extended**；VK 仅兜底与显示名；`KeyCode` 表需含美式扫描码列（09 U-03、M1-15）。
- `settings.json` 顶层 `version` 校验（09 U-16）：>1 时备份为 `settings.json.unsupported-<ts>` 并以默认配置启动。
- 其余模型/默认值/屏幕排序不变；新增的 `rightDragGesture`（默认 false，P2）为可选额外键，v1 读取时缺省 false。
