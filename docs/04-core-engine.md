# 04 — 核心引擎规格（正式版 · 经主代理审阅）

> 来源：源码分析员 B 的草稿 `docs/drafts/04-core-engine.md`（2027 行），主代理审阅后固化。正文中「悬疑点 B-n」的裁决见文末 **§15 主代理裁决**，裁决优先于正文中对应的"待决策"描述。
> 适用读者：M1（loop-core）与 M3（daemon/apply）实现者。所有公式以本文为准；行号指向 `MrKai77/Loop`（只读）。

# 04 核心引擎规格草稿（Loop macOS → Windows / Rust 移植）

> 分析员 B 产出。所有结论均来自 `MrKai77/Loop` 只读源码；行号格式为 `相对路径:行号`。
> 本文件只描述**算法与状态机**，不含 Rust 源文件。AX / SkyLight / AppKit 调用只保留语义。

## 0. 阅读范围、坐标系与公共约定

### 0.1 源码清单

| 模块 | 文件 |
|---|---|
| 几何 | `Loop\Extensions\CGGeometry+Extensions.swift`、`Loop\Extensions\NSScreen+Extensions.swift` |
| 分辨率上下文 | `Loop\Window Management\Window Manipulation\ResizeContext.swift`、`PaddingConfiguration.swift` |
| 帧解析 | `Loop\Window Management\Window Manipulation\WindowFrameResolver.swift` |
| 执行 | `WindowEngine.swift`、`WindowActionEngine.swift`、`WindowRecords.swift` |
| 循环 | `Loop\Window Management\Window Action\CycleActionCoordinator.swift`、`CycleProgressStore.swift` |
| 窗口 | `Loop\Window Management\Window\Window.swift`、`WindowUtility.swift`、`WindowUtility+FocusNavigation.swift` |
| 方向导航 | `Loop\Utilities\DirectionalNavigationUtility.swift` |
| 收纳 | `Loop\Stashing\StashManager.swift`、`StashedWindowStore.swift`、`StashedWindowInfo.swift`、`StashDirection.swift` |
| 测试 | `LoopTests\WindowEngineSizeFirstTests.swift`、`CycleActionCoordinatorTests.swift`、`CycleProgressStoreTests.swift` |

### 0.2 坐标系（必须原样保留，Windows 侧在边界层做转换）

- 所有 `CGRect frame` 均为 **CG 坐标**：原点左上，`y` 向下增长。`minY` 是"上边"，`maxY` 是"下边"（见 `CGGeometry+Extensions.swift:146-160` 的 `topLeftPoint/bottomLeftPoint` 定义）。
- AX / CGWindow 帧、`NSScreen.cgSafeScreenFrame`、`WindowFrameResolver` 和 `StashManager` 全部使用 CG 坐标。
- AppKit 的 `NSScreen.frame/visibleFrame` 是左下原点，进入算法前用 `flipY(maxY: NSScreen.screens[0].frame.maxY)` 翻转（`NSScreen+Extensions.swift:60-75`、`CGGeometry+Extensions.swift:84-91`）。**Rust 侧一律用 CG 约定（y 向下），不要引入第二套坐标。**
- Windows 的 `RECT`/`MONITORINFO` 也是 y 向下，天然一致；唯一差异是需要 `rcWork` 代替 `visibleFrame`（见 §13）。

### 0.3 基本类型

```rust
// 浮点：f64（源为 CGFloat == Double）
struct Point { x: f64, y: f64 }
struct Size  { width: f64, height: f64 }
struct Rect  { x: f64, y: f64, width: f64, height: f64 }   // origin + size
```

派生量（与 `CGRect` 完全一致）：
`minX = x`、`maxX = x + width`、`minY = y`、`maxY = y + height`、`midX = x + width/2`、`midY = y + height/2`、`center = (midX, midY)`（`CGGeometry+Extensions.swift:162-164`）。

### 0.4 边集合 `EdgeSet`（对应 SwiftUI `Edge.Set`）

```rust
bitflags EdgeSet { LEADING = 1, TOP = 2, TRAILING = 4, BOTTOM = 8 }  // ALL = 15, EMPTY = 0
```

- `getEdgesTouchingBounds` 的映射：`minX↔minX → LEADING`、`minY↔minY → TOP`、`maxX↔maxX → TRAILING`、`maxY↔maxY → BOTTOM`（`CGGeometry+Extensions.swift:183-203`）。
- `.all.subtracting(x)` = `ALL & !x`。
- `edges.contains(.all)`（`WindowFrameResolver.swift:637`）语义是"四条边全部包含"，即 `edges.contains(ALL)`。Rust：`edges == ALL || edges.is_empty()`（源码里写作 `edges.isEmpty || edges.contains(.all)`）。

### 0.5 容差常量（源码硬编码，逐字移植）

| 用途 | 值 | 位置 |
|---|---|---|
| 标量/点/尺寸/矩形 `approximatelyEqual` 默认容差 | **10**（严格 `<`） | `CGGeometry+Extensions.swift:11,37,48,117` |
| `writeChangedFrame` 原点/尺寸比较 | **1**（`<`） | `Window.swift:621,629,634` |
| `calculateSizeAdjustment` 尺寸回退 | **2**（`<`） | `WindowFrameResolver.swift:658` |
| `handleSizeConstrainedWindow` 尺寸比较 | **2**（`<`） | `WindowEngine.swift:247` |
| `handleSizeConstrainedWindow` 原点比较 | **1**（`<`） | `WindowEngine.swift:259` |
| `anchoredFrame` 后 `shouldSizeFirst` 原点比较 | **1**（`<`） | `WindowEngine.swift:259`、`:298` |
| `origin(afterAccepting:)` 尺寸比较 | **2**（`<`） | `WindowEngine.swift:317` |
| `shouldSizeFirst` 溢出差比较 | `> 1` 才比较 | `WindowEngine.swift:298` |
| `origin(afterAccepting:)` `shouldAnchorDuringAnimation` | 2 | `WindowEngine.swift:371` |
| `applyInnerPadding` 贴边判定 | `> 1` 视为"未贴边" | `PaddingConfiguration.swift:113-123` |
| `StashManager.shouldHide` 展开容差 | 15 | `StashManager.swift:582` |
| `StashManager` 重叠判定 tolerance | 100 | `StashManager.swift:67` |
| `getScreenForEdge` 同排/同列阈值 | 100 | `StashManager.swift:737` |
| `getStashedFrame` `minPeekSize` | 1 | `WindowFrameResolver.swift:101` |
| `getStashedFrame` `maxPeekPercent` | 0.2（默认参数） | `WindowFrameResolver.swift:86,99` |

### 0.6 默认配置常量（影响公式数值）

`sizeIncrement = 20`、`previewPadding = 10`、`enablePadding = false`、`padding = .zero`、`paddingMinimumScreenSize = 0`、`ignoreNotch = false`、`focusWindowOnResize = true`、`moveCursorWithWindow = false`、`previewVisibility = true`、`animateWindowResizes = false`、`useSystemWindowManagerWhenAvailable = false`、`ignoreFullscreen = false`、`resizeWindowUnderCursor = false`、`respectStageManager = true`、`stageStripSize = 150`、`animateStashedWindows = true`、`stashedWindowVisiblePadding = 20`、`shiftFocusWhenStashed = true`、`ignoreLowPowerMode = false`（`Loop\Extensions\Defaults+Extensions.swift:35,36,50,51,53-59,77,78,80,84,126,131,137,147`）。

---

## 1. 几何 helper 的精确 Rust 语义

全部来自 `Loop\Extensions\CGGeometry+Extensions.swift`。

### 1.1 近似比较

```
fn approx_eq_scalar(a, b, tol = 10) -> bool = |a - b| < tol          // :11-13
fn approx_eq_point(a, b, tol = 10)  -> bool = |a.x-b.x| < tol && |a.y-b.y| < tol   // :37-40
fn approx_eq_size(a, b, tol = 10)   -> bool = |a.w-b.w| < tol && |a.h-b.h| < tol   // :48-50
fn approx_eq_rect(a, b, tol = 10)   -> bool = x,y,w,h 四项都 |diff| < tol          // :117-122
```
边界：**严格小于**，`diff == tol` 返回 false。NaN 参与比较时全部为 false。

### 1.2 `padding(sides, amount)` — **向内收缩**

```rust
fn padding(&self, sides: EdgeSet, amount: f64) -> Rect {
    let mut r = *self;
    if sides.contains(TOP)      { r.y += amount;      r.height -= amount; }  // :96-99
    if sides.contains(BOTTOM)   {                     r.height -= amount; }  // :101-103
    if sides.contains(LEADING)  { r.x += amount;      r.width  -= amount; }  // :105-108
    if sides.contains(TRAILING) {                     r.width  -= amount; }  // :110-112
    r
}
```
- 语义：**正的 amount 向内收缩**（把该边往内推 amount）；**负的 amount 向外扩张**。
- 同一轴上两条边都出现时收缩量叠加（`height -= 2*amount`）。
- 不做任何 clamp：结果可能出现负宽/负高——上层 `getFrame` 的 `size < 0` 兜底负责处理（`WindowFrameResolver.swift:69-71`）。
- `amount == 0` 时返回原矩形（但 `x/y` 的 `+0.0` 会保留符号位风险，可忽略）。
- Swift 的 `CGRect.standardized` 不会被调用：**负尺寸矩形原样返回**，不做坐标归一化。

### 1.3 `inset(by amount, minSize)` — 以中心为锚的对称收缩，带最小尺寸下限

```rust
fn inset(&self, amount: f64, min_size: Size) -> Rect {            // :166-181
    let w = (self.width  - 2.0*amount).max(min_size.width);
    let h = (self.height - 2.0*amount).max(min_size.height);
    Rect { x: self.midX() - w/2.0, y: self.midY() - h/2.0, width: w, height: h }
}
```
- 正 amount 收缩、负 amount 扩张（第 5 章 `step` 可为负）。
- 中心 `(midX, midY)` 始终不变，即使触发下限。
- 注意 `midX/midY` 取自**原矩形**，不是逐步更新。

### 1.4 `intersection`（CGRect 语义）

```rust
fn intersection(&self, other: Rect) -> Rect  // 不相交 → 返回 "null 矩形"：{x:+inf,y:+inf,w:0,h:0}
```
- 相交判定：`max(minX) < min(maxX)` 且 `max(minY) < min(maxY)`；**退化为零宽/零高时算不相交 → null**（CoreGraphics 用半开区间语义）。
- null 矩形的派生量：`minX = maxX = minY = maxY = +inf`；`size = (0,0)`。`isFinite`（`CGGeometry+Extensions.swift:206-213`，含 `!isNull && !isInfinite`）会返回 false。
- 移植要求：Rust 里必须能表达"null"这一状态（例如 `Option<Rect>` 或 `Rect::null()`，并提供同语义的 `min_x() -> +inf` 等访问器），否则 §4/§6 的兜底行为会跑偏。**这是全篇最容易踩坑的一点。**

### 1.5 `intersects`

与 1.4 同判定；对 null 矩形一律 false。

### 1.6 `pushInside(container)` — 双向夹紧，**后写的约束优先**

```rust
fn push_inside(&self, b: Rect) -> Rect {                          // :124-144
    let mut r = *self;
    if r.minX() < b.minX() { r.x = b.minX(); }
    if r.minY() < b.minY() { r.y = b.minY(); }
    if r.maxX() > b.maxX() { r.x = b.maxX() - r.width; }   // 覆盖上面 x 的结果
    if r.maxY() > b.maxY() { r.y = b.maxY() - r.height; }  // 覆盖上面 y 的结果
    r
}
```
边界：窗口比容器大时，**右/下约束胜出**（先 x = minX，再被 maxX - width 覆盖）。

### 1.7 `getEdgesTouchingBounds(bounds, tol = 10)`

```rust
fn edges_touching_bounds(&self, b: Rect, tol: f64 = 10) -> EdgeSet {
    let mut e = EMPTY;
    if approx_eq_scalar(self.minX(), b.minX(), tol) { e |= LEADING; }   // :186-188
    if approx_eq_scalar(self.minY(), b.minY(), tol) { e |= TOP; }       // :190-192
    if approx_eq_scalar(self.maxX(), b.maxX(), tol) { e |= TRAILING; }  // :194-196
    if approx_eq_scalar(self.maxY(), b.maxY(), tol) { e |= BOTTOM; }    // :198-200
    e
}
```
默认容差是 **10pt**（`approximatelyEquals` 默认参数），不是 1。调用方 `handleSizeConstrainedWindow`（`WindowEngine.swift:251`）、`origin(afterAccepting:)`（`:327`）、`calculateSizeAdjustment` 的 `sidesToAdjust`（`WindowFrameResolver.swift:158`）都使用默认 10。

### 1.8 `contains(point)`

`minX <= x < maxX && minY <= y < maxY`（半开区间，`NSScreen+Extensions.swift:50-51` 明确记录了这一 CoreGraphics 行为）。`NSScreen.screenWithMouse` 因此显式改写成闭区间比较（`:52-57`）。`Window.setFrame` 之外的 `bounds.insetBy(dx:-1,dy:-1).contains(current)`（`WindowEngine.swift:292`）则是 `contains(rect)`：要求 `rect` 完全落在容器内。

### 1.9 其它 helper（其余算法会用到）

| helper | 公式 | 位置 |
|---|---|---|
| `size.area` | `width * height` | `:44-46` |
| `size.center(inside: parent)` | `Rect(parent.midX - w/2, parent.midY - h/2, w, h)` | `:52-63` |
| `size.fitting(aspectRatio)` | 任一边 ≤0 或 aspect ≤0 时原样返回；`w/h > aspect` → `(h*aspect, h)`，否则 `(w, w/aspect)` | `:65-76` |
| `point.angle(to:)` | `originX = other.x - self.x; originY = other.y - self.y; radians = -atan2(originY, originX)` | `:17-22` |
| `point.distance(to:)` | `sqrt(dx² + dy²)` | `:24-27` |
| `point.flipY(maxY)` | `(x, maxY - y)` | `:29-35` |
| `rect.flipY(maxY)` | `(minX, maxY - self.maxY, w, h)` | `:84-91` |
| `rect.center` | `(midX, midY)` | `:162-164` |
| `rect.topLeft/topRight/bottomLeft/bottomRight` | `(minX,minY) (maxX,minY) (minX,maxY) (maxX,maxY)` | `:146-160` |
| `rect.isFinite` | 四个分量 `isFinite()` 且 `!isNull && !isInfinite` | `:206-213` |
| `rect.overflow(outside bounds)` | `max(0, b.minX - minX) + max(0, maxX - b.maxX) + max(0, b.minY - minY) + max(0, maxY - b.maxY)` | `WindowEngine.swift:332-335` |

### 1.10 `NSScreen` 派生量（`Loop\Extensions\NSScreen+Extensions.swift`）

| 量 | 定义 | 行号 |
|---|---|---|
| `menubarHeight` | `frame.maxY - visibleFrame.maxY`（AppKit 坐标下） | `:102-104` |
| `safeScreenFrame` | `visibleFrame`；当 `respectStageManager && StageManager.enabled && StageManager.shown`：若 `position == .leading` 则 `origin.x += stageStripSize`，并且总是 `width -= stageStripSize` | `:77-91` |
| `displayBounds` | `CGDisplayBounds(displayID)`；失败回退 `frame.flipY(screen: self)` | `:93-100` |
| **`cgSafeScreenFrame`** | 见下 | `:60-75` |
| `diagonalSize` | `sqrt((frame.width/upi.w)² + (frame.height/upi.h)²)`，单位英寸 | `:113-125` |
| `unitsPerInch` | `25.4 * (deviceDescription[.size] 的宽/高，单位 pt) / CGDisplayScreenSize(displayID)`（mm）；无 EDID 数据时回退 `(72,72)` | `:127-146` |
| `isSameScreen` | `displayID == other.displayID` | `:106-108` |

`cgSafeScreenFrame` 精确算法：
```
cgbounds   = displayBounds()                                  // CG 全局坐标，y 向下
visible    = safeScreenFrame.flipY(maxY: screens[0].frame.maxY)
safe       = visible                                          // 尺寸取自 visible
safe.origin = cgbounds.origin                                 // 原点取自 CG 边界
safe.origin.y += menubarHeight                                // 让出菜单栏
safe.origin.x -= (cgbounds.minX - visible.minX)               // 处理左侧 Dock / 与 CG 原点的偏差
```
即：**尺寸 = visibleFrame 的尺寸（含 Stage Manager 走廊扣减），原点 = CG 显示边界原点 + 菜单栏高度 + 横向偏移修正**。

屏幕同排/同列判定（`StashManager.getScreenForEdge` 依赖）：`verticalOverlap = max(0, min(a.maxY,b.maxY) - max(a.minY,b.minY))`、`horizontalOverlap = max(0, min(a.maxX,b.maxX) - max(a.minX,b.minX))`；`screensInSameRow` 要求 `verticalOverlap >= threshold`，`screensInSameColumn` 要求 `horizontalOverlap >= threshold`（`:150-174`）。`leftmostScreenInSameRow` 取 `frame.maxX <= self.frame.minX` 的候选，按"垂直重叠最大，重叠相等则 `minX` 最小"排序；`rightmostScreenInSameRow` 取 `frame.minX >= self.frame.maxX`，重叠相等则 `maxX` 最大；`bottommostScreenInSameColumn` 取 `frame.minY >= self.frame.maxY`，重叠相等则 `maxY` 最大（`:176-243`）。

---

## 2. `PaddingConfiguration`

源：`Loop\Window Management\Window Manipulation\PaddingConfiguration.swift`。

### 2.1 字段

```rust
struct PaddingConfiguration {           // :11-19
    window: f64,            // 内部（窗口之间）padding，单位 pt，完全对称
    external_bar: f64,      // 额外顶部 padding（外部栏/状态栏）
    top: f64, bottom: f64, right: f64, left: f64,
    configure_screen_padding: bool,     // 仅 UI 状态，不参与任何计算（全仓无读取点）
}
impl PaddingConfiguration { const ZERO: Self = ...; }   // :25-33
```
派生：`total_top_padding = top + external_bar`（`:21-23`）；`all_equal = window==top&&window==bottom&&window==right&&window==left`（`:35-37`）。

### 2.2 `applyToBounds(bounds, screen)` → **屏幕可用区（外 padding）**

```
notch_offset = if ignoreNotch && screen != nil { screen.menubarHeight } else { 0 }   // :43-47
effective_top = max(0, total_top_padding - notch_offset)                              // :48
return bounds
    .padding(LEADING, left)      // :51
    .padding(TRAILING, right)    // :52
    .padding(BOTTOM, bottom)     // :53
    .padding(TOP, effective_top)// :54
```
- 结果就是 `ResizeContext.paddedBounds`，也是所有 `getFrame` 分支使用的 `bounds`。
- 四边都**向内**收缩；负值会向外扩张（`padding` 不 clamp）。
- **`ignoreNotch` 语义**：开启时把"顶部 padding"减小一个菜单栏高度（macOS 上是为了不与刘海重叠）。Windows 无此概念：**移植时固定 `notch_offset = 0`**，`effective_top = max(0, top + external_bar)`（一句话：只要 `ignoreNotch` 不出现在 Windows 设置里即可，不需要移植 `menubarHeight`）。
- 顺序无关（不同边互不影响），但为保持与源码一致按 leading→trailing→bottom→top 执行。

### 2.3 `applyToWindow(frame, paddedBounds, action, resolvedWindowProperties)` → **`padded` 帧**

用于把"用 paddedBounds 算出的 raw 帧"转成最终写入窗口的帧（`ResizeContext.swift:251-256`）。

```
// :71 早退：任一面面积为 0（含负）
if paddedBounds.area() <= 0 || frame.area() <= 0 { return frame }

// :76-82 不可缩放窗口：只居中并推回可用区，绝不改尺寸，也不做 inner padding
if let props = resolvedWindowProperties, !props.is_resizable {
    return props.frame.size.center(inside: frame).push_inside(paddedBounds)
}

// :85 内 padding 是否适用由 action 决定
if !action.is_inner_padding_applicable() { return frame }
return apply_inner_padding(frame, paddedBounds, action)
```

`action.is_inner_padding_applicable()`（`Loop\Window Management\Window Action\WindowAction.swift:223-239`）：
1. `direction == .undo || direction == .initialFrame` → **false**
2. `action.will_manipulate_existing_window_frame`（= `willAdjustSize || willShrink || willGrow || willMove`，`:191-200`）→ **false**（注释说明：这些动作调整的是"已经带过 padding 的帧"，再应用一次会越缩越小）
3. `direction ∈ {.custom,.stash}` 且 `sizeMode ∈ {.initialSize,.preserveSize}` → **false**
4. 否则 **true**

`applyInnerPadding(frame, paddedBounds, action)`（`PaddingConfiguration.swift:97-127`）：
```
result = frame.intersection(paddedBounds)        // ① 先裁到可用区
half   = window / 2                               // ② 用 window padding 的一半

// ③ macOSCenter 特例：窗口高度 >= 可用区高度时，贴顶并顶满
if action.direction == .macOSCenter && frame.height >= paddedBounds.height {
    result.y = paddedBounds.minY
    result.height = paddedBounds.height
}

// ④ center / macOSCenter 不加内 padding，直接返回
if action.direction == .center || action.direction == .macOSCenter { return result }

// ⑤ 逐边判定「是否贴着可用区边界」，只有未贴边的边才再缩 half
if |result.minX - paddedBounds.minX| > 1 { result = result.padding(LEADING,  half) }  // :113-115
if |result.maxX - paddedBounds.maxX| > 1 { result = result.padding(TRAILING, half) }  // :116-118
if |result.minY - paddedBounds.minY| > 1 { result = result.padding(TOP,      half) }  // :119-121
if |result.maxY - paddedBounds.maxY| > 1 { result = result.padding(BOTTOM,   half) }  // :122-124
return result
```
细节：
- 判定用的是**收缩前的 `result` 的对应边**；`.leading` 只改 `x/width`（`maxX` 不变），`.trailing` 只改 `width`（`maxX` 变），因此两边互不干扰，顺序无关。
- 阈值是 `abs(...) > 1`：差值恰为 1 视为"贴边"，不加内 padding。
- 结论：**不留缝的窗口（整屏/整半屏）内边不缩，只在与可用区边界有空隙的边缩 `window/2`**。相邻两个半屏窗口之间因此产生 `window` 的间隙。
- 若 `window == 0`，`half == 0`，`padding(...,0)` 无副作用。

### 2.4 `getConfiguredPadding(for screen)`（`PaddingConfiguration.swift:131-158`）

```
if macOS >= 15 && Defaults.useSystemWindowManagerWhenAvailable {   // :132-147
    if !SystemWindowManager.MoveAndResize.enablePadding { return .zero }
    let p = SystemWindowManager.MoveAndResize.padding
    return PaddingConfiguration{ window:p, externalBar:0, top:p, bottom:p, right:p, left:p, configureScreenPadding:false }
}
// :149-156
respects_threshold = if screen != nil {
    Defaults.paddingMinimumScreenSize == 0 || screen.diagonalSize > Defaults.paddingMinimumScreenSize
} else { true }                                    // 注意：screen==nil 时一律通过
enable = Defaults.enablePadding && respects_threshold
return if enable { Defaults.padding } else { .zero }
```
- 比较是**严格大于**（`screen.diagonalSize > paddingMinimumScreenSize`），`diagonalSize` 单位为英寸（§1.10）。
- `screen == nil`（例如 UI 预览、`WindowFrameResolver.getFrame(for:bounds:padding:)` 的同步路径）时跳过阈值判定。
- **移植提示**：Windows 无"macOS 15 系统窗口管理器"分支（`useSystemWindowManagerWhenAvailable` 分支整体不移植，恒走 else）。`paddingMinimumScreenSize` 可以保留（用显示器对角线英寸算，见 §13）。

---

## 3. `ResizeContext` 与 `ComputedFrame`

源：`Loop\Window Management\Window Manipulation\ResizeContext.swift`。

### 3.1 字段清单（`:26-49`）

| 字段 | 类型 | 说明 |
|---|---|---|
| `window` | `Option<Window>` `private(set)` | 目标窗口 |
| `screen` | `Option<Screen>` `private(set)` | 目标屏幕 |
| `bounds` | `Rect` `private(set)` | **未加 padding 的屏幕可用区**（= `screen.cgSafeScreenFrame`） |
| `padding` | `PaddingConfiguration` `private(set)` | 本次上下文使用的 padding |
| `paddedBounds` | `Rect` `private(set)` | `padding.applyToBounds(bounds, screen)`，所有帧解析的 `bounds` |
| `action` | `WindowAction` `private(set)` | 当前动作 |
| `parentAction` | `Option<WindowAction>` `private(set)` | 若 action 是某 cycle 的子动作，指向该 cycle；否则 nil |
| `sidesToAdjust` | `Option<EdgeSet>` **可变** | `willAdjustSize` 跨计算持久化的边集（见 §4.3 说明） |
| `initialMousePosition` | `Point` `private(set)` | 仅用于径向菜单定位 |
| `resolvedWindowProperties` | `Option<Window.ResolvedProperties>` 可变 | AX 快照 |
| `resolvedRecord` | `Option<WindowRecords.ResolvedRecord>` 可变 | 记录快照 |
| `cachedTargetFrame` | `ComputedFrame` `private(set)` | 见 3.2 |
| `needsRecompute` | `bool` `private` | 脏标记 |
| `cycleActionCoordinator` | `CycleActionCoordinator` `private` | 每个上下文自带一份循环进度 |
| `lastAppliedFrame` | `Option<Rect>` 可变 | 上一次真正写入窗口的帧 |

### 3.2 `ComputedFrame`

```rust
struct ComputedFrame {        // :272-290
    raw: Rect,        // getFrame 的结果（未加 padding）
    normalized: Rect, // raw 映射到「bounds 为 1x1」的归一化坐标，用于径向菜单角度
    padded: Rect,     // applyToWindow(raw) 的结果：外层 padding 已含在 raw 里，这里是内层 window padding
}
impl ComputedFrame { const ZERO: Self = Self{raw:ZERO, normalized:ZERO, padded:ZERO}; }
```
`padded` 是 `var`，其它两个是 `let`。当没有配置内层 padding 时 `padded == raw`。

### 3.3 初始化（`:51-77`）

```
frame  = initialFrame ?? window?.frame ?? .zero      // :62
bounds = bounds ?? screen?.cgSafeScreenFrame ?? .zero // :63
padding = padding ?? PaddingConfiguration.getConfiguredPadding(for: screen) // :64
cachedTargetFrame = ComputedFrame{ raw: frame, normalized: .zero, padded: frame }  // :67  ← 注意
screen / bounds / padding 入库
paddedBounds = padding.applyToBounds(bounds, screen) // :71
action = action; parentAction = parentAction
needsRecompute = !action.direction.isNoOp            // :75
cycleActionCoordinator = CycleActionCoordinator::new(cycleKeys) // :76
```
要点：
- `cachedTargetFrame.raw` 初值是**窗口当前帧**（或调用方给的 `initialFrame`），不是 zero；`padded` 也等于它。→ 所以 `willGrow/willShrink/willMove` 在 `lastAppliedFrame == nil` 时就从真实当前帧起算（§4.3）。
- `window?.frame` 会触发 AX 读取（移植时注意不要在构造里做昂贵的窗口查询；可改为惰性）。
- `needsRecompute` 由 `!isNoOp` 决定：`.noSelection` / `.noAction` 不标脏。
- 默认 `cycleKeys` = `WindowActionCache.shared.keys(for:)`（`:60`），即从绑定表反查某动作对应的按键集合（§9.6）。

### 3.4 `setScreen(to screen)`（`:79-86`）

```
self.screen = screen
bounds = screen?.cgSafeScreenFrame ?? .zero
padding = PaddingConfiguration.getConfiguredPadding(for: screen)   // 会随屏幕重新计算
paddedBounds = padding.applyToBounds(bounds, screen)
lastAppliedFrame = nil       // 换屏后不沿用旧的实际帧
needsRecompute = true
```
注意：`setScreen` 不改 `cachedTargetFrame`，也不清 `sidesToAdjust`。

### 3.5 `prepareWindowTarget(window)`（静态异步，`:89-112`）

```
resolvedWindowProperties = window.map(Window.ResolvedProperties::from)
resolvedRecord           = if let w = window { await WindowRecords.ResolvedRecord(for: w) } else { nil }
baseFrame = if let w = window,
               let revealed = await StashManager.shared.getRevealedFrameForStashedWindow(id: w.cgWindowID) {
               revealed                       // 已收纳窗口：从「展开帧」起算，避免从屏幕外开始
            } else { resolvedWindowProperties?.frame }
return PreparedWindowTarget{ window, resolvedWindowProperties, resolvedRecord, baseFrame }
```

### 3.6 `commitWindowTarget(target)`（`:115-134`）

```
window = target.window
resolvedWindowProperties = target.resolvedWindowProperties
resolvedRecord = target.resolvedRecord
lastAppliedFrame = nil                 // 换窗口后丢弃上一次实际帧
if let frame = target.baseFrame {      // :127-129
    cachedTargetFrame = ComputedFrame{ raw: frame, normalized: .zero, padded: frame }
}
needsRecompute = true
```
原文注释（`:123-126`）含义：**必须重置缓存基帧**，否则 `focus 到另一个窗口 → grow` 会用上一个窗口的缓存帧来伸缩新窗口——因为 `willGrow/willShrink/willMove` 在还没应用过帧之前读的是 `cachedTargetFrame.raw`。

### 3.7 `setAction(to:parent:)`（`:172-186`）

```
cycleActionCoordinator.recordActionTransition(
    from: action, currentParentAction: parentAction,
    to: newAction, newParentAction: newParentAction)   // :176-181  ← 先记跃迁
action = newAction
parentAction = newParentAction
needsRecompute = true
```

### 3.8 `refreshResolvedState()`（`:189-198`）

```
if window == nil { resolvedWindowProperties = nil; resolvedRecord = nil; return }
resolvedWindowProperties = Window.ResolvedProperties(from: window)
resolvedRecord = await WindowRecords.ResolvedRecord(for: window)
```

### 3.9 `derivedContext(action: newAction, bounds: newBounds)`（`:202-217`）

```
ctx = ResizeContext(
    initialFrame: resolvedWindowProperties?.frame,   // 若为 nil 则 .zero
    screen: screen,
    bounds: newBounds,                               // 调用方传父上下文的 paddedBounds
    padding: .zero,                                  // ★ 递归上下文不使用任何 padding
    action: newAction,
    initialMousePosition: initialMousePosition)
ctx.window = window                                  // 直接注入，跳过惰性 AX 读取
ctx.resolvedWindowProperties = resolvedWindowProperties
ctx.resolvedRecord = resolvedRecord
ctx.sidesToAdjust = sidesToAdjust
```
后果（重要）：递归上下文里 `paddedBounds == newBounds == 父上下文的 paddedBounds`，`padding == .zero`。因此 `undo` 递归解析时：
1. `calculateCustomFrame` 的百分比换算基准 = 父上下文的 `paddedBounds`（与 `WindowRecords.record` 生成自动动作时用的 `adjustedBounds` 一致，见 §7.4）；
2. 内层 padding 不会再应用一次——因为父上下文（`action == .undo`）的 `is_inner_padding_applicable()` 为 false（§2.3）。

### 3.10 `getTargetFrame()` 与 `recomputeTargetFrame()` 的重入保护

```rust
fn get_target_frame(&mut self) -> ComputedFrame {     // :219-225
    if self.needs_recompute { self.recompute_target_frame(); }
    self.cached_target_frame
}

fn recompute_target_frame(&mut self) {                // :227-265
    self.needs_recompute = false;                     // ① ★ 在解析之前就清标记
    if !self.action.direction.has_target_frame() { return; }   // ② 哨兵不写入缓存
    let result = WindowFrameResolver::get_frame(self);          // ③ 可能重入 get_target_frame()
    let normalized = Rect {
        x:      (result.frame.minX() - self.bounds.minX()) / self.bounds.width,
        y:      (result.frame.minY() - self.bounds.minY()) / self.bounds.height,
        width:  result.frame.width  / self.bounds.width,
        height: result.frame.height / self.bounds.height,
    };
    let padded = self.padding.apply_to_window(result.frame, self.padded_bounds,
                                             self.action, self.resolved_window_properties);
    self.cached_target_frame = ComputedFrame{ raw: result.frame, normalized, padded };
}
```

**重入保护原文注释含义**（`:228-232`）："在解析之前就清掉 recompute 标记，使该方法重入安全：如果 `WindowFrameResolver.getFrame` 在本上下文仍在计算时读取本上下文的 `getTargetFrame()`，此时标记已经清空，重入调用直接返回缓存帧，而不是再次 recompute 直到栈溢出。"

所以规则是：
1. **先清 `needsRecompute = false`，再做解析**；
2. 计算过程中若 `getFrame` 反过来读 `getTargetFrame()`，返回的是**上一次的缓存**（初始化时为窗口当前帧），不会递归；
3. `WindowFrameResolver` 的 `willAdjustSize/willShrink/willGrow/willMove` 分支（`WindowFrameResolver.swift:155,177,208`）**故意**不调用 `getTargetFrame()`，而是读 `lastAppliedFrame ?? cachedTargetFrame.raw`（`:203-207` 的注释说明了原因：否则会重入到栈溢出，并且这样能锚定在窗口真实位置上而不是被 clamp 掉的理论目标帧）；
4. **`!hasTargetFrame` 时直接 return，不清缓存**：原文注释（`:235-240`）——无目标帧的动作在 `getFrame` 里返回零尺寸哨兵，如果写进缓存会破坏"基帧"，导致后续 grow/shrink/move 从错误的位置起算。

**Rust 移植提示**：Swift 里这是"带 `&self` 的引用语义 + class"，Rust 需要把 `Recompute` 拆成"先置标记为 clean，再以 `&mut self` 计算（内部可能需要克隆必要的字段避免借用冲突）"。如果 Rust 选择改成"用一次 `Rc<Cell>`/`RefCell` 的共享上下文"，保留同样的顺序语义即可；也可以完全去掉重入保护，只要保证 `getFrame` 从不读取 `getTargetFrame()`（当前所有分支都已满足这一点），但建议仍保留"先清标记"的顺序以免未来回退。

### 3.11 `lastAppliedFrame` 的使用时机

- **读**：只在 `WindowFrameResolver.calculateTargetFrame` 的 3 个分支里读：`willAdjustSize`（`:155`）、`willShrink/willGrow`（`:177`）、`willMove`（`:208`），都是 `lastAppliedFrame ?? cachedTargetFrame.raw`。
- **写**：`WindowEngine.performResize` 末尾 `context.lastAppliedFrame = finalFrame`（`WindowEngine.swift:124`），写的是**窗口真实回读的最终帧**。
- **清**：`setScreen`（`:84`）与 `commitWindowTarget`（`:121`）。
- `window` 移动后帧变化不会自动同步；只有 `performResize` 结束才会更新。

### 3.12 其它成员

- `proposeCycleAction(in:restartAtBeginningWhenInterrupted:mode:)`（`:136-150`）：把 `window?.cgWindowID ?? 0`、`action`、`parentAction`、`recordedAction(in:)` 交给 `cycleActionCoordinator.proposeAction`。
- `recordedAction(in cycleAction)`（`:153-159`）：若 `resolvedRecord.currentAction` 的 id 在 `cycleAction.cycleActions` 里 → 返回它；否则返回 `WindowActionEngine.shared.lastDesktopSwitch`（桌面切换不记录在窗口上，用全局最后桌面切换来续接循环）。
- `commitCycleAction(_:in:)`（`:161-170`）：委托 `cycleActionCoordinator.commit`。

---

## 4. `WindowFrameResolver.getFrame` 全部分支

源：`Loop\Window Management\Window Manipulation\WindowFrameResolver.swift`。

### 4.1 入口与哨兵（`:49-74`）

```
getFrame(resizeContext ctx) -> (frame: Rect, sidesToAdjust: Option<EdgeSet>):
  action    = ctx.action
  bounds    = ctx.paddedBounds            // ★ 一切换算的基准是 paddedBounds
  direction = action.direction

  if !direction.has_target_frame():                           // :54-56
      return (Rect{ origin: bounds.center, size: ZERO }, None)   // 哨兵：可用区中心的零尺寸矩形

  sides = if action.will_manipulate_existing_window_frame { ctx.sidesToAdjust } else { None }  // :58-62
  (result, sides) = calculate_target_frame(&mut sides, ctx)   // :64-67
  if result.width < 0 || result.height < 0 || !result.is_finite() {   // :69-71
      result = Rect{ origin: bounds.center, size: ZERO }
  }
  return (result, sides)
```

`has_target_frame`（`WindowDirection.swift:175-178`）：
```
noFrame = { .noAction, .noSelection, .cycle, .minimize, .minimizeOthers, .hide, .close }
has = !(direction ∈ noFrame || willFocusWindow || willChangeSpace || willChangeScreen)
```
其中 `focus = {focusUp,focusDown,focusRight,focusLeft,focusNextInStack}`（`:121`），`spaceSwitching = desktopMoves + desktopSwitches`（`:95-115`），`screenSwitching = {nextScreen,previousScreen,leftScreen,rightScreen,topScreen,bottomScreen}`（`:94`）。

便利入口：
- 同步 `getFrame(for:bounds:padding:)`（`:23-30`）：`ResizeContext(window: nil, bounds:, padding:, action:)` → **window 为 nil**（`resolvedWindowProperties == nil`，preview/图标/收纳用），只返回 `.frame`。
- 异步 `getFrame(for:window:bounds:padding:)`（`:34-43`）：构造后 `await refreshResolvedState()`（拿到窗口属性与记录），返回 `.frame`。
- `getRevealedFrame(resizeContext:)`（`:76-78`）= `ctx.getTargetFrame().padded`；`getRevealedFrame(for:window:screen:)`（`:80-84`）= 构造 context（bounds = `screen.cgSafeScreenFrame`，padding = 该屏 configured padding）→ refresh → 返回 `padded`。

### 4.2 分派顺序（`calculateTargetFrame`，`:135-241`）

按顺序判断，命中即停（`if/else if` 链）：

1. `direction.frameMultiplyValues != nil` → §4.4
2. `direction.willAdjustSize` → §4.5
3. `direction.willShrink || direction.willGrow` → §4.6
4. `direction.willMove` → §4.7
5. `direction.isCustomizable`（`.custom`, `.stash`） → §4.8
6. `direction == .center` → §4.9
7. `direction == .macOSCenter` → §4.10
8. `direction == .undo && resolvedWindowProperties != nil` → §4.11
9. `direction == .initialFrame && resolvedWindowProperties != nil` → §4.12
10. `direction == .maximizeHeight && props != nil` → §4.13
11. `direction == .maximizeWidth && props != nil` → §4.13
12. `direction == .unstash && props != nil` → §4.12（同初始帧）
13. `direction == .fillAvailableSpace && ctx.window != nil` → §4.14
14. 都不命中 → 返回 `Rect::ZERO`（宽度高度为 0，`getFrame` 的兜底不触发）

> **注意（潜在缺陷，移植时请照抄但记录）**：分支 8-13 都带 `let properties`（`props != nil`）条件，若 `props == nil`（window 为 nil 的同步路径）会**穿透到第 14 步返回 `(0,0,0,0)`**，并在 `recomputeTargetFrame` 里被缓存成 `raw = (0,0,0,0)`。例如 `getFrame(for: .undo, bounds:)` 同步调用就会返回零矩形。Windows 侧建议给这类情形显式返回 `props` 缺失时的"当前帧/哨兵"；本文档标注为**悬疑点 B-1**。

### 4.3 `sidesToAdjust` 的真实作用

- `sidesToAdjust` 在 `getFrame` 里先被初始化为 `ctx.sidesToAdjust`（若 `willManipulateExistingWindowFrame`），但分支 2/3 **在内部重新计算并覆盖**它（`:159`、`:180-193`）；分支 4（willMove）与帧无关。
- 结果 `(frame, sides)` 返回后，全仓除了 `getFrame` 自身与 `derivedContext` 的拷贝外**没有其它消费者**（grep `sidesToAdjust` 只有 `WindowFrameResolver.swift` 与 `ResizeContext.swift`）。所以：**Rust 可以把它当作只在单次 `calculate_target_frame` 内部使用的临时量**，`ResizeContext.sidesToAdjust` 仅需保留字段以兼容 `derivedContext`。

### 4.4 `frameMultiplyValues` 分支（`:248-259`）

```
m = direction.frameMultiply_values            // 一个 CGRect，字段名就是 minX/minY/width/height，值是比例
raw = Rect{
    x:      bounds.x + bounds.width  * m.x,
    y:      bounds.y + bounds.height * m.y,
    width:  bounds.width  * m.width,
    height: bounds.height * m.height,
}
```
比例表（`WindowDirection.swift:189-227`，全部逐字移植）：

| 方向 | x | y | w | h |
|---|---|---|---|---|
| maximize / fullscreen | 0 | 0 | 1 | 1 |
| almostMaximize | 0.05 | 0.05 | 0.9 | 0.9 |
| topHalf | 0 | 0 | 1 | 0.5 |
| rightHalf | 0.5 | 0 | 0.5 | 1 |
| bottomHalf | 0 | 0.5 | 1 | 0.5 |
| leftHalf | 0 | 0 | 0.5 | 1 |
| horizontalCenterHalf | 0.25 | 0 | 0.5 | 1 |
| verticalCenterHalf | 0 | 0.25 | 1 | 0.5 |
| topLeft/topRight/bottomRight/bottomLeftQuarter | 0/0.5/0.5/0 | 0/0/0.5/0.5 | 0.5 | 0.5 |
| rightThird | 2/3 | 0 | 1/3 | 1 |
| rightTwoThirds | 1/3 | 0 | 2/3 | 1 |
| horizontalCenterThird | 1/3 | 0 | 1/3 | 1 |
| leftThird | 0 | 0 | 1/3 | 1 |
| leftTwoThirds | 0 | 0 | 2/3 | 1 |
| topThird | 0 | 0 | 1 | 1/3 |
| topTwoThirds | 0 | 0 | 1 | 2/3 |
| verticalCenterThird | 0 | 1/3 | 1 | 1/3 |
| bottomThird | 0 | 2/3 | 1 | 1/3 |
| bottomTwoThirds | 0 | 1/3 | 1 | 2/3 |
| firstFourth | 0 | 0 | 0.25 | 1 |
| secondFourth | 0.25 | 0 | 0.25 | 1 |
| thirdFourth | 0.5 | 0 | 0.25 | 1 |
| fourthFourth | 0.75 | 0 | 0.25 | 1 |
| leftThreeFourths | 0 | 0 | 0.75 | 1 |
| rightThreeFourths | 0.25 | 0 | 0.75 | 1 |

这里**不涉及 `resolvedWindowProperties`**，所以预览与真实执行结果一致。

### 4.5 `willAdjustSize` 分支（`:149-168`），方向 = `{larger, smaller, scaleUp, scaleDown}`

```
1. if let props = resolvedWindowProperties, !props.is_resizable { return props.frame }   // :151-153
   ★ 只要属性已解析且不可缩放，直接返回「窗口当前帧」（不做任何事）
2. from = ctx.lastAppliedFrame ?? ctx.cachedTargetFrame.raw                                // :155
3. touching = from.edges_touching_bounds(bounds)                                           // :158（tol 10）
4. sides = ALL & !touching                                                                 // :159（覆盖上下文值）
5. proportional = direction ∈ {.scaleUp, .scaleDown}                                       // :161
6. return calculate_size_adjustment(action, from, bounds, proportional, Some(sides))       // :162-168
```

### 4.6 `willShrink || willGrow` 分支（`:170-200`）

```
1. if props != nil && !props.is_resizable { return props.frame }
2. from = ctx.lastAppliedFrame ?? ctx.cachedTargetFrame.raw
3. sides =
     shrinkTop    | growTop      -> TOP
     shrinkBottom | growBottom   -> BOTTOM
     shrinkLeft   | growLeft     -> LEADING
     shrinkHorizontal | growHorizontal -> LEADING | TRAILING
     shrinkVertical   | growVertical   -> TOP | BOTTOM
     default                     -> TRAILING        // ★ 即 shrinkRight / growRight
4. return calculate_size_adjustment(action, from, bounds, proportional = false, Some(sides))
```
注意映射表里**没有** `shrinkRight/growRight` 分支，它们落到 `default → TRAILING`（`:191-192`）。

### 4.7 `willMove` 分支（`:202-210`），方向 = `{moveUp,moveDown,moveLeft,moveRight}`

```
from = ctx.lastAppliedFrame ?? ctx.cachedTargetFrame.raw
return calculate_position_adjustment(action, from)
```
原文注释（`:203-207`）：必须读 `lastAppliedFrame ?? cachedTargetFrame.raw`，**不能**读 `ctx.getTargetFrame()`，否则重入递归到栈溢出；同时这样锚定的是窗口真实位置。

`calculatePositionAdjustment`（`:670-685`）：
```
moveUp    -> y -= sizeIncrement
moveDown  -> y += sizeIncrement
moveRight -> x += sizeIncrement
moveLeft  -> x -= sizeIncrement
```
（`sizeIncrement` 默认 20）。**不做 bounds 裁剪**，可以移出屏幕。

### 4.8 `isCustomizable` 分支（`custom` / `stash`）（`:268-358`）

```
result = Rect{ origin: bounds.origin, size: ZERO }

// ---- 尺寸 ----
if sizeMode == .preserveSize && props != nil {
        result.size = props.frame.size                                     // :273-274
} else if sizeMode == .initialSize && props != nil {
        if let f = record?.initialFrame { result.size = f.size }           // :276-279（无 initialFrame 则保持 zero）
} else {  // sizeMode == .custom 或 nil
    if unit == .pixels {
        if props == nil {                                                   // :284-288 预览路径
            main = NSScreen.main ?? screens[0]
            result.w = (action.width ?? 0  / main.frame.width)  * bounds.width
            result.h = (action.height ?? 0 / main.frame.height) * bounds.height
            // 注意：括号内是先除后乘，即 width/mainWidth * boundsWidth
        } else {
            result.w = action.width ?? 0
            result.h = action.height ?? 0                                   // :289-290 真实路径：直接用 pt
        }
    } else {  // .percentage（default）
        if let w = action.width  { result.w = bounds.width  * (w / 100.0) } // :293-295
        if let h = action.height { result.h = bounds.height * (h / 100.0) } // :297-299
    }
}

// ---- 位置 ----
if positionMode == .coordinates {
    if unit == .pixels {
        if props == nil {                                                   // :308-311 预览路径（相对主屏比例）
            main = NSScreen.main ?? screens[0]
            result.x = (action.xPoint ?? 0 / main.frame.width)  * bounds.width
            result.y = (action.yPoint ?? 0 / main.frame.height) * bounds.height
            // ★ 是「=」不是「+=」：覆盖掉 origin（此时 origin 还是 bounds.origin，被丢弃）
        } else {
            result.x += action.xPoint ?? 0                                  // :314-315 真实路径：相对 bounds.origin 的绝对偏移
            result.y += action.yPoint ?? 0
        }
    } else {  // .percentage
        if let xp = action.xPoint { result.x += bounds.width  * (xp / 100.0) }   // :318-320
        if let yp = action.yPoint { result.y += bounds.height * (yp / 100.0) }   // :322-324
    }
} else {  // positionMode == .generic（或 nil）
    anchor = (direction == .stash) ? action.stashAnchor : action.anchor      // :327
    switch anchor {
      .top:        x = bounds.midX - result.w/2
      .topRight:   x = bounds.maxX - result.w
      .right:      x = bounds.maxX - result.w;  y = bounds.midY - result.h/2
      .bottomRight:x = bounds.maxX - result.w;  y = bounds.maxY - result.h
      .bottom:     x = bounds.midX - result.w/2;y = bounds.maxY - result.h
      .bottomLeft: y = bounds.maxY - result.h
      .left:       y = bounds.midY - result.h/2
      .center:     x = bounds.midX - result.w/2; y = bounds.midY - result.h/2
      .macOSCenter:yOff = get_macos_center_y_offset(result.h, bounds.height)
                   x = bounds.midX - result.w/2; y = (bounds.midY - result.h/2) + yOff
      default:     break      // ★ .topLeft 与 .none 落这里：保持 origin = bounds.origin
    }
}
return result
```
要点与边界：
- **`.pixels` + `props == nil`** 的两种路径是"按主屏比例缩放"：`width_pt / mainScreenWidth * boundsWidth`。这是给预览/图标在任意 bounds 下保持视觉比例用的。
- **`.pixels` + `props != nil`**：尺寸与坐标都是**绝对 pt**；坐标是**相对 `bounds.origin` 的偏移**（`+=`），因此 `xPoint` 必须写成"相对可用区左上角"的像素值。
- `.percentage` + coordinates 同样是相对 `bounds.origin` 的比例偏移。
- `stashAnchor`（`Loop\Stashing\StashDirection.swift:28-33`）：`.top/.center/.macOSCenter/.none` 全部**归一化到 `.topLeft`**，其余原样。因此 stash 的"锚点"只有 topLeft/topRight/bottomLeft/bottomRight/left/right/bottom 7 种有效。
- `anchor == nil`（`.none`）与 `.topLeft` 结果相同：`x = bounds.minX, y = bounds.minY`。
- 尺寸为 0 时（例如 `initialSize` 但无 initialFrame）会被 `getFrame` 的兜底判成"非负"从而原样返回零尺寸矩形——**悬疑点 B-2**（实际使用中 `fillDefaults` 会补默认 width/height=80，见 `WindowAction.swift:329-335`）。

### 4.9 `center`（`:365-379`）

```
size = props != nil ? props.frame.size : Size{ bounds.width/2, bounds.height/2 }
return Rect{ (bounds.midX - size.w/2, bounds.midY - size.h/2), size }
```
即：有窗口属性时**不改尺寸只居中**；预览（props nil）时用可用区一半尺寸。

### 4.10 `macOSCenter`（`:390-409` + `:417-421`）

```
size = props != nil ? props.frame.size : Size{ bounds.width/2, bounds.height/2 }   // 同上
yOff = get_macos_center_y_offset(size.h, bounds.height)
return Rect{ (bounds.midX - size.w/2, bounds.midY - size.h/2 + yOff), size }
```
```
get_macos_center_y_offset(windowHeight, screenHeight):
    halfScreen = screenHeight / 2
    pct        = windowHeight / screenHeight
    return (0.5 * pct - 0.5) * halfScreen          // 代数等价于 (windowHeight - screenHeight) / 4
```
- `yOff` 通常为**负**（窗口比屏幕小时上移）：窗口 500 / 屏 1080 → `(500-1080)/4 = -145`。
- 注释说明这与 `NSWindow.center()` 一致（`:411-416`）。
- `applyInnerPadding` 对 `.macOSCenter` 有特例（§2.3 步骤 ③④）。

### 4.11 `undo`（`:429-439`）

```
if let prev = ctx.resolvedRecord?.lastAction {
    derived = ctx.derived_context(action: prev, bounds: bounds)   // bounds = 父 ctx.paddedBounds；padding 归零
    return getFrame(derived).frame                                 // 递归解析
} else {
    return windowProperties.frame                                  // 无记录 → 当前帧（等于不动）
}
```
- `lastAction` 来自 `WindowRecords.getLastAction`（`actions[1]`，见 §7.5）——即"上一个动作"，不是"当前动作"。
- 递归深度最多 2（`getLastActionFrame` 只在 `direction == .undo` 分支被调用；若 `prev` 本身是 `.undo`，`records` 里不会存 `.undo`（§7.4 的 guard），因此不会无限递归）。
- 返回的是**未加 padding 的帧**；padding 由父上下文的 `applyToWindow` 处理（`.undo` 的 `is_inner_padding_applicable()` 为 false → `padded == raw`）。

### 4.12 `initialFrame` / `unstash`（`:446-453`）

```
if let f = record?.initialFrame { return f } else { return props.frame }
```
`.initialFrame` 与 `.unstash` 走同一实现（`:224-225`、`:233-234`）。`initialFrame` 是**窗口第一次被 Loop 操作前的帧**（§7.2），因此"还原原始大小/恢复收纳"都靠它。

### 4.13 `maximizeHeight` / `maximizeWidth`（`:461-491`）

```
getMaximizeHeightFrame(bounds, padding, props):
    Rect{ x: props.frame.minX - padding.window/2,
          y: bounds.minY,
          width: props.frame.width + padding.window,
          height: bounds.height }

getMaximizeWidthFrame(bounds, padding, props):
    Rect{ x: bounds.minX,
          y: props.frame.minY - padding.window/2,
          width: bounds.width,
          height: props.frame.height + padding.window }
```
- `+ padding.window` 与 `- padding.window/2` 是**补偿**：后续 `applyInnerPadding` 在"未贴边"的两侧各缩 `window/2`，补偿后净效果等于保持窗口原始的 x / 宽度。
- 与可用区的交集由 `applyInnerPadding` 第一步 `intersection(paddedBounds)` 完成（`PaddingConfiguration.swift:98`）。
- 对**不可缩放**窗口：`applyToWindow` 走"居中 + `pushInside`"分支，`maximizeHeight` 的效果退化为"移动到屏幕垂直居中"（§2.3）。

### 4.14 `fillAvailableSpace`（`:499-571`）

只在 `ctx.window != nil` 时可用（分支条件 `let window = context.window`）。

```
1. current = props?.frame ?? window.frame                                     // :500
2. screen  = ScreenUtility.screenContaining(window) ?? NSScreen.main
   若无 screen → return current                                                // :502
3. screenFrame = screen.cgSafeScreenFrame                                      // :503（★ 未加 padding）
4. obstacles = WindowUtility.windowList()
       .map(frame)
       .filter { !$0.intersects(current) }        // 忽略与当前窗口相交的窗口      :507
       .map { $0.intersection(screenFrame) }      // 裁到屏幕；不相交者得 null 矩形  :508
5. computeBoundaries():
       minX = screenFrame.minX; minY = screenFrame.minY
       maxX = screenFrame.maxX; maxY = screenFrame.maxY
       for f in obstacles:
           if f.maxX <= current.minX { minX = max(minX, f.maxX) }   // 左侧最近障碍
           if f.maxY <= current.minY { minY = max(minY, f.maxY) }   // 上方最近障碍
           if f.minX >= current.maxX { maxX = min(maxX, f.minX) }   // 右侧最近障碍
           if f.minY >= current.maxY { maxY = min(maxY, f.minY) }   // 下方最近障碍
6. X 候选集合（去重，Set）：
       (minX, maxX)                                  // 双向都受障碍约束
       (current.minX, maxX)                           // 保持左边界，向右扩
       (minX, current.maxX)                           // 向左扩，保持右边界
       (current.minX, screenFrame.maxX)               // 保持左，向右扩到屏幕边
       (screenFrame.minX, current.maxX)               // 向左扩到屏幕边，保持右
       (screenFrame.minX, screenFrame.maxX)           // 整屏宽度
7. Y 候选集合（6 个，同上替换为 y）：
       (minY, maxY) (current.minY, maxY) (minY, current.maxY)
       (current.minY, screenFrame.maxY) (screenFrame.minY, current.maxY)
       (screenFrame.minY, screenFrame.maxY)
8. valid = 所有 x×y 组合（最多 36 个）：
       comb = Rect{ x: xb.min, y: yb.min, width: xb.max - xb.min, height: yb.max - yb.min }
       仅保留「没有任何 obstacle 与 comb 相交」的组合（nonIntersectingWindowFrames.allSatisfy { !$0.intersects(comb) }）
9. return valid 中面积最大者；若为空 → return current
       （高 8 步的「comb 面积」也可以是负/0：xBound.max < xBound.min 时宽为负，
         Swift 的 intersects 对负尺寸矩形判定为不相交，因此负尺寸组合可能入选；
         实际场景下 current 在屏幕内时不会出现。★ 悬疑点 B-3：Rust 必须复现
         「负宽矩形 intersects 恒 false」这一行为，或显式过滤 width<=0||height<=0 并接受差异）
```
- 障碍里可能包含 null 矩形（窗口在其他屏）：null 的 `minX/minY/maxX/maxY` 均为 `+inf`，`min(maxX, +inf)` / `max(minX, -inf)` 类比较不会改变结果，因此无害（需 Rust 侧同样实现 `+inf` 语义）。
- 注意第 3 步用的是 `cgSafeScreenFrame` 而**不是** `paddedBounds`；而 `getFrame` 的结果随后会经 `applyToWindow` 与 `paddedBounds` 求交，因此屏幕 padding 仍然生效。

### 4.15 `getStashedFrame`（`:86-124`）

```
getStashedFrame(for action, window, screen, peekSize, maxPeekPercent = 0.2):
    bounds        = screen.cgSafeScreenFrame
    revealedFrame = await getFrame(for: action, window: window, bounds: bounds)   // 异步路径：解析属性，raw 帧（无内 padding）
    return getStashedFrame(action, revealedFrame, bounds, peekSize, maxPeekPercent)

getStashedFrame(action, revealedFrame, bounds, peekSize, maxPeekPercent = 0.2):
    frame = revealedFrame
    minPeekSize = 1
    switch action.stashEdge {
      .left, .right:
          maxPeekSize      = frame.width * maxPeekPercent
          clampedPeekSize  = max(minPeekSize, min(peekSize, maxPeekSize))
          if edge == .left  { frame.x = bounds.minX - frame.width + clampedPeekSize }   // 右边缘露出 peek
          else              { frame.x = bounds.maxX - clampedPeekSize }                 // 左边缘露出 peek
      .bottom:
          maxPeekSize      = frame.height * maxPeekPercent
          clampedPeekSize  = max(minPeekSize, min(peekSize, maxPeekSize))
          frame.y = bounds.maxY - clampedPeekSize
      .none: break
    return frame
```
- `clampedPeekSize` 的下界恒为 1（即使 `peekSize <= 0` 也至少露出 1pt）；上界为窗口相应边长的 `maxPeekPercent`。
- `stashEdge` 由 `stashAnchor` 映射（`StashDirection.swift:35-55`）：`left→.left`、`right→.right`、`bottom→.bottom`、`topLeft→.left`、`topRight→.right`、`bottomLeft→.left`、`bottomRight→.right`。
- y（或 x）坐标保持不变，只平移。
- **悬疑点 B-4**：`getStashedFrame` 内部重算的 `revealedFrame` 是**未加内 padding 的 raw 帧**，而 `StashedWindowInfo.revealedFrame` 用的是 `getRevealedFrame`（`padded`，带内 padding）。两者在有 `window` padding 时不一致，会导致"收起时的尺寸"和"展开时的尺寸"相差若干 pt。移植时二选一并记录。

---

## 5. 尺寸/位置调整公式

### 5.1 `calculateSizeAdjustment`（`WindowFrameResolver.swift:581-663`）

```
calculate_size_adjustment(action, frameToResizeFrom, bounds, proportionalIfPossible = false, sidesToAdjust):
    direction = action.direction
    step = Defaults.sizeIncrement * (direction ∈ {.larger, .scaleUp} || direction.willGrow ? -1 : +1)   // :589
    previewPadding = Defaults.previewPadding                                  // 10
    minSize = Size{ previewPadding + 100, previewPadding + 100 }              // 110 x 110     :592-595

    // ① 全边：按中心对称收缩，不保比例
    insetAllEdges(rect) = rect.inset(by: step, minSize: minSize)

    // ② 全边 + proportional 时的等比缩放（scaleUp/scaleDown）
    scaleAllEdgesIfPossible(rect):
        if !proportionalIfPossible || rect.width <= 0 || rect.height <= 0 { return None }   // :602
        sx = (rect.width  - 2*step) / rect.width
        sy = (rect.height - 2*step) / rect.height
        target = min(sx, sy)                                                          // :606
        if !target.is_finite() || target <= 0 { return None }                          // :608
        minScaleW = minSize.width  / rect.width
        minScaleH = minSize.height / rect.height
        minUniform = max(minScaleW, minScaleH)                                         // :611
        target = max(target, minUniform)                                               // :612
        center = (rect.midX, rect.midY)
        scaledSize = (rect.width * target, rect.height * target)
        return Rect{ center - scaledSize/2, scaledSize }                               // :624-629

    result = frameToResizeFrom
    if let edges = sidesToAdjust {                                  // :636（Option：None 时完全不动）
        resizeAllEdges = edges.isEmpty || edges.contains(ALL)        // :637
        if resizeAllEdges {
            result = scaleAllEdgesIfPossible(result) ?? insetAllEdges(result)      // :640
        } else {
            result = result.padding(edges, step)                    // :642 只动选定边
            if result.width < minSize.width {                       // :644-647
                result.width = minSize.width
                result.x = frameToResizeFrom.midX - minSize.width/2   // ★ 用原帧 midX 重新居中
            }
            if result.height < minSize.height {                     // :648-651
                result.height = minSize.height
                result.y = frameToResizeFrom.midY - minSize.height/2
            }
        }
    }
    result = result.intersection(bounds)                            // :655-656（不相交 → null）
    if result.size.approximatelyEqual(to: frameToResizeFrom.size, tolerance: 2) {   // :658-660
        result = frameToResizeFrom                                   // ★ 尺寸基本没变则回退到原帧
    }
    return result
```

细节与边界：
- **step 符号**：`larger` / `scaleUp` / 所有 `grow*` → **负**（负的 padding 量 → 扩张）；`smaller` / `scaleDown` / 所有 `shrink*` → **正**（收缩）。
- `minSize` 恒为 `previewPadding + 100`（默认 110），与窗口类型无关。
- 非全边分支：**宽/高分别**判定下限，触发时以 `frameToResizeFrom` 的 `midX`/`midY` 重新定心（注意 x 与 y 独立判定）。
- `intersection(bounds)`：如果窗口被推得与可用区完全不相交，结果为 null 矩形 → 在 `getFrame` 里触发 `!isFinite` 兜底（§4.1）→ 变成"可用区中心的零尺寸矩形"。**这是已知的极端行为**。
- `approxEqual(tolerance: 2)` 回退：因为 `intersection` 可能把尺寸改变量吃光（例如窗口已贴边且向该方向 grow），此时用原帧，保证"该方向已经到边界了就不动"。
- `sidesToAdjust == None` 时：`result = frameToResizeFrom`，随后仍会走 `intersection(bounds)` 与回退——即"至少被裁到可用区"。
- `scaleAllEdgesIfPossible` 的 `sx/sy` 用 `step` 自身（负值时 `-2*step` 变正）：`scaleUp` step=-20 → `sx = (w+40)/w`；若 `step > w/2`（如窗口很小而 increment 很大）`sx` 可能 ≤0 → 返回 None → 回退到 `insetAllEdges`。
- `minUniform` 保证结果不小于 `minSize`（等比意义下）。

### 5.2 `calculatePositionAdjustment`（`:670-685`）

见 §4.7。`moveUp: y -= inc`、`moveDown: y += inc`、`moveRight: x += inc`、`moveLeft: x -= inc`，无裁剪、无回退。

### 5.3 `getStashedFrame`

见 §4.15。

---

## 6. `Window.setFrame` 语义与 `WindowEngine.performResize`

### 6.1 窗口属性快照 `Window.ResolvedProperties`（`Window.swift:737-759`）

```rust
struct ResolvedProperties {
    frame: Rect,               // window.frame（AX position + size）
    is_resizable: bool,        // ax.can_set(.size)；出错时返回 **true**（Window.swift:502-510）
    is_fullscreen: bool,       // ax.fullScreen；出错时 false（:319-328）
    is_enhanced_ui: bool,      // 应用级 AX 属性；出错时 false（:247-257）
}
impl ResolvedProperties {
    fn from(window) -> Self { ... }                                  // 4 次读
    fn updating(frame, from other) -> Self {                         // :753-758
        Self { frame, is_resizable: other.is_resizable,
               is_fullscreen: FALSE,                                 // ★ 恒为 false（因为 resize 前已退出全屏）
               is_enhanced_ui: other.is_enhanced_ui }
    }
}
```
`Window.frame = Rect{ origin: position, size: size }`（`:512-514`）。`isWindowHidden`：遍历 on-screen 窗口列表，若存在同 pid 且 `isOnscreen == true` 的窗口则 false，否则 true（`:355-373`）。

### 6.2 `performFrameAdjustment(resolvedProperties, adjustment)`（`:640-654`）

```
enhancedUI = resolvedProperties?.isEnhancedUserInterface ?? window.enhancedUserInterface
if enhancedUI { log; window.enhancedUserInterface = false }     // 写帧期间临时关闭
adjustment(FrameWriter(window))                                 // 只允许通过 FrameWriter 写
if enhancedUI { window.enhancedUserInterface = true }
```
`FrameWriter` 只暴露 `setPosition(point)`（写 AX position）与 `setSize(size)`（写 AX size）（`:704-718`）。`isOwnWindow` 时改走 AppKit `NSWindow`（`:520-567`），Windows 侧不需要。

### 6.3 `setFrame(rect, placement, resolvedProperties)`（`:576-590`）

```
if window 属于 Loop 自身 { 用 AppKit 设置并 return }
should_set_size = resolvedProperties?.isResizable ?? true        // 缺属性时默认 true
performFrameAdjustment { writer in
    writeChangedFrame(rect, writer, placement, should_set_size)
}
```

`setFrameSynchronously(rect, resolvedProperties)`（`:592-605`）唯一区别：`placement = nil`（因此 `sizeFirst` 恒为 false，永远"先移动后改尺寸"）。用于 `StashManager.restoreAllStashedWindows`（同步恢复）。

### 6.4 `writeChangedFrame`（`:608-637`）— **size-first 与二次设置的精确顺序**

```
current = window.frame            // 重新读真实帧
origin  = rect.origin
sizeFirst = placement.map { WindowEngine.shouldSizeFirst(from: current, to: rect,
                                                         within: placement.bounds,
                                                         willChangeScreens: placement.willChangeScreens) }
                       ?? false

// ① 可选：先改尺寸
if sizeFirst && should_set_size && !current.size.approx_eq(rect.size, tol = 1) {
    writer.setSize(rect.size)
    current = window.frame                                  // 重新读（App 可能不接受）
    if let placement { origin = WindowEngine.origin(afterAccepting: current.size,
                                                   for: rect, within: placement.bounds) }
}

// ② 再移动
if !current.origin.approx_eq(origin, tol = 1) { writer.setPosition(origin) }

// ③ 最后再补一次尺寸（防止"旧位置把尺寸夹住"）
if should_set_size && !current.size.approx_eq(rect.size, tol = 1) { writer.setSize(rect.size) }
return
```
关键点：
- 非 size-first 路径顺序是 **position → size**（`current` 是移动前读的，因此尺寸比较用的是原始尺寸；只要 `|原尺寸 - 目标尺寸| >= 1` 就会再写一次 size）。
- size-first 路径顺序是 **size → position → size（若仍未达成）**。
- `should_set_size == false`（不可缩放）时**一次 size 都不写**，只写 position。
- 所有比较容差为 **1**。
- `current` 在写完 position 后**不刷新**，因此第 ③ 步用的是第 ① 步后（或最开始）读到的尺寸。

### 6.5 `shouldSizeFirst`（`WindowEngine.swift:272-303`）

```
1. if willChangeScreens { return true }                                    // :279-281 跨屏一定先改尺寸
2. if current.size.approx_eq(target.size, tol = 1) { return false }        // :283-285 尺寸不变 → 先移动
3. if bounds.area() <= 0 { return false }                                  // :287-289
4. if !bounds.insetBy(dx: -1, dy: -1).contains(current) { return true }    // :292-294 当前有部分在屏外
5. sizedFirst = overflow(Rect{ current.origin, target.size }, bounds)      // :296
   movedFirst = overflow(Rect{ target.origin, current.size }, bounds)      // :297
6. if |sizedFirst - movedFirst| > 1 { return sizedFirst < movedFirst }     // :298-300
7. return true                                                             // :302 打平 → 先改尺寸
```
`overflow` 见 §1.9。

### 6.6 `origin(afterAccepting:for:within:)`（`:307-330`）

```
placedSize = Size{ max(acceptedSize.w, targetFrame.w), max(acceptedSize.h, targetFrame.h) }
if !placedSize.approx_eq(targetFrame.size, tol = 2)
   && placedSize.w <= bounds.width && placedSize.h <= bounds.height {
       return anchoredFrame(for: placedSize, within: targetFrame,
                            targetEdges: targetFrame.edges_touching_bounds(bounds),
                            bounds: bounds).origin
}
return targetFrame.origin
```
设计意图（注释 `:306`）：先改尺寸时 App 可能只接受一个更小的尺寸（往往是被**旧位置**夹住），那种情况交给 `handleSizeConstrainedWindow` 在移动之后再纠正；只有 **App 接受了一个更大的尺寸**时才需要重新算落点，让锚定边贴住目标边。

### 6.7 `anchoredFrame(for:within:targetEdges:bounds:)`（`:337-366`）

```
frame = Rect{ origin: requestedFrame.origin, size: actualSize }
// X
if edges 含 LEADING && TRAILING { frame.x = requestedFrame.midX - actualSize.w/2 }
else if edges 含 LEADING       { frame.x = requestedFrame.minX }
else if edges 含 TRAILING      { frame.x = requestedFrame.maxX - actualSize.w }
else                            { frame.x = requestedFrame.midX - actualSize.w/2 }
// Y（同构，用 TOP / BOTTOM / requestedFrame.midY）
return frame.push_inside(bounds)
```
最后一步 `pushInside` 保证不出可用区（并带 §1.6 的"右下优先"语义）。

### 6.8 `handleSizeConstrainedWindow`（`:233-267`）

```
if window.isOwnWindow || bounds == ZERO { return actualFrame }                    // :240-242
if actualFrame.size.approx_eq(targetFrame.size, tol = 2) { return actualFrame }   // :247-249
targetEdges = targetFrame.edges_touching_bounds(bounds)                           // tol 10
corrected   = anchoredFrame(actualFrame.size, within: targetFrame, targetEdges, bounds)
if actualFrame.origin.approx_eq(corrected.origin, tol = 1) { return actualFrame } // :259-261
window.performFrameAdjustment { writer in writer.setPosition(corrected.origin) }   // 只写位置
return corrected
```
适用场景：固定宽高比 / 固定最小宽高的窗口（如终端、视频播放器）——App 拒绝了目标尺寸，于是保留应用给的尺寸、只把位置修正到锚定边。

### 6.9 `shouldAnimateResize`（`:166-178`）

```
if props?.is_enhanced_ui ?? window.enhancedUserInterface { return false }      // :170
if macOS15 && useSystemWindowManagerWhenAvailable { return SystemWM.MoveAndResize.enableAnimations }  // :172-174
if !animateWindowResizes { return false }                                      // :175
if lowPowerMode && !ignoreLowPowerMode { return false }                        // :176
return true
```
（Windows：去掉系统 WM 分支与低电量判定，或映射到 `IsOnBatterySaver`；默认 `animateWindowResizes=false` → 通常走**非动画**路径。）

### 6.10 `resizeWindow`（`:182-229`）— 重试策略

```
if animate {
    try await window.setFrameAnimated(targetFrame, bounds: bounds, resolvedProperties)
    actualFrame = window.frame
} else {
    placement = FramePlacement{ bounds, willChangeScreens }
    await window.setFrame(targetFrame, placement, resolvedProperties)
    try Task.checkCancellation()
    frameAfterResize = window.frame
    if !frameAfterResize.approx_eq(targetFrame) {            // tol 10（默认）
        await window.setFrame(targetFrame, placement, resolvedProperties)   // ★ 第 2 次
        try Task.checkCancellation()
        frameAfterResize = window.frame
    }
    if willChangeScreens {
        sleep(25 ms)                                          // 等系统稳定
        frameAfterResize = window.frame
        if !frameAfterResize.approx_eq(targetFrame) {
            await window.setFrame(targetFrame, placement, resolvedProperties)  // ★ 第 3 次
            try Task.checkCancellation()
            frameAfterResize = window.frame
        }
    }
    actualFrame = frameAfterResize
}
return handleSizeConstrainedWindow(window, actualFrame, targetFrame, bounds, resolvedProperties)
```
- 最多 **3 次** `setFrame`（第 1 次 + 立即重试 1 次 + 跨屏 25ms 后 1 次），比较容差为默认 10。
- 原文引用了 Rectangle 的实现作为依据（`WindowEngine.swift:207-209`）。
- 每次 `setFrame` 后都有 `Task.checkCancellation()`（任务取消会向上抛）。

### 6.11 `performResize(context)` 逐步流程（`WindowEngine.swift:18-134`）

```
 1. GUARD: window = ctx.window != nil && !direction.isNoOp && !direction.willFocusWindow  else return   // :20-25
 2. quick_actions = {.hide, .close, .minimize, .fullscreen, .minimizeOthers}
    GUARD: direction ∉ quick_actions else return                                                        // :28-29
 3. if ctx.resolvedWindowProperties == nil { await ctx.refreshResolvedState() }                          // :31-33
 4. willChangeScreens = ScreenUtility.screenContaining(window) != ctx.screen                             // :35
 5. targetFrame = ctx.getTargetFrame().padded            ★ 走重算 + 内 padding                             // :36
 6. await WindowRecords.shared.recordFirstIfNeeded(for: window, resolvedProperties: ctx.props)             // :40-43
 7. storeAsFrame = WindowRecords.shared.shouldStoreAsFinalFrame(ctx.action)                               // :45
 8. if !storeAsFrame { await WindowRecords.shared.record(window, resolvedProperties: ctx.props, ctx.action) }  // :49-55
 9. useSystemWM = macOS15 && useSystemWindowManagerWhenAvailable                                          // :57-61
10. if focusWindowOnResize || useSystemWM { await window.focus() }                                        // :63-65
11. if moveCursorWithWindow && previewVisibility { warp_cursor(targetFrame.center) }                      // :68-70
12. finalFrame:
      if !willChangeScreens && useSystemWM && await resizeWithSystemWindowManager(window, ctx.action) {
          finalFrame = window.frame                                    // :75-78（macOS 专有，Windows 不移植）
      } else {
          if (ctx.props?.isFullscreen ?? true) { window.fullscreen = false }   // :80-83 ★ nil 时也退出全屏
          shouldAnimate = shouldAnimateResize(window, ctx.props)               // :85-88
          do    { finalFrame = try await resizeWindow(window, targetFrame, ctx.paddedBounds,
                                                     willChangeScreens, shouldAnimate, ctx.props) }
          catch { log; finalFrame = window.frame }                              // :99-102
      }
13. postResizeProperties = ctx.props.map { ResolvedProperties(updating: finalFrame, from: $0) }             // :105-107
14. if direction == .undo { await records.removeLastAction(for: window) }                                   // :110-111
    else if storeAsFrame  { await records.record(window, resolvedProperties: postResizeProperties, ctx.action) }  // :112-118
15. if let p = postResizeProperties { ctx.resolvedWindowProperties = p }                                    // :121-123
    ctx.lastAppliedFrame = finalFrame                                                                       // :124
    ctx.resolvedRecord  = await WindowRecords.ResolvedRecord(for: window)                                   // :125
16. if let screen = ctx.screen { await StashManager.shared.onWindowResized(action: ctx.action, window, screen) }  // :127-133
```

要点：
- **记录时机由 `shouldStoreAsFinalFrame` 决定**：`false` → 在 resize **之前**记录动作（因为该动作能"重放"，比如 leftHalf/center/initialFrame）；`true` → 在 resize **之后**用**真实最终帧**记录一条自动生成的 custom 动作（§7.4）。见 `:47-48` 的注释。
- `willChangeScreens` 用 `ScreenUtility.screenContaining(window)` 与已存 `ctx.screen` 比较（对象比较，Windows 上应比较显示器句柄）。
- 第 12 步的 `?? true`：**属性缺失时按"全屏"处理并主动退出全屏**。
- 第 15 步的 `resolvedRecord` 用**重新读取**（因为第 14 步刚改了记录）。
- 第 16 步：无论动作是什么都会通知 `StashManager`，由它决定 stash/unstash/忽略。

### 6.12 `resizeWithSystemWindowManager`（`:139-162`，不移植）

macOS 15 的 "Move & Resize" 菜单项；若 `action.direction == .undo` 则先取 `records.getLastAction` 替换 action；需要 `direction.systemEquivalent`、应用是前台、AX 菜单项 enabled。Windows 上直接返回 false，走普通路径。

---

## 7. `WindowRecords`

源：`Loop\Window Management\Window Manipulation\WindowRecords.swift`（actor，单例 `shared`）。

### 7.1 结构（`:15-38`）

```rust
struct Record {                  // 每个 cgWindowID 一条
    initial_frame: Rect,         // 开始记录时的窗口帧
    actions: Vec<WindowAction>,  // ★ 倒序：actions[0] = 最新（"current"）
    // new(initialFrame) 时 actions = [WindowAction(.initialFrame)]      :21-24
}
struct ResolvedRecord {          // 同步快照
    initial_frame: Option<Rect>,
    last_action: Option<WindowAction>,      // actions[1]
    current_action: Option<WindowAction>,   // actions[0]
}
storage: HashMap<WindowID, Record>   // recordsByWindowID
```

### 7.2 `recordFirstIfNeeded(window, resolvedProperties)`（`:56-60`）

```
if recordsByWindowID[window.cgWindowID] != nil { return }
recordsByWindowID[id] = Record{ initialFrame: resolvedProperties?.frame ?? window.frame }
actions = [ WindowAction(.initialFrame) ]
```
即：**首次记录时 `actions[0]` 是 `.initialFrame` 动作**，它其实就是"初始帧"的可重放形式（因为 `initialFrame` 分支返回 `record.initialFrame`）。

### 7.3 `shouldStoreAsFinalFrame(action)`（`:65-70`，`nonisolated`）

```
return action.direction.willChangeScreen || action.willManipulateExistingWindowFrame
```
其中 `willManipulateExistingWindowFrame = willAdjustSize(at:larger/smaller/scaleUp/scaleDown) || willShrink || willGrow || willMove`（`WindowAction.swift:191-200`）。

→ **存"最终帧"的动作集合**：`nextScreen/previousScreen/left|right|top|bottomScreen`、`larger/smaller/scaleUp/scaleDown`、`shrink*`、`grow*`、`move*`。
→ **存"动作"本身**：`maximize`、各 half/third/fourth、`center`、`macOSCenter`、`initialFrame`、`custom`、`stash`、`maximizeHeight/Width`、`fillAvailableSpace` 等。

### 7.4 `record(window, resolvedProperties, action)`（`:77-119`）

```
1. recordFirstIfNeeded(window, resolvedProperties)                     // :79 保证有记录
2. if action.direction == .undo { return }                            // :82-84 ★ 永不记录 undo
3. if shouldStoreAsFinalFrame(action), let screen = ScreenUtility.screenContaining(window) {
       // ---- 生成「自动生成的 custom 动作」----
       name       = "autogenerated_record_" + action.getName()                     // :87
       windowFrame = resolvedProperties?.frame ?? window.frame                     // :88
       adjustedBounds = PaddingConfiguration.getConfiguredPadding(for: screen)
                            .applyToBounds(screen.cgSafeScreenFrame, screen)       // :89-91
       proportional = Rect{
           x:      (windowFrame.minX - adjustedBounds.minX) / adjustedBounds.width,
           y:      (windowFrame.minY - adjustedBounds.minY) / adjustedBounds.height,
           width:  windowFrame.width  / adjustedBounds.width,
           height: windowFrame.height / adjustedBounds.height,
       }                                                                           // :93-98
       newAction = WindowAction(.custom, name: name, unit: .percentage, anchor: nil,
                                width:  proportional.width  * 100,
                                height: proportional.height * 100,
                                xPoint: proportional.x      * 100,
                                yPoint: proportional.y      * 100,
                                positionMode: .coordinates, sizeMode: .custom)     // :100-111
       actions.insert(newAction, at: 0)                                            // :113
   } else {
       actions.insert(action, at: 0)                                               // :115
   }
```
- 自动动作**永远是** `unit = .percentage` + `positionMode = .coordinates` + `sizeMode = .custom`（哪怕原动作是 pixels）。
- 换算基准是**该窗口当前所在屏幕**的 `getConfiguredPadding(for: screen).applyToBounds(screen.cgSafeScreenFrame)`，与 `WindowFrameResolver` 递归解析时用的 `derivedContext.bounds`（= 父上下文 `paddedBounds`，即同一屏幕同一 padding）一致——**前提是 padding 配置在记录与 undo 之间没有变化**（否则会偏移）。
- `getName()` 的取值（`WindowAction.swift:165-173`）：有自定义 name 且 `hasCustomizableName`（custom/stash/cycle）→ name；cycle → 子动作名拼接；否则 `direction.name`（本地化字符串）。Rust 侧需要一个稳定的 `direction` → 名称映射。
- 注意 `adjustedBounds` 可能是零宽（屏幕信息异常）→ 会得到 inf/NaN 的比例值 → 后续 `getFrame` 的 `isFinite` 兜底。

### 7.5 查询与删除

```
removeLastAction(window)  : 若 records[win] 存在 && actions.count > 1 { actions.removeFirst() }  // :122-133
                            // 永不删除初始动作（count == 1 时跳过）
getLastAction(window)     : actions.count >= 2 ? Some(actions[1]) : nil      // :139-147
getCurrentAction(window)  : actions.count >= 1 ? Some(actions[0]) : nil      // :153-161
getInitialFrame(window)   : records[win]?.initialFrame                      // :163-165
eraseRecords(window)      : records[win] = nil                              // :42-50
```

### 7.6 undo 执行时栈如何变化

以 `performResize` 的 undo 分支（`WindowEngine.swift:110-111`）为准：

| 步骤 | `actions` |
|---|---|
| 窗口首次被操作（`.leftHalf`） | `[.leftHalf, .initialFrame]` |
| 施加 `.larger`（storeAsFrame=true，resize 后记录） | `[auto(custom, "autogenerated_record_larger"), .leftHalf, .initialFrame]` |
| 施加 `.undo` | 先 `getFrame` 读 `lastAction = actions[1] = .leftHalf` → 解析出左半帧并应用；resize 后 `removeLastAction` 移除 `actions[0]`（那条 auto 记录） |
| 结果 | `[.leftHalf, .initialFrame]` |
| 再施加 `.undo` | `lastAction = .initialFrame` → 回到初始帧；`removeLastAction` → `[.initialFrame]` |
| 再施加 `.undo` | `actions.count == 1` → `getLastAction == nil` → 帧 = 当前帧（不动）；`removeLastAction` 被跳过 |

即：**undo 消耗掉栈顶那条记录，而它重放的是"下一条"记录**。

---

## 8. `WindowActionEngine`

源：`Loop\Window Management\Window Manipulation\WindowActionEngine.swift`。

### 8.1 `Result`（`:36-49`）

```rust
struct Result { success: bool, new_target_window: Option<Window> }
const NO_OP  = Result{ true, None };  const FAILED = Result{ false, None };  const RESIZED = Result{ true, None };
fn focused(w) = Result{ success: w.is_some(), new_target_window: w }
```

### 8.2 `apply(context)` 的取消机制（`:79-106`）

```
if direction.switchesDesktop || ctx.window == nil {
    return await performApply(ctx)                 // ★ 不参与任务注册（桌面切换按显示器算，不需要窗口）
}
await actionTasks[windowID]?.cancel()              // ① 取消同一窗口上尚未完成的上一个任务
task = Task {
    result = try await performApply(ctx)
    try Task.checkCancellation()                   // ② 跑完再检查一次
    return result
}
actionTasks[windowID] = task
result = try await task.value                      // ③ 被取消时抛 CancellationError
actionTasks.removeValue(forKey: windowID)
return result
```
语义总结：
- **同一窗口（同 `cgWindowID`）的新动作会取消旧动作**；`apply` 会向上抛 `CancellationError`（`:77` 文档注释）。
- 取消是"协作式"的：`performApply` 内部只在 `resizeWindow` 的若干 `Task.checkCancellation()`（`WindowEngine.swift:198,203,215`）与 `setFrameAnimated`（`Window.swift:662`）处响应，所以旧任务可能在**几次 AX 写入之后**才终止。
- 桌面切换/无窗口的动作**不进任务表**：并发调用不会互相取消。
- **Windows 移植提示**：如果用同步模型实现（推荐：UI 线程串行、动作执行期间阻塞或入队），可以完全忽略这套取消语义；但若采用异步/多线程，需按上表实现"每窗口一个在飞任务 + 取代式取消"。注意"取消发生在旧任务已写入部分帧之后"会导致中间态帧，同步模型反而更可预测。

### 8.3 `performApply(context)` 分派顺序（`:108-148`）

```
1. direction.isNoOp || direction == .cycle            → Result.noOp        // :114-116
2. direction.willFocusWindow                          → handleFocusAction  // :119-121
3. direction.switchesDesktop && let dest = direction.spaceDestination
       → await SpaceSwitcher.switchDesktop(dest)，失败 .failed
       → 成功：lastDesktopSwitch = action（全局锁保护），返回 .noOp            // :123-128
4. let window = ctx.window, let dest = direction.spaceDestination
       → throwWindow(window, dest) ? .noOp : .failed                        // :131-133（Windows 不移植）
5. direction == .stash && let screen = ctx.screen
       && await StashManager.toggleStashedWindow(action, screen) → .noOp    // :135-139
       （返回 false 说明该屏没找到匹配的已收纳窗口 → 落到第 7 步走正常 resize）
6. if let r = await handleQuickAction(action, ctx.window) { return r }      // :142-144
7. await WindowEngine.performResize(ctx); return .resized                   // :146-147
```
顺序要点：**`.stash` 先尝试"收起/展开已有收纳窗口"**；若没有匹配窗口，才走 `performResize`（把它当作"把当前窗口收纳到边上"的自定义动作）。
`lastDesktopSwitch`（`:29-33`）用于 cycle 中桌面切换动作的续接（见 §3.12）。

### 8.4 quick action（`:180-209`）

```
handleQuickAction(action, window):
    if window == nil {
        if direction ∈ {.hide,.close,.minimize,.fullscreen,.minimizeOthers} {
            log("Cannot apply quick action without a target window"); return .failed   // :181-185
        }
        return nil                                                                     // 非 quick action
    }
    .hide          → window.toggleHidden();   return .noOp                             // :191-193
    .close         → await window.close() ? .noOp : .failed                            // :194-195
    .minimize      → window.toggleMinimized(); return .noOp                            // :196-198
    .fullscreen    → window.toggleFullscreen(); return .noOp                           // :199-201
    .minimizeOthers→ minimizeOtherWindows(except: window, keeping: await StashManager.stashedWindowIDs); return .noOp  // :202-205
    default        → nil
```
- **无窗口时的失败条件**：窗口为 `nil` 且动作属于上述 5 个 quick action → `.failed`；其它动作 → `nil`（继续向下走）。
- `toggle*` 语义：`toggleHidden` 用 `NSRunningApplication.hide()/unhide()`；`toggleMinimized = !minimized`；`toggleFullscreen = !fullscreen`；`close()` 按关闭按钮（`:338-446`）。

`minimizeOtherWindows(except, keeping)`（`:214-228`）：
```
for w in WindowUtility.windowList()
   where w.cgWindowID != except.cgWindowID
      && !keptWindowIDs.contains(w.cgWindowID)     // 已收纳的窗口保留（停在屏幕边缘待召回）
      && !w.minimized
      && !w.isWindowHidden:
    w.minimized = true
```

### 8.5 `resolveFocusTarget`（`:152-174`）

```
if direction == .focusNextInStack  { WindowUtility.nextStackedWindow(from: currentWindow) }
else if let d = direction.focusDirection { WindowUtility.directionalWindow(from: currentWindow, direction: d) }
else { nil }
```
`focusDirection` 映射（`WindowDirection.swift:229-237`）：`focusLeft→.left`、`focusRight→.right`、`focusUp→.top`、`focusDown→.bottom`。
`handleFocusAction`：解析到目标就在后台 task 里 `focus()`，返回 `.focused(target)`（target 为 nil 时 `success = false`）。

### 8.6 `throwWindow`（`:233-254`）

把窗口挪到 Mission Control 的其他桌面（macOS 14+，SkyLight + Dock）。**Windows 不移植**；若配置里出现 `moveToSpaceN/nextSpace/previousSpace`，在 Windows 上直接返回 `.failed` 即可（可选：映射到 Windows 的虚拟桌面 API，但不在本期范围）。

---

## 9. `CycleActionCoordinator` + `CycleProgressStore`

源：`Loop\Window Management\Window Action\CycleActionCoordinator.swift`、`CycleProgressStore.swift`。

### 9.1 `CycleProgressStore`（`:12-163`）

```rust
enum Direction { Forward, Backward }

struct Key: Hashable { target_window_id: WindowID, parent_cycle_action_id: UUID }
struct Cursor { child_action_id: UUID, last_known_index: i32 }
struct Selection { action: WindowAction, index: i32, key: Key }     // key 为 fileprivate

enum Origin {
    SessionProgress { fallback: Option<WindowAction> },  // 本会话上次选择（能区分重复子项），无则用 fallback
    Action(Option<WindowAction>),                        // 指定动作；若为 None 或不在 cycle 中 → 从第一个子项之前开始
}
vars: cursors: HashMap<Key, Cursor>
```

**`proposeSelection(for:in:from:moving:)`**（`:53-86`，`mutating`，**不更新进度**）：
```
1. key = Key{ target_window_id, cycleAction.id }
2. if cycleAction.direction != .cycle || children = cycleAction.cycleActions == nil || children.isEmpty {
       cursors.remove(key)                    // :68 ★ 清掉该 key 的游标
       return nil
   }
3. originIndex =
     Origin::SessionProgress{ fallback } → sessionIndex(key, children, matching: fallback)
                                           ?? index(of: fallback, in: children)     // :73-74
     Origin::Action(a)                  → index(of: a, in: children)                  // :75-76
4. index =
     if let oi = originIndex, let dir = direction { nextIndex(after: oi, count: children.count, dir) }
     else { originIndex.unwrap_or(0) }                                               // :79-83
5. return Selection{ action: children[index], index, key }
```
- **`sessionIndex(key, children, matching: action)`**（`:132-140`）：`cursors[key]` 必须存在，且 `action == nil || cursor.child_action_id == action.id`，否则 `nil`；命中则返回 `validatedIndex(cursor, children)`。
- **`index(of: action, in: children)`**（`:142-145`）：`action == nil` → `nil`；否则 `children.firstIndex(where: { $0.id == action.id })`（按 id，不是值相等）。
- **`validatedIndex(cursor, children)`**（`:147-154`）：若 `last_known_index` 在范围内且 `children[last_known_index].id == cursor.child_action_id` → 返回 `last_known_index`；否则 `children.firstIndex(where: { $0.id == cursor.child_action_id })`（子项被重排后跟随 id）。
- **`nextIndex(after:count:direction:)`**（`:156-163`）：forward `(i+1) % count`；backward `i == 0 ? count-1 : i-1`。**单子项 cycle 恒定返回 0**。
- `direction == nil` 时返回"当前 origin 所指的子项"（selectCurrent 的语义）。

**`commit(_:for:in:)`**（`:89-129`，`mutating`）：
```
1. key = Key{ target_window_id, cycleAction.id }
2. if key != selection.key { return nil }                       // :99-101 ★ 不匹配则既不提交也不清理
3. if cycleAction.direction != .cycle || children 空 { cursors.remove(key); return nil }   // :103-109
4. acceptedIndex =
      if children.indices.contains(selection.index) && children[selection.index].id == selection.action.id
      { selection.index }                                        // :111-113 位置与 id 都对上
      else { children.firstIndex(where: { $0.id == selection.action.id }) }   // :115 id 兜底（子项被重排）
5. if acceptedIndex == nil { cursors.remove(key); return nil }    // :118-121 子项被删
6. cursors[key] = Cursor{ child_action_id: children[acceptedIndex].id, last_known_index: acceptedIndex }
7. return children[acceptedIndex]                                 // :128
```

### 9.2 `CycleActionCoordinator`（`:10-163`）

```rust
enum SelectionMode {
    Advance(Direction),
    SelectCurrent,   // 从 cycle 外部选中：显示"若前进会选到什么"（即 forward）
    ResumeCurrent,   // 类似 SelectCurrent，但从外部回到 cycle 时恢复本会话进度（手势用）
}
struct Proposal { action: WindowAction, selection: CycleProgressStore.Selection }
typealias KeyLookup = Fn(WindowAction) -> Set<KeyCode>   // 动作本身不带 keybind，需外部反查
fields: progress_store: CycleProgressStore, keybind_sequence_origin_action: Option<WindowAction>, keys: KeyLookup
```

**`proposeAction(for:in:currentAction:currentParentAction:recordedAction:restartAtBeginningWhenInterrupted:mode:)`**（`:36-91`）：
```
1. belongs = belongs(currentAction, from: currentParentAction, to: cycleAction)
2. isInsideCycle = belongs
       || isRepeatingLongerKeybind(currentAction, currentParentAction, keybindSequenceOriginAction, cycleAction, keys)
3. restartAtBeginning = shouldRestartAtBeginning(whenEnabled: restartAtBeginningWhenInterrupted, ...)
4. origin =
     if isInsideCycle { Origin::SessionProgress{ fallback: belongs ? Some(currentAction) : nil } }   // :64-65
     else if mode == .ResumeCurrent { Origin::SessionProgress{ fallback: nil } }                      // :66-67
     else { Origin::Action(if restartAtBeginning { nil } else { recordedAction }) }                   // :68-69
5. direction =
     mode.Avance(d)            → Some(d)
     mode.SelectCurrent        → if isInsideCycle { nil } else { Some(Forward) }                      // :75
     mode.ResumeCurrent        → nil                                                                  // :76
6. selection = progress_store.proposeSelection(for: windowID, in: cycleAction, from: origin, moving: direction)
7. selection == nil → return nil；否则 return Proposal{ action: selection.action, selection }
```

`belongs(action, from parentAction, to cycleAction)`（`:146-149`）— 原文注释："链接到同一 stash 的 cycle 会共享 id，所以一个动作只属于它被运行的那个 cycle"：
```
parentAction?.id == cycleAction.id && cycleAction.cycleActions?.contains { $0.id == action.id } == true
```

`isRepeatingLongerKeybind(...)`（`:151-163`）— "按住较短 keybind 的同时重复 cycle 的长 keybind 会先短暂选中较短的那个动作"：
```
currentKeys = keys(currentParentAction ?? currentAction)
return keybindSequenceOriginAction?.id == cycleAction.id
    && !currentKeys.isEmpty
    && currentKeys.isStrictSubset(of: keys(cycleAction))
```

`shouldRestartAtBeginning(whenEnabled:currentAction:currentParentAction:keybindSequenceOriginAction:in:keys:)`（`:122-144`，**static，可单测**）：
```
isRepeatingLonger = isRepeatingLongerKeybind(...)
return isEnabled && ( !isRepeatingLonger
                      && ( currentAction.direction == .noSelection
                           || !belongs(currentAction, from: currentParentAction, to: cycleAction) ) )
```

`commit(proposal, for:in:)`（`:93-103`）：直接转发 `progress_store.commit`，返回值未在内部使用（返回类型 `WindowAction?`）。

**`recordActionTransition(from currentAction, currentParentAction, to newAction, newParentAction)`**（`:105-120`，`mutating`）：
```
currentBinding = currentParentAction ?? currentAction
nextBinding    = newParentAction ?? newAction
currentKeys    = keys(currentBinding)
continues      = !currentKeys.isEmpty && currentKeys.isStrictSubset(of: keys(nextBinding))
if !continues {
    keybindSequenceOriginAction = currentBinding      // ★ 记下"这段按键序列的起点动作"
}
// continues == true 时保持原值不变
```
语义：当用户正在"同一绑定的嵌套按键序列"里（例如先按 `ctrl+opt+←` 的子绑定，再按 `ctrl+opt+←+→` 的 cycle），`keybindSequenceOriginAction` 保持为这段序列的起点；否则把它更新为刚被触发的那个绑定动作。

### 9.3 关键测试向量（见 §12 表，来源 `CycleProgressStoreTests.swift`、`CycleActionCoordinatorTests.swift`）

### 9.4 `CycleProgressStore` 源码测试用例逐条核算结果

`restartBeginsAtTheFirstChildEvenWithStoredProgress`、`storedProgressAdvancesAndWrapsForward/Backward`、`parentCyclesKeepIndependentCursors`、`reorderedChildrenFollowTheSelectedChildID`、`removedSelectedChildReseedsFromTheUpdatedCycle`、`targetWindowsKeepIndependentCursors`、`singleChildCycleRemainsOnItsOnlyChild`、`selectingDuplicateChildPreservesSelectedOccurrence` 共 9 条均已按 §9.1 的步骤手工核算，结果与断言一致（见 §12 的 V33-V41）；`CycleActionCoordinatorTests` 两条同理（V42、V43）。

### 9.5 `SelectionMode` 在调用方如何选择

- 键盘按住 cycle keybind 重复触发 → `.advance(.forward)`（反向绑定用 `.advance(.backward)`）。
- 径向菜单/动作面板"选中当前 cycle" → `.selectCurrent`。
- 手势回到已访问过的动作 → `.resumeCurrent`（同文件 `:14-16` 注释：从外部回到已访问动作时不应推进循环）。

### 9.6 Windows 移植时 `keyLookup` 如何提供

`KeyLookup = (WindowAction) -> Set<KeyCode>` 的实现来自 `WindowActionCache.shared.keys(for:)`（`ResizeContext.swift:60` 默认参数），即"由绑定表反查该动作对应 keybind 的按键集合"。Windows 侧：
1. 在绑定存储里维护 `action_id -> HashSet<KeyCode>`（与 macOS 一致的语义：一个动作可能被多个绑定引用，需要合并？源码只取一个绑定的键集，具体见 `WindowActionCache`，本期假定"每个动作至多一段按键序列"）；
2. 未绑定（如径向菜单里临时选的动作、gesture 动作）→ 返回空集，此时 `isRepeatingLongerKeybind` 恒为 false、`continues` 恒为 false（行为与源码一致：空集永远不是"严格子集"判定的正向条件）；
3. `isStrictSubset` 语义：`a ⊂ b` 且 `a != b`。
4. `keybindSequenceOriginAction` 的比较是**按动作 id**（`?.id == cycleAction.id`），Rust 的 `WindowAction` 必须带稳定 UUID。

---

## 10. 目标窗口选择与方向导航

### 10.1 `WindowUtility.Rejection`（`WindowUtility.swift:15-36`）

```rust
enum Rejection { AppExcluded, FullscreenWindow }
fn rejection(window: Option<Window>) -> Option<Rejection> {
    let w = window?;                                  // None → None（只有"不需要窗口的动作"可继续）
    if w.is_app_excluded { return Some(AppExcluded) } // Defaults.excludedApps 包含应用 bundle 路径
    if Defaults.ignore_fullscreen && w.fullscreen { return Some(FullscreenWindow) }
    None
}
```
- 无窗口时**不拒绝**（返回 `None`），交由 action 自己的 `needsWindow` 决定（`WindowDirection.swift:135`）。
- `isAppExcluded`：`excludedApps` 里包含 `nsRunningApplication.bundleURL`（`Window.swift:311-317`）。Windows：按可执行文件完整路径匹配。

### 10.2 `userDefinedTargetWindow()`（`:40-65`）

```
result = nil
if Defaults.resizeWindowUnderCursor {
    if let mouse = CGEvent.mouseLocation, let w = windowAtPosition(mouse) { result = w }
}
if result == nil { result = try? frontmostWindow() }
return result
```
即：**"窗口在光标下"优先，失败则回退前台应用窗口**。

### 10.3 `frontmostWindow()`（`:69-87`）

```
app = NSWorkspace.frontmostApplication ?? nil
if app == nil → nil
if app.pid <= 0 { 用 AX 的 focusedApplication → Window(pid:) }   // 处理 pid == -1 的偶发情况
return Window(pid: app.pid)                                       // 取该应用 focusedWindow
```
无 focusedWindow → `WindowError.cannotGetWindow`。

### 10.4 `windowAtPosition(position)`（`:92-129`）— 三级回退

```
1. SkyLight.windowIDAtPosition(pos) → Window.fromWindowID(id)
     若抛 .blockedBundleID → **立即返回 nil**（不再往下找）
2. AX: systemWide.elementAtPosition(pos)?.get(.window) → Window(element:)
     若抛 .blockedBundleID → 立即返回 nil；其它错 → 继续
3. windowList().first { $0.frame.contains(pos) }（半开区间）
4. return nil
```

### 10.5 `windowList()`（`:132-148`）— 过滤条件概要

```
CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
逐个 Window.fromWindowInfo()，抛错即丢弃。过滤规则（Window.swift:137-212 + 69-107）：
  1. alpha > 0.01（否则 filteredOutFromWindowInfo）           :140
  2. windowLevel ∈ [kCGNormalWindowLevel, kCGMainMenuWindowLevel)（否则 invalidWindowLevel）  :94-97,147-150
  3. 应用 AX windows 列表非空；只有 1 个窗口时直接用它（并校验 cgWindowID 一致）  :153-172
     多个时按 CGWindowBounds 与 AX position/size **完全相等** 过滤候选，再按 windowID 匹配  :175-204
  4. role != .sheet                                          :90-92
  5. SkyLight window tags 合法                                :99-101
  6. bundleID ∉ {com.apple.PIPAgent, com.apple.notificationcenterui}   :45-48,103-106
返回顺序 = CGWindowList 顺序 = **z 序（前 → 后）**（StashManager 依赖这一点，StashManager.swift:567-568）
```
Windows 侧等价实现：`EnumWindows` 的 z 序 + `IsWindowVisible` + 非 `WS_EX_TOOLWINDOW`（可选）+ `DwmGetWindowAttribute` 取扩展边界（§13）+ 过滤掉自身进程的窗口（对应 `isOwnWindow`）。

### 10.6 方向导航：`directionalWindow(from:direction:)`（`WindowUtility+FocusNavigation.swift:24-87`）

```
navigationUtility = DirectionalNavigationUtility<Window>(
    minDirectionalSpan: .percentage(10),     // :14
    minStackedArea:     .percentage(50),     // :15
    frameProvider: \.frame)

directionalWindow(from currentWindow, direction):
  available = windowList().filter { !minimized && !isWindowHidden && !isAppExcluded }     // :30-35
  if available.isEmpty → nil
  if let current = currentWindow {
      others = available.filter { $0.cgWindowID != current.cgWindowID }
      if others.isEmpty → nil
      return navigationUtility.directionalItem(from: current, others: others,
                                               direction: direction, canWrap: true)       // :53-58
  } else {
      screen = NSScreen.screenWithMouse ?? NSScreen.main ?? → nil
      center = screen.cgSafeScreenFrame.center                                            // :71
      return available
          .filter { isInDirection($0.frame, from: center, direction) }                    // :76
          .min { center.distance($0.frame.center) < center.distance($1.frame.center) }    // :77
  }
```
`isInDirection(frame, from point, direction)`（`:147-164`，CG 坐标）：
`left: center.x < point.x`；`right: center.x > point.x`；`top: center.y > point.y`；`bottom: center.y < point.y`。
> **注意**：这里的 `.top` 判定是 `center.y > point.y`，与 `DirectionalNavigationUtility.directDirectionalItem` 的 `.top` 判定（`otherCenter.y < currentCenter.y`，`DirectionalNavigationUtility.swift:221`）**相反**。前者是"从屏幕中心出发，找位于其下方（y 更大）的窗口"——语义上等价于"往上/$top"方向但坐标系是 y 向下……两条路径不一致。**悬疑点 B-5**：移植时请实测并在两处统一（推荐统一到 §10.7 的 `DirectionalNavigationUtility` 语义，即 `top: other.y < current.y`）。

### 10.7 `DirectionalNavigationUtility.directionalItem`（`DirectionalNavigationUtility.swift:69-100`）

```
1. currentFrame = frameProvider(current)
2. itemsInSpan = filterItemsBySharedSpan(others, axis: direction.axis, currentFrame)
3. if let n = directDirectionalItem(itemsInSpan, direction, currentFrame) { return n }
4. if !canWrap { return None }
5. return furthestItemInDirection(itemsInSpan.isEmpty ? others : itemsInSpan, direction.flipped)
```
`axis`：`left/right → horizontal`，`top/bottom → vertical`（`:25-30`）；`flipped`：top↔bottom、left↔right（`:16-23`）。

**`filterItemsBySharedSpan`**（`:130-167`，`minDirectionalSpan = 10%`）：
```
for other:
    sharedAxisPointSpan =
        axis == horizontal ? min(cur.maxY, oth.maxY) - max(cur.minY, oth.minY)   // 沿 y 轴的重叠长度
                           : min(cur.maxX, oth.maxX) - max(cur.minX, oth.minX)   // 沿 x 轴的重叠长度
    fullSpanOverlaps = axis == horizontal ? (sharedAxisPointSpan == oth.height) : (sharedAxisPointSpan == oth.width)
    if fullSpanOverlaps { keep }                                   // ★ 严格 ==，候选被当前帧完整包含在正交轴上
    consideredLength = axis == horizontal ? cur.height : cur.width
    // .percentage(10):
    sharedSpanPercent = consideredLength > 0 ? max(0, sharedAxisPointSpan / consideredLength) : 0
    keep iff (sharedSpanPercent * 100) > 10                        // ★ 严格 >，且分母是「当前帧」的对应边长
```
注意：`sharedAxisPointSpan` 可以为负（完全不重叠），此时 `fullSpanOverlaps` 为 false 且 percent 被 clamp 到 0 → 被过滤掉。

**`directDirectionalItem`**（`:206-237`）：在 `itemsInSpan` 中
```
filter: otherCenter 严格在方向侧
        left:  oth.center.x < cur.center.x
        right: oth.center.x > cur.center.x
        top:   oth.center.y < cur.center.y
        bottom:oth.center.y > cur.center.y
min by: currentCenter.distance(to: otherCenter)
```
距离是欧氏距离（`CGGeometry+Extensions.swift:24-27`），**不是**该轴上的距离。平局时 `min` 返回先出现者（= z 序更靠前的窗口）。

**`furthestItemInDirection`**（`:244-258`）：`left → min(minX)`、`right → max(maxX)`、`top → min(minY)`、`bottom → max(maxY)`。回绕时传入 `direction.flipped`，于是"向左找不到邻居 → 取最右的窗口"。

**`cycleInStack`**（`:108-122`）：
```
if others.isEmpty { return nil }
overlapping = filterItemsBySharedArea(others, currentFrame)
return overlapping.last                       // ★ 取最后一个（z 序最靠后的）
```
**`filterItemsBySharedArea`**（`:174-198`，`minStackedArea = 50%`）：
```
curArea = cur.size.area
otherArea = oth.size.area
sharedArea = oth.intersection(cur).size.area       // 不相交 → null → area 0
// .percentage(50):
overlaps1 = 100 * (sharedArea / curArea)   > 50
overlaps2 = 100 * (sharedArea / otherArea) > 50
keep iff overlaps1 || overlaps2                     // ★ 任一方向超过 50% 即算「堆叠」
```
（`curArea`/`otherArea` 为 0 时会得到 NaN/inf，比较结果为 false。）

### 10.8 `nextStackedWindow(from:)`（`WindowUtility+FocusNavigation.swift:93-139`）

```
available = windowList().filter { !minimized && !isWindowHidden && !isAppExcluded }
if available.isEmpty → nil
if currentWindow == nil { return available.last }            // ★ 无当前窗口 → 取 z 序最靠后的窗口
others = available.filter { $0.cgWindowID != current.cgWindowID }
if others.isEmpty → nil
return navigationUtility.cycleInStack(from: current, others: others)   // = filterBySharedArea(>=50%) 后取 .last
```
行为特征：`others` 保持 z 序（前 → 后），`filterBySharedArea` 保序，取 `.last` → 等价于"在所有与当前窗口重叠面积 ≥50% 的窗口里，选 z 序最靠后的那个"。这是 Rectangle 的 "cycle through stacked windows" 语义：每次都跳到栈底，因此连续触发的顺序是 当前 → 栈底 → 次栈底 → …（因为"当前"变成栈底后，它自己从 `others` 移除，`.last` 变成下一个）。

---

## 11. `StashManager` 状态机

源：`Loop\Stashing\StashManager.swift`（另有 `StashedWindowStore.swift`、`StashedWindowInfo.swift`）。

### 11.1 存储的内容

**`StashedWindowInfo`**（`StashedWindowInfo.swift:13-19`）：
```rust
struct StashedWindowInfo {
    window: Window,
    screen: Screen,
    action: WindowAction,       // 触发收纳的动作（决定 stashEdge / stashAnchor / stashID）
    restore_frame: Rect,        // 恢复时的帧
    revealed_frame: Rect,       // 展开（贴边露出）时的帧
    stashed_frame: Rect,        // 收起（隐藏）时的帧
}
```
- **`restore_frame`**（`:24`）= `WindowRecords.getInitialFrame(window) ?? window.frame` —— "初始帧"（即窗口被 Loop 操作前的帧）；没有记录时用当前帧。
- **`revealed_frame`**（`:25`）= `WindowFrameResolver.getRevealedFrame(for:action:window:screen:)` = `ResizeContext(window:window, screen:screen, action:action).getTargetFrame().padded`（**带内 padding**）。
- **`stashed_frame`**（`:26`）= `WindowFrameResolver.getStashedFrame(for:action:window:screen:peekSize: = Defaults.stashedWindowVisiblePadding)`（公式见 §4.15）。
- `updatingStashedFrame(peekSize:)`（`:38-49`）：**只重算 `stashedFrame`**（peek 大小变化时用）。
- `updatingFrames(screen:peekSize:)`（`:51-58`）= `create(...)` 用新屏幕全部重算。

**`StashedWindowsStore`**（`StashedWindowStore.swift:26-31`）：
```rust
stashed: HashMap<WindowID, StashedWindowInfo>
revealed: HashSet<WindowID>
failedToRestore: HashMap<WindowID, WindowAction>     // 跨空间暂时找不到的窗口
```
- `stashedWindow(for action, on screen, inSpace spaceID)`（`:52-58`）：`stashed.values.first` 满足 `action.stashID == $0.action.stashID && screen.isSameScreen($0.screen) && StashSpaceMatcher.matches(spaces(of: window), spaceID)`。**注意用的是 `stashID`**（`linkedStashID ?? id`，`WindowAction.swift:19`），因此绑定链接共享的 stash 动作可以互相找到同一个窗口。
- `setStashedWindow`（`:60-73`）：有变化时才落盘 `Defaults.stashManagerStashedWindows`（`persistedActions` 把 `action.id` 设成 `action.stashID`，`:172-174`）。
- `Prune` 判定（`:161-170`）：`isConfirmedMissing(id) = !hasSpaceMembership && windowExists == false`（SLS 查询空 **且** CGWindowList 也查不到才算"确认缺失"；注释说明 SLS 空结果也可能是查询失败）。

### 11.2 `unmanage(windowID)`（`:724-733`）

```
store.setStashedWindow(id, nil)      // 从 stashed 移除 + 持久化
store.markWindowAsHidden(id)         // 从 revealed 移除
lastRevealTime.removeValue(forKey: id)
transitionIDs.removeValue(forKey: id)
if store.stashed.isEmpty { stopListeningToRevealTriggers() }
```
`pruneClosedStashes()`（`:715-721`）：对每个 `stashed.keys` 满足 `isConfirmedMissing` → `unmanage` 并取消进行中的动画。

### 11.3 `onWindowResized(action, window, screen)`（`:174-230`）— `WindowEngine.performResize` 末尾调用

```
A) if let edge = action.stashEdge {                                   // :175-191  ★ 收纳动作
       if let target = getScreenForEdge(currentScreen: screen, edge: edge), screen != target {
           // 把多屏视为统一虚拟空间：left → 该行最左屏，right → 最右屏，bottom → 该列最下屏
           await onWindowResized(action, window, screen: target)      // 递归改到正确屏幕
       } else {
           info = await StashedWindowInfo.create(window, screen, action, peekSize: stashedWindowVisiblePadding)
           await stash(info)
       }
B) else if action.direction == .unstash {                             // :192-195
       // 帧已由调用方移到收纳位置，这里不需要再挪
       await unstash(window.cgWindowID, resetFrame: false, resetFrameAnimated: animate)
C) else if action.direction == .undo {                                // :196-200
       guard let a = await records.getCurrentAction(window), a.direction != .undo else { return }
       await onWindowResized(action: a, window, screen)               // ★ 递归处理"被 undo 出来的动作"
D) else if action.direction.willGrow || willShrink || willAdjustSize { // :201-221
       if let info = store.stashed[window.cgWindowID] {
           currentScreen = ScreenUtility.screenContaining(window) ?? screen
           updated = await info.updatingFrames(screen: currentScreen, peekSize: stashedWindowVisiblePadding)
           guard store.stashed[window.cgWindowID] == info else { return }   // 期间被取消收纳则放弃
           store.setStashedWindow(id, updated)
           // 帧被改到屏幕内但 id 不在 revealed 里（不会有 hide 动画）→ 手动补上
           if currentScreen.cgSafeScreenFrame.contains(window.frame) && !store.isWindowRevealed(id) {
               store.markWindowAsRevealed(id)
           }
       }
E) else if action.direction.willMove {                                // :222-225
       // 空实现（注释：stash 每次 show/dismiss 都会重算帧，所以移动是"临时"的）
F) else {                                                             // :226-229
       unmanage(windowID: window.cgWindowID)                           // 其它动作 → 不再收纳
   }
```
`getScreenForEdge(currentScreen, edge)`（`:735-747`，阈值 100）→ 委托 `NSScreen` 的 `leftmostScreenInSameRow / rightmostScreenInSameRow / bottommostScreenInSameColumn`（§1.10）。

### 11.4 `stash(_ windowToStash)`（`:234-242`）

```
await unstashOverlappingWindows(windowToStash)                     // 先处理重叠
store.setStashedWindow(id, windowToStash)
await hideWindow(windowToStash, allowUnrevealed: true, shouldThrottle: false)   // 立刻收到边上
startListeningToRevealTriggers()
```

### 11.5 `unstash` 两条路径（`:245-296`）

```
unstash(windowID, resetFrame, resetFrameAnimated):
    if let info = store.stashed[id] { await unstash(info, resetFrame, resetFrameAnimated) }
    else { unmanage(windowID) }

unstash(info, resetFrame, resetFrameAnimated):
    if resetFrame {
        if resetFrameAnimated { try? await info.window.setFrameAnimated(info.restoreFrame, bounds: .zero) }
        else                   { await info.window.setFrame(info.restoreFrame) }
    }
    unmanage(windowID: info.window.cgWindowID)
```
`restoreAllStashedWindows()`（`:271-278`）：`pruneClosedStashes()` → 对快照的 id 列表逐个 `unstashSynchronously(id, resetFrame: true)` → `window.setFrameSynchronously(info.restoreFrame)` → `unmanage`。用于应用退出（`shutdown()`，`:100-105`）。

### 11.6 展开 / 隐藏

**`revealWindow(info)`**（`:303-357`）：
```
1. guard isManaged(id)                      // 期间可能已被取消收纳
2. guard !store.isWindowRevealed(id)        // 已经展开则不重复
3. guard !shouldThrottle(windowID: id)      // 节流
4. // ★ 同一桌面只保留一个展开窗口（注释 :37 "Currently supports only one revealed window per desktop"）
   for revealedID in store.revealed where revealedID != id {
       guard let other = store.stashed[revealedID] else { break }
       guard StashSpaceMatcher.shareSpace(spaces(revealedID), spaces(id)) else { continue }
       Task { await hideWindow(other, shouldUnfocus: false) }      // 异步、不 unfocus（我们马上会 focus 自己）
   }
5. transitionID = beginTransition(id, revealed: true)   // ★ 先标记 revealed，再写帧
6. if shiftFocusWhenStashed { Task { await info.window.focus() } }
7. 写帧：animate ? setFrameAnimated(info.revealedFrame, bounds: .zero) : setFrame(info.revealedFrame)
   失败或 CancellationError → cancelTransition(id, transitionID, fallbackRevealed: false) 并 return
8. finishTransition(id, transitionID) → 若 transitionID 仍是当前的则提交
```
- "每个桌面一个展开窗口"的判定用 `StashSpaceMatcher.shareSpace`（同一 Space 才算同一桌面）；**不同显示器可以各有一个展开窗口**（`:514-515` 注释）。
- `beginTransition`（`:749-760`）写 `transitionIDs[id] = UUID()` 并 `markWindowAsRevealed(id)`（隐藏时 `markWindowAsHidden`）；`finishTransition`（`:762-770`）只有 ID 匹配才清；`cancelTransition`（`:772-782`）回滚 revealed 状态。

**`hideWindow(info, shouldUnfocus = true, allowUnrevealed = false, shouldThrottle = true)`**（`:360-401`）：
```
1. guard allowUnrevealed || store.isWindowRevealed(id) else { log; return }
2. guard !shouldThrottle || !shouldThrottle(windowID: id) else { log; return }
3. transitionID = beginTransition(id, revealed: false)     // ★ 先标记 hidden
4. if shouldUnfocus { unfocus(id) }
5. 写帧：animate ? setFrameAnimated(info.stashedFrame, bounds: .zero) : setFrame(info.stashedFrame)
   失败 → cancelTransition(id, transitionID, fallbackRevealed: true)
6. finishTransition
```

**`shouldThrottle(windowID)`**（`:404-411`）：
```
now = Date.now
if let last = lastRevealTime[id], now - last < 0.1 { return true }      // revealThrottleInterval = 0.1s
lastRevealTime[id] = now                                                 // ★ 返回 false 时也刷新时间戳
return false
```
→ reveal 与 hide 共用同一个 0.1s 节流窗口，**每次真正执行（或尝试执行）都会重置计时**。

**`unfocus(windowID)`**（`:417-439`）：
```
if !shiftFocusWhenStashed { return }
guard let info = store.stashed[windowID] else { return }
guard let screen = ScreenUtility.screenContaining(info.window) ?? NSScreen.main else { return }
focusWindow = WindowUtility.windowList().first { w in
    guard let ws = ScreenUtility.screenContaining(w) ?? NSScreen.main else { return false }
    guard screen.isSameScreen(ws) else { return false }
    return store.stashed[w.cgWindowID] == nil          // 不选任何已收纳窗口
        && w.cgWindowID != windowID
        && !w.isApplicationHidden
        && !w.isWindowHidden
        && !w.minimized
}
if let focusWindow { focus it }
```
选择规则：**同一块屏幕上 z 序最靠前的、非收纳、非自身、可见、未最小化的窗口**。

### 11.7 触发（reveal / hide）条件

`startListeningToRevealTriggers()`（`:445-477`）：若 `mouseMonitor != nil` 直接返回；否则监听 `.mouseMoved` 与 `.leftMouseDragged`（后者用于"拖拽到收纳窗口"），并启动"前台应用变化"监听（`didActivateApplicationNotification`）。

**鼠标移动去抖**（`:495-507`）：`handleMouseMoved` 取消上一个 `mouseMovedTask`，睡 `mouseMovedDebounceInterval = 0.05s` 后执行 `processMouseMovement()`。

**`processMouseMovement()`**（`:510-530`）：
```
mouse = NSEvent.mouseLocation.flipY(screens[0])        // 转到 CG 坐标
windows = getZSortedStashedWindows()                   // 见下
hasRevealedWindow = false
for w in windows {
    if store.isWindowRevealed(w.id) {
        if await shouldHide(w, for: mouse) { await hideWindow(w) } else { hasRevealedWindow = true }
    } else if !hasRevealedWindow && await isMouseOverStashed(w, location: mouse) {
        await revealWindow(w); hasRevealedWindow = true
    }
}
```
- `getZSortedStashedWindows()`（`:566-576`）：沿 `WindowUtility.windowList()` 的 z 序取 `store.stashed[id]`，并过滤"窗口不在当前 Space"的（`StashSpaceMatcher.matches`）。→ **鼠标位于多个重叠收纳窗口时，只展示 z 序最靠前的那个**。
- `isMouseOverStashed(w, loc) = w.stashedFrame.contains(loc)`（`:589-591`）。
- **`shouldHide(w, loc)`**（`:580-586`）：
```
tolerance = 15
expanded = w.revealedFrame.insetBy(dx: -15, dy: -15)      // ★ 向外扩 15pt 容差
return !expanded.contains(loc) && !w.stashedFrame.contains(loc)
```
  → 鼠标既不在"展开帧外扩 15pt"里，也不在"收起帧"里 → 隐藏。

**前台应用变化**（`:532-561`）：`appWindow = Window(pid: 新前台应用)`；对每个 z 序收纳窗口：
```
if revealed {
     if appWindow.id != w.id && !isMouseOverStashed(w) { hideWindow(w, shouldUnfocus: false) }
     else { hasRevealedWindow = true }
} else if !hasRevealedWindow && appWindow.id == w.id {
     revealWindow(w); hasRevealedWindow = true      // 通过 Spotlight / cmd-tab 等方式激活被收纳窗口
}
```

### 11.8 重叠处理（`:605-705`）

**`unstashOverlappingWindows(windowToStash)`**：
```
pruneClosedStashes()
newFrame = windowToStash.revealedFrame                       // ★ 用「展开帧」参与比较
for (id, existing) in store.stashed {
    guard id != new.id else { continue }
    guard StashSpaceMatcher.shareSpace(spaces(existing), spaces(new)) else { continue }
    guard new.action.stashEdge == existing.action.stashEdge else { continue }   // 不同边不冲突
    if existing.action.stashID == new.action.stashID && existing.screen.isSameScreen(new.screen) {
        await unstash(existing, resetFrame: true, resetFrameAnimated: animate)   // 同位置 → 直接顶掉
    } else {
        if !isThereEnoughNonOverlappingSpace(between: newFrame, and: existing.stashedFrame,
                                            edge: new.action.stashEdge, tolerance: 100) {
            await unstash(existing, resetFrame: true, resetFrameAnimated: animate) // 空间不足 → 顶掉旧的
        }
    }
}
```
**`isThereEnoughNonOverlappingSpace(between:and:edge:tolerance:)`**（`:650-665`）：
```
if edge.isHorizontal  { range1 = rect1.minY...maxY; range2 = rect2.minY...maxY }   // left/right 看 y 区间
else                  { range1 = rect1.minX...maxX; range2 = rect2.minX...maxX }   // bottom 看 x 区间
return areRangesNonOverlappingByAtLeast(tolerance, range1, range2)
```
**`areRangesNonOverlappingByAtLeast(tol, r1, r2)`**（`:675-705`）：
```
if r1.upper < r2.lower || r2.upper < r1.lower { return true }        // 完全不相交
len1 = r1.upper - r1.lower; len2 = r2.upper - r2.lower
(longer, shorter) = len1 >= len2 ? (r1, r2) : (r2, r1)
belowExtension = shorter.lower < longer.lower ? longer.lower - shorter.lower : 0
aboveExtension = shorter.upper > longer.upper ? shorter.upper - longer.upper : 0
return belowExtension >= tol || aboveExtension >= tol
```
- 语义：两个收纳窗口在**边方向上**（left/right → 垂直方向；bottom → 水平方向）必须"完全不相交"或"较短的那个至少比长的多伸出 100pt"，否则认为不够空间 → 把**旧窗口**弹出收纳。
- 常量：`minimumVisibleSizeToKeepWindowStacked = 100`（`:67`，即上面的 `tolerance`）。

### 11.9 其它对外接口

- `stashedWindowIDs: Set<WindowID>`（`:90-93`）：先 `pruneClosedStashes`，返回 `store.stashed.keys`（含"仅 peeking"与"已展开"的）。用于 `minimizeOthers`。
- `stashedWindow(for:on:)`（`:124-134`）：`action.direction == .stash` 才继续；prune；查 `store.stashedWindow(for:on:inSpace: currentSpaceID)`；要求窗口 `!isWindowHidden && !isApplicationHidden`。
- `toggleStashedWindow(for:on:)`（`:138-152`）：找到 → 已展开则 `hideWindow`，否则 `revealWindow`，返回 true；找不到 → false（上层据此走 `performResize`）。
- `onWindowManipulated(id)`（`:95-97`）= `unmanage(id)`。
- `onConfigurationChanged()`（`:107-121`）：prune → 对每个收纳窗口 `updatingStashedFrame(peekSize)` → 若仍存在则 `setStashedWindow` 并**无动画** `setFrame(stashedFrame)`。
- `getRevealedFrameForStashedWindow(id)`（`:154-157`）：prune 后返回 `store.stashed[id]?.revealedFrame`（`ResizeContext.prepareWindowTarget` 用它作为 baseFrame）。
- `start()`（`:83-87`）：`await store.restore()` 从 `Defaults.stashManagerStashedWindows` 恢复跨会话的收纳窗口（`StashedWindowStore.swift:77-122`）；失败的放进 `failedToRestore` 并在 Space 变化时重试（`:124-158`）。

---

## 12. 测试向量

约定：`bounds` / `paddedBounds` 均为 CG 坐标（y 向下）；`inc = sizeIncrement = 20`；`previewPadding = 10` → `minSize = (110,110)`；"期望"给的是 `getFrame` 的 raw（若无 padding）或经 `applyToWindow` 的 padded。

| # | 动作 / 用例 | 窗口帧 | 屏幕工作区 | padding | inc | records | 期望 | 来源 |
|---|---|---|---|---|---|---|---|---|
| V1 | `sizeFirst`：整屏 → 右侧 1/3 | cur (0,0,1920,1080) | (0,0,1920,1080) | – | – | – | `true`（先改尺寸） | `WindowEngineSizeFirstTests.swift:17-23` |
| V2 | `sizeFirst`：右侧 1/3 → 整屏 | cur (1280,0,640,1080) tgt (0,0,1920,1080) | (0,0,1920,1080) | – | – | – | `false`（先移动） | `:25-31` |
| V3 | `sizeFirst`：混合（溢出 600 vs 1080） | cur (0,600,1900,400) tgt (1100,0,800,1080) | (0,0,1920,1080) | – | – | – | `true` | `:33-39` |
| V4 | `sizeFirst`：两种顺序都在屏内（打平） | cur (0,0,640,1080) tgt (960,0,960,1080) | (0,0,1920,1080) | – | – | – | `true` | `:41-46` |
| V5 | `sizeFirst`：当前窗口部分在屏外 | cur (1500,0,960,1080) tgt (0,0,1920,1080) | (0,0,1920,1080) | – | – | – | `true` | `:48-53` |
| V6 | `origin(afterAccepting:)`：App 接受更大尺寸（最小宽 800） | tgt (1280,0,640,1080)，accepted (800,1080) | (0,0,1920,1080) | – | – | – | origin = (1120, 0)（右边缘贴 1920） | `:55-60` |
| V7 | `origin(afterAccepting:)`：App 接受更小尺寸 | tgt (1280,0,640,1080)，accepted (640,500) | (0,0,1920,1080) | – | – | – | origin = (1280, 0)（交给 handleSizeConstrained） | `:62-67` |
| V8 | `leftHalf` + 外/内 padding | 任意 | cgSafe (0,25,1920,1055) | l=r=t=b=8, window=10, externalBar=0 | – | – | paddedBounds (8,33,1904,1039)；raw (8,33,952,1039)；padded (8,33,**947**,1039)（右侧内缩 5） | 推导（`WindowFrameResolver.swift:253-258` + `PaddingConfiguration.swift:97-127`） |
| V9 | `almostMaximize` + 同上 padding | 任意 | 同上 | 同上 | – | – | raw (103.2, 84.95, 1713.6, 935.1)；padded (108.2, 89.95, **1703.6**, **925.1**)（四边各缩 5） | 推导（比例 0.05/0.05/0.9/0.9，`WindowDirection.swift:192`） |
| V10 | `maximize` + 无 padding | 任意 | cgSafe (0,0,1920,1080) | zero | – | – | raw = padded = (0,0,1920,1080) | 推导 |
| V11 | `maximizeHeight`（`window` padding 生效） | frame (200,300,800,500) | paddedBounds (8,33,1904,1039) | window=10 | – | – | raw (195, 33, 810, 1039)；padded (200, 33, 800, 1039)（左右各缩 5，上下贴边不缩） | 推导（`WindowFrameResolver.swift:461-472`） |
| V12 | `center`（有属性） | frame (100,100,800,600) | paddedBounds (0,0,1920,1080) | zero | – | – | (560, 240, 800, 600)（尺寸不变，居中） | 推导（`:365-379`） |
| V13 | `macOSCenter` | frame (100,100,800,600) | paddedBounds (0,0,1920,1080) | zero | – | – | yOff = (600-1080)/4 = -120 → (560, **120**, 800, 600) | 推导（`:390-421`） |
| V14 | `macOSCenter`（无属性，预览） | – | paddedBounds (0,0,1920,1080) | zero | – | – | size (960,540)，yOff = (540-1080)/4 = -135 → (480, 270-135=**135**, 960, 540) | 推导 |
| V15 | `larger`（全边、非比例） | frame (560,340,800,400) | paddedBounds (0,0,1920,1080) | zero | 20 | – | step=-20；无触边 → sides=ALL → inset by -20 → (540, 320, 840, 440) | 推导（`:634-653`、`:597-599`） |
| V16 | `scaleUp`（全边、等比） | frame (560,340,800,400) | 同上 | zero | 20 | – | sx=1.05, sy=1.10 → target 1.05 → (540, **330**, 840, **420**)；与 V15 对比验证等比分支 | 推导（`:601-632`） |
| V17 | `scaleDown`（等比） | frame (560,340,800,400) | 同上 | zero | 20 | – | sx=0.95, sy=0.90 → target 0.90；minUniform=0.275 → 0.90 → (600, **360**, 720, 360) | 推导 |
| V18 | `smaller`（窗口贴左上角） | frame (0,0,900,1000) | paddedBounds (0,0,1920,1080) | zero | 20 | – | touching={LEADING,TOP} → sides={TRAILING,BOTTOM}，非全边 → padding(...,+20) → (0, 0, 880, 980) | 推导（`:158-159`、`:642`） |
| V19 | `shrinkHorizontal` 触发 minSize 强制居中 | frame (100,100,120,400) | paddedBounds (0,0,1920,1080) | zero | 20 | – | padding([LEADING,TRAILING],20) → w=80 < 110 → w=110, x = 原 midX(160) - 55 = **105** → (105, 100, 110, 400) | 推导（`:644-651`） |
| V20 | `shrinkLeft` 单边 | frame (100,100,600,400) | 同上 | zero | 20 | – | (120, 100, 580, 400) | 推导 |
| V21 | `growLeft` 单边（step 为负） | frame (100,100,600,400) | 同上 | zero | 20 | – | x=100-20=80, w=620 → (80, 100, 620, 400) | 推导 |
| V22 | `moveDown` / `moveLeft` | frame (100,100,600,400) | 同上 | zero | 20 | – | moveDown → (100,**120**,600,400)；moveLeft → (**80**,100,600,400)；不裁剪 | 推导（`:670-685`） |
| V23 | `larger` 但已贴满可用区（approxEqual 回退） | frame (0,0,1920,1080) | paddedBounds (0,0,1920,1080) | zero | 20 | – | touching=ALL → sides 空 → `edges.isEmpty` → 走 insetAllEdges：w = max(110, 1920+40) = 1960 > bounds → intersection → (0,0,1920,1080)；尺寸与 from 相同 → 回退 from | 推导（`:637,640,655-660`） |
| V24 | `almostMaximize` + `ignoreNotch` | 任意 | screen: frame (0,0,1512,982)、visibleFrame (0,0,1512,957) → menubarHeight 25 | top=0, externalBar=20, 其余 0 | – | – | notch 开启时 effectiveTop = max(0, 20-25) = **0**；关闭时 = 20 | 推导（`PaddingConfiguration.swift:43-48`） |
| V25 | `getStashedFrame` left，peek 20 | revealed (8,33,947,1039) | cgSafe (0,25,1920,1055) | – | – | – | maxPeek = 947*0.2 = 189.4；clamp(20) = 20 → x = 0 - 947 + 20 = **-927**，y 不变 | 推导（`WindowFrameResolver.swift:99-124`） |
| V26 | `getStashedFrame` right，peek 很大 | revealed (8,33,947,1039) | cgSafe (0,25,1920,1055) | – | – | – | peek=400 → maxPeek=189.4 → clamp=189.4 → x = 1920 - 189.4 = **1730.6** | 推导 |
| V27 | `getStashedFrame` bottom，peek 0 | revealed (8,33,947,1039) | cgSafe (0,25,1920,1055) | – | – | – | clamp = max(1, min(0, 207.8)) = **1** → y = 1055 - 1 = **1054** | 推导（`minPeekSize = 1`） |
| V28 | `fillAvailableSpace` 空屏（仅当前窗口） | cur (200,200,600,400) | cgSafe (0,0,1920,1080) | zero | – | – | 无障碍：minX=0,minY=0,maxX=1920,maxY=1080 → 候选含 (0,0,1920,1080)（面积最大） → 全屏 | 推导（`:513-570`） |
| V29 | `fillAvailableSpace` 右侧有障碍 | cur (200,200,600,400)；障碍 (1400,0,520,1080) | cgSafe (0,0,1920,1080) | zero | – | – | minX=0, maxX=1400, minY=0, maxY=1080 → 最大候选 (0,0,1400,1080) | 推导（`:519-524`） |
| V30 | `PaddingConfiguration.applyToWindow` 非 resizable | 目标 raw (8,33,952,1039)；窗口实际 size (600,400) | paddedBounds (8,33,1904,1039) | window=10 | – | – | 返回 `size.center(inside: raw).pushInside(paddedBounds)` → (184, 352.5, 600, 400)（不缩内 padding） | 推导（`PaddingConfiguration.swift:76-82`） |
| V31 | `applyInnerPadding` 边界阈值（差值恰为 1） | raw (9,33,1903,1039) | paddedBounds (8,33,1904,1039) | window=10 | – | – | minX 差 1 → 视为贴边不缩；maxX 差 1 → 不缩；y 差 0 → 不缩 → padded == raw | 推导（`:113-123`） |
| V32 | `shouldSizeFirst` 跨屏 | 任意 | 任意 | – | – | – | `willChangeScreens = true` → 恒 `true` | 推导（`WindowEngine.swift:279-281`） |
| V33 | Cycle store：重启总是从首项开始 | – | – | – | – | cursor（未提交前最后一次是 index 1） | `restartAtBeginning` 时 propose 得到 index 0 / 首项 | `CycleProgressStoreTests.swift:16-43` |
| V34 | Cycle store：前向推进 + 环形回绕（3 子项） | – | – | – | – | 3 次 commit | 依次 index [0,1,2,**0**] | `:45-63` |
| V35 | Cycle store：反向推进 + 回绕 | – | – | – | – | 首次 commit index 0 | backward → index **2**，再 backward → index **1** | `:65-94` |
| V36 | Cycle store：不同父 cycle 游标独立 | – | – | – | – | cycleA 已提交 index 0；cycleB 重新种子 | 恢复 cycleA → 得到 index 1（secondA） | `:96-125` |
| V37 | Cycle store：子项重排后跟随 id | – | – | – | – | 游标 = (first.id, 0)；children 变为 [second, first, third] | 按 id 定位到 index 1 → forward → index 2 = third | `:127-145` |
| V38 | Cycle store：选中子项被删除 | – | – | – | – | 游标 = (removed.id, 1)；children 变为 [first, third] | sessionIndex 失配 → 回退 `index(of: third) = 1` → forward → index 0 = first | `:147-171` |
| V39 | Cycle store：不同目标窗口游标独立 | – | – | – | – | targetA index 1；targetB index 0 | A → index 2（third）；B → index 1（second） | `:173-198` |
| V40 | Cycle store：单子项 cycle | – | – | – | – | – | forward/backward 恒 index 0 | `:200-223` |
| V41 | Cycle store：重复子项保留所选出现位置 | – | – | – | – | children = [R, M, R]；游标 = (R.id, 2) | `propose(from:.sessionProgress(fallback:R), moving:nil)` → index **2**；再 forward → index **0** | `:225-252` |
| V42 | Coordinator：`shouldRestartAtBeginning` 六连断言 | – | – | – | – | keys: prefix=[←], dual=[←,→], unrelated=[↑] | (outside,nil,nil,cycle)=true；(noSelection,…)=true；(first,parent=cycle)=false；(enabled=false)=false；(outside,parent=prefix,origin=nil,dual)=true；(origin=dual)=**false**；(origin=unrelated)=true | `CycleActionCoordinatorTests.swift:16-88` |
| V43 | Coordinator：`resumeCurrent` 从外部恢复会话进度 | – | – | – | – | 会话已推进到 second | `.resumeCurrent` → 选中 **second**；随后 `.advance(.forward)` → **first** | `:90-143` |
| V44 | Records：undo 栈变化 | – | – | – | – | `[auto(larger), leftHalf, initialFrame]` | 施加 undo：帧 = leftHalf 的解析结果；之后 actions = `[leftHalf, initialFrame]` | 推导（`WindowEngine.swift:110-111`、`WindowRecords.swift:122-133`） |
| V45 | Records：自动记录动作的比例换算 | 终帧 (8,33,947,1039) | cgSafe (0,25,1920,1055)，padding l=r=t=b=8 | window=10 | – | 首次 | adjustedBounds (8,33,1904,1039) → w% = 947/1904*100 ≈ 49.7368，h% = 100，x% = 0，y% = 0 | 推导（`WindowRecords.swift:86-111`） |
| V46 | `getEdgesTouchingBounds` 容差 10 | frame (9,9,1902,1062) | (0,0,1920,1080) | – | – | – | minX 差 9 <10 → LEADING；minY 差 9 → TOP；maxX = 1911 差 9 → TRAILING；maxY = 1071 差 9 → BOTTOM → `ALL` | 推导（`CGGeometry+Extensions.swift:183-203`） |
| V47 | `pushInside` 右下优先 | rect (0,0,800,600) | (100,100,500,400) | – | – | – | minX 0<100 → x=100；minY→100；maxX 800>600 → x = 600-800 = **-200**；maxY 600>500 → y = 500-600 = **-100** | 推导（`:124-144`） |
| V48 | `calculateSizeAdjustment` 无交集的极端情形 | frame (5000,5000,800,600)，`shrink*` | paddedBounds (0,0,1920,1080) | zero | 20 | – | `intersection` → null → `getFrame` 的 `!isFinite` 兜底 → `(bounds.center, size 0)` = (960,540,0,0) | 推导（`:655-656` + `:69-71`） |

---

## 13. Windows 平台差异与移植提示

> 以下均为**移植提示**，不改变 §1-§12 的算法。

1. **屏幕可用区 `paddedBounds`**
   - `cgSafeScreenFrame` → Windows 用 `MONITORINFO.rcWork`（已是 y 向下的客户区工作区，且天然排除任务栏）。**不要**再做 `flipY`，也不要重实现"尺寸取 visibleFrame、原点取 CG 边界"的两段拼装（那是 macOS 上多显示器坐标系不统一的补丁）。
   - `menubarHeight` / `ignoreNotch`：**忽略**。`applyToBounds` 里固定 `notch_offset = 0`（§2.2）。
   - Stage Manager 走廊（`safeScreenFrame` 的 `stageStripSize` 分支）：**不移植**。
2. **窗口可见帧（visible frame）**
   - 用 `DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS)` 取"视觉边界"，而不是 `GetWindowRect`（后者含不可见阴影边距，会让"贴边判定"和 padding 全部偏移 7-8px）。回退到 `GetWindowRect` 并裁剪。
   - "读取帧" `Window.frame`、`setPosition`/`setSize` 都应对齐同一套边界，否则 `writeChangedFrame` 的 1pt 容差比较会反复触发重写。
3. **最大化 / 最小化窗口**
   - 任何 resize 前若 `IsZoomed(hwnd)`（最大化态）必须先 `ShowWindow(hwnd, SW_RESTORE)`，否则 `SetWindowPos` 改不动尺寸。语义等价于源码里"全屏窗口先退出 fullscreen"（`WindowEngine.swift:80-83` 的 `?? true` 兜底可以保留：状态未知时也先还原）。
   - 最小化窗口：`IsIconic` → 先 `ShowWindow(SW_RESTORE)` 再动（源码的 `ResolvedProperties` 不读 minimized，但 `windowList()` 里 `minimized` 会被 `minimizeOtherWindows`/focus 过滤用到）。
4. **`isResizable`**
   - macOS 用 `AXUIElementIsAttributeSettable(.size)`。Windows 用 `GetWindowLong(GWL_STYLE)`：有 `WS_THICKFRAME` 且无 `WS_DISABLED` 才算可缩放；经典 Win32 窗口（记事本等）通常没有 → 会走 §2.3 的"居中 + pushInside"分支。**注意与 macOS 的行为差异**：macOS 上很多 App 的 `isResizable` 为 true，Windows 上固定尺寸窗口更多，`applyToWindow` 的非 resizable 分支会被更频繁地触发。
5. **`isEnhancedUserInterface`**
   - macOS 特有（临时关闭以让 AX 写入生效）。Windows：**直接视为 false**；`performFrameAdjustment` 退化为"直接调用 FrameWriter"。若引入 `DeferWindowPos`/`SetWindowPos` 批量提交，可作为等价优化点。
6. **`useSystemWindowManagerWhenAvailable` / `resizeWithSystemWindowManager`**
   - 整支不移植（返回 false）。Windows 没有等价的"Aero Snap 菜单项"。
7. **`isFullscreen`**
   - macOS 的 AX fullscreen（独立 Space）。Windows 上可视为 `false`（全屏独占游戏/浏览器 F11 用 `SetWindowPos` 仍能改）。`ResolvedProperties::updating` 里的 `is_fullscreen = false` 也就自然成立。
8. **Dock / 任务栏避让**
   - macOS 的 `visibleFrame` 已排除 Dock 与菜单栏。Windows `rcWork` 已排除任务栏，因此 `padding.bottom` 的语义与 macOS 一致（都是"可用区下边界再往上缩"）。
9. **多显示器**
   - `ScreenUtility.screenContaining(window)` → `MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)` + `GetMonitorInfo`。`isSameScreen` → 比较 `HMONITOR` 或显示器设备名。
   - 源码的"虚拟空间"逻辑（`getScreenForEdge`：left → 该行最左屏、right → 最右屏、bottom → 该列最下屏）可直接移植，阈值 100pt；只把 `NSScreen.screens` 换成 `EnumDisplayMonitors` 的结果，并用 `GetMonitorInfo().rcMonitor` 做同排/同列判定。
10. **坐标与 DPI**
    - 全流程使用物理像素还是 DIP 需一次定死：建议按 "per-monitor DPI aware + 直接物理像素" 处理，或统一在 DIP。**不要混用**：本文档里的 1pt / 2pt / 10pt 阈值都是"逻辑点"，在 150% 缩放下若用物理像素会放大 1.5 倍。推荐方案：内部一律 DIP（进入算法前用 `GetDpiForMonitor` 把 `DWMWA_EXTENDED_FRAME_BOUNDS` 的物理值换算为 DIP，写回时再换算回物理像素）。
11. **`sizeIncrement = 20` / `previewPadding = 10`**
    - 直接搬常量即可，无需换算。
12. **`Window.close()`** → `PostMessage(hwnd, WM_CLOSE, 0, 0)`；`toggleMinimized` → `ShowWindow(SW_MINIMIZE/SW_RESTORE)`；`isWindowHidden` → `IsWindowVisible`；`isApplicationHidden` 无等价概念（恒 false）；`toggleHidden` 无等价（可退化为 `ShowWindow(SW_HIDE)`，注意别影响 `Alt-Tab` 之外的恢复路径）。
13. **Focus / 激活**
    - `Window.focus()` 在 Windows 需处理前台锁定（`SetForegroundWindow` 失败时用 `AttachThreadInput` + `BringWindowToTop`）。`shiftFocusWhenStashed` 与 `focusWindowOnResize` 都依赖它。
14. **重点轴方向一致性（见 §10.6 悬疑点 B-5）**
    - 移植前请先用实测确认 `focusUp/focusDown` 的期望方向（用户的直觉是"focusUp 选中屏幕上方的窗口"），再决定用哪一套 y 比较；两处现状互相矛盾。
15. **打印/调试**
    - 源码用 `log.info("Computed target frame - raw: … normalized: … padded: …")`（`ResizeContext.swift:264`）。Rust 侧建议保留同格式的 trace，便于对照本文档的测试向量做断言。

---

## 14. 悬疑点清单（需主 agent 决策）

| 编号 | 位置 | 问题 |
|---|---|---|
| B-1 | `WindowFrameResolver.swift:221-238` | 分支 8-13（`.undo / .initialFrame / .maximizeHeight / .maximizeWidth / .unstash / .fillAvailableSpace`）都带 `props != nil` / `window != nil` 条件；若在 `window == nil` 的同步路径构造 context（`getFrame(for:bounds:padding:)`），这些分支全部跳过，落到 `result = .zero` 并返回 `(0,0,0,0)`；`recomputeTargetFrame` 还会把它写进 `cachedTargetFrame.raw`（因为 `hasTargetFrame` 为 true）。Windows 侧建议改为"回退当前帧 / 返回哨兵 / 报错"，需明确取舍。 |
| B-2 | `WindowFrameResolver.swift:276-279` | `sizeMode == .initialSize` 但 `record?.initialFrame == nil` 时 `result.size` 保持 `(0,0)`，最终返回零尺寸帧（不会报错）。 |
| B-3 | `WindowFrameResolver.swift:557-570` | `fillAvailableSpace` 的候选组合允许 `width/height` 为负（当 `xBound.max < xBound.min`），CoreGraphics 对负尺寸矩形的 `intersects` 恒为 false，因而负尺寸候选可能入选。Rust 需显式复现或过滤，二者行为不同。 |
| B-4 | `WindowFrameResolver.swift:86-97` vs `:76-78` | `stashedFrame` 用的是"raw 展开帧"（无内 padding）算露出量，而 `StashedWindowInfo.revealedFrame` 用的是 `padded` 帧。配置了非零 `window` padding 时两者不一致。 |
| B-5 | `WindowUtility+FocusNavigation.swift:147-164` vs `DirectionalNavigationUtility.swift:218-223` | `.top` 方向的 y 比较方向相反（`>` vs `<`）。从屏幕中心导航与从当前窗口导航对"上/下"的定义不一致。 |
| B-6 | `ResizeContext.swift:244-249` | `normalized` 除法用 `context.bounds`（非 padded）。若 `bounds.width/height == 0`（如 `setScreen(nil)` 后 `bounds = .zero`）会产生 inf/NaN，且**未做 `isFinite` 检查**。径向菜单角度会因此失效。 |
| B-7 | `WindowRecords.swift:86-98` | 自动记录动作的比例是相对"当时所在屏幕的 adjustedBounds"，而 undo 重放时相对"父上下文的 paddedBounds"。若期间改了 padding 设置或窗口换屏，undo 会偏移。源码无版本/屏幕校验。 |
| B-8 | `ResizeContext.swift:38,215` + `WindowFrameResolver.swift:58-62` | `sidesToAdjust` 看起来要"跨计算持久化"，但 3 个分支每次都重算并覆盖它，且返回值无人消费。注释与实现不完全一致；Rust 可实现为局部变量。 |
| B-9 | `CycleActionCoordinator.swift:29-33`、`CycleProgressStore.swift:31-34` | `cursors` 以 `(targetWindowID, parentCycleActionID)` 为键，**永不清理**（窗口关闭后仍占内存，键集合单调增长）。Windows 侧建议加"窗口销毁时清理"的钩子，并在文档中说明这是与源实现的刻意差异。 |
| B-10 | `CycleActionCoordinator.swift:36-52` | `isRepeatingLongerKeybind` 依赖 `keybindSequenceOriginAction?.id == cycleAction.id`，而 `WindowAction.id` 是每次加载重新生成的 UUID（见 `WindowAction.swift:283` 的解码逻辑：缺 id 时生成新 UUID）。跨会话/重载绑定表后该状态依赖的 id 会变化（虽然它只存在于内存中的单次会话内，风险有限）。 |
| B-11 | `StashManager.swift:174-191` | `onWindowResized` 的 A 分支在"目标屏 != 当前屏"时**递归调用自己**（`onWindowResized(action:window:screen: target)`）。理论上如果 `getScreenForEdge` 返回的屏幕又指向另一屏会无限递归；实际靠 `leftmost/rightmost/bottommost` 的返回自反性收敛。Rust 需加递归深度上限或改成迭代（建议改为一次"最多 2 跳"的循环）。 |
| B-12 | `StashManager.swift:609-633` | `unstashOverlappingWindows` 在遍历 `store.stashed`（字典）时调用 `await unstash(...)`（可能修改字典），Swift 的写时复制使遍历安全但**读到的可能是旧快照**；Rust 必须先把 key 列表拷贝出来再遍历，否则借用/迭代冲突。 |
| B-13 | `WindowEngine.swift:75-78` | `resizeWithSystemWindowManager` 成功后 `finalFrame = window.frame`，但它绕过了 `handleSizeConstrainedWindow`，与普通路径行为不一致（该分支 Windows 不移植，仅记录）。 |
| B-14 | `PaddingConfiguration.swift:19` | `configureScreenPadding` 字段全仓无任何读取点（grep 确认），似为遗留字段。移植时可保留在配置结构里以兼容配置文件格式，但不参与计算。 |
| B-15 | `StashedWindowsStore.swift:52-58` | `stashedWindow(for:on:inSpace:)` 用 `values.first` 命中任意一个满足条件的窗口；若同一 stashID+屏幕+Space 上有多个窗口（理论上应被 `unstashOverlappingWindows` 清掉），选择结果取决于字典遍历顺序（不确定）。Rust 的 `HashMap` 同样不确定；如需要确定性请排序。 |

---

## 15. 主代理裁决（对 §14 悬疑点 B-1..B-15 的规范决定）

以下裁决必须落实在 Rust 实现与测试中；与源 Swift 不同之处同时记入 `docs/02-architecture.md` §9 差异表（W-13 起）。

| 编号 | 裁决 | Rust 落地要求 |
|---|---|---|
| B-1 | **调用方契约**：daemon 只对 `needs_window && has_target_frame` 的动作传入有效 `props`。`loop-core::compute_frame` 在 `props == None` 时对 undo/initialFrame/maximizeHeight/maximizeWidth/unstash/fillAvailableSpace 分支返回 `Rect::ZERO`（照源码）。**若结果宽或高 ≤ 0，daemon 不得执行，记录警告并返回失败**（不写入 records、不改 context 缓存） | `compute_frame` 保持源行为；`daemon::apply` 加守卫 `if target.w <= 0.0 || target.h <= 0.0 || !target.is_finite() { bail!("empty target frame") }` |
| B-2 | 保持源行为（initialSize 且无 initialFrame → 尺寸 0）；由 B-1 的 daemon 守卫拦截，不缩小窗口 | `frame.rs` 单测覆盖 `initialSize` 无 record → 零帧；daemon 守卫测试 |
| B-3 | `fillAvailableSpace` 候选**过滤**：仅接受 `width > 0 && height > 0` 的组合再取面积最大 | 有意偏差（源允许负尺寸候选）；写单测：构造会产生负候选的窗口布局，断言结果不含负尺寸 |
| B-4 | `get_stashed_frame` 的 `revealed_frame` 统一使用 **padded** 帧（与 `StashedWindowInfo.revealedFrame` 一致）；stashed 露出量也用 padded 帧宽/高计算 | 有意偏差，记 W-13 |
| B-5 | 方向导航统一为**窗口中心向量判定**：候选窗口中心 `c`、当前窗口中心 `o`；`up: c.y < o.y`、`down: c.y > o.y`、`left: c.x < o.x`、`right: c.x > o.x`（`c.x`/`c.y` 为屏幕坐标中心，差值为 0 的方向不算）；候选必须与当前窗口在另一轴上有重叠或足够接近（具体评分沿用 `DirectionalNavigationUtility` 的距离公式，y 比较一律按此裁决） | 以本文裁决为准，写 `focus_nav` 单测覆盖上下左右 |
| B-6 | `normalized` 防护：`bounds.w <= 0 �� bounds.h <= 0` → `normalized = Rect::ZERO`；相除结果非有限 → `Rect::ZERO`。`radial_menu_angle` 仅在 normalized 面积 > 0 时返回 `Some`，否则 `None` | `frame.rs` 单测：bounds 0 → normalized 零且不 panic |
| B-7 | 保持源行为（自动记录比例相对当时屏幕的 adjustedBounds）；作为已知限制登记，不做迁移 | 写注释说明 |
| B-8 | `sidesToAdjust` 实现为 `compute_frame` 的**局部变量**（返回值 `(Rect, Option<Edges>)`），不存 ResizeContext 字段 | 参照 02 §5.3 签名 |
| B-9 | 窗口销毁事件到来时同时清理 `CycleProgressStore` 中该 window id 的所有 cursor（`remove_window(window_id)`）；提供 `retain_windows(&HashSet<WindowId>)` 供配置重载时清理 | `cycle.rs` 增加 `remove_window`，daemon `WindowDestroyed` 调用 |
| B-10 | 配置加载时：对 `id` 缺失的 keybind/radial action/cycle step 生成 UUIDv4 **并立即持久化**（一次写回），保证跨会话 id 稳定（cycle 进度与 radial 选中依赖它） | `config.rs::load_or_init` 内做「补全后回写」 |
| B-11 | `on_window_resized` 的屏重定向改为**迭代、最多 2 跳**（`get_screen_for_edge` 结果与当前屏不同则跳一次；第 2 次仍不同则直接按当前目标屏处理并记录警告） | `stash.rs` 单测覆盖不递归 |
| B-12 | `unstash_overlapping_windows`：先收集要处理的 window id 列表（按 id 升序）再逐个操作 | 避免借用冲突 + 确定性 |
| B-13 | 不移植（system WM 路径） | 无 |
| B-14 | `PaddingConfiguration.configure_screen_padding` 保留字段用于 JSON 兼容，不参与任何计算 | 反序列化默认 false |
| B-15 | `stashed_window(for:on:)` 命中多个候选时按 `window_id` 升序取第一个 | 确定性；单测覆盖 |

---

## 16. Windows 操作习惯适配修订（以 `09-windows-ux-adaptation.md` 为准）

1. **`Maximize`**：当 padding 全 0（`enablePadding == false` 或六项 padding 全为 0）时，执行 `ShowWindow(SW_MAXIMIZE)`（系统原生最大化），不计算 SetWindowPos 帧；`IsZoomed` 检查以此为准。padding 非 0 或其它动作仍按 §4/§6 的帧算法（09 U-05）。
2. **`Fullscreen`**：补全保存/恢复：`GetWindowPlacement` + GWL_STYLE/GWL_EXSTYLE + monitor；进入：`ShowWindow(SW_RESTORE)` → 去边框加 `WS_POPUP` → `SetWindowPos(HWND_TOPMOST, rcMonitor, SWP_FRAMECHANGED|SWP_NOACTIVATE|SWP_SHOWWINDOW)`；退出：`HWND_NOTOPMOST` + 原 style/exStyle + `SetWindowPlacement`。daemon 内存表按 HWND 保存，`WindowDestroyed` 清理（09 U-06）。
3. **按键匹配**：不在本文件（属 05/09 U-03）。
4. 其余算法（§1–§9）不变；本文件与 09 冲突处以 09 为准。
