# 05 — 输入系统与 UI 规格（正式版 · 经主代理审阅）

> 来源：源码分析员 C 的草稿 `docs/drafts/05-input-ui.md`（1421 行），主代理审阅后固化。正文「待确认问题」裁决见文末 **§12 主代理裁决**，裁决优先。
> 适用读者：M3（daemon/input、overlay、coordinator）、M5（设置窗口、托盘、吸附、Stash 完整）。

# 05 - 输入系统与 UI 规格草稿（源码分析员 C）

> 来源仓库：`MrKai77/Loop`（只读）。下文路径均为该仓库根相对路径，`路径:行号` 指向源码。
> 约定：数值常量全部读自源；标 **P2** 的章节为手势/图标等低优先级参考；标 **【移植建议】** 的是给 Rust 侧的建议，不逐字对应源码。

---

## 1. 键盘触发状态机（KeybindTrigger + KeybindResolver）

### 1.1 事件入口（`Loop/Core/Observers/KeybindTrigger.swift`）

监听器：`ActiveEventMonitor("keybind_trigger", events: [.keyDown, .keyUp, .flagsChanged])`，`onTapDisabled` 触发 `resetInputState()`（`KeybindTrigger.swift:185-197`）。启动前要求 `AccessibilityManager.shared.isGranted`（`:179`）。

`handle(_:)` 完整流水（`:199-265`）：

| 步骤 | 条件 | 结果 |
|---|---|---|
| 1 | `event.isPostedByLoop` | 直接 `.forward`，完全不碰状态（`:201`） |
| 2 | — | `rawKeyCode = event.keyboardEventKeycode`；`fnKeyState.update(type:keyCode:flags:)`（`:203-204`） |
| 3 | — | `keyCode = rawKeyCode.baseKey(isFnPressed: fnKeyState.isPressed)`（`:206`） |
| 4 | — | `filteredFlags = fnKeyState.filteredFlags(event.flags)`：Fn 未被物理按住时剥掉 `maskSecondaryFn`（`:207`） |
| 5 | `type == .flagsChanged` 且 `filteredFlags.keyCodes ⊂ 严格子集 effectiveEventFlags.keyCodes` | `isModifierUp = true`（`:208-209`）→ 事件类型变 `.modifierUp` |
| 6 | — | `isLoopOpen = checkIfLoopOpen()`（`:211`） |
| 7 | — | `isARepeat = rawKeyCode != .kVK_Placeholder && event.keyboardEventAutorepeat == 1`（`:213`）——占位键（Fn/Globe 合成键）每次都是"新按下"，可双击 |
| 8 | — | `effectiveEventFlags = filteredFlags`（`:214`） |
| 9 | `type != .keyUp` | `pressedKeys.dropReleasedKeys { $0.isHeld() }`：丢弃系统已不再按住的键（secure input 吞掉 key-up 时的兜底）（`:217-219`） |
| 10 | `.keyUp` / `.keyDown` | `pressedKeys.release(rawKeyCode)` / `pressedKeys.press(rawKeyCode, as: keyCode, isRepeat: isARepeat)`（`:221-225`） |
| 11 | `specialEventKeys.contains(keyCode)`（`specialEventKeys = [.kVK_Globe_Emoji]`，`:144`） | 取 `canPassthrough = canPassthroughNextSpecialEvent`，随即重置为 `true`，返回 `canPassthrough ? .forward : .ignore`（`:228-232`）。LoopManager 移动过鼠标时会把 `canPassthroughNextSpecialEvent = false`（`,:146-147`）→ 下一次 Globe 事件被吞掉 |
| 12 | `.keyDown → .keyDown`；`.keyUp → .keyUp`；`.flagsChanged → isModifierUp ? .modifierUp : .flagsChanged`；其他 → `nil → .forward`（`:234-240`） |
| 13 | — | `performKeybind(type:isARepeat:pressedKeys: pressedKeys.keys, flags: filteredFlags, isLoopOpen:)`（`:243-249`） |
| 14 | `result == .consume` **或**（`type == .keyDown && isARepeat && pressedKeys.wasConsumed(rawKeyCode)`） | 若为 keyDown 则 `markConsumed(rawKeyCode)`；返回 `.ignore`（吞掉事件）（`:251-255`） |
| 15 | `result != .opening && type == .keyDown && systemKeybindCache.contains(keys)` | `closeLoop(forceClose: true)`（系统快捷键如截图触发时强制关闭 Loop 并放行）（`:259-262`） |
| 16 | 其他 | `.forward`（`:264`） |

`systemKeybindCache`：`CGKeyCode.systemKeybinds` 的快照，TTL `keybindCacheLifetime = .seconds(30)`（`:139-141`、`:409-422`）。

### 1.2 `PressedKeys` 结构（`:51-96`）

```swift
private var keysByCode: [CGKeyCode: CGKeyCode]   // 物理码 -> 逻辑码
private var consumedCodes: Set<CGKeyCode>
var keys: Set<CGKeyCode> { Set(keysByCode.values) }
```

- `press(code, as key, isRepeat:)`（`:57-64`）：三条 guard —— ① `code != .kVK_Placeholder`（占位键不入表，使其仅靠修饰位匹配触发键）；② `keysByCode[code] == nil`（同物理键重复 down 忽略）；③ `!isRepeat || matchingCode(for: code) == nil`（重复事件只有在之前没匹配上时才补记）。通过后 `keysByCode[code] = key`。
- `release(code)`（`:66-71`）：先 `matchingCode(for:)` 找到实际存储的物理码（Fn 会在 key-up 之前改写上报码），移除并清 `consumedCodes`。
- `dropReleasedKeys(isKeyDown:)`（`:74-79`）：遍历 `keysByCode.keys`，若 `!isKeyDown(code) && !isKeyDown(code.baseKey(isFnPressed: true))` 则移除。
- `matchingCode(for:)`（`:91-95`）：先直接命中 `keysByCode[code]`；否则用 `code.baseKey(isFnPressed: true)` 找**任一** base key 相同的已按下项 → 左右修饰键/Fn 改写都不会丢键。
- `markConsumed` / `wasConsumed`（`:81-89`）均经 `matchingCode` 归一化。

### 1.3 `Selection` / `DelayedSelection`

`Selection`（`:98-106`）：`action: WindowAction`、`reverseCycleWithShift: Bool`、`bypassedKeys: Set<CGKeyCode>?`。
`hasReleasedBypassKeys(pressedKeys)` = `bypassedKeys.map { !$0.isSubset(of: pressedKeys) } ?? false`。

`DelayedSelection`（`:108-123`）：
- `replacing(with:)`：新 selection 非 bypassed（`bypassedKeys == nil`）→ 整体替换；否则保留 fallback（原 selection 若非 bypassed，或沿用已有 `normalFallback`）。
- `afterRelease(pressedKeys:triggerIsHeld:)`：若释放了 bypass 键 → `triggerIsHeld && normalFallback != nil` 时换成 `normalFallback`，否则返回 `nil`（取消延迟开启）；未释放则原样返回。

### 1.4 `FnKeyState`（`Loop/Core/Observers/Helpers/FnKeyState.swift`，**macOS 特有，Windows 可忽略/等价替换**）

- `update(type:keyCode:flags:)`（`:19-25`）：仅当 `type == .flagsChanged && keyCode == .kVK_Function` 时 `isPressed = flags.contains(.maskSecondaryFn)`；否则若 flags 不含 `maskSecondaryFn` → `isPressed = false`。原因（注释 `:13-15`）：macOS 会在方向键/F 键/Apple 顶排键上附加 `maskSecondaryFn`，不能只看 flags 判定 Fn 是否真的按住。
- `filteredFlags`（`:33-35`）：`isPressed ? flags : flags.subtracting(.maskSecondaryFn)`。
- `reset(isPressed: Bool = false)`（`:38-40`）。
- **Windows 对应**：Windows 无 Fn 虚拟键语义，也无 `maskSecondaryFn` 污染；可直接令 `FnKeyState` 恒为 `isPressed = false` 并让 `filteredFlags` 恒等返回，`kVK_Function` / `kVK_Globe_Emoji` / `kVK_Placeholder` / `baseKey(isFnPressed:)` 等价为恒等映射。左右修饰键区分逻辑（`baseModifier`、`isModifierOnRightSide`）在 Windows 上依然适用（L/R Shift、Ctrl、Alt、Win 可区分），建议保留 side-dependent 能力。

### 1.5 `KeybindResolver`（`Loop/Core/Observers/Helpers/KeybindResolver.swift`，纯函数）

**`EventType`**（`:12-17`）：`keyDown`、`keyUp`、`flagsChanged`、`modifierUp`。

**`TriggerConfiguration`**（`:19-44`）：
- 字段：`keys: Set<CGKeyCode>`（触发键，含修饰）、`isSideDependent: Bool`（= `Defaults[.sideDependentTriggerKey]`）。
- `normalizedKeys`（`:23-25`）：`isSideDependent ? keys : keys.baseModifiers`。
- `pressedKeys(_ keys:, modifiers:)`（`:27-29`）：`keys ∪ (isSideDependent ? modifiers : modifiers.baseModifiers)`。
- `canMatch(_ actionKeys:)`（`:31-43`）：
  1. `actionKeys != actionKeys.baseModifiers` → false（动作键本身不允许左右不敏感）；
  2. `!isSideDependent` → `actionKeys.isDisjoint(with: normalizedKeys)` 才可匹配（动作键不能复用触发键）；
  3. side-dependent → 左右配对表 `{Shift↔RightShift, Control↔RightControl, Option↔RightOption, Command↔RightCommand}`；拒绝条件：存在 key ∈ actionKeys 使得 `keys.contains(key)` 且（`pairs[key]` 为空 **或** `keys` 也含对应键）。

**`Input`**（`:46-56`）：`eventType`、`isRepeat`、`pressedKeys`、`modifierKeys`、`trigger`、`isLoopOpen`、`isOpeningFromKeybind = false`、`actionsByKeybind: [Set<CGKeyCode>: WindowAction]`、`bypassedActionsByKeybind: [Set<CGKeyCode>: WindowAction]`。

**`Effect`**（`:58-65`）：`.none` / `.open(action:, overrideExistingTriggerDelayAction: Bool)` / `.close(force: Bool)`。
**`Handling`**（`:67-73`）：`.forward` / `.consume` / `.opening` / `.consumeIfLoopOpens`（后者注释原文：直到 trigger delay 或双击打开 Loop 之前，该键照常输入）。
**`Decision`**（`:75-80`）：`effect`、`handling`、`isBypassedKeybind = false`、`notifyDoubleClickKeyUp = false`。

**`resolve(_:)` 分支顺序（不可重排）**（`:85-143`）：

```
allPressedKeys  = trigger.pressedKeys(pressedKeys, modifiers: modifierKeys)
triggerKeys     = trigger.normalizedKeys
containsTrigger = allPressedKeys ⊇ triggerKeys
actionKeys      = (allPressedKeys − triggerKeys).baseModifiers
allPressedKeysBaseModifiers = allPressedKeys.baseModifiers

(1) 若 (isLoopOpen || isOpeningFromKeybind) && pressedKeys.contains(.kVK_Escape)
      → effect .close(force: true), handling .consume        (:92-97)
(2) releasedLastKey = !isLoopOpen && !isOpeningFromKeybind && allPressedKeys.isEmpty   (:99)
(3) 若 eventType == .keyUp
      → effect .none, handling .forward, notifyDoubleClickKeyUp = releasedLastKey      (:101-103)
      （key-up 永不匹配动作，避免"松开复合键时触发其子集"）
(4) 若 isLoopOpen && eventType != .keyDown && !containsTrigger
      → effect .close(force: false), handling .forward                                 (:105-107)
(5) 若 eventType != .modifierUp && containsTrigger && actionsByKeybind[actionKeys] 命中
      → actionDecision(action, isRepeat: isRepeat)                                     (:109-114)
(6) 若 eventType != .modifierUp && bypassedActionsByKeybind[allPressedKeysBaseModifiers] 命中
      → actionDecision(action, isRepeat: isRepeat, isBypassedKeybind: true)            (:116-122)
(7) 若 containsTrigger：
      若 eventType != .modifierUp && allPressedKeys == triggerKeys
        → effect .open(action: WindowAction(.noSelection), overrideExistingTriggerDelayAction: !isRepeat)
          handling .opening                                                            (:124-133)
    else（!containsTrigger）：
      → effect .close(force: false), handling .forward,
        notifyDoubleClickKeyUp = (eventType == .modifierUp && releasedLastKey)         (:134-140)
(8) 兜底 → effect .none, handling .forward                                             (:142)
```

**`actionDecision(_:isRepeat:isBypassedKeybind:)`**（`:145-161`）：
```
shouldActivate = !isRepeat || (action.direction != .cycle && action.allowsRapidRepeat)
effect         = shouldActivate ? .open(action:, overrideExistingTriggerDelayAction: true) : .none
handling       = .consumeIfLoopOpens
isBypassedKeybind = 入参
```
其中 `allowsRapidRepeat`（`Loop/Window Management/Window Action/WindowAction.swift:206-208`）= `willManipulateExistingWindowFrame || direction.willFocusWindow`；`willManipulateExistingWindowFrame`（`:191-200`）= `willAdjustSize || willShrink || willGrow || willMove`。

依赖键表来源（`Loop/Window Management/Window Action/WindowActionCache.swift`）：
- `Snapshot`（`:21-30`）：`triggerKey`、`isTriggerSideDependent`、`actionsByKeybind`、`backwardCycleKeys`、`bypassedActionsByKeybind`、`keysByActionID`、`linkResolver`。
- 构建（`:90-142`）：排除 `Keybind.conflictingIDs`（同键冲突的 keybind 全部禁用，`:97-105`）与 `isMatchable == false`；**普通** keybind 以 `binding.keys`（不含触发键）为键（`:112-115`）；**bypass** keybind 以 `binding.keys`（已含修饰）为键（`:117-120`）；当 `cycleBackwardsOnShiftPressed && !triggerKey.baseModifiers.contains(.kVK_Shift)` 时，为每个 `direction == .cycle` 的普通 keybind 追加 `keys ∪ {Shift}` 条目并记入 `backwardCycleKeys`，若该组合已被显式占用则跳过（`:122-134`）。

### 1.6 `performKeybind`（`KeybindTrigger.swift:294-354`）

1. `snapshot = WindowActionCache.shared.snapshot`（`:301`）；`trigger = TriggerConfiguration(keys: snapshot.triggerKey, isSideDependent: snapshot.isTriggerSideDependent)`（`:302`）。
2. `allPressedKeys = trigger.pressedKeys(pressedKeys, modifiers: flags.keyCodes)`（`:303`）。
3. **释放时更新延迟定时器的起始动作**（仅 `type == .keyUp || type == .modifierUp`，`:304-310`）：
   `triggerKeys = trigger.normalizedKeys`；`triggerIsHeld = !triggerKeys.isEmpty && triggerKeys ⊆ allPressedKeys`；
   `triggerDelayTimer.updateStartingAction { pending in pending.afterRelease(pressedKeys: allPressedKeys.baseModifiers, triggerIsHeld: triggerIsHeld) }`。
4. `decision = KeybindResolver.resolve(Input(..., isLoopOpen:, isOpeningFromKeybind: checkIfOpeningFromKeybind(), actionsByKeybind: snapshot.actionsByKeybind, bypassedActionsByKeybind: snapshot.bypassedActionsByKeybind))`（`:311-323`）。
5. `decision.notifyDoubleClickKeyUp` → `doubleClickTimer.handleKeyUp()`（`:324-326`）。
6. `shouldConsumeKey = (decision.handling == .consumeIfLoopOpens)`（`:327`）。
7. 分支（`:328-351`）：
   - `.none`：若 `shouldConsumeKey` → 返回 `checkIfLoopOpen() && !checkIfLoopHasNoWindow() ? .consume : .opening`（"若 Loop 已开且已有窗口则吞键，否则先放行"）；否则落到末尾 `decision.handling`（`.forward`/`.consume`）。
   - `.open(action, overrideExistingTriggerDelayAction)`：
     - `actionKeys = allPressedKeys.subtracting(trigger.normalizedKeys).baseModifiers`（`:334`）
     - `selection = Selection(action:, reverseCycleWithShift: !decision.isBypassedKeybind && snapshot.backwardCycleKeys.contains(actionKeys), bypassedKeys: decision.isBypassedKeybind ? allPressedKeys.baseModifiers : nil)`（`:335-339`）
     - `shouldConsume = openLoop(selection, isRepeat:, overrideExistingTriggerDelayTimerAction:, waitForAcceptance: shouldConsumeKey)`（`:340-345`）
     - 若 `shouldConsumeKey` → 返回 `shouldConsume ? .consume : .opening`（`:346-348`）
   - `.close(force)` → `closeLoop(forceClose: force)`（`:349-350`），随后返回 `decision.handling`。

### 1.7 `openLoop`（`:357-382`）与 `checkIf*` 回调语义

```
isLoopOpen = checkIfLoopOpen()
若 !isLoopOpen：
  (a) 若 doubleClickToTrigger && !triggerDelayTimer.isActive &&
         !doubleClickTimer.handleKeyDown(keybindID: selection.bypassedKeys == nil ? nil : selection.action.id,
                                        isRepeat: isRepeat)
      → return false                                (:365-368)
      （开启双击模式时，第一次"快速按下-松开"不打开；第二次命中才继续）
  (b) 若 useTriggerDelay（= Defaults[.triggerDelay] > 0.1，:149）
      → startTriggerDelayTimer(startingAction:overrideExistingTriggerDelayTimerAction:); return false   (:370-376)
request = waitForAcceptance && (!isLoopOpen || checkIfLoopHasNoWindow()) ? KeybindOpenRequest() : nil    (:379)
openCallback(selection, request)                                                                        (:380)
return request?.waitForAcceptance() ?? isLoopOpen                                                       (:381)
```

- `checkIfLoopOpen`（`:129,211,363`）：Loop 是否处于打开状态 → 供 `resolve` 的 `isLoopOpen`、`.consumeIfLoopOpens` 判定、`openLoop` 分支使用。
- `checkIfLoopHasNoWindow`（`:130,331,379`）：Loop 已开但当前没有目标窗口 → 影响是否吞键（`.consume` vs `.opening`）以及是否创建 `KeybindOpenRequest`。
- `checkIfOpeningFromKeybind`（`:131,319`）：Loop 正处于"由 keybind 触发的开启动画/过程"中 → 与 `isLoopOpen` 一起参与 Escape 关闭判定和 `releasedLastKey` 计算。回调实现位于 LoopManager（本任务未读，见 §11）。
- `KeybindOpenRequest`（`:14-45`）：三态（pending/accepted/rejected）+ `DispatchSemaphore`；`waitForAcceptance(until: .now() + .milliseconds(50))` —— **超时 50 ms**，超时后 `reject()`，返回 `state == .accepted`。即事件 tap 最多阻塞 50 ms 等 Loop 决定是否接收该键。
- `closeLoop(forceClose:)`（`:384-390`）：`triggerDelayTimer.cancel()`；`forceClose` 时 `doubleClickTimer.reset()`；`closeCallback(forceClose)`。
- `startTriggerDelayTimer`（`:392-407`）：已有活动定时器时，只在 `overrideExistingTriggerDelayTimerAction == true` 时 `updateStartingAction { $0.replacing(with: startingAction) }`；否则新建 `handleTrigger(startingAction: DelayedSelection(selection:))`。
- `resetInputState`（`:273-284`）：`triggerDelayTimer.cancel()`、`doubleClickTimer.reset()`、`inputInterruptedCallback()`（键盘 tap 停止上报时通知 Loop 层）、清空 `pressedKeys`/`effectiveEventFlags`/`fnKeyState`、`canPassthroughNextSpecialEvent = true`。`stop()`（`:267-271`）也调用它。

### 1.8 `TriggerDelayTimer`（`Helpers/TriggerDelayTimer.swift`）

- `handleTrigger(startingAction:delay: .seconds(Defaults[.triggerDelay]))`（`:48-64`）：生成新 UUID，取消旧 task，起 `Task.sleep(delay)`，醒来后校验 `pending.id == id` 才 `openCallback(action)`，并把 pending 置 nil。
- `updateStartingAction(_ update: (Action) -> Action?)`（`:67-78`）：返回 nil 则取消并清空；否则仅替换 action（**不重启定时器**）。
- `cancel()` = `updateStartingAction { _ in nil }`（`:81-83`）；`isActive` = pending != nil（`:29`）。
- 触发键 keybind 侧传入 `DelayedSelection<Selection>`，超时后 `openCallback(pending.selection, nil)`（`KeybindTrigger.swift:151-153`，无 `KeybindOpenRequest`）。

### 1.9 `triggerKeyTimeout`

`TriggerKeyTimeoutTimer`（`Helpers/TriggerKeyTimeoutTimer.swift`）：
- `timeout = Defaults[.triggerKeyTimeout]`（CGFloat，默认 `0`）（`:19`，`Loop/Extensions/Defaults+Extensions.swift:166`）。
- `start()`（`:37-49`）：`guard timeout > 0 else { return }`；先 `cancel()`；sleep `timeout` 秒后若非取消 → `closeCallback(false)`（非强制关闭）并 `cancel()`。
- `cancel()`（`:52-55`）。`isActive`（`:22`）。**当前设置界面没有任何控件暴露此键**（仅在 `Keybinds` 相关视图中未出现），见 §11。

### 1.10 双击判定 `DoubleClickTimer`（`Helpers/DoubleClickTimer.swift`）

- `doubleClickInterval = min(NSEvent.doubleClickInterval, 0.4)`（`:25-27`，硬上限 0.4 s）。
- `handleKeyDown(keybindID:isRepeat:now:)`（`:35-44`）：`isRepeat` → 直接 `false`；记录 `lastPress = (now, keybindID)`；仅当 `lastRelease` 存在、`lastRelease.keybindID == keybindID`、且 `now − lastRelease.time < interval` → 清 `lastRelease` 并返回 `true`。
- `handleKeyUp(now:)`（`:49-58`）：若 `lastPress` 存在且 `now − lastPress.time < interval` → `lastRelease = (now, lastPress.keybindID)`；否则 `lastRelease = nil`；最后 `lastPress = nil`（长按会取消双击序列）。
- `reset()`（`:60-63`）。
- 调用点：`openLoop` 的 `handleKeyDown`（`KeybindTrigger.swift:366`）；`performKeybind` 的 `handleKeyUp`（`:324-326`）；`MiddleClickTrigger`（`MiddleClickTrigger.swift:71,79-81`）。
- 按此语义：**按下 + 松开都必须很快（< 0.4 s），且两次触发必须来自"同一个 trigger 或同一个 bypass keybind"**（`keybindID` 为 nil 表示触发键，非 nil 表示该 bypass keybind 的 `action.id`）（`:16,38-40`）。

### 1.11 bypassTriggerKey 行为

- 数据侧（`Loop/Window Management/Window Action/Bindings/Keybind.swift`）：`effectiveKeys(triggerKey:)` = `bypassTriggerKey ? keys : triggerKey.union(keys)`（`:106-108`）；`isMatchable` 在 bypass 模式下要求 `keys == keys.baseModifiers`（`:127-131`）；`conflictKey` 见 `:115-125`。
- 设置界面（`KeybindItemView.swift:44-47`）：`!keybind.bypassTriggerKey` 时才显示"触发键图标 + 加号"的前缀指示器。
  - `switchToBypassMode()`（`:71-74`）：`keys = triggerKey.baseModifiers ∪ keys`；`bypassTriggerKey = true`。
  - `restoreStandardMode()`（`:65-68`）：从 keys 里剔除 triggerKey 的 baseModifier；`bypassTriggerKey = false`。
  - `clearKeybind()`（`:77-80`）。
  - 右键菜单（`:101-110`）："Unlink Trigger Key"/"Link Trigger Key" + "Clear Keybind"。
- 运行期（`KeybindResolver`）：bypass keybind 走分支 (6)：以 `allPressedKeysBaseModifiers` 直接查 `bypassedActionsByKeybind`，**与触发键无关**（无需含触发键即可触发），并置 `isBypassedKeybind = true`；对应 `Selection.reverseCycleWithShift` 恒为 `false`、`bypassedKeys` 记录当时按下的全部 base 修饰键（`KeybindTrigger.swift:337-338`），并在释放时通过 `DelayedSelection.afterRelease` 决定是否回落。
- 录制校验（`Keycorder.swift:212-219`）：bypass 模式下必须至少包含一个修饰键。

### 1.12 【移植建议】Rust 侧纯函数接口

```rust
// ---------- 建议放在 crates/input/src/keybind.rs ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EventType { KeyDown, KeyUp, FlagsChanged, ModifierUp }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Handling { Forward, Consume, Opening, ConsumeIfLoopOpens }

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Effect {
    None,
    Open { action: WindowAction, override_existing_trigger_delay_action: bool },
    Close { force: bool },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Decision {
    pub effect: Effect,
    pub handling: Handling,
    pub is_bypassed_keybind: bool,
    pub notify_double_click_key_up: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TriggerConfiguration { pub keys: BTreeSet<u16>, pub is_side_dependent: bool }

#[derive(Clone, Debug)]
pub struct ResolveInput {
    pub event_type: EventType,
    pub is_repeat: bool,
    pub pressed_keys: BTreeSet<u16>,          // 逻辑键码（已处理 Fn/左右归一）
    pub modifier_keys: BTreeSet<u16>,
    pub trigger: TriggerConfiguration,
    pub is_loop_open: bool,
    pub is_opening_from_keybind: bool,
    pub actions_by_keybind: BTreeMap<BTreeSet<u16>, WindowAction>,
    pub bypassed_actions_by_keybind: BTreeMap<BTreeSet<u16>, WindowAction>,
}

/// 与 KeybindResolver.resolve 一一对应的纯函数：无状态、可单测
pub fn resolve(input: &ResolveInput) -> Decision;

// ---------- 对外入口：一条底层键盘事件 -> 多个决策 ----------

pub struct LoopState {
    pub is_open: bool,
    pub has_no_window: bool,
    pub is_opening_from_keybind: bool,
}

#[derive(Clone, Debug)]
pub struct KeyEventInput<'a> {
    pub raw_key_code: u16,
    pub kind: RawKeyKind,                 // Down { is_autorepeat: bool } | Up | FlagsChanged { flags: ModifierFlags }
    pub flags: ModifierFlags,
    pub pressed_keys: &'a mut PressedKeys,
    pub effective_flags: &'a mut ModifierFlags,
    pub snapshot: &'a KeybindSnapshot,
    pub loop_state: LoopState,
    pub can_passthrough_next_special_event: &'a mut bool,
}

#[derive(Clone, Debug)]
pub enum TriggerDecision {
    /// 事件是否允许透传到系统/前台应用（对应 ActiveEventMonitor 的 .forward / .ignore）
    EventHandling(Handling),
    /// 立即打开 Loop（可能带延迟定时器）
    Open { selection: Selection },
    /// 延迟 N 毫秒后打开（triggerDelay > 0.1 时）
    ScheduleDelayedOpen { selection: DelayedSelection },
    /// 关闭 Loop
    Close { force: bool },
    /// 通知双击计时器按下/松开
    DoubleClickPress { keybind_id: Option<Uuid>, is_repeat: bool },
    DoubleClickRelease,
    /// 取消待触发的延迟打开
    CancelDelayedOpen,
    /// 更新延迟定时器的起始动作
    UpdateDelayedOpen { trigger_is_held: bool, pressed_base_modifiers: BTreeSet<u16> },
    /// 输入被打断（tap 失效 / stop）
    InputInterrupted,
    /// 键被判定为"已消费"（供后续重复事件吞掉）
    MarkConsumed(u16),
}

/// 建议签名：一条事件产出 0..n 个决策，调用方按序执行
pub fn process_key_event(input: KeyEventInput<'_>) -> Vec<TriggerDecision>;
```

建议把 `PressedKeys`、`FnKeyState`、`DoubleClickTimer`、`TriggerDelayTimer` 也做成显式状态机（`PressedKeys` 保留 `keys_by_code: BTreeMap<u16,u16>` + `consumed_codes: BTreeSet<u16>`），避免任何全局可变状态。

---

## 2. 按住 trigger：key-up 关闭 / 重复按键推进 cycle

从 `performKeybind`（`KeybindTrigger.swift:294-354`）与 `resolve` 归纳：

1. **按键按下即打开，按住期间不关闭。** 触发键单独按下（`allPressedKeys == triggerKeys`，非 `modifierUp`、非 `isRepeat` 覆盖问题见下）→ `Effect::open(action: WindowAction(.noSelection), overrideExistingTriggerDelayAction: !isRepeat)`，`handling = .opening`（`KeybindResolver.swift:124-133`）。动作状态随后由 `MouseInteractionObserver`（§3）或后续按键/手势推进。
2. **按键松开 / 触发键不再被包含 → 关闭。** 两条路径：
   - `isLoopOpen && eventType != .keyDown && !containsTrigger` → `.close(force: false)`（`:105-107`）；
   - 非 keyUp/keyDown 事件（即 `flagsChanged`/`modifierUp`）且 `!containsTrigger` → `.close(force: false)`，并在 `modifierUp && releasedLastKey` 时顺带 `notifyDoubleClickKeyUp`（`:134-140`）。
   - 纯 `keyUp` **永不匹配动作**（`:101-103`），所以松开一个复合键的最后一个键不会误触发其子集 keybind。
3. **Escape 强制关闭。** `(isLoopOpen || isOpeningFromKeybind) && pressedKeys.contains(.kVK_Escape)` → `.close(force: true)` + `handling = .consume`（`：92-97`），且强制关闭会 `doubleClickTimer.reset()`（`KeybindTrigger.swift:386-388`）。
4. **重复按键（auto-repeat）规则**（`actionDecision`，`KeybindResolver.swift:145-161`）：
   - `isRepeat == false` → 正常激活；
   - `isRepeat == true` → 仅当 `direction != .cycle && allowsRapidRepeat` 才激活；
   - 因此 **cycle 动作在重复按键时不会被 KeybindTrigger 反复触发**；`larger/smaller/grow*/shrink*/move*/focus*` 等 `allowsRapidRepeat` 动作会被重复触发。
   - 重复事件还必须在 `isARepeat && pressedKeys.wasConsumed(rawKeyCode)` 时被吞掉（`KeybindTrigger.swift:251-255`）→ 阻止把重复字母打进前台应用。
   - 重复按键的 `overrideExistingTriggerDelayAction = !isRepeat`（`:129`）→ **重复事件不覆盖已有延迟定时器的起始动作**；动作命中时 `actionDecision` 恒为 `true`（`:156`）。
5. **cycle 的推进由 Loop 层负责**（`Loop/Window Management/Window Action/CycleActionCoordinator.swift`）：
   - `shouldRestartAtBeginning(whenEnabled: currentAction: currentParentAction: keybindSequenceOriginAction: in: keys:)`（`:122-144`）：仅当设置开启（`cycleModeRestartEnabled`，默认 `false`）、且不是"在重复更长的 keybind"、且（`currentAction.direction == .noSelection` 或不 `belongs(currentAction, from: currentParentAction, to: cycleAction)`）时回到第一步。
   - `belongs`（`:147-149`）：`parentAction?.id == cycleAction.id && cycleAction.cycleActions?.contains { $0.id == action.id } == true`（链接到同一 stash 的 cycle 共享 id，因此用 parent 区分）。
   - `recordActionTransition`（`:105-120`）：当"当前动作的键"是"下一动作的键"的严格子集时，视为同一 keybind 序列，不更新 `keybindSequenceOriginAction`；否则更新。
   - `isRepeatingLongerKeybind`（`:152-163`）：`keybindSequenceOriginAction?.id == cycleAction.id && !currentKeys.isEmpty && currentKeys ⊂ keys(cycleAction)`。
   - 结论：**"按住较短 keybind + 重复较长 cycle keybind" 时不会重置到首项；松开后重新按下（或动作不属于该 cycle）才会从头开始。**
6. **反向 cycle**：`Selection.reverseCycleWithShift` 仅当 `!isBypassedKeybind && snapshot.backwardCycleKeys.contains(actionKeys)`（`KeybindTrigger.swift:337`）。`backwardCycleKeys` 仅在 `cycleBackwardsOnShiftPressed == true`（默认 `true`）且触发键本身不含 Shift 时生成（`WindowActionCache.swift:122-134`）。
7. **双击模式**：`doubleClickToTrigger == true` 且 `!triggerDelayTimer.isActive` 时，第一次短按（按下+松开都在 0.4 s 内）不打开；第二次同源 press 命中 `handleKeyDown` → 打开（`KeybindTrigger.swift:365-368`、`DoubleClickTimer.swift:35-44`）。长按（按下超过 0.4 s 再松开）会清掉 `lastRelease` 从而取消双击序列。
8. **延迟开启**：`triggerDelay > 0.1` 时按键不会立即打开 Loop，而是在 `triggerDelay` 秒后由定时器调用 `openCallback(selection, nil)`（无 `KeybindOpenRequest`）；期间若 trigger 已在松开事件里释放且没有 `normalFallback`，延迟被取消（`DelayedSelection.afterRelease`）。

---

## 3. 鼠标径向选择（`Loop/Core/Observers/MouseInteractionObserver.swift`）

### 3.1 常量

| 常量 | 值 | 位置 |
|---|---|---|
| `directionalActionDistance` | `50`（pt） | `:14` |
| `noActionDistance` | `10`（pt） | `:15` |
| `unresolvedLinkAction` | `WindowAction(.noAction)`（稳定 ID） | `:40` |
| 边缘补偿 `edgeThreshold` | `1`（pt） | `:187` |
| 采样的鼠标距离阈值（含厚度补偿） | `50 − Defaults[.radialMenuThickness]`（默认厚度 22 → `28`） | `:138` |
| 事件源 | `.mouseMoved`、`.otherMouseDragged`（被动）；`.leftMouseDown`（主动） | `:74-91` |

### 3.2 打开条件 `start(initialMousePosition:)`（`:54-94`）

1. `stop()` 清空状态（`:55`）。
2. `screenBounds = NSScreen.screens.first { $0.frame.contains(initialMousePosition) }?.frame`（`:57`）。
3. 若距屏幕任一有效边的距离 `< 50`（`closeToMinX/MaxX/MinY/MaxY`）→ `shouldAccountForAbsoluteMousePosition = true`（`:61-68`）。
4. 记录 `initialMousePosition`，`latestMousePosition = initialMousePosition`（`:71-72`）。
5. 启动 `PassiveEventMonitor("mouse_movement_monitor", events: [.mouseMoved, .otherMouseDragged], callback: processNewMouseLocation)`（`:74-83`）。
6. 启动 `ActiveEventMonitor("left_click_monitor", events: [.leftMouseDown], callback: activateNextCycleAction)`（`:85-91`）。

`stop()`（`:96-113`）：停两个 monitor，并重置 `previousAngleToMouse = .zero`、`previousDistanceToMouse = .zero`、`pendingRepeatableAction = nil`、`screenBounds = nil`、`shouldAccountForAbsoluteMousePosition = false`、两个鼠标位置 = `.zero`。

### 3.3 每帧计算 `processNewMouseLocation`（`:115-169`，可直接实现的计算步骤）

```
1. if !checkIfLoopOpen() { return }                      // 仅在 Loop 打开时处理
2. current          = computeLatestMousePosition(event)   // 见 3.4
3. angleToMouse     = initialMousePosition.angle(to: current) + .radians(π / 2)
4. distanceToMouse  = initialMousePosition.distance(to: current)
5. if angleToMouse == previousAngleToMouse && distanceToMouse == previousDistanceToMouse { return }
6. previousAngleToMouse = angleToMouse; previousDistanceToMouse = distanceToMouse
7. newAction = nil
8. if distanceToMouse > 50 - radialMenuThickness:                       // (A) 外环 = 方向槽
       if radialMenuActions.count <= 1 {                                 // 单槽：直接 return，不调用 changeAction
           newAction = radialMenuActions.first; return
       }
       actions        = radialMenuActions.dropLast()                     // 去掉中心槽
       span           = 360.0 / actions.count                            // 每个槽的角度
       halfSpan       = span / 2.0
       index          = Int((angleToMouse.normalized().degrees + halfSpan) / span) % actions.count
       newAction      = actions[index]
   else if distanceToMouse > 10:                                         // (B) 内环 = 中心槽
       newAction = radialMenuActions.last
   // (C) distance <= 10 → newAction 保持 nil（= 无选择）
9. resolvedAction = newAction != nil
       ? (newAction.resolvedAction(with: linkResolver) ?? unresolvedLinkAction)
       : WindowAction(.noSelection)
10. if resolvedAction.allowsRapidRepeat:
        if pendingRepeatableAction?.id != resolvedAction.id { changeAction(resolvedAction) }
        pendingRepeatableAction = resolvedAction
    else:
        pendingRepeatableAction = nil
        changeAction(resolvedAction)
```

要点：
- **角度归一**：以 `initialMousePosition` 为原点，"正上方"为 0°，顺时针增长（`+π/2` 补偿 `angle(to:)` 的坐标系）。
- **槽位 index 公式**：`floor((deg_norm + span/2) / span) mod n`，与手势侧 `RadialGestureGeometry.slotIndex`（无 cardinal bias 时）完全一致（§5.3）。
- **10 / 50 阈值**：`>50 − thickness` → 方向槽；`(10, 50 − thickness]` → 中心槽（`radialMenuActions.last`）；`<=10` → 无选择。
- **`allowsRapidRepeat` 动作（larger/smaller/grow*/shrink*/move*/focus*）**：只在"解析后的动作 id 发生变化"时调用 `changeAction`，避免鼠标微动反复重放；其它动作每次鼠标位移都 `changeAction`（含 `.noSelection`）。
- **单槽且外环**：源码在 (A) 的 `guard` 里 `return` 整个 Task，因此不会更新 `changeAction` 或 `pendingRepeatableAction`（细微行为，移植时需确认是否有意为之，见 §11）。

### 3.4 边缘补偿 `computeLatestMousePosition`（`:179-216`）

```
if !shouldAccountForAbsoluteMousePosition || screenBounds == nil {
    latestMousePosition = NSEvent.mouseLocation; return latestMousePosition
}
edgeThreshold = 1; maxOffset = 50
deltaX = event.mouseEventDeltaX; deltaY = event.mouseEventDeltaY
atMinX/atMaxX = |current.x - bounds.minX/maxX| < 1   （atMinY/atMaxY 同理）
resolved = current
if atMinX || atMaxX:
    resolved.x = clamp(latestMousePosition.x + deltaX, bounds.minX - 50, bounds.maxX + 50)
else if atMinY || atMaxY:
    resolved.y = clamp(latestMousePosition.y + deltaY, bounds.minY - 50, bounds.maxY + 50)
latestMousePosition = resolved; return resolved
```
目的（注释 `:171-175`）：macOS 光标被钳制到屏幕边缘后无法继续位移，因此用 event delta 累积出"虚拟位置"，最多超出屏幕 50 pt，刚好够选到方向槽。

### 3.5 左键推进 `activateNextCycleAction`（`:218-245`）

```
1. guard eventSourceStateID == .hidSystemState else { return .forward }   // 只认真实 HID 事件
2. guard checkIfLoopOpen() else { return .forward }
3. if let pendingRepeatableAction {
       advanceSelectedAction(pendingRepeatableAction); pendingRepeatableAction = nil; return .ignore
   }
4. pendingRepeatableAction = nil
5. guard canSelectNextCycleitem() else { return .forward }
6. advanceSelectedAction(nil); return .ignore
```
- 即：**当前悬停的是 `allowsRapidRepeat` 动作 → 左键确认该动作并吞掉点击；否则若当前选中项是 cycle 动作（`canSelectNextCycleitem()`）→ 推进下一个 cycle 步骤并吞掉点击；两者都不成立 → 点击透传（`.forward`，让点击到前台应用）。**
- 回调语义（`:18-21`）：
  - `changeAction: (WindowAction) -> ()` —— 更新 Loop 的当前选中动作（触发预览刷新、动作应用）。
  - `advanceSelectedAction: (WindowAction?) -> ()` —— 传具体动作 = "立即应用这个 repeatable 动作"；传 `nil` = "推进当前 cycle 动作的下一步"。
  - `canSelectNextCycleitem: () -> Bool` —— 当前选中动作是否可继续推进 cycle。
  - `checkIfLoopOpen: () -> Bool`。

---

## 4. 中键触发（`Loop/Core/Observers/MiddleClickTrigger.swift`）

- 配置：`middleClickTriggersLoop = Defaults[.middleClickTriggersLoop]`（默认 `false`，`:21`）；`useTriggerDelay = Defaults[.enableTriggerDelayOnMiddleClick] && Defaults[.triggerDelay] > 0.1`（`:22`）；`doubleClickToTrigger = Defaults[.doubleClickToTrigger]`（`:23`）。
- 监听：`PassiveEventMonitor("middle_click_trigger", events: [.otherMouseDown, .otherMouseUp])`（`:46-51`）。
- 处理（`:63-87`，`Task { @MainActor }`）：
  1. `guard middleClickTriggersLoop else { return }`（`:65-67`）。
  2. 若 `type == .otherMouseDown && mouseEventButtonNumber == 2`（中键）：
     - 若 `doubleClickToTrigger` 且 `!doubleClickTimer.handleKeyDown()` → `return`（需双击）（`:71`）；
     - `useTriggerDelay` → `triggerDelayTimer.handleTrigger(startingAction: .init(.noSelection))`，否则 `openCallback(.init(.noSelection))`（`:73-77`）。
     - 注意：中键触发的动作恒为 `.noSelection`（`:37` 注释），随后由鼠标移动（§3）选择动作。
  3. 否则（`otherMouseUp`，或按钮号非 2 的 otherMouse 事件）：
     - 若 `!checkIfLoopOpen()` → `doubleClickTimer.handleKeyUp()`（只在 Loop 未开时记录松开时刻，用于双击序列）（`:79-81`）；
     - `triggerDelayTimer.cancel()`；
     - `closeCallback(false)`（`:83-84`）。
- 与 keybind 相比的差异：无 `KeybindOpenRequest` 等待、无 `bypassTriggerKey`、无 `triggerKeyTimeout`、不影响事件流（Passive 监视器）。

---

## 5. 手势系统（**P2 参考**）

### 5.1 `GestureBinding` 与冲突（`Loop/Window Management/Window Action/Bindings/GestureBinding.swift`）

- 字段（`:14-20`）：`id`、`configID`、`fingerCount: Int`（默认 `2`）、`kind: Kind?`（默认 `nil`）、`action: Action`（默认 `.singleAction(.action(WindowAction(.noAction)))`）、`activationZone: ActivationZone`（默认 `.titlebar`）。
- `Kind`（`:38-90`）：`radialMenu`（"Both"，同时管 swipe + magnify 打开径向菜单）、`swipeUp/Down/Left/Right`、`magnifyOut`（Pinch，双指靠拢）、`magnifyIn`（Spread，双指分开）。
  - `radialMenuAngle`（`:72-80`）：`swipeUp = −90°`、`swipeRight = 0°`、`swipeDown = +90°`、`swipeLeft = 180°`；`radialMenu`/`magnifyOut`/`magnifyIn` → `nil`。
  - `isDirectionalSwipe`（`:82-89`）：四种 swipe 为 true。
- `ActivationZone`（`:98-115`）：`titlebar`（"Title Bar Only"，图标 `menubar.rectangle`）/ `anywhere`（"Anywhere"，图标 `rectangle.dashed`）。
- **`effectiveActivationZone`（`:137-139`）：`fingerCount <= 2 ? .titlebar : activationZone`** —— 2 指及以下强制只在标题栏起手（对齐 macOS 系统 2 指手势）。
- 默认值（`:212-221`）：单条 `GestureBinding(fingerCount: 2, kind: .radialMenu, action: .radialMenuActions, activationZone: .titlebar)`。
- **冲突**（`:176-207`）：`conflicts(with:)` = `id != other.id && isAssigned && fingerCount == other.fingerCount && kind == other.kind`；`conflictingIDs` 对所有两两冲突的双方都收 ID；`activeGestures(in:)` = `isAssigned && !conflictingIDs.contains(id)`（`:169-172`，冲突双方都**停用**，不是后者覆盖前者）。
- **覆盖径向菜单**（`:185-193`）：`radialMenuOverrideIDs` = 活跃 gestures 中「`kind != .radialMenu` 且其 fingerCount 上存在活跃 `radialMenu`」的 ID（同指数的 swipe/magnify 抢占径向菜单的一个方向）。

### 5.2 识别器装配（`Loop/Core/Multitouch/MultitouchRecognizerRegistry.swift`）

- 按 `fingerCount` 分组 `GestureBinding.activeGestures(in: Defaults[.gestures])`（`:67`），只为出现的指数建 `Entry`；消失的指数 `stopRecognizer`（`:71-76`）。
- `SubsurfaceGestureRecognizer(fingerCount:, recognizedGestureTypes: [.swipe, .magnify], requiresExactFingerCountToContinue: true)`（`:134-138`）。
- `Entry.categorize`（`:26-34`）：`radialMenuGesture = first(kind == .radialMenu)`、`directionalGestures = filter(isDirectionalSwipe)`、`magnifyOutGesture/magnifyInGesture = first`。
- `rebuild` 由 `Defaults.updates(.gestures)` 触发（`MultitouchTrigger.swift:78-83`）；停止时返回 `StopResult(didOpenLoopWithGesture:didAcquireGestureBlocker:)`，用于补发 `closeCallback(false)` 与 `gestureBlocker.release()`（`MultitouchTrigger.swift:135-149`、`Registry:160-168`）。
- 冲突只记录日志（`Registry:112-125`）。

### 5.3 几何常量与公式（`Loop/Core/Multitouch/RadialGestureGeometry.swift`）

- `normalizedAngle(fromSubsurfaceAngle angle)`（`:9-15`）：`(π/2 − angle) mod 2π`，负值 +2π。→ **0 = 上，顺时针增长**。
- `slotIndex(angle:actionCount:cardinalBias: 0.1)`（`:17-41`）：
  ```
  guard actionCount > 0 else { return 0 }
  span      = 2π / actionCount
  halfSpan  = span / 2
  adjusted  = (angle + halfSpan) mod 2π
  rawSegment= Int(adjusted / span) % actionCount
  guard actionCount == 8 else { return rawSegment }        // 仅 8 槽启用 cardinal bias
  segmentPosition = (adjusted mod span) / span
  guard rawSegment % 2 != 0 else { return rawSegment }     // 只修 intercardinal 段
  if segmentPosition < cardinalBias / 2   { return (rawSegment - 1 + actionCount) % actionCount }
  if segmentPosition > 1 - cardinalBias / 2 { return (rawSegment + 1) % actionCount }
  return rawSegment
  ```
  （`cardinalBias = 0.1` → 每个 intercardinal 段两端各让出 5% 给相邻 cardinal 槽。）
- `slotBoundaryAngles(actionCount:cardinalBias: 0.1)`（`:46-72`）：`span = 2π/n`，`halfSpan = span/2`；非 8 槽 → `index*span − halfSpan`；8 槽 → 只返回 intercardinal 段的 `start + span*bias/2 − halfSpan` 与 `start + span*(1 − bias/2) − halfSpan`。
- `thresholdRadii(baseline:step:maximum:)`（`:74-99`）：从 baseline 向上按 step 递增直到 > maximum，再从 `baseline − step` 向下递减到 < 0；结果升序返回。
- `magnifyDisplayRadius(distance:originDistance:activationRadius:ringStep:magnifyActivation:magnifyStep:)`（`:104-122`）：
  `delta = |distance − originDistance|`；`delta <= magnifyActivation` → `activationRadius * delta / magnifyActivation`；否则 `activationRadius + (delta − magnifyActivation) / magnifyStep * ringStep`。

### 5.4 阈值与步进

| 常量 | 值 | 位置 |
|---|---|---|
| `swipeStepSize`（swipe 重复步长） | `20` mm | `MultitouchTrigger.swift:48` |
| `magnifyStepSize`（pinch 重复步长） | `18` mm | `MultitouchTrigger.swift:50` |
| swipe 激活阈值 | `recognizer.minimumSwipeDistance`（**外部包 Subsurface 提供，仓库内无数字**） | `MultitouchGestureSession` / `MultitouchTrigger+Magnify` 等引用 |
| magnify 激活阈值 | `recognizer.minimumMagnificationDistance`（同上，外部） | `MultitouchTrigger+Magnify.swift:305` |
| 方向判定 | 4 象限，每 90°，边界 `π/4 / 3π/4 / 5π/4 / 7π/4` | `MultitouchTrigger+Swipe.swift:360-370` |
| 方向容差 | 无独立容差角；仅"径向速度 ≥ 0"的向外判定 | `Swipe.swift:372-376` |
| 指数量范围（设置） | `2...5` | `GestureConfigurationView.swift:142-149` |
| 标题栏高度 | `Defaults[.gestureTitlebarHeight]`，默认 `50` | `Defaults+Extensions.swift:172` |
| 标题栏截止时间 | `40 ms` | `SystemGestureFilter.swift:108` |
| Blocker 方向阈值 | `directionDistance = 4`，`directionAxisRatio = 1.5`（≈ 45° 拆分） | `MultitouchGestureBlocker.swift:63-65` |
| Blocker 滚动相位常量 | began=1、ended=4、cancelled=8、mayBegin=128；momentum begin=1、end=3 | `Blocker:57-62` |

### 5.5 Swipe 逻辑（`MultitouchTrigger+Swipe.swift`）

1. **径向菜单模式**（`entry.radialMenuGesture != nil`，`:56-133`）：
   - `.began`/`.changed`：`.began` 且 session 未 began → `handleGestureBegan`；`activateGestureIfNeeded` 成功才继续（`:63-70`）。
   - `normalizedAngle` → `overrideGesture = radialMenuOverride(angle:actionCount: actions.count, fingerCount:, session:)`；`guard overrideGesture != nil || actions.count > 1 else { return }`（`:72-80`）。
   - `newIndex = RadialGestureGeometry.slotIndex(angle:, actionCount: actions.count)`（`:82-85`）。
   - `resetSwipeActionIfNeeded(fingerCount:distance:)` 为真 → return（回到原点后重置）（`:87-89`）。
   - `session.commitSwipe(distance:, newKey: overrideGesture.map { .gesture($0.id) } ?? .radialSlot(newIndex), step: swipeStepSize)`；仅在跨越步进阈值时回调（`:94-116`），回调里 `triggerSingleAction(from: overrideGesture, reverse:, canAdvanceCycle: !session.isRevisitingAction)` 或 `triggerRadialMenuAction(at: newIndex, from: actions, reverse:, canAdvanceCycle:)`。
   - `.ended(reason)` → `endStroke(for:reason:)`；`.cancelled` → `endStroke(for:reason: nil)`。
2. **radial 覆盖选择** `radialMenuOverride`（`:137-167`）：
   - 候选 = `entry.directionalGestures.filter { session.canActivate($0) }`，空 → nil。
   - `actionCount <= 1` → 直接按 4 象限取 `overrides.first { $0.kind == direction }`。
   - 否则：先 `selectedSlot = slotIndex(normalizedAngle)`；候选须满足 `slotIndex(directionAngle) == selectedSlot`（`directionAngle` = `kind.normalizedSwipeAngle`，即 up 0 / right π/2 / down π / left 3π/2）；取角度差最小者：`offset = min(|a−b|, 2π − |a−b|)`。→ **槽数 < 4 时两个方向可能落在同一槽，取更近的那个**。
3. **方向 swipe**（`:169-269`）：
   - `.began`：无匹配绑定且 session 未 began → `systemGestureFilter.releaseCurrentTouch(fingerCount:)`（"这一笔属于 Dock"，`:49-52`）。
   - 从"无选择"切换到某个动作需要**在越过阈值的同时向外移动**：`!hasCommittedSwipeAction && (distance <= minimumSwipeDistance || !isSwipeMovingOutward)` → return（`:190-194`）；`isSwipeMovingOutward` = `translation·velocity >= 0`（`:372-376`）。
   - 方向与当前不同：① 恰好是对向 → `handleSwipeReversal`；② 有匹配绑定 → `switchSwipeGesture`（失败且未 reset 过 → `resetLoopState(forceClose: true, endsStroke: false)`）；③ 无匹配（未绑定方向）→ `clearSwipeAction`（保持 stroke，不关闭）。
   - 方向相同 → `session.commitSwipe(distance:, newKey: .gesture(activeGesture.id), step: swipeStepSize)`。
4. **反向**（`:271-353`）：`hasSwipeCrossedOrigin` = 沿当前方向投影 `< 0`（up: y, down: −y, right: x, left: −x）。
   - 对向未绑定 → `clearSwipeAction`，保持 stroke 与 overlay；
   - 跨过原点且有对向绑定 → 尝试 `switchSwipeGesture`；若当前是 cycle 动作 → 反向触发一次并 `synchronizeSwipeStepIndex(distance:)`；
   - 否则 `resetLoopState(forceClose: true, endsStroke: false)`。

### 5.6 Magnify 逻辑（`MultitouchTrigger+Magnify.swift`）

- `hasCrossedActivationThreshold` = `|distance − originDistance| >= recognizer.minimumMagnificationDistance`（`:301-306`）。
- 方向：`distance >= originDistance ? magnifyInGesture : magnifyOutGesture`（`:43,163`）；`hasMagnifyCrossedOrigin`：`magnifyOut` 用 `distance >= originDistance`，`magnifyIn` 用 `distance <= originDistance`（`:285-297`）。
- `routesMagnifyToOverride`（`:152-189`）：若当前 resolvedGesture 不是 `.radialMenu`，且新方向有可激活的 override → 继续由 override 接管；否则 `restoreRadialMenuGesture()` 交还径向菜单。若当前是 `.radialMenu`，则在 `.began/.changed`、未提交过 magnify、已越过阈值时有 override → `overrideRadialMenuGesture(with:)`。
- 径向菜单模式下的 magnify → **提交中心槽（最后一个）动作**：`centerActionIndex = actions.count - 1`（`:223-244`）。
- `retractsOneShotMagnify`（`:266-278`）：非 rapid-repeat 且已提交过、且回穿原点、且对向没有越过阈值可接管 → 撤销（清空动作）。
- 反向（`:308-334`）：有对向绑定 → `switchMagnifyGesture`；cycle 动作 → 反向触发一次 + `synchronizeMagnifyStepIndex`；否则 `resetLoopState(forceClose: true, endsStroke: false)`。
- `allowsRapidRepeatAction = resolvedAction.map { allowsRapidRepeat || direction == .cycle }`（`:62-64`）——magnify 侧把 cycle 也算作可重复步进。

### 5.7 目标窗口/激活区域（`MultitouchTargetResolver.swift`）

- `MultitouchGestureActivationContext.allows(gesture)` = `effectiveActivationZone == .anywhere || startedInTitlebar`（`:18-20`）。
- 每次触摸只解析一次（按 `touchID` 缓存，`:87-90`），字段：`window`、`startedInTitlebar`、`startedOverExcludedApp`（`:32-38`）。
- 解析（`:92-119`）：
  - `cursor = NSEvent.mouseLocation.flipY(screen: screens[0])`
  - `Defaults[.resizeWindowUnderCursor] == true` → `window = windowAtPosition(cursor)`；`startedInTitlebar = window.map { isInTitlebar(cursor, $0) } ?? false`
  - 否则：`window = frontmostWindow()`；`startedInTitlebar = window.map { windowIDAtPosition(cursor) == $0.cgWindowID && isInTitlebar(cursor, $0) } ?? false`（仅当聚焦窗就是光标下最上层窗口才算标题栏）
  - `startedOverExcludedApp = windowUnderCursor?.isAppExcluded == true`
- `isInTitlebar`（`:121-137`）：
  - `minimumTitlebarHeight = Defaults[.gestureTitlebarHeight]`（默认 50）
  - macOS 26（且非 27）且能取到圆角 → `max(2 * cornerRadius, minimumTitlebarHeight)`；否则 `minimumTitlebarHeight`
  - `cursor.y ∈ [window.frame.minY, window.frame.minY + titlebarHeight]`
- `activationContext(for:touchID:allowsRapidRepeat:)`（`:45-64`）：`.titlebar` → 只有 `startedInTitlebar` 才给窗口；`.anywhere` → `target.window ?? fallbackWindow(allowsRapidRepeat:)`。
- `fallbackWindow`（`:80-85`）：`allowsRapidRepeat && lastRepeatableWindow != nil` → 用它，否则 `frontmostWindow()`；`rememberRepeatableWindow` 只在 `allowsRapidRepeat` 时记住（`:74-77`）。

### 5.8 SystemGestureFilter（`Loop/Core/Multitouch/SystemGestureFilter.swift`）

**Dock 手势声明（`:573-597`）**：`claims(for gestures:)` 对 `activeGestures` 的每个 gesture，按 `effectiveActivationZone` 把 `dockGestures(for: kind)` 加到 `anywhere` 或 `titlebarOnly`（按 `fingerCount` 分组）：
| kind | 抢占的 Dock 手势 |
|---|---|
| `radialMenu` | 全部 6 种（swipeLeft/Right/Up/Down/pinch/spread） |
| `swipeLeft/Right/Up/Down` | 同名 |
| `magnifyOut` | `pinch` |
| `magnifyIn` | `spread` |

**状态**（`:52-75`）：`isRunning`、`claims: [Int: Claims]`、`fingerCounts: [deviceID: Int]`、`touchID`、`isTouching`、`hasLookedUpTouch`、`titlebarLookup: pending/inside/outside`、`dockKeepsTouch`、`owners: [fingerCount: .loop/.dock]`（缺省 = undecided）、`sequenceGeneration`。
- `fingerCount` = `fingerCounts.values.max() ?? 0`（`:67-69`）。
- `lookupFingerCount` = `claims` 中非空项的最小 fingerCount，并 `max(that, 2)`（`:72-74`）。

**触摸生命周期**（`:302-349`）：触点数用 `SubsurfaceContactFilter.activeTouches(from: removePalms(from: contacts)).count`（`:138-141`）；`count > 0` 存 `fingerCounts[deviceID]`，`count == 0` 删除。`isTouching` 跃变时：`hasLookedUpTouch = false`、`titlebarLookup = .pending`、`dockKeepsTouch = false`、`owners.removeAll()`，开始触摸时 `touchID += 1`。当 `isTouching && !hasLookedUpTouch && fingerCount >= lookupFingerCount` 时做一次 `@MainActor` 查询并写入：`titlebarLookup = isInTitlebar ? .inside : .outside`；**`dockKeepsTouch = MissionControl.isShowing || isCursorOverExcludedApp(touchID)`**（`:340-348`）。

**归属 API**（`:173-194`）：
- `canClaimCurrentTouch(fingerCount:)` = `!isRunning || (!dockKeepsTouch && owners[fingerCount] != .dock)`
- `claimCurrentTouch(fingerCount:)`（成功则 `owners[fingerCount] = .loop`），失败表示 Dock 已接手
- `releaseCurrentTouch(fingerCount:)`（`owners[fingerCount] = .dock`）

**滚动/缩放归属**（`:197-260`）→ 返回值 `ScrollOwner = .loop | .apps | .undecided`：
```
scrollOwner(heldFor:direction:):
  若 !isRunning || !isTouching → .apps
  若 owners.values 含 .loop → .loop                       // 保持到所有手指抬起
  若 owners[fingerCount] == .dock || dockKeepsTouch || claims[fingerCount] == nil → .apps
  mayBeInTitlebar = titlebarLookup == .inside ? true
                  : titlebarLookup == .outside ? false
                  : elapsed < 40ms
  claimedSwipes = (mayBeInTitlebar ? anywhere ∪ titlebarOnly : anywhere).filter(isSwipe)
  若空 → .apps；若 direction 非空且不在其中 → .apps；否则 .undecided
magnifyOwner(heldFor:): 同上，但 claimedPinches = 非 isSwipe 的集合，且不比对 direction
```
**Dock swipe 事件拦截**（`:353-423`）：
- 只处理 `gestureHIDType == dockSwipe` 的事件；`event.isPostedByLoop` 放行；`sourceProcessID` 非 0 且非自身进程 → 放行（其他 App 发出的 Dock swipe 归它们自己）（`:356-366`）。
- `sequenceGeneration` 变化时 `sequence = .passing`（`:368-372`）。
- `phase == .began` → `beginSequence`（返回 `true` 转发，`false` 吞掉）；`sequence` 状态机：`passing`（转发）、`dropping`（吞掉直到 end）、`holding(Hold)`（缓存事件副本）。
- `beginSequence`（`:426-473`）：若未运行或取不到 `dockSwipeMotion` → passing+转发；`dockKeepsTouch` → passing+转发（"Mission Control 正在显示 或 触摸起于被排除的 App"）；否则构造 `Hold` 并 `settle`：`.loop` → dropping+吞；`.dock` → passing+转发；`.awaitingTitlebar`/`.awaitingDirection` → holding+吞。
- `settle`（`:476-494`）：已有 owner（loop/dock）直接胜出；否则 `resolve` 并把结论写回 `owners[fingerCount]`。
- `resolve`（`:496-545`）：`directions = 已知 direction ? [it] : gestures(motion, progress: 0)`（progress 0 时取该轴两个方向）；对每个方向：`anywhere` 命中 → loop；`titlebarOnly` 命中 → 依赖 titlebar（inside→loop / outside→dock / pending 且 `isPastDeadline`→dock 且记 missedDeadline / pending 未超时→awaitingTitlebar）；都未声明 → dock。若 `owners.count > 1`（只声明了轴向的一半）→ `.awaitingDirection`。若有 awaitingTitlebar → `.awaitingTitlebar`。
- **绕过/放行规则汇总**：非 dockSwipe 事件、Loop 自己发出的事件、其他进程发出的事件、未启用（`!isRunning`）、Mission Control 显示中、光标起于被排除 App 之上、该指数无声明、方向未被声明、titlebar 查询超过 40 ms 未完成 —— 全部归 Dock（转发）。
- `gestures(motion:progress:)`（`:556-566`）：horizontal → (负: swipeRight, 正: swipeLeft)；vertical → (负: swipeUp, 正: swipeDown)；pinch → (负: spread, 正: pinch)；`progress<0` 取负向，`>0` 取正向，`==0` 两个都返回。
- 只在 `recognizerRegistry.hasRecognizers` 时才 `start(claiming:)`（`MultitouchTrigger.swift:111-118`）。

### 5.9 MultitouchGestureBlocker（`Loop/Core/Multitouch/MultitouchGestureBlocker.swift`）

- 用途：Loop 手势激活期间阻止触控板滚动/手势到达 App；**引用计数**（`activeCount`，`acquire()`/`release()`，`:105-128`），`stop()` 会把计数清零以修复泄漏（`:94-103`）。
- **始终放行**（不阻塞）：触点帧、force click、gesture 括号；`blockedGestureHIDTypes = [rotation, zoomToggle]`（`:52-55`）。
- 监听 `[.scrollWheel, NSEvent.EventType.gesture]`（`:138`）。
- 滚动状态机 `ScrollSequence = passing(hasForwarded) | holding(Hold) | dropping(hasForwarded)`（`:29-33`）：`handleScroll`（`:192-265`）
  - 非连续（鼠标滚轮）且 phase/momentum 都为 0 → 放行。
  - `phase == mayBegin(128) || began(1)` → `beginScroll`：按 `scrollOwner(.zero, nil)` 初始化（`.loop`→dropping、`.undecided`→holding、`.apps`→passing）；若 `began` 紧跟 `mayBegin` 则继承 `hasForwarded`。
  - momentum：`momentumPhaseBegin` 时锁定"是否正在 dropping"，`momentumPhaseEnd` 时清除。
  - `phase == 0`（平滑滚动工具发出的无相位事件）→ `activeCount > 0` 时丢弃，否则放行。
  - `holding`：累加 `fingerTranslation`（`sign = nsEvent.isDirectionInvertedFromDevice ? 1 : -1`，`:293-297`）→ `direction(of:)`：任一轴 ≥ 4，且 `horizontal >= vertical*1.5` → 左右，`vertical >= horizontal*1.5` → 上下，否则 nil（`:299-311`）；用 `scrollOwner(heldFor: direction:)` 决策：`.loop` → dropping 并丢弃；`.undecided && isScrollOpen` → 继续缓存并吞；`.apps`/`.undecided` → passing，把缓存事件 `tapPostEvent(proxy)` 重放并转发当前事件。
  - `dropScroll`（`:313-329`）：当 `hasForwarded && (phase == ended || cancelled)` 时把 6 个 delta 字段置 0、3 个 fixed delta 字段置 0 后放行，避免 App 卡在滚动中途；否则丢弃。
- navigationSwipe / zoom 用 `handleHeldGesture`（`:335-389`）同样的 passing/holding/dropping 三态；`direction(ofSwipeMask:)`：1→swipeUp、2→swipeDown、4→swipeLeft、8→swipeRight（`:392-400`）。
- `handleGesture`（`:404-412`）：只放行 `.ended`/`.cancelled`。

### 5.10 手势会话（`MultitouchTrigger.swift` 可见部分）

- 开始一笔记 `handleGestureBegan(fingerCount:gesture:)`（`:172-234`）顺序：`session.shouldAttemptBegin` → 解析动作 → `allowsRapidRepeat` → `activationContext` → `loopWasAlreadyOpen = checkIfLoopOpen()` → `releaseGestureBlocker(for:)` → `systemGestureFilter.canClaimCurrentTouch` → `session.begin(activationContext:gesture:loopWasAlreadyOpen:needsWindow:)` → `claimCurrentTouch` → 记录 `minimumSwipeDistance`/`minimumMagnificationDistance` → `rememberRepeatableWindow` → `gestureBlocker.acquire()` + `session.acquireGestureBlocker()`。
- `needsWindow`（`:500-513`）：有 resolvedAction → `!canSelectWithoutWindow(action)`；否则仅对 `.radialMenu` 逐个检查槽位与可激活的 directional/magnify override 是否都不需要窗口。
- `activateGestureIfNeeded`（`:371-403`）：已激活 → true；`openCallback(.init(.noSelection), target)` 返回 `.opened` 视为打开；失败则 reject + 释放 blocker + 释放 touch。
- `endStroke(for:reason:)`（`:406-408`）：`resetLoopState(forceClose: reason == .fingerCountChanged(.increased), endsStroke: true)` —— **手指数量增加会强制关闭 Loop**。
- `clearActionSelection()` = `changeAction(.init(.noSelection))`（`:475-477`）。

### 5.11 Windows PTP Raw Input 补充规格（M6-1）

> 前置规格补读：`MrKai77/Loop\Loop\Loop\Core\Multitouch\MultitouchGestureSession.swift`（只读，498 行）。本节把该文件的阈值/会话结论与 Windows 精确式触控板（Precision Touchpad, PTP）的 Raw Input 通道对齐，是 `M6-1` 的实现依据。

#### 5.11.1 `MultitouchGestureSession.swift` 声明式核对（源码事实）

| 项 | 源码位置 | 结论 |
|---|---|---|
| `swipeStepIndex(distance:baseline:step:)` | `:456-460` | `max(floor((distance − baseline)/step + 0.000001), 0)`；`step <= 0` → 0 |
| `signedMagnifyStepIndex` | `:462-473` | 带符号：`≥ 0` 用 `floor`，`< 0` 用 `ceil`（均带 `±0.000001` 容差） |
| `directionalMagnifyStepIndex` | `:475-484` | `floor((distance − baseline) * direction / step + eps)` 再取 `max(0)`；`magnifyDirection`（`:487-498`）`magnifyOut = −1`、`magnifyIn = +1` |
| `commitSwipe` | `:158-201` | 同一 `ActionKey`：只按步进环差 `crossedStepCount` 触发 `|N|` 次，`reverse = crossed < 0`；新 `ActionKey`：`enterAction`（`visitedActions` → `isRevisitingAction`）+ 设 `firstCommitSwipeDistance`（缺省用 `swipeActivationDistance`，都无则用当前 `distance`）/`lastCommittedSwipeStepIndex` 后 `fire(false)` |
| `swipeMoveBackReset` | `:217-231` / `:296-308` | `distance <= firstCommitSwipeDistance` 时清空已提交动作并置 `swipeMoveBackResetActive`，在离开该环前**抑制**任何再提交 |
| `clearSwipeAction` | `:234-240` | 进入未绑定方向时清空提交（保持 stroke），置 `swipeActionResetActive` |
| `commitMagnify` | `:344-382` | 新 key 立即 `fire(false)` 并把 `lastCommittedMagnifyStepIndex` 置 0；重复步进**受 `allowsRapidRepeat` 门控** |
| `commitRadialMagnify` | `:310-342` | 径向菜单下的捏合提交 `ActionKey.radialCenter`（最后一个槽），用 `signedMagnifyStepIndex`，首帧 `fire(distance < originDistance)` |
| `resetMagnifyActionIfNeeded` / `shouldSuppressMagnifyAction` | `:267-294` | `|distance − originDistance| <= magnifyActivationDistance` 时清空提交并抑制，直到重新离开该环 |
| `begin(...)` | `:84-123` | `shouldAttemptBegin`（`!isStrokeLocked && !ineligibleGestureIDs.contains`）→ `reset(endsStroke: false)` → `startedOverExcludedApp` → `reject()`（置 `isStrokeLocked`）；`!activationContext.allows(gesture)` → 记入 `ineligibleGestureIDs` + `isGestureRejected`（不锁定，其余方向仍可起手）；`targetWindow == nil && !loopWasAlreadyOpen && needsWindow` → `reject()`；`hasActivated = loopWasAlreadyOpen`（Loop 已开则无需跨阈值） |
| `canActivate` | `:384-388` | `hasGestureBegun && !isGestureRejected && allows(gesture)` |
| `overrideRadialMenuGesture` / `restoreRadialMenuGesture` | `:391-402` | 仅当 `resolvedGesture.kind == .radialMenu` 时可把 stroke 交给 override，并可还原 |
| `switchSwipeGesture` / `switchMagnifyGesture` | `:404-435` | 前提 `canActivate`；改 `resolvedGesture` + `lastCommittedAction = .gesture(id)`；swipe 侧沿用已有 `firstCommitSwipeDistance`/`swipeStepDistance` 重算步进下标，magnify 侧重设 `firstCommitMagnifyDistance` 与下标 0 |
| `synchronizeSwipeStepIndex` / `synchronizeMagnifyStepIndex` | `:437-454` | 反向触发一次后把步进下标同步到当前位置（避免重复触发） |
| `reset(endsStroke:)` | `:53-82` | `endsStroke == false` 时**保留** `isStrokeLocked` 与 `ineligibleGestureIDs`，其余全清（含 `ownsGestureBlocker`、`radialMenuGesture`、全部步进字段） |

#### 5.11.2 Raw Input 通道与报告解析

- **注册**（`loop-win/src/raw_input.rs`）：独立线程 `loop-raw-input` 建隐藏窗口（类名 `LoopRawInputWindow`，`WS_POPUP`，`DefWindowProcW`），`RegisterRawInputDevices` 注册 HID 顶层集合 **Usage Page `0x0D` / Usage `0x05`（Touch Pad）**，`dwFlags = RIDEV_INPUTSINK`（后台也收报告），自建 `GetMessageW` 泵；`WM_INPUT` 在消息循环内联处理（不再 `DispatchMessageW`），处理完调 `DefWindowProcW` 释放 Raw Input 句柄。`user32` 三个入口（`RegisterRawInputDevices` / `GetRawInputData` / `GetRawInputDeviceInfoW`）以 `#[link(name = "user32")] unsafe extern "system"` 本地声明（`windows` 的 `Win32_UI_Input` feature 未启用，与 `winevent.rs` 同一做法）。
- **缓冲拆分**：`GetRawInputData(RID_INPUT)` → `RAWINPUTHEADER{dwType, dwSize, hDevice, wParam}`（仅 `dwType == RIM_TYPEHID(2)` 处理）+ `RAWHID{dwSizeHid, dwCount, bRawData}`，按 `dwSizeHid` 切成 `dwCount` 份报告（`split_raw_input`，有单测）。设备名取 `GetRawInputDeviceInfoW(RIDI_DEVICENAME)`（`\\?\HID#VID_..&PID_..&Col01#<instance>#{guid}`）。
- **报告描述符**：Raw Input 只给报告本体，字段布局来自 HID 报告描述符。从设备注册表键 `HKLM\SYSTEM\CurrentControlSet\Enum\HID\<VID_..&PID_..>\<instance>\Device Parameters` 的 `Report Descriptor`（`REG_BINARY`）读取（`descriptor_key_path` 做 `\\?\HID#..#..#` → `HID\..\..` 的路径归一，有单测），每个设备只在首份报告里随报告下发一次 (`RawInputReport.descriptor`)；读不到就不解码该设备（记一条 warn）。
- **描述符解析**（`loop-app/src/daemon/raw_input.rs::parse_descriptor`，纯函数、有单测）：按 HID item 逐字节走（前缀 `bSize/bType/bTag`，全局状态 `Usage Page / Logical Min / Logical Max / Report Size / Report Count / Report ID`，`Push/Pop` 栈，局部 `Usage`/`Usage Min..Max`），只在 **Touch Pad Application Collection（`0x0D/0x05`）** 内记录非 `Constant` 且 `Variable` 的 Input 字段的 `(usage, bit_offset, bit_size, logical_min, logical_max)`；`Contact Count` 与每位字段都在同一报告 ID 下按位累加偏移（支持 bit 级 padding）。输出 `TouchpadLayout{uses_report_ids, reports[]}`。
- **报告解码**（`TouchpadDecoder::decode`）：`uses_report_ids` 时首字节为 report ID；读出
  `Contact Count (0x0D/0x54)`、`Contact Identifier (0x0D/0x51)`、`Tip Switch (0x0D/0x42)`、`X (0x01/0x30)`、`Y (0x01/0x31)`。
  每个属性按声明顺序入列、按下标配对（同时兼容「属性为主」`Report Count (n)` 与「触点为主」两种描述符写法）。只有 `Tip Switch` 为 1 的触点成为活动触点（对齐 `05 §5.8` 的 `activeTouches`）；`Contact Count == 0` 得到**空帧**（= 全部手指抬起，会话据此结束 stroke）。
- **单位换算**：PTP 的 X/Y 是逻辑值，按 `logical_max` 归一后映射到**标称触控板尺寸 100 × 70 mm**（`NOMINAL_TOUCHPAD_WIDTH_MM/HEIGHT_MM`），使 `05 §5.4` 的毫米阈值直接可用。这是近似（真实物理尺寸由设备 Feature Report 的分辨率给出，见 5.11.5 缺口）。

#### 5.11.3 阈值与度量（与 `05 §5.4` 对齐）

| 项 | 值 | 来源 |
|---|---|---|
| swipe 重复步长 `SWIPE_STEP` | 20 mm | `MultitouchTrigger.swift:48`（§5.4） |
| magnify 重复步长 `MAGNIFY_STEP` | 18 mm | `MultitouchTrigger.swift:50`（§5.4） |
| swipe 激活阈值 `DEFAULT_MINIMUM_SWIPE_DISTANCE` | **10 mm**（Windows 取值，替代外部 `recognizer.minimumSwipeDistance`） | §5.4 该值为外部包提供，此处补数 |
| magnify 激活阈值 `DEFAULT_MINIMUM_MAGNIFY_DISTANCE` | **10 mm**（替代 `minimumMagnificationDistance`） | 同上 |
| 指数量范围 | `2..=5`（`FINGER_COUNT_RANGE`） | `GestureConfigurationView.swift:142-149` |
| 标题栏高度 | `Defaults[.gestureTitlebarHeight]`，默认 50（`Settings.gesture_titlebar_height`） | §5.4 / §5.7 |
| 方向判定 | 4 象限、每 90°，`angle = atan2(x, −y) mod 2π`（0 = 上，顺时针），边界 `π/4, 3π/4, 5π/4, 7π/4` | `Swipe.swift:360-376` |
| swipe 度量 | 质心位移 `distance = |centroid − origin|`；`isSwipeMovingOutward = translation · velocity ≥ 0`（velocity = 上一帧质心差） | §5.5 |
| magnify 度量 | `spread = 2 × mean(|p − centroid|)`；`delta = spread − origin_spread`；`delta ≥ 0` → `magnifyIn`（分开），否则 `magnifyOut`（靠拢） | `Magnify.swift:43,163` |
| 标题栏判定 | `cursor.y ∈ [frame.minY, frame.minY + titlebarHeight]` 且 `cursor.x ∈ [minX, maxX]`（Windows 顶左原点，对应 §5.7 的 bottom-left 带） | `MultitouchTargetResolver.swift:121-137` |

#### 5.11.4 会话状态机与协调器接线（`loop-app/src/daemon/gestures.rs`）

- `GestureSession::process_frame(frame, context, bindings)` 是纯函数式状态机：`context`（`StrokeContext{started_in_titlebar, started_over_excluded_app, has_target_window, loop_already_open}`）只在 stroke **首帧**锁存。
- 指数量必须**逐帧不变**（`requiresExactFingerCountToContinue`）：数量变化立即 `End{finger_count_increased}`（对齐 §5.10 `endStroke` → 手指增多强制关闭 Loop）。
- 候选 = `GestureBinding::active_gestures(bindings)`（**冲突双方停用**，§5.1）∩ `finger_count == count` ∩ `allows()`（`effectiveActivationZone == anywhere || started_in_titlebar`；2 指及以下强制标题栏）。
- stroke 起手：`started_over_excluded_app` 或（`!has_target_window && !loop_already_open`）→ 整笔锁定（等价 `reject()` / `isStrokeLocked`），不再产生任何事件。
- **模式锁定**：首帧同时算 swipe 位移与 magnify 位移；`distance > 10 mm 且向外` → `Swipe`，`|delta| ≥ 10 mm` → `Magnify`；同帧都越阈值时取「超出阈值更多」者；锁定后不再切换（Raw Input 一份报告同时给两种度量，这是对 macOS 识别器事件分离的适配）。
- 解析：`resolve(candidates, kind)` 先找 `kind` 精确匹配，否则回落到同指数 `kind == radialMenu`（对齐 §5.5 `radialMenuOverride`：同指数的方向/捏合绑定抢占径向菜单的一个方向）。
- Swipe：无提交时须「越阈值且在向外移动」；同方向按 20 mm 步进环 `swipeStepIndex`，跨越 N 步产出 `Fire{repeat: true, reverse: crossed < 0}`；方向改变 → 新方向有绑定则切换并 `Fire`，新方向解析到同一绑定（径向菜单覆盖多方向）只更新方向，未绑定方向 → 清空选择但保持 stroke（`clearSwipeAction`）；回到 10 mm 环内 → 清空并抑制。
- Magnify：首提交记 `first_commit_magnify = spread`、下标 0；重复步进仅在 `SingleAction` 且 `allows_rapid_repeat() || direction == Cycle` 时递增（对齐 `MultitouchTrigger+Magnify.swift:62-64`）；反向需重新跨 10 mm 阈值；回到环内清空并抑制。
- **生成动作**（`GestureOutcome`）：`Fire{binding, reverse, repeat}` 或 `End{finger_count_increased}`。协调器 `on_gesture_frame`：
  - `RadialMenuActions` → `open_loop(TriggerSource::Gesture, Selection::trigger_only())`（打开径向菜单）；
  - `SingleAction` → `binding.resolved_action(&link_resolver)` → `open_loop(TriggerSource::Gesture, Selection::new(action))`（无有效动作/断链只记 warn）；`reverse` 写入 `Selection.reverse_cycle_with_shift`；
  - `End` → 仅当会话由 `TriggerSource::Gesture` 打开时 `close_loop(finger_count_increased)`（`true` = 强制关闭）；
  - 暂停（tray `Pause`）或 `enableGestures == false` → 重置会话并忽略帧。
- 注册开关：`run_daemon` 调 `spawn_raw_input()`；`enableGestures == false` 时**完全不注册** Raw Input（只记 debug 日志，`docs/09` U-12 §5 的 P2 提示仍由 `ux_notify::note_gestures` 负责）；配置重载时 `sync_raw_input()` 按新值注册或释放线程。

#### 5.11.5 与 macOS 参考实现的差异 / 未移植项

1. **径向槽位**：手势驱动的径向**槽位下标**（`RadialGestureGeometry.slotIndex` 的 8 槽 cardinal bias、`radialMenuOverride` 的槽位-角度最近匹配、`commitRadialMagnify` 的 `radialCenter`）未在会话里计算；径向手势只负责**打开** Loop，槽位仍由鼠标径向选择（§3）完成。`signedMagnifyStepIndex` 因此只有单测覆盖、未接入径向槽位步进。
2. **`visitedActions` / `isRevisitingAction`**：未建模（仅用于 `canAdvanceCycle`，Windows 手势不做 cycle 前进；`repeat` 帧由协调器以 `ActionSource::Gesture` 重放当前选中项）。
3. **`SystemGestureFilter`（§5.8）与 `MultitouchGestureBlocker`（§5.9）**：Windows PTP 没有 macOS Dock Swipe 的 HID 事件仲裁需求，滚动/缩放拦截不需要（Raw Input 不吞事件）；`gestureBlocker` 的引用计数因此无对应实现。
4. **`hapticFeedback`**：`docs/09` U-12 未要求，未实现。
5. **物理尺寸**：X/Y 用标称 100 × 70 mm 近似；真机标定应改读 Feature Report 的 `Input Resolution` 或按 `HIDP_VALUE_CAPS`/设备能力换算。
6. **真机验证**：沙箱无 PTP 硬件，全部结论由合成描述符/合成触点帧的单测覆盖（`cargo test -p loop-app gestures:: raw_input::`），真机上的 `WM_INPUT` 到阈值手感需人工确认（含描述符注册表路径在个别厂商驱动下是否存在）。

---

## 6. 拖拽吸附

### 6.1 `WindowDragManager`（`Loop/Core/WindowDragManager.swift`）

- 单例 `shared`（`:15`）。
- **是否需要全局拖拽逻辑**：`shouldMonitorDragActions = Defaults[.windowSnapping] || Defaults[.restoreWindowFrameOnDrag] || !Defaults[.stashManagerStashedWindows].isEmpty`（`:38-42`）。
- 监听器（`setupListeners`，仅在 Accessibility 授权时挂载，`:44-57`、`:83-103`）：
  - `PassiveEventMonitor("snapping_left_mouse_dragged_monitor", events: [.leftMouseDragged], callback: leftMouseDragged)`
  - `PassiveEventMonitor("snapping_left_mouse_up_monitor", events: [.leftMouseUp], callback: leftMouseUp)`
- 额外：macOS 15+ 同步 `Defaults.suppressMissionControlOnTopDrag` 到 `SystemWindowManager.MissionControl.enteredByTopWindowDrag`（取反）（`:60-70`）。

**`leftMouseDragged` 状态机（`:113-152`）**：
```
1. guard shouldMonitorDragActions else return
2. if resizeContext == nil && !didFailToResolveDraggedWindow { setCurrentDraggingWindow() }  // 每次拖拽只解析一次
3. if let window = resizeContext?.window, let initialFrame = initialWindowFrame,
      hasWindowResized(window.frame, initialFrame) {
     if hasWindowMoved(window.frame, initialFrame) {
        if Defaults[.restoreWindowFrameOnDrag] { await restoreInitialWindowSize(window) }
        if Defaults[.windowSnapping] {
           // macOS < 15：若 suppressMissionControlOnTopDrag 且鼠标贴 displayBounds.minY → 把光标 Y 抬到 minY + 1
           if #unavailable(macOS 15), Defaults[.suppressMissionControlOnTopDrag],
              let frame = NSScreen.main?.displayBounds, let mouse = CGEvent.mouseLocation,
              mouse.y == frame.minY {
               CGWarpMouseCursorPosition(CGPoint(x: mouse.x, y: frame.minY + 1))
           }
           processSnapAction()          // 每帧判定吸附方向并更新预览
        }
     }
     StashManager.shared.onWindowManipulated(window.cgWindowID)
     await WindowRecords.shared.eraseRecords(for: window)
 }
```
- `setCurrentDraggingWindow`（`:178-206`）：`determineDraggedWindowTask == nil` 才执行；`WindowUtility.windowAtPosition(currentMousePosition)` 且 `!window.isAppExcluded` 才继续，否则 `didFailToResolveDraggedWindow = true`（本次拖拽不再重试，避免游戏中反复解析）；成功则 `initialWindowFrame = window.frame`，创建 `ResizeContext(window:, initialMousePosition: currentMousePosition)` 并 `await context.refreshResolvedState()`。
- `currentMousePosition` = `NSEvent.mouseLocation.flipY(screen: NSScreen.screens[0])`（`:33-35`，**Y 向下**）。
- `hasWindowResized`（`:223-228`）：四个角点中**至少一个** `!approximatelyEqual`；`hasWindowMoved`（`:216-221`）：四个角点**全部** `!approximatelyEqual`。
  → 只有"整体平移（尺寸不变）"才算拖动；单纯改变尺寸不会触发吸附。

**`restoreInitialWindowSize`（`:230-263`）——初始尺寸恢复公式**：
```
startFrame   = window.frame
initialFrame = await WindowRecords.shared.getInitialFrame(for: window)   // 无记录则直接返回
if let screen = NSScreen.screenWithMouse {
    var newWindowFrame = window.frame
    newWindowFrame.size = initialFrame.size                              // (1) 先恢复尺寸
    newWindowFrame = newWindowFrame.pushInside(screen.displayBounds)     // (2) 推回屏幕内
    await window.setFrame(newWindowFrame)
} else {
    window.performFrameAdjustment { writer in writer.setSize(initialFrame.size) }
}
// (3) 保持鼠标相对位置
if !window.frame.contains(currentMousePosition) {
    var newFrame = window.frame
    newFrame.origin.x = startFrame.maxX - newFrame.width                 // 保持 maxX（右边缘）不变
    await window.setFrame(newFrame)
    if !newFrame.contains(currentMousePosition) {
        newFrame.origin.x = currentMousePosition.x - (newFrame.width / 2) // 仍不包含 → 以光标水平居中
        await window.setFrame(newFrame)
    }
}
await WindowRecords.shared.eraseRecords(for: window)
```
即：**优先保持窗口右边缘（maxX）不动；若光标仍不在窗口内，则以光标 x 为中心水平居中。** 纵向位置保持 `window.frame.origin.y` 不变（未调整）。

**`processSnapAction`（`:265-318`）—— `ignoredFrame` 构造**：
```
guard let screen = NSScreen.screenWithMouse else return
mainScreen  = NSScreen.screens[0]
screenFrame = screen.frame.flipY(screen: mainScreen)          // Y 向下
inset       = Defaults[.snapThreshold]                        // 默认 2
topInset    = max(screen.menubarHeight / 2, inset)            // ← macOS 特有
var ignoredFrame = screenFrame
ignoredFrame.origin.x += inset
ignoredFrame.size.width -= inset * 2
ignoredFrame.origin.y += topInset
ignoredFrame.size.height -= inset + topInset
oldDirection = resizeContext?.action.direction ?? .noAction

if !ignoredFrame.contains(currentMousePosition) {
    newDirection = WindowDirection.getSnapDirection(mouseLocation: currentMousePosition,
                                                    currentDirection: oldDirection,
                                                    screenFrame: screenFrame,
                                                    ignoredFrame: ignoredFrame)
    if newDirection != oldDirection {
        Task { await AccentColorController.shared.refresh() }      // 兼容壁纸取色
        resizeContext?.setScreen(to: screen)
        resizeContext?.setAction(to: .init(newDirection), parent: nil)
        if let context = resizeContext { previewController.open(context: context) }
        if newDirection != .noAction, Defaults[.hapticFeedback] {
            NSHapticFeedbackManager.defaultPerformer.perform(.alignment, performanceTime: .now)
        }
    }
} else if !oldDirection.isNoOp {
    resizeContext?.setAction(to: .init(.noAction), parent: nil)
    previewController.close()
}
```
- **Windows 上的 `topInset` 建议**：Windows 没有菜单栏，`menubarHeight` 等价物为 0（或 Monitor 工作区顶部偏移）；**建议 `topInset = inset`（仅保留 snapThreshold 的顶部内缩）**，或为了保留"顶边最大化"手感保留一个固定窄带（如 8 px）—— 见 §11。

**`leftMouseUp`（`:154-176`）——提交**：
```
guard Defaults[.windowSnapping] else return
previewController.close()
if let context = resizeContext, !context.action.direction.isNoOp,
   let window = context.window, let initialFrame = initialWindowFrame,
   hasWindowMoved(window.frame, initialFrame) {
    try? await WindowActionEngine.shared.apply(context: context)      // 真正应用吸附
}
resetDragState()   // resizeContext = nil; didFailToResolveDraggedWindow = false;
                   // initialWindowFrame = nil; 取消 determineDraggedWindowTask
```
注意：**松开时要求 `hasWindowMoved`**（窗口确实被拖动了）才提交。

### 6.2 `WindowDirection.getSnapDirection`（`Loop/Window Management/Window Action/WindowDirection+Snapping.swift`）

**simpleMode 判定（`:88-94`）**：
```
aspectRatio     = screenFrame.width / screenFrame.height
isNearSquare    = ratio >= 3/4 && ratio <= 4/3
verticalSimple  = !isNearSquare && width  > height     // 竖轴是短轴 → 左右边只给角+半边
horizontalSimple= !isNearSquare && height > width      // 横轴是短轴 → 上/下边只给角+半边
```
注释（`:88-90`）：只在屏幕较长轴上启用 thirds；接近正方形（4:3 以内）两轴都启用。

**分区入口顺序（`:96-133`）**（坐标已 flipY，`minY` 为顶）：
| 条件 | 调用 |
|---|---|
| `x < ignoredFrame.minX` | `processEdgeSnap(mousePos: y, axisMax: screenFrame.maxY, axisLength: height, zones: .leftEdge, simpleMode: verticalSimple)` |
| `x > ignoredFrame.maxX` | `processEdgeSnap(..., zones: .rightEdge, simpleMode: verticalSimple)` |
| `y < ignoredFrame.minY` | `processTopSnap(mouseLocation, screenFrame)` ← **只看 y，不区分 x** |
| `y > ignoredFrame.maxY` | `processEdgeSnap(mousePos: x, axisMax: screenFrame.maxX, axisLength: width, zones: .bottomEdge, simpleMode: horizontalSimple)` |
| 其他 | `.noAction` |

**EdgeZoneDirections 表（`:42-79`）**：

| 字段 | leftEdge | rightEdge | bottomEdge |
|---|---|---|---|
| `nearCorner` | topLeftQuarter | topRightQuarter | bottomLeftQuarter |
| `half` | topHalf | topHalf | leftHalf |
| `third` | topThird | topThird | leftThird |
| `edgeHalf` | leftHalf | rightHalf | bottomHalf |
| `centerThird` | verticalCenterThird | verticalCenterThird | horizontalCenterThird |
| `farThird` | bottomThird | bottomThird | rightThird |
| `farHalf` | bottomHalf | bottomHalf | rightHalf |
| `farCorner` | bottomLeftQuarter | bottomRightQuarter | bottomRightQuarter |
| `cycleNear` | (topThird, topTwoThirds) | (topThird, topTwoThirds) | (leftThird, leftTwoThirds) |
| `cycleFar` | (bottomThird, bottomTwoThirds) | (bottomThird, bottomTwoThirds) | (rightThird, rightTwoThirds) |

**`processEdgeSnap` 分区（`:136-236`）**，按顺序（`axisMax` = 该轴最大值，`axisLength` = 该轴总长，`mousePos` = 该轴上的坐标）：
```
1. mousePos < axisMax - axisLength*94/95                 → nearCorner   (≈ 0% – 1.05%)
2. mousePos > axisMax - axisLength*1/95                  → farCorner    (≈ 98.95% – 100%)
3. simpleMode                                            → edgeHalf     (短轴：只有角 + 半边)
4. mousePos < axisMax - axisLength*89/95                 → half         (≈ 1.05% – 6.32%)
5. mousePos < axisMax - axisLength*2/3                   → third        (≈ 6.32% – 33.33%)
6. mousePos > axisMax - axisLength*6/95                  → farHalf      (≈ 93.68% – 98.95%)
7. mousePos > axisMax - axisLength*1/3                   → farThird     (≈ 66.67% – 93.68%)
8. 中心区（≈ 33.33% – 66.67%）：
     centerMid = axisMax - axisLength*0.5
     threshold = axisLength*0.05                          // 中心区 ±5% 死区
     if currentDirection == edgeHalf                → 保持 currentDirection（一旦选到"整边半屏"就锁住）
     if currentDirection == centerThird:
          mousePos < centerMid - threshold → cycleNear.twoThirds
          mousePos > centerMid + threshold → cycleFar.twoThirds
          否则                              → 保持 currentDirection
     if currentDirection == cycleNear.twoThirds:  mousePos > centerMid → centerThird，否则保持
     if currentDirection == cycleFar.twoThirds:   mousePos < centerMid → centerThird，否则保持
     if currentDirection == nearCorner          → cycleNear.twoThirds
     if currentDirection == farCorner           → cycleFar.twoThirds
     if currentDirection ∈ {half, farHalf, third, farThird}:
          mousePos < centerMid - threshold → cycleNear.twoThirds
          mousePos > centerMid + threshold → cycleFar.twoThirds
          否则                              → centerThird
     default                                    → edgeHalf
```
**中心区 cycle 逻辑的语义**：中心区不直接固定一个动作，而是依据 `currentDirection`（上一帧的方向，来自 `resizeContext.action.direction`）逐级推进：`近端角 → 近端 2/3 → 中心 1/3（或反向 2/3）→ 保持`；`整边半屏（edgeHalf）一旦选定则稳定不动`；未进入过任何象限时默认给 `edgeHalf`。

**`processTopSnap`（`:238-268`）**（只看 x）：
```
mouseX < maxX - width*94/95   → .topLeftQuarter     (≈ 0% – 1.05%)
mouseX < maxX - width*4/5     → .topHalf            (≈ 1.05% – 20%)
mouseX > maxX - width*1/95    → .topRightQuarter    (≈ 98.95% – 100%)
mouseX > maxX - width*1/5     → .topHalf            (≈ 80% – 98.95%)
否则                          → .maximize           (中心 20% – 80%)
```
注意顺序：**nearCorner 先于 nearHalf 判断，farCorner 也在 farHalf 之前**，所以 0–1.05% 与 98.95–100% 是角，1.05–20% 与 80–98.95% 是 topHalf，中间 20–80% 是 maximize；**顶边不产生 thirds**。

---

## 7. 径向菜单 UI 规格

### 7.1 尺寸与位置

| 项 | 值 | 位置 |
|---|---|---|
| 面板边长 `windowSize` | `100 + 80 = 180` | `RadialMenuController.swift:37` |
| 视图内容边长 `radialMenuSize` | `100`；外层 `.padding(40)` → 100 + 80 = 180 | `RadialMenuView.swift:18, 36` |
| 面板定位 | `lockRadialMenuToCenter && NSScreen.main` → `(screenFrame.midX − 90, screenFrame.midY − 90)`；否则 `(mouseX − 90, mouseY − 90)`，`mouse = context.initialMousePosition` | `RadialMenuController.swift:55-72` |
| 圆角默认 / 范围 | `radialMenuCornerRadius` 默认 `50`，滑块 `30...50`（clampsUpper/Lower = true） | `Defaults+Extensions.swift:30`、`RadialMenuConfigurationView.swift:38-44` |
| 厚度默认 / 范围 | `radialMenuThickness` 默认 `22`，滑块 `10...35` | `Defaults+Extensions.swift:31`、`RadialMenuConfigurationView.swift:55` |
| 圆角/厚度联动 | 圆角改小 → 若 `cornerRadius − 1 < thickness` 则 `thickness = cornerRadius − 1`；厚度改大 → 若 `thickness + 1 > cornerRadius` 则 `cornerRadius = thickness + 1` | `RadialMenuConfigurationView.swift:46-67` |
| 圆形 vs 方形 | `radialMenuCornerRadius >= radialMenuSize/2 − 2`（即 ≥ 48）→ Circle 变体；否则 RoundedRectangle 变体 | `RadialMenuView.swift:139, 161, 181` |

### 7.2 面板属性（`RadialMenuController.swift:39-52`）

`ActivePanel`（`Loop/Window Action Indicators/ActivePanel.swift`：覆写 `hasKeyAppearance = true`、`hasActiveAppearance = true` 的 `NSPanel`）：
- `styleMask: [.borderless, .nonactivatingPanel]`、`backing: .buffered`、`defer: true`、`contentRect: .zero`
- `ignoresMouseEvents = true`
- `collectionBehavior = .canJoinAllSpaces`
- `hasShadow = false`
- `backgroundColor = .clear`
- **`level = .screenSaver`**
- `contentView = NSHostingView(rootView: RadialMenuView(viewModel:))`

### 7.3 槽位角度与选中项角度

- **槽位角度公式**（`RadialMenuViewModel.swift:48-53`）：
  `directionalCount = slots.count − 1`；`index < directionalCount` → `Angle(degrees: index * (360 / directionalCount) − 90)`；否则 → `.center`（最后一项）。
  → 默认 9 槽（8 方向 + 1 中心）时每槽 45°，第 0 槽 −90°（正上方），与 `MouseInteractionObserver` 的角度归一一致。
- **方向选择器扇形**：以 `viewModel.angle` 为中心，跨度 **±22.5°**。
  - 圆形：`DirectionSelectorCircleSegment` —— 从中心点连线 + 半径 = `radialMenuSize`（=100）的圆弧，`startAngle = angle − 22.5`、`endAngle = angle + 22.5`、`clockwise: false`（`DirectionSelectorCircleSegment.swift:19-40`）；`animatableData` 暴露 angle 以做补间。
  - 方形：`DirectionSelectorSquareSegment` —— `RoundedRectangle(cornerRadius:)` 的 `.trim(from: (angle−22.5).normalized/360, to: (angle+22.5).normalized/360)`，`lineWidth = radialMenuThickness * 2`；再叠一个 `(angle − 180 ± 22.5)` 的同样的 trim 并 `rotationEffect(180°)`（对边对称高亮）（`DirectionSelectorSquareSegment.swift:15-32`）。
- **角度动画**（`RadialMenuViewModel.swift:135-167`）：
  - `targetAngle`：`position(for: effectiveWindowAction)` 为 `.direction(d)` → `d`；否则 `currentAction.radialMenuAngle(context:)`。
  - `closestAngle = Angle.degrees(angle).angleDifference(to: targetAngle)`（取最短角差）；`angle += closestAngle.degrees`。
  - `shouldAnimate`：`abs(closestAngle.degrees) < 179`，且存在 `previousAction` 且（`position(for: previousAction)` 是 `.direction` 或 `previousAction.direction.hasRadialMenuAngle`）。
  - 动画曲线：`Defaults[.animationConfiguration].radialMenuAngle`；不满足则 `.linear(duration: 0)`。
- **`radialMenuAngle(context:)`**（`WindowAction.swift:250-260`）：`guard direction.hasRadialMenuAngle`；`targetFrame = context.getTargetFrame().normalized`；`angle = CGPoint(0.5, 0.5).angle(to: targetFrame.center)`；返回 `(-angle).normalized()`（即把目标帧中心相对屏幕中心的方向映射为角度）。

### 7.4 绘制元素与颜色

- **填充**（`RadialMenuView.swift:117-131`）：`LinearGradient(colors: [accentColorController.color1, color2], startPoint: .topLeading, endPoint: .bottomTrailing)` 铺满 `Rectangle`。
- **遮罩**（`:133-157`）：`directionSelectorMask` —— `shouldFillRadialMenu` → 整块白（填满整个圆/方）；否则用 `DirectionSelectorCircleSegment`/`DirectionSelectorSquareSegment` 按 `viewModel.angle` 生成扇区，并 `opacity(shouldHideDirectionSelector ? 0 : 1)`。
- **外框**（`:159-177`）：圆形 = 两个 `Circle().stroke(.quinary, lineWidth: 2)`（第二个 `.padding(radialMenuThickness)`）；方形 = 两个 `RoundedRectangle(cornerRadius:)` / `(cornerRadius − thickness)` 的 `stroke(.quinary, lineWidth: 2)` + padding。
- **形状遮罩**（`:179-189`）：`Circle()/RoundedRectangle().strokeBorder(.black, lineWidth: radialMenuThickness)` —— 只有"环带"部分的填充可见（内圈中空）。
- **背景**：macOS < 26 用 `VisualEffectView(material: .hudWindow, blendingMode: .behindWindow, state: .active)`（`:99`）；macOS 26+ 用 `.glassEffect(.regular.tint(color1.opacity(0.025)), in: .rect(cornerRadius: radialMenuCornerRadius))` 并在 `appearsActive` 时画 0.5 pt 内描边（`innerBorderThickness = 0.5`，`inset(by: radialMenuThickness − 0.5)`，颜色：暗色 = `.white.opacity(0.25).mix(with: color1, by: 0.25)`，亮色 = `.white`，用 `LinearGradient([white, clear, white])` 遮罩）（`:46-94`）。
- **图标**（`:191-206`）：`viewModel.radialMenuImage`，`foregroundStyle(accentColorController.color1)`，`font(.system(size: 20, weight: .bold))`，铺满全框居中；macOS 26+ 用 `.symbolEffect(.drawOn, options: .speed(2))` 与 `.contentTransition(.symbolEffect(.replace, options: .speed(2)))`。
- **阴影**：`shadow(radius: 10)`（预 Tahoe，`:111`）；Tahoe 用 `.shadow(color: .black.opacity(isShadowShown ? 0.2 : 0), radius: 10)`（`:92`）。
- **缩放**：`.scaleEffect(shouldFillRadialMenu ? 0.85 : 1.0)`（`:93, 114`）。
- **文本**：径向菜单本体**不绘制动作名称文本**；文本仅出现在设置页的槽位列表（`RadialMenuActionItemView` → `BindingActionSelection` → `BindingActionLabel`：图标 + `action.getName()`）。

### 7.5 出现 / 关闭动画

- **出现**：
  - `RadialMenuController.open`（`:23-33`）：若面板已存在 → `viewModel.setIsShown(true, animationDuration: 0.1)` 并 `orderFrontRegardless()`。
  - 首次创建面板时，由 `RadialMenuView.onAppear`（`:40-42`）调用 `viewModel.setIsShown(true, animationDuration: isSettingsPreview ? 0.0 : 0.1)`。
- **关闭**：`RadialMenuController.close()`（`:79-93`）：`setIsShown(false, animationDuration: 0.15)` → `sleep(0.15 s)` → `orderOut` + `close` + 置 nil（可取消的 `closeTask`）。
- **`setIsShown` 实现**（`RadialMenuViewModel.swift:105-123`）：
  ```
  duration = Defaults[.animationConfiguration].animateRadialMenuAppearance ? animationDuration : 0.0
  if duration == 0 { isShown = newState; isShadowShown = newState; return }
  withAnimation(.smooth(duration: duration)) { isShown = newState }
  shadowAnimationTrimFactor = 0.05
  shadowDelayOffset = newState ? 0.05 : 0.0
  withAnimation(.smooth(duration: duration - 0.05).delay(shadowDelayOffset)) { isShadowShown = newState }
  ```
- **`AnimationConfiguration`**（`Loop/Utilities/AnimationConfiguration.swift`，`Int` 枚举，默认 `.snappy`，`Defaults+Extensions.swift:46`）：

| case | rawValue | `name` | `previewWindow` | `radialMenuSize` | `radialMenuAngle` | `animateRadialMenuAppearance` |
|---|---|---|---|---|---|---|
| `.fluid` | 0 | "Fluid" | `.timingCurve(0, 0.26, 0.45, 1, duration: 0.325)` | `.easeOut(duration: 0.2)` | `.timingCurve(0.22, 1, 0.36, 1, duration: 0.2)` | true |
| `.relaxed` | 1 | "Relaxed" | `.timingCurve(0.15, 0.8, 0.46, 1, duration: 0.3)` | `.easeOut(duration: 0.2)` | 同上 | true |
| `.snappy` | 2 | "Snappy" | `.timingCurve(0.22, 1, 0.47, 1, duration: 0.25)` | `.easeOut(duration: 0.2)` | 同上 | true |
| `.brisk` | 3 | "Brisk" | `.timingCurve(0.25, 1, 0.48, 1, duration: 0.15)` | `.easeOut(duration: 0.15)` | 同上 | true |
| `.instant` | 4 | "Instant" | `nil`（无动画） | `.easeOut(duration: 0.1)` | `.linear(duration: 0)` | false |

- 另：`.animation(animationConfiguration.radialMenuSize, value: viewModel.currentAction)`（`RadialMenuView.swift:38`）；颜色变化用 `luminareAnimation`（`:39`）。
- 视图转场（Tahoe）：`.transition(.scale(scale: 1.25).combined(with: .opacity))`（`:87`）；预 Tahoe 用 `.opacity(viewModel.isShown ? 1 : 0)`（`:113`）。

### 7.6 `shouldFillRadialMenu` / `shouldHideDirectionSelector` / 无窗口警告

**`position(for:)` 槽位匹配（`RadialMenuViewModel.swift:43-75`）** —— 依赖 `WindowActionCache.shared.linkResolver`：
```
resolver = WindowActionCache.shared.linkResolver
slots    = resolver.radialMenuActions
gestures = Defaults[.enableGestures] ? resolver.gestures : []

1) slots.firstIndex { $0.isSource(of: action) } → slotPosition(index)
2) gestures.first { $0.isSource(of: action) } 且有 kind.radialMenuAngle → .direction(angle)
3) slots.last?.runs(action, with: resolver) == true → .center
4) slots.dropLast().firstIndex { $0.runs(action, with: resolver) } → slotPosition(index)
5) gestures.filter { $0.runs(action, with: resolver) }.compactMap { $0.kind?.radialMenuAngle }.first → .direction
6) 都不匹配 → nil
```
- `isSource(of:)`（`BindingLink.swift:243-245`）：`id == action.id || bindingTarget?.action?.id == action.id`。
- `runs(_:with:)`（`:231-241`）：`resolvedAction(with:)?.id == action.id`，或链接指向的 `identity.id == action.id`，或链接目标的 `action.id == action.id`。

**`shouldFillRadialMenu`（`ViewModel:77-83`）**：
```
switch position(for: effectiveWindowAction) {   // effectiveWindowAction = parentAction ?? currentAction
case .center:    true         // 中心槽动作 → 整个圆/方填满
case .direction: false        // 方向槽动作 → 只画扇区
case nil:        effectiveWindowAction.direction.shouldFillRadialMenu
}
```
`WindowDirection.shouldFillRadialMenu`（`WindowDirection.swift:185-187`）：`{fullscreen, maximize, almostMaximize, maximizeHeight, maximizeWidth, fillAvailableSpace}` 或 `willCenter`（`{center, macOSCenter, verticalCenterHalf, horizontalCenterHalf}`，`:136`）。

**`shouldHideDirectionSelector`（`ViewModel:85-93`）**：
```
if position(for: effectiveWindowAction) != nil { return false }   // 用户配置的径向槽/手势动作 → 永远显示方向选择器
return currentAction.direction.hasRadialMenuAngle != true
    || (currentAction.direction.isCustomizable == true && currentAction.direction != .stash)
```
- `hasRadialMenuAngle`（`WindowDirection.swift:180-183`）：排除 `noAction, noSelection, minimize, minimizeOthers, hide, close, initialFrame, undo, cycle`，并排除 `shouldFillRadialMenu`、`willChangeScreen`、`willChangeSpace`、`willAdjustSize`、`willShrink`、`willGrow`、`willMove`、`willFocusWindow`。
- `isCustomizable`（`:137`）：`{custom, stash}`。
- → 结论：**无方向角度的动作（最小化/隐藏/关闭/cycle/尺寸调整/移动/聚焦/切换屏幕或桌面/填充整屏/居中）以及 `custom` 隐藏选择器；`stash` 不隐藏。**

**无窗口警告图标（`ViewModel:95-103`）**：
```
if window == nil && !isSettingsPreview && currentAction.direction.needsWindow {
    Image(systemName: "exclamationmark.triangle")
} else if let image = currentAction.image { image.image } else { nil }
```
`needsWindow`（`WindowDirection.swift:135`）= `!(noSelection || willFocusWindow || willChangeScreen || switchesDesktop)`。
`window` 来自 `updateContext(with: context)` 的 `context.window`（`ViewModel:125-133`）。

**整条显示链（`WindowActionIndicatorService.swift`）**：
```
openAndUpdate(context:, hideOnNoSelection:):
  if hideOnNoSelection && context.action.direction == .noSelection {
      radialMenuController.update(context: context)   // 径向菜单要收到 .noSelection（缓存选中项的语义）
      closeAll()                                      // 预览无"未选中"态，只关闭
      return
  }
  if Defaults[.previewVisibility] { previewController.open(context: context) }
  if Defaults[.radialMenuVisibility] { radialMenuController.open(context: context) }
closeAll() { radialMenuController.close(); previewController.close() }
```
`hideOnNoSelection` 由调用方（LoopManager）按 `hideOnNoSelectionForKeybinds` 等传入（见 §11）。

---

## 8. 预览窗口 UI 规格

### 8.1 参数与默认值（`Loop/Extensions/Defaults+Extensions.swift:35-42`）

| Defaults 键 | 默认值 | 设置控件范围 | 位置 |
|---|---|---|---|
| `previewVisibility` | `true` | 开关 / 与 `windowSnapping` 联动为两选项 | `PreviewConfiguration.swift:29-45` |
| `previewPadding` | `10` | 滑块 `0...20` pt（clampsLower = true） | `:48-58` |
| `previewCornerRadius` | `10` | 滑块 `0...25` pt（clampsLower = true） | `:61-72`, `:100-110` |
| `previewBorderThickness` | `4` | 滑块 `0...10` pt | `:75-85` |
| `previewUseWindowCornerRadius` | `true` | 开关（macOS 26+ 才可有 UI） | `:92-97` |
| `previewBackgroundStyle` | `.system` | 菜单：System / Custom | `:116-122` |
| `previewBackgroundEnableBlur` | `false` | 开关（仅 Custom 时显示） | `:125` |
| `previewBackgroundAccentOpacity` | `0.1` | 滑块 0...100%（步进 10，显示 ×100 换算） | `:127-140` |
| `previewStartingPosition` | `.actionCenter` | （仅 Defaults，设置页无控件 → 见 §11） | `Defaults+Extensions.swift:156` |
| `animationConfiguration` | `.snappy` | 见 §7.5 | `:46` |

### 8.2 外观（`Loop/Window Action Indicators/Preview Window/PreviewView.swift`）

- **圆角取值**（`:28-48`）：
  - 若 `viewModel.overrideCornerRadii?.inset(by: previewPadding)` 存在且非 `.zero` → 用它；
  - 否则 `radius = (macOS 26+ && previewUseWindowCornerRadius) ? 16 : previewCornerRadius`，四角相同。
- **布局**（`:50-61`）：`windowView().compositingGroup().frame(width: computedFrame.width, height: computedFrame.height).offset(x: computedFrame.minX, y: computedFrame.minY).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading).opacity(isShown ? 1 : 0)` —— 面板覆盖整屏，预览帧用**屏幕局部坐标**通过 `offset` 定位。
- **背景层**（`:63-110`，自下而上）：
  1. `Color.black.opacity(previewBackgroundStyle == .system ? 0.15 : 0)`
  2. `VisualEffectView(material: .hudWindow, blendingMode: .behindWindow, state: .active).opacity(previewBackgroundStyle == .custom && previewEnableBlur ? 1 : 0)`
  3. `LinearGradient([color1, color2], .topLeading → .bottomTrailing).opacity(previewBackgroundStyle == .custom ? previewBackgroundAccentOpacity : 0)`
  4. `.clipShape(.rect(cornerRadii:))`
  5. 内描边 `UnevenRoundedRectangle(cornerRadii:).strokeBorder(.quinary, lineWidth: 1)`
  6. 外描边 `UnevenRoundedRectangle(cornerRadii:).stroke(LinearGradient([color1, color2], .topLeading → .bottomTrailing), lineWidth: previewBorderThickness).shadow(color: .black.opacity(0.2), radius: 10)`
  7. `.padding(previewPadding + previewBorderThickness / 2)`
  8. 颜色/开关变化用 `luminareAnimation`。
- **`PreviewBackgroundStyle`**（`PreviewBackgroundStyle.swift:12-25`）：`system`（"System"，半透明黑，模仿系统平铺预览）/ `custom`（"Custom"，可配置模糊 + 强调色渐变）。

### 8.3 显示 / 隐藏条件与起始帧（`PreviewViewModel.swift:31-140`）

```
updateContext(with:isScreenSwitch:):
  macOS 26+ 且有 window → overrideCornerRadii = getCornerRadius(for: window)   // 需 previewUseWindowCornerRadius 且 radii 非全 0
  否则 overrideCornerRadii = nil
  paddedFrame = context.getTargetFrame().padded
  if let bounds = context.screen?.displayBounds { paddedFrame.origin -= (bounds.minX, bounds.minY) }   // 全局 → 屏幕局部
  shouldBecomeVisible =
      if !action.direction.hasTargetFrame                       → false
      else if isSettingsPreview && action.willManipulateExistingWindowFrame → false
      else                                                      → paddedFrame.size.area > 0
  分支：
    已显示 && !shouldBecomeVisible → 隐藏
    已隐藏 && shouldBecomeVisible → 若 !isScreenSwitch 则 computedFrame = computeStartingFrame(...)；显示；目标帧 = paddedFrame
    已显示 && shouldBecomeVisible → 目标帧 = paddedFrame
  if isScreenSwitch { 直接赋值（无动画） } else { withAnimation(Defaults[.animationConfiguration].previewWindow) { ... } }
```
- `hasTargetFrame`（`WindowDirection.swift:175-178`）：排除 `noAction, noSelection, cycle, minimize, minimizeOthers, hide, close` 以及 `willFocusWindow`、`willChangeSpace`、`willChangeScreen`。
- `willManipulateExistingWindowFrame`（`WindowAction.swift:191-200`）：`willAdjustSize || willShrink || willGrow || willMove`（设置页没有真实窗口，无法预览这类动作）。
- 帧的 `hasTargetFrame == false` 时隐藏而不是保留上一动作的缓存帧（注释 `:46-50`）。

**起始帧三选一公式**（`computeStartingFrame`，`:102-140`，`Defaults[.previewStartingPosition]`）：
| 取值 | 公式 |
|---|---|
| `.screenCenter` | `center = context.screen.frame.center`；再减去 `screenFrame.minX/minY` → `CGRect(origin: center, size: .zero)`（从屏幕中心零尺寸放大） |
| `.radialMenu` | `mouse = context.initialMousePosition`；再减去 `screenFrame.minX/minY` → `CGRect(origin: mouse, size: .zero)` |
| `.actionCenter`（默认） | `w = targetFrame.width * 0.8`，`h = targetFrame.height * 0.8`，`origin = (targetFrame.midX − w/2, targetFrame.midY − h/2)`（从 80% 尺寸居中放大） |

### 8.4 面板与动画时序（`PreviewController.swift`）

- `open(context:)`（`:19-63`）：`guard let screen = context.screen`；面板已存在时若 `window.screen != screen` → `window.setFrame(screen.frame, display: true)` 并记 `didScreenSwitch = true`；`orderFrontRegardless()`；`viewModel.updateContext(with: context, isScreenSwitch:)`。
- 面板属性（`:44-58`）：`ActivePanel`，`.borderless + .nonactivatingPanel`、`buffered`、`defer`；`ignoresMouseEvents = true`；`collectionBehavior = .canJoinAllSpaces`；`hasShadow = false`；`backgroundColor = .clear`；**`level = NSWindow.Level(screenSaver.rawValue − 1)`**（比径向菜单低一级）；`contentView = NSHostingView(PreviewView)`；`setFrame(screen.frame, display: true)`（覆盖整屏）。
- `close()`（`:65-79`）：`viewModel.setIsShown(false)` → `sleep(0.4 s)` → `orderOut` + `close`。
- 动画曲线：全部来自 `Defaults[.animationConfiguration].previewWindow`（见 §7.5 表；`.instant` 时为 `nil`，即无动画）。
- 位置换算：`PreviewView` 内一切都是**屏幕局部坐标**（`offset` 相对面板左上角）；`updateContext` 里已减掉 `screen.displayBounds.minX/minY`；`computeStartingFrame` 也分别减掉 `screen.frame.minX/minY`。

---

## 9. 设置窗口规格

### 9.1 结构（`SettingsContentView.swift`、`SettingsTab.swift`）

- 布局：`LuminareDividedStack` = 侧边栏（宽 **215**，`padding(.top, titleBarHeight)`）+ 内容 `LuminarePane`（宽 **410**）+ 可选 inspector（宽 **520**，`padding(12)`，背景 `BackdropBlurView(radius: 6)`）（`SettingsContentView.swift:37-112`）。
- 侧边栏分三组（`:39-41`）：`"Theming"` = `[.icon, .accentColor, .radialMenu, .preview]`；`"Settings"` = `[.behavior, .keybinds, .gestures]`；`"\(Bundle.main.appName)"` = `[.advanced, .excludedApps, .about]`（`SettingsTab.swift:110-112`）。
- Pane header：`tab.icon` + `tab.title`（`.font(.title2)`）+ 右侧 inspector 开关按钮（macOS 26+ 用 `.buttonStyle(.glass(.regular.interactive()))`，宽高 28）（`:49-82`）。
- Inspector 内容（`:86-112`）：`showPreview` → `PreviewView(model.previewViewModel)`（`onGeometryChange` 回填 `model.setPreviewBounds`）；`showRadialMenu` → `RadialMenuView(model.radialMenuViewModel).allowsHitTesting(false)`；`showRadialMenuGuide` → `RadialMenuActionsGuide()`。
  - `showRadialMenu = model.showRadialMenu && radialMenuVisibility`（`:23-25`）
  - `showPreview = model.showPreview && (previewVisibility || windowSnapping)`（`:28-30`）
  - `showRadialMenuGuide = enableRadialMenuCustomization && model.showRadialMenu && currentTab == .radialMenu`（`:32-34`）
- 全局 tint = `accentColorController.color1`（`:114`）。

### 9.2 10 个页签（顺序 / 标题 / 图标 / 颜色 / 指示器）（Windows v1 改为 8 页签，去 Icon/Accent Color，见 §13 / 09 U-12）

| # | case | `title`（localized key → 默认值） | `image` | `color`（`#colorLiteral` RGB） | 位置 |
|---|---|---|---|---|---|
| 1 | `icon` | "Settings tab: Icon" → **Icon** | `sparkles` | (0.310, 0.498, 0.843) | `SettingsTab.swift:16,36,60,75` |
| 2 | `accentColor` | "Settings tab: Accent Color" → **Accent Color** | `paintbrush.pointed.fill` | (0.914, 0.404, 0.380) | `:17,37,61,76` |
| 3 | `radialMenu` | "Settings tab: Radial Menu" → **Radial Menu** | `Image(.loop)`（资源） | (0.851, 0.663, 0.310) | `:18,39,62,77` |
| 4 | `preview` | "Settings tab: Preview" → **Preview** | `inset.filled.center.rectangle` | (0.2706, 0.6627, 0.9020) | `:19,41,63,78` |
| 5 | `behavior` | "Settings tab: Behavior" → **Behavior** | `gearshape.fill` | (0.463, 0.722, 0.278) | `:21,43,64,79` |
| 6 | `keybinds` | "Settings tab: Keybindings" → **Keybinds** | `keyboard.fill` | (0.651, 0.424, 0.247) | `:22,45,65,80` |
| 7 | `gestures` | "Settings tab: Gestures" → **Gestures** | `hand.draw.fill` | (0.4353, 0.4588, 0.9098) | `:23,47,66,81` |
| 8 | `advanced` | "Settings tab: Advanced" → **Advanced** | `wrench.adjustable.fill` | (0.5647, 0.4941, 0.8471) | `:25,49,67,82` |
| 9 | `excludedApps` | "Settings tab: Excluded Apps" → **Excluded Apps** | `xmark.octagon.fill` | (0.784, 0.357, 0.341) | `:26,51,68,83` |
| 10 | `about` | "Settings tab: About" → **About** | `info.circle.fill` | (0.541, 0.541, 0.541) | `:27,53,69,84` |

- 侧边栏图标样式（`:115-131`）：`RoundedRectangle(cornerRadius: 6)` 填充 `tab.color.gradient`、`opacity(0.8)`，overlay 白色 12pt medium 图标 + `shadow(black 0.25, radius 1)`，`frame 22×22`。
- `showIndicator`：仅 `.about` 且 `Updater.shared.updateState == .available` 时为 true（`:88-93`）。
- `id = title`（`:14`）。

### 9.3 Behavior 页（`Settings/Behavior/BehaviorConfiguration.swift`）

分 5 个 `LuminareSection`（`:34-40`）：

**General**（`:51-64`）
| 设置项（UI 文案） | Defaults 键 | 控件 | 默认 | 备注 |
|---|---|---|---|---|
| "Launch at login" | `launchAtLogin` | 开关 | `false` | |
| "Animation speed" | `animationConfiguration` | `LuminareSliderPicker`，选项 `AnimationConfiguration.allCases.reversed()`（Instant→Fluid），显示 `item.name` 等宽字体 | `.snappy` | `:55-62` |

**Window**（`:66-95`）
| UI | 键 | 控件 | 默认 |
|---|---|---|---|
| "Target window" | `resizeWindowUnderCursor` | `LuminarePickerMenu`（`.frontmost` "Active" 图标 `.interfaceWindowOnRectangleDashed` / `.underCursor` "Under Cursor" 图标 `.interfaceWindowAndPointerArrow`）→ `resizeWindowUnderCursor = (selection == .underCursor)` | `false`（Active） |
| "Focus window on resize" | `focusWindowOnResize` | 开关，**仅当 `resizeWindowUnderCursor && !useSystemWindowManagerWhenAvailable` 才显示** | `true` |
| "Move to cursor's screen" | `useScreenWithCursor` | 开关 | `true` |
| "Padding" / "Configure…" 按钮 | （弹窗） | `LuminareButton` + `.luminareModal`，`PaddingConfigurationView().frame(width: 400)`，`luminareModalCornerRadius(24)`，**仅 `!useSystemWindowManagerWhenAvailable` 显示** | `:84-93` |

**Dragging**（`:104-130`）
| UI | 键 | 控件 | 默认 | 备注 |
|---|---|---|---|---|
| "Restore size when dragging" | `restoreWindowFrameOnDrag` | 开关，仅 `!useSystemWindowManagerWhenAvailable` | `false` | |
| "Snap by dragging to screen edges" | `windowSnapping` | 开关；macOS 15+ 且 `SystemWindowManager.MoveAndResize.snappingEnabled` 时追加警示 ToolTip "Conflicts with “Tile by dragging windows to screen edges” in System Settings." | `false` | `:111-124` |
| "Prevent Mission Control at top edge" | `suppressMissionControlOnTopDrag` | 开关，**仅 `windowSnapping` 显示** | `true` | `:126-128` |

**Stage Manager**（`:132-149`）
| UI | 键 | 控件 | 默认 | 备注 |
|---|---|---|---|---|
| "Respect Stage Manager" | `respectStageManager` | 开关 | `true` | |
| "Stage strip size" | `stageStripSize` | 滑块 `50...250` pt，step 1，`clampsUpper: false` | `150` | 仅 `respectStageManager` 显示 |

**Stash**（`:151-171`）
| UI | 键 | 控件 | 默认 | 备注 |
|---|---|---|---|---|
| "Animate stashing" | `animateStashedWindows` | 开关 | `true` | |
| "Peek size" | `stashedWindowVisiblePadding` | 滑块 `1...100` pt | `20` | 变更时异步 `StashManager.shared.onConfigurationChanged()` |
| "Focus next window when stashing" | `shiftFocusWhenStashed` | 开关 | `true` | |

### 9.4 Padding 弹窗（`Settings/Behavior/Padding Configuration/PaddingConfigurationView.swift`）

- 根：`LuminareForm` + `ScreenView { PaddingPreview($paddingModel) }`（`disabled(!enablePadding)`）（`:22-28`）。
- 开关："Apply padding" → `enablePadding`（默认 `false`）（`:29-31`）。
- 模式选择器 `paddingMode()`（`:67-110`）：`LuminarePicker(elements: [false, true], columns: 2)`：
  - `false` → `square` + "Simple"；`true` → `slider.horizontal.3` + "Custom"。
  - set 时：`paddingModel.configureScreenPadding = newValue`；切回 Simple 时若 `allEqual` → `top/bottom/right/left = window`，否则 `window = top = bottom = right = left = 0`（`:78-92`）。
- 字段（`PaddingConfiguration`：`window`, `externalBar`, `top`, `bottom`, `right`, `left`, `configureScreenPadding`；`Loop/Window Management/Window Manipulation/PaddingConfiguration.swift:11-37`）：
  - **Simple**（`!configureScreenPadding`）：单个 "Padding" 滑块，写入 `window` 并同步到 `top/bottom/right/left`（`:112-136`）。
  - **Custom**（`configureScreenPadding`）："Top" / "Bottom" / "Right" / "Left" 四个滑块（`$paddingModel.top` 等），`luminareSliderLayout(.compact(textBoxWidth: 76))`（`:138-195`）。
  - 额外 section（仅 Custom）："Window gaps" → `paddingModel.window`；"External bar"（带 ToolTip "Leaves room for a custom menu bar."）→ `paddingModel.externalBar`（`:197-229`）。
  - 全部滑块范围 `range = 0...100`，`SettingUnit.points`（step 1，suffix "pt"），`clampsUpper: false`（`:20, 127-132`）。
- 持久化：`onChange(of: paddingModel)` → 若非"滑块编辑中"（`isDeferringDefaultsCommit`）则 `Defaults[.padding] = paddingModel`；滑块拖动结束（`onEditingCommit`）时提交（`:60-64, 231-238`）。
- 默认值：`Defaults[.padding] = .zero`（所有字段 0，`configureScreenPadding = false`）（`Defaults+Extensions.swift:51`、`PaddingConfiguration.swift:25-33`）。
- `PaddingConfiguration` 派生：`totalTopPadding = top + externalBar`（`:21-23`）、`allEqual`（`:35-37`）、`applyToBounds(_:screen:)` 含 `ignoreNotch` 处理（`:39-50`）。

### 9.5 Keybinds 页（`Settings/Keybinds/**`）

**结构**（`KeybindsConfigurationView.swift:53-67`）：3 个 section —— `triggerKeySection`、`settingsSection`（2 个小节）、`keybindsSection`。`@BindingLinks private var linkResolver`。

**Trigger Key 段**（`:69-76`）：`TriggerKeycorder($triggerKey)` + `.luminareBorderedStates(.normal)`。

**设置段**（`:78-119`，第二个 `LuminareSection` 标题 "Cycles"）：
| UI | 键 | 控件 | 默认 | 备注 |
|---|---|---|---|---|
| "Distinguish left and right modifier keys" | `sideDependentTriggerKey` | 开关 | `true` | |
| "Trigger delay" | `triggerDelay` | 滑块 `0...1` 秒，step 0.1，`SettingUnit.seconds` | `0` | |
| "Hide when no action is selected" | `hideOnNoSelectionForKeybinds` | 开关 | `false` | |
| "Double-click to trigger" | `doubleClickToTrigger` | 开关 | `false` | |
| "Middle-click to trigger" | `middleClickTriggersLoop` | 开关 | `false` | |
| "Apply trigger delay on middle-click" | `enableTriggerDelayOnMiddleClick` | 开关，仅 `middleClickTriggersLoop && Defaults[.triggerDelay] != 0` | `false` | `:49-51, 102-104` |
| "Always start from the first action"（ToolTip "When off, each window's cycle continues where it left off."） | `cycleModeRestartEnabled` | 开关 | `false` | `:108-113` |
| "Cycle backward with Shift" | `cycleBackwardsOnShiftPressed` | 开关，仅当触发键不含 `kVK_Shift`（`triggerKey.map(\.baseModifier).contains(.kVK_Shift)` 为 false） | `true` | `:45-47, 115-117` |

**Keybinds 列表段**（`:121-162`）：
- 按钮行：`Add`（`keybinds.insert(Keybind(), at: 0)`）+ `BindingRemoveButton(selection:)`（`:123-129`）。
- `LuminareList(items: $keybinds, selection: $model.selectedKeybinds, id: \.id)`；空态："No keybinds" / "Click “Add” to add a keybind"（`:132-149`）。
- 选中变化 → `windowModel.isPreviewingUserSelection = true` + `setPreviewedAction(to:)`（仅当恰好选中 1 条）（`:34-37, 150-157`）。

**`KeybindItemView`**（`:12-111`）：`BindingRow(trailingSpacing: 6)`：
- 主行：`BindingActionSelection(target: $keybind.target, owner: keybind.identity, help: "Customize this keybind's action.")`
- trailing：
  - 重复键（`Keybind.conflictingIDs(in: others + [keybind], triggerKey:, isTriggerSideDependent:)` 含自身）→ 红色三角 ToolTip "Another keybind uses this key combination."（`:25-28, 39-41`）
  - `!keybind.bypassTriggerKey` → `triggerKeyIndicator`（触发键修饰图标 + "plus"）+ `.fadesWhenCrowded()`（`:43-47, 82-99`）
  - `Keycorder($keybind)`，`opacity(hasDuplicateKeybinds || !keybind.isAssigned ? 0.5 : 1)`，`luminareTint(.red)`，`luminareCornerRadius(8)`，右键菜单含 Unlink/Link Trigger Key + Clear Keybind（`:49-54, 101-110`）

**`Keycorder`（动作键录制器，`Keybind Recorder/Keycorder.swift`）**：
- `keyLimit = 6`（`:17`）。
- 开始录制（`:107-147`）：`selectionKeybind = []`、`isActive = true`、**`LoopManager.shared.keybindTrigger.stop()`**、`fnKeyState.reset(isPressed: NSEvent.modifierFlags.contains(.function))`；`LocalEventMonitor(events: [.keyDown, .keyUp, .flagsChanged])`：
  - 先 `fnKeyState.update(with: event)`；
  - `flagsChanged` → 只用于 Fn 跟踪，返回 event；
  - `event.keyCode == .kVK_Placeholder` → 吞掉（返回 nil）；
  - `keyDown && !isARepeat`：`Escape` → `finishedObservingKeys(wasForced: true)` 并吞掉；否则 `handleKeyDown(with:)`；
  - `keyUp` → `finishedObservingKeys()` 并吞掉。
- `handleKeyDown`（`:150-185`）：`currentKeys = (selectionKeybind + [keyCode]).map { $0.baseKey(isFnPressed: fnKeyState.isPressed) }`；`flags = fnKeyState.filteredFlags(CGEventFlags(cocoaFlags: modifierFlags ∩ .deviceIndependentFlagsMask))`（去掉左右依赖）；`validModifiers = bypassTriggerKey ? flags.keyCodes : flags.keyCodes.filter { !Defaults[.triggerKey].map(\.baseModifier).contains($0) }`（普通模式剔除触发键修饰）；`finalKeys = Set(currentKeys + validModifiers)`；**超限校验 `finalKeys.count <= 6`**，否则 errorMessage = "You can only use up to 6 keys in a keybind." + shake。
- `finishedObservingKeys(wasForced:)`（`:187-205`）：`willSet = !wasForced && checkValidKeybindConditions()`；true → 提交 `validCurrentKeybind = selectionKeybind`，false → 回退；停止 monitor；`Task { await LoopManager.shared.keybindTrigger.start() }`。
- `checkValidKeybindConditions`（`:207-243`）：与旧值相同 → false；bypass 模式下不含修饰键 → "Include at least one modifier key."；与 `Defaults[.keybinds]` 任一 keybind 冲突（`Keybind.conflictingIDs(in: [keybind, selection], triggerKey:)` 非空）→ 错误文案按 `resolvedAction` 生成（有 name → "That keybind is already being used by \(name)."；`.custom` → "…another custom keybind."；`.stash` → "…another stash keybind."；否则 "…\(direction.name.lowercased())."）。
- 其它约束：`allowsHitTesting(model.selectedKeybinds.count <= 1)`（多选时禁用）× 监听 `model.currentEventMonitor` 与 `appearsActive` 变化时强制结束（`:85-94, 102`）；`validCurrentKeybind` 外部变化时同步（`:95-99`）。
- 显示：空 → `exclamationmark.triangle`（27×27）；否则按"修饰键优先、再按码值排序"渲染 `modifierSystemImage` 或 `humanReadable`（`:45-73`）。

**`TriggerKeycorder`（触发键录制器，`TriggerKeycorder.swift`）**：
- `keyLimit = 5`（`:17`）。
- 录制（`:129-162`）：`selectionKey = []`、`isActive = true`、停止 `keybindTrigger`；`LocalEventMonitor(events: [.keyDown, .flagsChanged])`：
  - `keyDown` 只用于 Escape（`wasForced: true`），一律返回 nil；
  - `flagsChanged`：`selectionKey.formUnion(flags.keyCodes)`；`keycodes.isEmpty && !selectionKey.isEmpty` → `finishedObservingKeys()`；`!keycodes.isEmpty && selectionKey.isEmpty` → shake（表示先松开了）。
- 结束（`:164-189`）：`willSet = !wasForced`；**`selectionKey.count > 5` → willSet = false + shake + popover "You can only use up to 5 keys in your trigger key."**；提交或回退；重启 `keybindTrigger`。
- 显示：空 → "Set a trigger key…"（录制中）/ "None"；非空 → 按 `sortedKeys`（sideDependent 时原样，否则 `baseModifiers`）渲染 `TriggerKeycorderKeyView` 并用 `Divider` 分隔（`:34-37, 64-87`）。
- `Change` 按钮：`shouldShowChangeButton = (totalWidth − (triggerKeyIndicatorWidth + 4)) < changeButtonWidth` 时隐藏（`:39-42`）。
- `TriggerKeycorderKeyView`（`:198-223`）：图标 `key.modifierSystemImage ?? "exclamationmark.circle.fill"`；sideDependent 时前缀 "Left "/"Right "（依据 `key.isModifierOnRightSide`）。

**`BindingActionSelection`（动作选择按钮，`Settings/BindingActionSelection.swift`）**：
- 组成（`:110-182`）：`BindingActionLabel`（`opensRadialMenu` 时显示 Loop 图标 + "Radial Menu"；否则 `IconView(action:)` + `action.getName()`；`action == nil` 时显示 `bolt.horizontal.fill` + 缺失链接标题）+ 右侧 info ToolTip（`direction.infoText`）+ 链接徽章 `BindingLinkBadge`（点开可 Unlink）+ `slider.horizontal.3`（`direction.isCustomizable` 时开 Editor）+ `repeat`（`direction == .cycle` 时开 Editor）。
- `ActionPickerView` 弹窗：`frame(width: 300, height: 300)`，`arrowEdge: .top`，`shouldHideAnchor: true`，`shouldAnimate: false`（`:76-85`）。
- 选择流程（`:46-72`）：若 `opensRadialMenu`（手势打开径向菜单）→ 忽略选择；若选了 `.direction(d)` 且 `BindingLinkResolver.current.wouldUnlinkCycleSteps(picking: d, for: target, owner: owner)` → 弹确认框（标题 "A cycle step links to the action you're changing."，按钮 Unlink/Cancel，消息 "Unlinking keeps the current action in each affected step."）；否则 `target.pick(item, owner:)`，若返回 direction 则按 `direction.isCustomizable` / `== .cycle` 直接打开对应编辑器。
- `editableAction` 绑定（`:28-44`）：有 owner 时读写该绑定（`BindingStore.saveEdited`），无 owner 时仅在 id + direction 未变时 `target.saveEdited`。
- 链接解析器（`:288-307`）：`BindingLinks` 组合 `Defaults[.keybinds] / [.gestures] / [.radialMenuActions] / [.enableRadialMenuCustomization]`；**未开启 `enableRadialMenuCustomization` 时用 `RadialMenuBinding.defaults` 作为"径向菜单"，但仍以保存值为 `savedRadialMenuActions`**。

**`ActionPickerView`（`Settings/ActionPickerView.swift`）**：
- `Item`（`:15-20`）：`.direction(WindowDirection)` / `.binding(BindingIdentity)`；`owner: BindingIdentity?`，`nil` 表示在 cycle 步骤里（`:30-40`）。
- 分节顺序 = `directionSections + [moreSection] + linkSections`（`:107`）。
- **方向分节**（来自 `PickerSection.windowDirections`，`Loop/Utilities/PickerList.swift:178-218`；各节动作来自 `WindowDirection.swift:88-121`）：

| 分节标题 | 动作 |
|---|---|
| General | fullscreen, maximize, almostMaximize, maximizeHeight, maximizeWidth, fillAvailableSpace, center, macOSCenter, minimize, minimizeOthers, hide, close |
| Halves | topHalf, verticalCenterHalf, bottomHalf, leftHalf, horizontalCenterHalf, rightHalf |
| Quarters | topLeftQuarter, topRightQuarter, bottomLeftQuarter, bottomRightQuarter |
| Horizontal Thirds | rightThird, rightTwoThirds, horizontalCenterThird, leftTwoThirds, leftThird |
| Vertical Thirds | topThird, topTwoThirds, verticalCenterThird, bottomTwoThirds, bottomThird |
| Horizontal Fourths | firstFourth, secondFourth, thirdFourth, fourthFourth, leftThreeFourths, rightThreeFourths |
| Screen Switching | nextScreen, previousScreen, leftScreen, rightScreen, topScreen, bottomScreen |
| Move Window to Desktop（仅 macOS 14+，且桌面数 > 1，按 `spaceDestination.desktopNumber <= 当前桌面数` 过滤） | `WindowDirection.desktopMoves`（`WindowDirection.swift:95-104`，未逐项读出，见 §11） |
| Switch Desktop（同样按桌面数过滤） | `WindowDirection.desktopSwitches`（`:105-116`，同上） |
| Size Adjustment | larger, smaller, scaleUp, scaleDown |
| Shrink | shrinkTop, shrinkBottom, shrinkRight, shrinkLeft, shrinkHorizontal, shrinkVertical |
| Grow | growTop, growBottom, growRight, growLeft, growHorizontal, growVertical |
| Move | moveUp, moveDown, moveRight, moveLeft |
| Focus | focusUp, focusDown, focusRight, focusLeft, focusNextInStack |
| Stash | stash, unstash |
| Go Back | initialFrame, undo |
| **More**（`ActionPickerView.swift:50-55`） | cycle 编辑器内：仅 `custom`；否则：`custom` + `cycle` |

- 在 cycle 步骤里，方向列表会**过滤掉 `WindowAction($0).allowsRapidRepeat` 的方向**（"cycle 本身已经重复"）（`:44-46`）。
- **链接分节**（`:57-83`）：顺序为 "Your Keybinds" / "Your Gestures" / "Your Radial Menu"（最后一项仅 `enableRadialMenuCustomization` 时非空，注释：内置径向菜单不落盘，链接修改会丢）。过滤条件：`identity.kind != owner?.kind` 且 `isInCycle ? canBeLinked(fromCycle:) : canBeLinked()`。
  - `canBeLinked(_:)`（`BindingLink.swift:337-339`）：`target(of: identity)?.action != nil` —— **只有持有单动作的绑定可被链接**（链接不会链式/成环）。
  - `canBeLinked(fromCycle:)`（`:328-334`）：`target(of:)?.action.map(canUseAsCycleStep:) ?? false`，`canUseAsCycleStep` = `direction != .cycle && !allowsRapidRepeat`。
- 行渲染（`:109-134`）：`.direction` → `IconView(direction:)` + `direction.name`；`.binding` → `IconView(action:)` + `action.getName()`，重名时追加副标题（径向菜单槽：最后一项显示 `WindowDirection.center.name`，其余 "Slot \(index + 1)"，`:172-178`），右侧 `BindingLinkToolTip(kind:)`（keybind `keyboard.fill` / gesture `hand.draw.fill` / radialMenu `Image(.loop)`，文案 "Links to this keybind/gesture/radial menu action. Changes apply to both."，`:245-269`）。
- 搜索（`:180-241`）：`fuzzyScore(text, pattern)` —— 0 = 前缀、1 = 子串、2 = 子序列（字符按序出现），`nil` = 不匹配；候选来自 `directionSections + linkSections`（**不含 More**），结果按分数升序排列；**`searchResults = matches + moreSection.items`（More 永远排在最后）**（`:209`）。
- `PickerList` 键盘操作（`Loop/Utilities/PickerList.swift:87-134`）：↓/↑ 移动 `arrowSelection`（并 `scrollTo(.center)`）、Return 确认并 dismiss、Escape dismiss；`LazyVStack(spacing: 4)`，分节 header 为 `.fontWeight(.medium)` + `.foregroundStyle(.secondary)` + `padding([.top, .horizontal], 6)`。

**Modal Views（`Settings/Keybinds/Modal Views/`）**：

- **`CustomActionConfigurationView`（custom 编辑器，`:12-364`）**：
  - 顶部 `ScreenView(isBlurred: action.sizeMode != .custom) { ActionPreview(action:) }`（`:60-62`）。
  - 名称文本框：`LuminareTextField(WindowDirection.custom.name, text: action.name ?? "")`（`:81-90`）。
  - Tab 选择（`:23-34, 110-124`）：`position`（"Position"，图标 `viewfinder`）/ `size`（"Size"，图标 `rectangle.expand.diagonal`）。
  - 单位开关（`:126-137`）："Use points" → `action.unit = .pixels` / `.percentage`；切换时把 xPoint/yPoint/width/height 用 `unit.setting.rounded(...)` 取整，percentage 额外 clamp 到 `0...100`。
  - **Position 页**（`:171-274`）：
    - "Use coordinates" 开关 → `action.positionMode = .coordinates / .generic`；
    - generic：9 宫格 anchor 选择器（`anchors = [.topLeft, .top, .topRight, .left, .center, .right, .bottomLeft, .bottom, .bottomRight]`，3 列，用 `anchor.iconAction` 的 `IconView` 渲染）；当 `anchor == .center || anchor == .macOSCenter` 时多出 "Use macOS center" 开关（`:44-46, 212-232`）；
    - coordinates：X / Y 滑块，范围 percentage `0...100` / pixels `0...screen.width|height`，默认值 `action.xPoint ?? 0`、`yPoint ?? 0`（`:234-272`）。
  - **Size 页**（`:277-346`）：`CustomWindowActionSizeMode.allCases` 三列选择器（图标 + 名称）；`== .custom` 时显示 Width/Height 滑块（默认 `width ?? 100`、`height ?? 100`），范围同 Position。
  - 按钮（`:139-168`）："Preview"（**长按** `minimumDuration: 100.0`、`maximumDistance: .infinity` 时打开 `PreviewController`；`disabled(action.sizeMode != .custom)`）+ "Done"。
  - 双向同步（`:67-75, 348-363`）：滑块编辑期间 `isDeferringExternalCommit = true` 不提交；`saveFrameEdits()` 用 `applyingFrameEdits(from: savedAction, to: action)` 合并帧编辑。
  - `onAppear { action.fillDefaults() }`（`:105-107`）。

- **`CycleActionConfigurationView`（cycle 编辑器，`:12-96`）**：
  - 名称：`LuminareTextField(linkResolver.resolvingCycle(of: action).getName(), text: action.name ?? "")`（`:29-35`）。
  - 按钮行（`:38-52`）：`Add` → 若 `action.cycle == nil` 则置 `[]`，再 `append(CycleStep(target: .action(WindowAction(.noAction))))`；`Remove`（destructive，`disabled(selectedSteps.isEmpty)`）→ `action.cycle?.removeAll(where: selectedSteps.contains)`。
  - 列表（`:54-79`）：`LuminareList(items: $action.cycle, selection: $selectedSteps, id: \.id)`，行 = `CycleStepItemView(step:index:)`；空态 "Nothing to cycle through" / "Click “Add” to add an action"；`.luminareListFixedHeight(until: 275)`。
  - "Done" 按钮 + `onAppear { action.fillDefaults() }`（`:82-94`）。
  - **无其他校验字段**（cycle 步骤的合法性由 picker 过滤保证：不含 cycle、不含 rapid-repeat）。

- **`CycleStepItemView`（`:11-48`）**：`BindingRow(trailingSpacing: 6)` = `BindingActionSelection(target:, owner: nil, help: "Customize this step's action.")` + 右侧 `Text("\(index + 1)")`（27×27，`luminareSurface`，圆角 8）。`owner == nil` 即"在 cycle 内"。

- **`StashActionConfigurationView`（stash 编辑器，`:13-309`）**：与 Custom 结构相同，差异：
  - Tab：`position`（"Position"）/ `size`（**"Unstashed Size"**）（`:24-35`）；
  - anchors：`[.topLeft, .none, .topRight, .left, .none, .right, .bottomLeft, .bottom, .bottomRight]`（中心列为 `none`，即 stash 不支持居中）（`:37-41`）；
  - sizeModes：`[.custom, .preserveSize]`（仅两项）（`:43-45`）；
  - **没有** "Use points" 单位开关与 "Use coordinates" 开关（`:156-219` 只在 generic 分支给出 anchor 选择器，否则直接给 X/Y 滑块）；
  - 其余（名称文本框用 `WindowDirection.stash.name`、Preview 长按、Done、双向同步）同 Custom。

- **`ActionPreview`（`:11-43`）**：`GeometryReader` 内 `WindowFrameResolver.getFrame(for: action, bounds: proxy.size)` → `VisualEffectView(.hudWindow, withinWindow, .active)` + `RoundedRectangle(cornerRadius: 7).strokeBorder(accentColor1, lineWidth: 2)` + `clipShape(RoundedRectangle(cornerRadius: 7))`；`luminareAnimation`。
- **`ScreenView`（`:10-94`）**：16:10 比例的"屏幕"容器，`UnevenRoundedRectangle(topLeading: 8, bottomLeading: 0, bottomTrailing: 0, topTrailing: 8)`；截图壁纸（`WallpaperImageFetcher.takeScreenshot()`，缩放至宽 300×ratio、高 300）；`isBlurred` 时 `blur(radius: 10)` + `opacity(0.5)`；无图时用 `tintColor.opacity(0.1)`；三层描边（`gray` 2 / `black` 5 inset 2.5 / `gray.opacity(0.2)` 1 inset 3）；`overlay(content().padding(5))`；`opacity(isEnabled ? 1 : 0.5)`。

### 9.6 Gestures 页（`Settings/Gestures/**`）

- 开关："Trackpad gestures" → `enableGestures`（默认 `false`）；开启后才显示列表（`GesturesConfigurationView.swift:49-53, 42-44`）。
- 列表（`:55-108`）：`Add`（`gestures.insert(GestureBinding(), at: 0)`）+ `BindingRemoveButton`；`LuminareList(items: $gestures, selection:, id: \.id)`；空态 "No gestures" / "Click “Add” to add a gesture"；分节 header "Gestures"，footer "Continue the swipe or magnify gesture to step through cycle actions."
- 行 = `GestureItemView(gesture, hasConflict:, overridesRadialMenu:)`；`hasConflict` 来自 `GestureBinding.conflictingIDs(in:)`，`overridesRadialMenu` 来自 `radialMenuOverrideIDs(in:)`（`:30-36`）。
- **`GestureItemView`（`:11-110`）**：`BindingRow` = `BindingActionSelection(target:, owner: gesture.identity, help: "Customize this gesture's action.", opensRadialMenu: gesture.action == .radialMenuActions)` + trailing：
  - 冲突时红色三角 ToolTip "Another gesture is set up the same way."；仅"覆盖径向菜单"时 `Image(.handDrawFillBadge)` ToolTip "Takes priority over the radial menu."（`:45-53`）；
  - 手势配置按钮：有 `displayName` 时显示它（`activationZone == .titlebar` 时下面一行小字显示 `activationZone.displayName`），否则显示 "Set Gesture…"（`:62-95`）；冲突时 opacity 0.5；弹窗 `GestureConfigurationView().frame(width: 380)`，`luminareModalCornerRadius(24)`（`:101-108`）。
  - `target` 绑定：`get { gesture.bindingTarget ?? .action(WindowAction(.noAction)) }`，`set { _ = gesture.setTarget($0) }`（`:29-34`）。
- **`GestureConfigurationView`（`:11-310`）**：
  - 类别选择（`LuminarePicker`，紧凑）：`GestureCategory` = `all`（"Both"，`Image(.loop)`）/ `swipe`（"Swipe"，`arrow.up.and.down.and.arrow.left.and.right`）/ `magnify`（"Magnify"，`arrow.down.left.and.arrow.up.right`）（`:183-220`）；`nil` 表示尚未设置（`:25-27`）。
    - 选 `all` → `kind = .radialMenu`；选 `swipe` 时若当前不是方向 swipe → `kind = .swipeRight`；选 `magnify` → `kind = .magnifyOut`（`:48-66`）。
  - swipe 时显示 "Direction" 菜单（Up/Down/Left/Right，图标来自 `kind.image`）；magnify 时显示 "Gesture" 菜单（Pinch = `magnifyOut` / Spread = `magnifyIn`）（`:119-137, 222-310`）。
  - "Fingers"：`LuminareSliderPicker(Array(2...5))`，紧凑布局 `textBoxWidth: 24`（`:141-150`）。
  - 激活区域：`LuminarePicker(compactElements: GestureBinding.ActivationZone.allCases)`，**`fingerCount <= 2` 时禁用并 `opacity(0.5)`**，且 fingerCount 变更时会强制 `activationZone = .titlebar`（`:82-97, 152-166`）。
  - **联动副作用**（`:29-46`）：改为 `.radialMenu` 时 `BindingStore.unlinkBindings(linkingTo: gesture.identity)` 并把 `action = .radialMenuActions`；从 `.radialMenu` 改走时 `action = .singleAction(.action(WindowAction(.noAction)))`。
  - "Done" 按钮；`.animation(luminareAnimation, value: gesture.kind)`。
  - 选中动作预览：与 Keybinds 相同，`windowModel.setPreviewedAction`（`:25-28, 90-100`）。

### 9.7 Radial Menu 页（`Theming/Radial Menu/RadialMenuConfigurationView.swift`）

| UI | 键 | 控件 | 默认 | 备注 |
|---|---|---|---|---|
| "Radial menu" | `radialMenuVisibility` | 开关 | `true` | 关闭后隐藏后面两个滑块（`:32-35`） |
| "Corner radius" | `radialMenuCornerRadius` | 滑块 `30...50` pt，clampsUpper/Lower = true | `50` | 变更时联动厚度（`:35-50`） |
| "Thickness" | `radialMenuThickness` | 滑块 `10...35` pt | `22` | 变更时联动圆角（`:52-67`） |
| "Actions"（仅 `enableRadialMenuCustomization`） | `radialMenuActions` | 列表：`Add`（`insert(RadialMenuBinding(), at: 0)`）+ `BindingRemoveButton` + `LuminareList` | `RadialMenuBinding.defaults`（9 项，见下） | 分节 footer "Click to step through cycle actions."（`:72-113`） |

- `RadialMenuActionItemView`（`Theming/Radial Menu/RadialMenuActionItemView.swift:28-53`）：`BindingRow` = `BindingActionSelection(target: $action.target, owner: action.identity, help: "Customize this radial menu action.")` + trailing 两个 27×27 按钮（`arrow.up` / `arrow.down`，`luminareContentSize(aspectRatio: 1.0, contentMode: .fit, hasFixedHeight: true)`）。
- 移动（`:117-129`）：`newIndex = index ± 1`，越界则忽略；`radialMenuActions.move(fromOffsets: [index], toOffset: newIndex > index ? newIndex + 1 : newIndex)`。
- 双向联动（`:107-152`）：选中项变为 `previewedAction`，反向 `previewedActionChanged` 在 `radialMenuActions` 里按 `id` 或 `runs()` 找到匹配项并选中。
- **`RadialMenuBinding.defaults`（9 项，`Loop/Window Management/Window Action/Bindings/RadialMenuBinding.swift:50-75`，顺序即槽位顺序 0…8）**：
  1. `top-cycle`：cycle [topHalf, topThird, topTwoThirds]（名 "Top Cycle"）
  2. `top-right-quarter`：topRightQuarter
  3. `right-cycle`：cycle [rightHalf, rightThird, rightTwoThirds]（"Right Cycle"）
  4. `bottom-right-quarter`：bottomRightQuarter
  5. `bottom-cycle`：cycle [bottomHalf, bottomThird, bottomTwoThirds]（"Bottom Cycle"）
  6. `bottom-left-quarter`：bottomLeftQuarter
  7. `left-cycle`：cycle [leftHalf, leftThird, leftTwoThirds]（"Left Cycle"）
  8. `top-left-quarter`：topLeftQuarter
  9. `maximize-macos-center`（中心槽）：cycle [maximize, macOSCenter]，名 "Maximize + macOS Center"
- `RadialMenuBinding.userConfigured` = `Defaults[.enableRadialMenuCustomization] ? Defaults[.radialMenuActions] : defaults`（`:77-79`）。

### 9.8 Preview 页（`Theming/PreviewConfiguration.swift`）

| UI | 键 | 控件 | 默认 | 备注 |
|---|---|---|---|---|
| "Preview" | `previewVisibility` | `windowSnapping` 开启时：菜单（"Always" / "Window Snapping Only"）；否则：开关（Always / windowSnappingOnly） | `true`（Always） | `:29-45, 156-175` |
| "Padding" | `previewPadding` | 滑块 `0...20` pt，clampsLower | `10` | 仅 `isPreviewUsed` |
| "Corner radius" | `previewCornerRadius` | 滑块 `0...25` pt | `10` | macOS 26 以下直接显示；26+ 移到 "Corner Radius" 段（`:60-73`） |
| "Border thickness" | `previewBorderThickness` | 滑块 `0...10` pt | `4` | |
| "Match target window" | `previewUseWindowCornerRadius` | 开关 | `true` | 仅 macOS 26+、独立 "Corner Radius" 段（`:92-97`） |
| "Radius" | `previewCornerRadius` | 滑块 `0...25` | `10` | 仅 `!previewUseWindowCornerRadius` |
| "Style" | `previewBackgroundStyle` | 菜单（System / Custom） | `.system` | "Background" 段 |
| "Blur" | `previewBackgroundEnableBlur` | 开关 | `false` | 仅 Custom |
| "Accent opacity" | `previewBackgroundAccentOpacity` | 滑块 0...100%，step 10，`SettingUnit.percent`（显示 ×100） | `0.1` | 仅 Custom |

`isPreviewUsed = previewVisibility || windowSnapping`（`:152-154`）。

### 9.9 Advanced 页（`Loop/AdvancedConfiguration.swift`）

Section 顺序：`generalSection`、`radialMenuSection`、`keybindsSection`、`permissionsSection`、`commandLineToolSection`（`:240-253`）。

**generalSection**（`:267-323`）
| UI | 键 | 控件 | 默认 | 备注 |
|---|---|---|---|---|
| "Integrate with macOS window manager" | `useSystemWindowManagerWhenAvailable` | 开关 | `false` | 仅 macOS 15+ 显示（`:269-271`） |
| "Animate window resizing"（含 Low Power Mode 警告 ToolTip + "Open Battery Settings" 按钮） | `animateWindowResizes` | 开关 | `false` | 仅 `!isSystemWindowManagerIntegrated` 显示（`:274-292`）；警告条件 `animateWindowResizes && !ignoreLowPowerMode && isLowPowerModeEnabled`（`:227-229`） |
| "Select actions with cursor" | `disableCursorInteraction`（取反） | 开关 | `true`（因 `disableCursorInteraction` 默认 false） | `:294-300` |
| "Ignore full-screen windows" | `ignoreFullscreen` | 开关 | `false` | `:301` |
| "Haptic feedback" | `hapticFeedback` | 开关 | `true` | `:302` |
| "Next/previous screen order" | `screenOrder` | 菜单（`ScreenOrder.allCases`） | `.zShaped` | `:304-310` |
| "Size increment" | `sizeIncrement` | 滑块 `5...50` pt | `20` | `:312-321` |

**radialMenuSection**（`:325-366`）：`enableRadialMenuCustomization` 开关（默认 `false`），开启后出现跳转到 Radial Menu 页的按钮（`arrow.up.right.square.fill`，`windowModel.currentTab = .radialMenu`）与 "Reset radial menu actions…"（destructive，确认后 `BindingStore.unlinkBeforeReplacing(with: RadialMenuBinding.defaults)` + `Defaults.reset(.radialMenuActions)`，成功显示绿色 checkmark 2 秒）。

**keybindsSection**（`:368-417`）：`Import…`（`Migrator.importPrompt`）、`Export…`（`Migrator.exportPrompt`）、`Reset…`（确认后 `BindingStore.unlinkBeforeReplacing(with: Keybind.defaults)` + `Defaults.reset(.keybinds)`）。成功指示器均 0.5 s 淡入 / 停 2 s / 0.5 s 淡出（`:182-194`）。

**permissionsSection**（`:419-424, 459-483`）：单行 `LuminareButton`，已授权显示绿色 `checkmark.seal.fill`；标题随系统版本："Accessibility access"（≤ macOS 26）/ "Device Control and Data Access"（macOS 27）/ "System & App Protection Override"（≥ macOS 27.3）；按钮 "Request…"（`AccessibilityManager.requestAccess()`），已授权时 `disabled`。

**commandLineToolSection**（`:426-457`）：行标题 "`loop` command"（装好显示绿色 `checkmark.seal.fill`，有警告时显示 `exclamationmark.triangle.fill` ToolTip）；按钮标题由安装状态决定（`:125-136`）：`notInstalled`→"Install…"、`blocked`→"Replace…"、`installedStale/installedMissing/installedWithoutAdministrator`→"Repair…"、`installedCurrent`→"Uninstall…"。

**隐藏/无 UI 的项**：`ignoreLowPowerMode`（默认 `false`，只用于 Low Power 警告判定）、`triggerKeyTimeout`（默认 `0`）、`previewStartingPosition`（默认 `.actionCenter`）、`ignoreNotch`（默认 `false`，注释说明用 `defaults write` 调整，`Defaults+Extensions.swift:133-137`）、`lockRadialMenuToCenter`（默认 `false`，`:111`）、`gestureTitlebarHeight`（默认 `50`）、`snapThreshold`（默认 `2`）、`lastUsedAccentColor1/2`（`:193-194`）。

### 9.10 Excluded Apps 页（`Loop/ExcludedAppsConfiguration.swift`）

- `excludedApps`：`[URL]`，默认 `[]`（`Defaults+Extensions.swift:88`）。
- `LuminareButtonRow`：`Add`（打开 `NSOpenPanel`：`allowsMultipleSelection = true`、`canChooseDirectories = false`、`canChooseFiles = true`、`allowedContentTypes = [.application]`、`allowsOtherFileTypes = false`、`resolvesAliases = true`、`directoryURL = 用户 Applications 目录`；去重后 `append(contentsOf:)`）与 `Remove`（destructive，`disabled(selectedApps.isEmpty)`，`keyboardShortcut(.delete)`）（`:19-29, 54-75`）。
- 行 `ExcludedListAppView`（`:78-137`）：36×36 应用图标（异步加载，未加载显示 `ProgressView`）+ 名称 + 路径（caption）+ 右侧"在 Finder 中显示"按钮（macOS 26+ 用 `finder` 图标，否则 `arrow.up.forward`）。`Equatable` 按 `app.url` 比较（`:139-141`）。
- 空态："No excluded apps" / "Click “Add” to add an app"（`:39-48`）。

### 9.11 About 页（`Loop/AboutConfiguration.swift`）

- `iconHeader`（`:187-245`）：当前图标（`IconManager.image(forAssetNamed:)`，高 60）+ 应用名 + 一行计数：**悬停时显示 "Version <fullDisplay>"（并出现复制按钮 `document.on.clipboard`，成功后 popover "Copied!"），否则显示 "You've looped N times!"（`timesLooped >= 1_000_000` 时显示 "You've looped… uhh… I… lost count…"）**；`contentTransition(.numericText)`。
- `updateSection`（`:247-285`）：更新按钮（文本由 `updater.updateState.text` 决定；`updatesEnabled == false` 时显示 "Updates are disabled"，悬停显示 "`sudo upgrade loop`"；无更新时展示 44 条随机不重复的玩笑文案之一，展示 2 秒）；"Include development versions" → `includeDevelopmentVersions`；"Automatically install updates" → `automaticallyUpdate`（开启时显示 ToolTip "\(appName) installs updates only while it's in the background."）。
- `communitySection`（`:287-309`）：说明文本 + 三个按钮 → GitHub / Discord / Donate URL。
- `creditsSection`（`:311-363`）：4 条 `CreditItem`（Kai-Development、Kami-Development、Jace-Design、Contributors on GitHub），40pt 圆形头像 + 名称 + 角色 + link 按钮。
- `showIndicator`（tab 上的提示点）由 `Updater.shared.updateState == .available` 驱动（`SettingsTab.swift:88-93`）。

### 9.12 `SettingUnit`（`SettingUnit.swift:11-54`）

| case | symbol | decimalPlaces | format | sliderStep | showsSliderTicks |
|---|---|---|---|---|---|
| `.points` | "pt" | 1 | `.number.precision(.fractionLength(0...1))` | 1 | false |
| `.percent` | "%" | 2 | `.number.precision(.fractionLength(0...2))` | 1 | false |
| `.seconds` | "s" | 1 | `.number.precision(.fractionLength(1))` | 0.1 | **true**（拖动时吸附刻度） |

`rounded(_ value:)`（`:51-54`）：`(value * 10^decimalPlaces).rounded() / 10^decimalPlaces`。

---

## 10. 强调色系统概要 & 图标解锁机制（图标部分 **P2**）

### 10.1 强调色（`Loop/Accent Color/**`）

- **来源选项** `AccentColorOption`（`Int, Codable, CaseIterable`）（`AccentColorOption.swift:11-30`）：
  | case | image | text |
  |---|---|---|
  | `.system` | `apple.logo` | "System" |
  | `.wallpaper` | `photo` | "Wallpaper" |
  | `.custom` | `eyedropper.halffull` | "Custom" |
- `AccentColorController.shared`（`AccentColorController.swift`）：
  - 初始 `color1 = Defaults[.lastUsedAccentColor1]`、`color2 = Defaults[.lastUsedAccentColor2]`（默认都是 `.black`，`Defaults+Extensions.swift:193-194`）（`:19-20`）。
  - 监听 `Defaults.updates(.accentColorMode, .customAccentColor, .useGradient, .gradientColor)` → 每次 `await refresh()`（`:26-43`）。
  - **`refresh(ignoreThrottle:)` 默认取色规则**（`:50-69`）：
    | `accentColorMode` | `color1` | `color2` |
    |---|---|---|
    | `.system` | `Color.accentColor` | `useGradient ? NSColor.controlAccentColor.blended(withFraction: 0.5, of: .black) : Color.accentColor` |
    | `.wallpaper` | `wallpaperProcessor.fetchLatest(ignoreThrottle:)` 的 `primary` | `useGradient ? secondary : primary` |
    | `.custom` | `Defaults[.customAccentColor]`（默认 `.teal`） | `useGradient ? Defaults[.gradientColor]（默认 `.blue`） : customAccentColor` |
    并把结果写回 `lastUsedAccentColor1/2`。
  - `Color.systemGray`（`:72-76`）：`NSColor.systemGray.blended(withFraction: 0.2, of: .black)`。
- **设置页**（`Theming/AccentColorConfiguration.swift`）：`accentColorMode` 3 列 `LuminarePicker`（每格 `option.image` + `option.text`，高 90，`.environment(\.appearsActive, true)` 以保持颜色显示）；"Gradient" → `useGradient`（默认 `false`）；`accentColorMode == .wallpaper` 时显示 "Match Wallpaper" 按钮（`refresh(ignoreThrottle: true)`，成功显示绿色 checkmark 2 秒）；`accentColorMode == .custom` 时 "Color" 段显示两个 `LuminareColorPicker(.textFieldWithColorWell())`（`customAccentColor`，`useGradient` 时再显示 `gradientColor`）。
- 渐变用法：径向菜单填充、预览描边/背景、设置页 tint 均取 `LinearGradient([color1, color2], topLeading → bottomTrailing)`（见 §7.4、§8.2）。

### 10.2 图标解锁机制（**P2**，`Theming/IconConfiguration.swift`）

- `Defaults.posts`：`currentIcon`（默认 `"AppIcon-Classic"`）、`showDockIcon`（默认 `false`）、`notificationWhenIconUnlocked`（默认 `true`）、`timesLooped`（默认 `0`）（`Defaults+Extensions.swift:17-20`）。
- 选择器：`LuminarePicker(elements: Icon.all)`，set 时 `currentIcon = icon.assetName` 并 `IconManager.refreshCurrentAppIcon()`（`:109-131`）。
- 解锁判定：`icon.isSelectable`（未读 Icon.swift；语义为 `timesLooped >= unlockTime`，见 `:174` 与 `nextIconUnlockLoopCount`）；未解锁格显示 `lock` 图标 + "N Loops left"（当 `nextUnlockCount == icon.unlockTime`）或 "Locked"；点击弹出 28 条随机不重复玩笑消息之一（`:16-55, 202-227`）。
- 通知：`notificationWhenIconUnlocked` 打开时尝试发通知；若系统未允许通知则自动关闭并弹 `NSAlert`（"Notifications for <app> are turned off." / "Turn them on in System Settings." → 打开通知设置）（`:57-91`）。
- 说明：`IconManager` / `Icon` 源码本任务未读，仅通过调用点确认 `IconManager.image(forAssetNamed:)`、`IconManager.currentAppIcon`、`Icon.all`、`icon.assetName`、`icon.isSelectable`、`icon.unlockTime`。

---

## 11. 待确认问题清单

1. **`useTriggerDelay` 判定不一致**：运行时是 `Defaults[.triggerDelay] > 0.1`（`KeybindTrigger.swift:149`、`MiddleClickTrigger.swift:22`），设置页显示"Apply trigger delay on middle-click"的条件是 `Defaults[.triggerDelay] != 0`（`KeybindsConfigurationView.swift:40-42`）。→ 0 < delay ≤ 0.1 时设置页显示选项但实际不生效。移植时以哪个为准？
2. **`triggerDelay` 滑块范围 0...1 秒、step 0.1**，与 `> 0.1` 阈值配合时，用户在 0.1 处（滑块一档）仍然不生效。是否应改为 `> 0`？
3. **`triggerKeyTimeout` 无设置 UI**，默认 `0`（关闭）。Windows 版是否需要暴露该选项？
4. **`previewStartingPosition` 无设置 UI**，但默认值是 `.actionCenter`（`Defaults+Extensions.swift:156`）。是否需要补设置项（三选一）？
5. **`hideOnNoSelection`（`WindowActionIndicatorService.openAndUpdate` 的入参）由谁决定**：从设置看应为 `hideOnNoSelectionForKeybinds`（仅 keybind 触发时隐藏）与手势触发时的 `presentation policy`（`MultitouchTrigger.swift:244-245` 注释提到 "The presentation policy decides whether the no-selection state is visible"）。需读 LoopManager / MultitouchGestureSession 才能定论。
6. **`checkIfLoopOpen` / `checkIfLoopHasNoWindow` / `checkIfOpeningFromKeybind` / `inputInterruptedCallback` 的实现**均在 LoopManager（本任务未读）。特别是 `checkIfLoopHasNoWindow` 的"无窗口"定义（无目标窗口？窗口已被排除？），以及 `inputInterruptedCallback` 是否等同"立即关闭 Loop 且不提交"。
7. **手势激活阈值 `minimumSwipeDistance` / `minimumMagnificationDistance`** 来自外部包 Subsurface，仓库内没有数值。需要拿到该包源码或实测数值才能定 Windows 阈值（当前只知步进 `swipeStepSize = 20 mm`、`magnifyStepSize = 18 mm`）。
8. **`MultitouchGestureSession` 未读**（`MultitouchGestureSession.swift`）：`shouldAttemptBegin`、`begin`、`commitSwipe(distance:newKey:step:)`、`commitMagnify(...)`、`overrideRadialMenuGesture`、`restoreRadialMenuGesture`、`canActivate`、`isRevisitingAction`、`hasSwipeActionReset`、`shouldSuppressSwipeAction`、`resetSwipeActionIfNeeded` 等状态机细节未纳入本稿；若 P2 手势要完整移植必须补读。
9. **`WindowDirection.desktopMoves` / `desktopSwitches` 的具体枚举项**未逐项读出（`WindowDirection.swift:95-116`）。
10. **`RadialMenuActionsGuide`**（设置页径向菜单辅助图）未读，属于设置页 inspector 的一部分。
11. **`SettingsWindowManager`**（`showPreview` / `showRadialMenu` / `setPreviewedAction` / `setPreviewBounds` / `isPreviewingUserSelection` / `previewedParentAction`）未读，影响"设置页预览什么动作、何时显示 inspector"的判定。
12. **`MouseInteractionObserver` 单槽分支提前 `return`**（`MouseInteractionObserver.swift:139-142`）：径向菜单只有 1 个动作时，外环分支直接结束整个 Task，既不 `changeAction` 也不更新 `pendingRepeatableAction`。是否为有意行为？（疑似缺陷）
13. **`radialMenuActions.last`（中心槽）与 `MouseInteractionObserver` 的"内环"语义**：`distance ∈ (10, 50 − thickness]` 一律选中心槽，但在 `RadialGestureGeometry` 侧中心槽对应"pinch 提交"与"径向菜单中心态"。两者是否要严格对齐？另外 `radialMenuThickness` 最大 35 时 `50 − 35 = 15`，与 `noActionDistance = 10` 只差 5 pt，内环非常窄，是否可接受？
14. **`topInset = max(screen.menubarHeight / 2, inset)` 的 Windows 等价物**：Windows 无菜单栏，建议 `topInset = inset`（或保留一个固定窄带如 8 px 以维持"顶边最大化"手感）。需产品决策。
15. **`snapThreshold` 默认 2 pt** 与 `ignoredFrame` 的 4 边内缩（左右各 2、顶 2、底 2）在 Windows 多显示器/DPI 缩放下是否要按 DPI 缩放？
16. **吸附方向计算坐标系**：源码使用 `flipY(screen: screens[0])` 后的"Y 向下"坐标（`WindowDragManager.swift:33-35, 271`）。Windows 的窗口矩形是左上原点（Y 向下），可直接对应，但多显示器负坐标与主屏关系需确认。
17. **`KeybindOpenRequest` 的 50 ms 等待**（`KeybindTrigger.swift:30`）：Windows 侧若采用低级键盘钩子（`WH_KEYBOARD_LL`），不能阻塞过久（否则系统会摘钩）。需决定是否保留等待机制，或改为"乐观放行 + 事后抑制"。
18. **`ActiveEventMonitor` / `PassiveEventMonitor` 的 `.forward` / `.ignore` 语义与 `onTapDisabled`** 未读：Windows 侧对应"是否调用 `CallNextHookEx`"。另外 `systemKeybindCache = CGKeyCode.systemKeybinds`（`:420`）依赖 macOS 系统快捷键清单（截图等），Windows 无等价数据，需决定是否放弃"系统快捷键强制关闭"这一行为。
19. **`Keybind.defaults` 的 9 条默认键位**（`Keybind.swift:184-227`）需要评估在 Windows 上是否冲突（例如默认 `↑/↓/←/→` 组合 + Fn 触发键在 Windows 上等价于单按 `Win`/无触发键）。
20. **`ignoreNotch`、`lockRadialMenuToCenter` 无设置 UI**：前者是 macOS 刘海屏专用（Windows 可丢弃），后者是否要暴露给用户？
21. **`MouseInteractionObserver` 的 `angle(to:)` / `distance(to:)` / `Angle.normalized()` 实现**未读（`Loop/Extensions/` 下的 CGPoint/Angle 扩展），只确认了公式与注释语义（上方 = 0，顺时针）。移植前需确认 `angle(to:)` 的符号约定，否则 ±22.5° 扇区与槽位会镜像。
22. **`Icon` / `IconManager` 源码**未读（P2），图标解锁阈值表（每个图标需要多少次 loop）未知。

---

## 12. 主代理裁决（对 §11 待确认问题 1–22 的规范决定）

| # | 裁决 | 落地要求 |
|---|---|---|
| 1 | 统一以 **`triggerDelay > 0`** 为生效阈值（修复源 `> 0.1` 与设置页 `!= 0` 的不一致）；滑块 0–1s、step 0.1；`enableTriggerDelayOnMiddleClick` 同规则 | `input.rs` 用 `> 0.0`；差异 W-18 |
| 2 | 同 1（`triggerDelay > 0`） | 单测：delay=0.1 生效 |
| 3 | `triggerKeyTimeout` 进入 Advanced 设置页（秒，0=关闭）；默认 0 | 设置窗口控件；daemon 定时消息实现超时关闭 |
| 4 | `previewStartingPosition` 进入 Preview 设置页（三选一）；默认 `actionCenter` | 设置窗口 |
| 5 | no-selection 隐藏规则：keybind 触发 → `hideOnNoSelectionForKeybinds`（默认 false）；手势触发 → `hideOnNoSelectionForGestures`（默认 true）；鼠标/中键触发按 keybind 值（false） | `coordinator.open_loop` 按 `TriggerSource` 选布尔 |
| 6 | `checkIfLoopOpen` = `session.is_open`；`checkIfLoopHasNoWindow` = `session.window.is_none()`；`checkIfOpeningFromKeybind` = opening 已接受且未关闭；`inputInterruptedCallback` = `force_close(true)`（不提交动作、不计数 `timesLooped`） | `daemon/coordinator.rs` 状态字段与函数注释写明 |
| 7 | 手势（P2）阈值以源步进 `swipeStepSize=20mm`、`magnifyStepSize=18mm` 为规范；`minimumSwipeDistance` 等来自外部 Subsurface 包的数值在 P2 开工时以实测/依赖源码确定并回写 05；**P0 不实现手势** | M6-1 前置条件写入 PROGRESS |
| 8 | `MultitouchGestureSession` 状态机属 P2 前置；M6-1 开工前必须补读并在本文件追加规格；P0/M5 不依赖 | 同上 |
| 9 | `desktopMoves`/`desktopSwitches` 枚举以 `03-data-model.md` 全表为准（`moveToSpace1..16`、`switchToSpace1..16`、`nextSpace/previousSpace`、`switchToPreviousSpace/switchToNextSpace`） | `direction.rs` 穷举测试 |
| 10 | `RadialMenuActionsGuide` 属设置页装饰，不在 v1 要求；P1 可选择实现 | 设置窗口 §9 列表为准 |
| 11 | `SettingsWindowManager` 的实时联动预览不在 v1 强制要求；设置页内静态预览（示例径向菜单/预览框）按 05 §9 实现；「预览用户选择」功能列为 P2 可选 | 不阻塞 M5 |
| 12 | 单槽（`radialMenuActions.count()-1 == 1`）分支缺陷：**修复**——单方向槽时外环（距离 ≥ noActionDistance）直接选中该槽；不再提前 return；记录偏差 W-21 | `input.rs` 单测：1 方向槽 + 中心槽 |
| 13 | 中心槽/内环几何保持源公式（`(noActionDistance, directionalActionDistance - radialMenuThickness]` 选中心槽）；`radialMenuThickness` 设置范围 0..35 | 按 05 §3 公式实现，不改参数 |
| 14 | Windows 无 menubar：`topInset = inset`（= snapThreshold），去掉 `menubarHeight/2` 项；登记 W-19 | `snap.rs::snap` 用 `topInset = inset` |
| 15 | `snapThreshold` 为物理像素，不做 DPI 缩放（与全系统物理像素约定一致） | 注释说明 |
| 16 | 坐标系直接使用 Windows 左上原点 Y 向下（物理像素），多显示器负坐标照常参与比较；不再 flipY | `snap.rs` 注释 |
| 17 | **不保留 50ms 等待**：钩子回调基于 `HookSnapshot` 同步决定吞/放行（命中已分配 keybind 的键序列即吞）；协调器事后处理动作。钩子回调绝不阻塞等待协调器 | `hooks.rs`+`input.rs` 契约；单测快照判定函数纯函数 |
| 18 | 放行/吞 = `CallNextHookEx`（放行）vs 返回非 0（吞）。不实现 macOS「系统快捷键强制关闭」（无对应清单）；`systemKeybinds` 缓存忽略。登记 W-20 | `hooks.rs` |
| 19 | 默认键位照源映射：Space/Return/↑↓←→ 及方向组合，配合默认 triggerKey `F24`（按住 F24 时才触发，不与正常输入冲突）；不额外加 Windows 默认键位 | `config.rs` 默认键位表（03 表为准） |
| 20 | `ignoreNotch` 丢弃（W-10）；`lockRadialMenuToCenter` 保留在 JSON（默认 false），v1 不出现在设置 UI | `config.rs` 字段保留，设置页无控件 |
| 21 | 角度约定按 05 §3 实现：`angleToMouse = atan2(dy, dx)` 在屏幕坐标（y 向下）再 `+90°`，归一化到 `[0,360)`；必须单测四方向：鼠标右→索引 2（8 槽时 right-cycle）、上→0（top-cycle）、左→6、下→4（以默认 9 槽为例：0=top,1=TR,2=right,3=BR,4=bottom,5=BL,6=left,7=TL） | `input.rs` 单测钉死四方向映射；对照源 `MouseInteractionObserver` 公式 |
| 22 | 图标解锁系统（Icon/IconManager）为 P2；v1 仅固定图标（托盘+应用 exe 图标）；`currentIcon/timesLooped/notificationWhenIconUnlocked` 不进入 v1 JSON 或保留但无 UI | README/PROGRESS 记录 |

---

## 13. Windows 操作习惯适配修订（以 `09-windows-ux-adaptation.md` 为准）

1. **键位匹配**：`KeybindResolver`/`HookSnapshot` 以**物理扫描码 + extended** 为主键（`scan | 0x100 if extended`）；`vk` 仅在 `scan == 0` 时兜底；显示名用 §1 的美式键名。输入法激活（`VK_PROCESSKEY`）不影响触发（09 U-03）。
2. **默认 triggerKey = `["RAlt"]`**（覆盖 §12-19 使用的 F24 示例）；默认键位 10 条不变；首次运行向导（09 U-13）可改。
3. **设置窗口改为 8 页签**（去掉 Icon、Accent Color）：Radial Menu / Preview / Behavior / Keybinds / Gestures / Advanced / Excluded Apps / About；即时保存；主题跟随 `AppsUseLightTheme`；窗口尺寸/位置记忆（`%LOCALAPPDATA%\Loop4Win\ui-state.json`）；标题 `Loop4Win Settings`（09 U-12）。
4. **托盘**：左键单击 = 打开设置；右键菜单 5 项（09 U-08/U-14）；首次运行气泡一次。
5. **吸附**：`topInset = snapThreshold`（已见 §12-14）；坐标为 Windows 左上原点 y 向下，无 flipY。
6. **浮层**：忽略 `previewBackgroundEnableBlur`（日志一次）；系统动画关闭（`SPI_GETCLIENTAREAANIMATION == false`）时不做淡入/角度动画；高对比度时预览 alpha 0.35 / 描边 3px；强调色取 `DwmGetColorizationColor`（09 U-11/U-17）。
7. 其余输入/UI 规则（§1–§10）不变；与 09 冲突处以 09 为准。
