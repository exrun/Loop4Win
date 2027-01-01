# 02 — Windows 移植架构设计

> 依赖文档：`00-README.md`（范围/决策）、`01-source-analysis.md`（行为基线）。
> 本文是**架构契约**：实现必须产出这些 crate、模块名与公共接口（允许新增私有辅助函数，不得改公共名称/语义）。

---

## 1. 进程模型

三个可执行入口，同一套代码由 `loop-app` 与 `loop-cli` 两个 workspace 成员产出：

| 进程 | 二进制 | 启动方式 | 职责 |
|---|---|---|---|
| Daemon | `Loop4Win.exe --daemon` | 安装/自启/托盘常驻；单实例（互斥体 `Local\Loop4WinDaemon`） | 配置监听、钩子、协调器、浮层、托盘、命名管道服务、窗口/桌面事件 |
| Settings | `Loop4Win.exe --settings`（无参运行 = 确保 daemon 在跑并打开设置窗口） | 用户双击 / 托盘「Settings…」/ `loop.exe launch` | 只做 eframe 设置 UI；保存 `settings.json` 后经命名管道发 `reload`（daemon 另有文件监听兜底） |
| CLI | `loop.exe <list\|run\|launch> …` | 终端/脚本 | 解析参数 → 命名管道请求 → 格式化输出 |

- 无参 `Loop4Win.exe`：若 daemon 未运行先 spawn `Loop4Win.exe --daemon --start-hidden`，然后以 `--settings` 逻辑打开设置窗口。
- `--start-hidden`：仅 daemon 使用，不弹设置。
- daemon 单实例：`CreateMutexW(Local\Loop4WinDaemon)`；已存在则直接退出（CLI 仍通过管道联系既有 daemon）。
- 设置进程单实例：互斥体 `Local\Loop4WinSettings`；重复启动则 `FindWindowW("Loop4WinSettingsWindow")` + `SetForegroundWindow` 并退出。

## 2. daemon 线程与消息模型（核心）

```
┌──────────────────────────────────────────────────────────────────────┐
│ 主/协调器线程（daemon 的 main）                                       │
│  - 拥有全部可变状态：Settings, ResizeContext, Records, Stash,         │
│    CycleProgressStore, 会话状态（opening/is_active/triggered_by）      │
│  - 事件循环：std::sync::mpsc::Receiver<DaemonMsg> + 定时（tick）       │
│  - 唯一允许调用「应用动作 → Win32 窗口操作」的线程                      │
└──────▲───────────────▲────────────────▲─────────────────▲────────────┘
       │ mpsc          │ mpsc           │ mpsc            │ mpsc + oneshot
┌──────┴───────┐ ┌─────┴────────┐ ┌─────┴─────────┐ ┌─────┴────────────┐
│ Hook 线程     │ │ Overlay 线程  │ │ 事件线程       │ │ IPC 线程(tokio)  │
│ WH_KEYBOARD_LL│ │ 径向菜单 HWND │ │ SetWinEventHook│ │ \\.\pipe\loop-   │
│ WH_MOUSE_LL   │ │ 预览 HWND     │ │ 窗口销毁/前台  │ │ windows 服务     │
│ GetMessage 泵 │ │ tiny-skia +   │ │ 变化/移动尺寸   │ │ tokio named pipe │
│ (也装 WinEvent)│ │ UpdateLayeredWindow│ │ 通知       │ │ 请求→DaemonMsg   │
└──────────────┘ └──────────────┘ └───────────────┘ └──────────────────┘
┌──────────────┐
│ 配置监听线程  │  每 500ms 检查 settings.json mtime+长度+hash，变化 → DaemonMsg::ConfigReloaded
└──────────────┘
```

规则：
- **没有 `Arc<Mutex<State>>`**。业务状态只在协调器线程。其它线程只发消息。
- 所有阻塞操作（SetWindowPos 等）在协调器线程同步执行（单次 < 10ms）。需要延迟（跨屏 25ms 重试、长按重复、double-click 窗口）用「延迟消息」：`DaemonMsg::Delayed { at: Instant, msg: Box<DaemonMsg> }` 进入定时队列；`recv_timeout(next_deadline)`；**禁止在协调器线程 sleep**。
- 钩子回调（`CallNextHookEx` 前）必须极快：只做「事件打包 + `try_send`」，以及查询一份只读快照 `Arc<HookSnapshot>`（经 `RwLock<Arc<HookSnapshot>>` 发布，只换指针）：triggerKey、keybinds 有效键、会话是否打开、设置开关（middleClick 等）。协调器每次改配置/开会话后重建并发布快照。钩子回调不允许访问协调器状态。
- 浮层线程：`mpsc` 接 `OverlayMsg::{ShowRadial(RadialState), ShowPreview(PreviewState), HideAll, UpdateStyle(StyleSnapshot)}`；渲染只依赖消息参数与样式快照。
- 托盘：由协调器线程拥有的隐藏消息窗口（`CreateWindowExW` + `Shell_NotifyIconW`）处理 `WM_TRAY` 回调；菜单命令转 `DaemonMsg`。

## 3. crate 划分

```
Loop4Win/                     （仓库根）
├─ Cargo.toml
├─ rust-toolchain.toml           channel = "stable"（当前 1.99.1），components fmt/clippy
├─ LICENSE                       从 MrKai77/Loop\LICENSE 复制的 GPL-3.0 全文
├─ README.md                     来源声明 + 构建/运行/UIPI 说明
├─ docs/                         本套文档
├─ crates/
│  ├─ loop-core/                 纯逻辑（除 serde/uuid/tracing 零外部依赖；不调用 Win32）
│  │   src/lib.rs
│  │   src/geom.rs               Rect/Point/Size、inset/intersection/edges/approx/push_inside
│  │   src/direction.rs          WindowDirection + 全部性质 + frame_multiply_values
│  │   src/action.rs             WindowAction/CustomSize/CycleStep/BindingTarget/链接解析
│  │   src/config.rs             Settings 结构 + Default + JSON 读写 + 默认绑定/菜单/手势
│  │   src/bindings.rs           Keybind/GestureBinding/RadialMenuBinding + 冲突 + catalog 摘要
│  │   src/keycode.rs            KeyCode 枚举（逻辑键名 ↔ u16 VK；无 Win32 调用）
│  │   src/cycle.rs              CycleProgressStore + CycleActionCoordinator
│  │   src/frame.rs              WindowFrameResolver + ResizeContext（纯几何）
│  │   src/padding.rs            PaddingConfiguration
│  │   src/records.rs            WindowRecords
│  │   src/stash.rs              Stash 纯状态/帧计算/节流规则
│  │   src/screen_order.rs       屏幕排序 zShaped/clockwise + 方向屏幕选择（纯 Rect）
│  │   src/snap.rs               getSnapDirection
│  │   src/automation.rs         Route/Target/TargetOptions/响应模型/kebab
│  ├─ loop-win/                  平台层（windows crate）
│  │   src/lib.rs
│  │   src/dpi.rs                enable_per_monitor_v2()
│  │   src/win.rs                WinWindow + 可见/窗口矩形换算
│  │   src/window_list.rs        枚举/过滤/前台/光标下/进程路径
│  │   src/win_ops.rs            set_visible_frame / restore / fullscreen / close / minimize / focus
│  │   src/window_props.rs       is_resizable / is_cloaked / is_fullscreen / corner_radius
│  │   src/monitor.rs            MonitorInfo 枚举、monitor_from_window/point、primary、dpi
│  │   src/focus_nav.rs          directional_window / next_stacked_window
│  │   src/vdesk.rs              switch_desktop / move_window_to_desktop
│  │   src/hooks.rs              KeyboardHook/MouseHook → HookEvent（线程+消息泵）
│  │   src/winevent.rs           SetWinEventHook：destroy/foreground/movesize
│  │   src/overlay.rs            分层窗口（CreateWindowExW + UpdateLayeredWindow）
│  │   src/render_radial.rs      径向菜单光栅化（tiny-skia）
│  │   src/render_preview.rs     预览光栅化
│  │   src/tray.rs               Shell_NotifyIconW + 弹出菜单 + 隐藏消息窗口
│  │   src/pipe.rs               命名管道服务端/客户端
│  │   src/registry.rs           autostart / loop:// / accent color
│  │   src/single_instance.rs    互斥体
│  ├─ loop-app/                  bin: Loop4Win.exe
│  │   src/main.rs               arg 分发（--daemon/--settings/--start-hidden/loop://）
│  │   src/daemon/mod.rs         线程引导 + 事件循环 + 定时队列
│  │   src/daemon/coordinator.rs 会话状态机（open/change/close/apply，≡LoopManager）
│  │   src/daemon/actions.rs     WindowActionEngine 等价（分派/quick/focus/stash/resize）
│  │   src/daemon/input.rs       HookEvent → 键绑定判定 + 鼠标径向选择
│  │   src/daemon/apply.rs       WindowEngine 等价（size-first/anchoredFrame/收敛/records）
│  │   src/daemon/stash.rs       StashManager Win32 驱动（hover、reveal/hide）
│  │   src/daemon/snap.rs        拖拽吸附控制器
│  │   src/daemon/ipc.rs         管道服务 + AutomationRunner 等价
│  │   src/daemon/overlay_bridge.rs 生成 OverlayMsg
│  │   src/settings/mod.rs       eframe App（10 页签）
│  │   src/settings/tabs/*.rs    每页签一个模块
│  └─ loop-cli/                  bin: loop.exe
│      src/main.rs               clap List/Run/Launch + --json
│      src/client.rs             管道客户端
│      src/format.rs             表格/tab 输出
├─ assets/                       图标（ico/png）
└─ tests/                        工作区级集成测试（可选）
```

## 4. Cargo 依赖（版本策略）

**规则**：文档写主版本；执行者用 `cargo add <crate>@^<major>` 解析实际版本并提交 `Cargo.lock`；若小版本 API 有差异以 `cargo doc --open` 为准，不替换 crate（换 crate 必须在本文件「平台差异表」登记）。

workspace `Cargo.toml`：

```toml
[workspace]
resolver = "3"
members = ["crates/loop-core", "crates/loop-win", "crates/loop-app", "crates/loop-cli"]

[workspace.package]
version = "0.1.0"
edition = "2024"
rust-version = "1.85"
license = "GPL-3.0-only"

[workspace.dependencies]
serde = { version = "1", features = ["derive"] }
serde_json = "1"
uuid = { version = "1", features = ["v4", "serde", "fast-rng"] }
thiserror = "2"
anyhow = "1"
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter"] }
tracing-appender = "0.2"
windows = "0.61"
tiny-skia = "0.11"
eframe = { version = "0.31", default-features = false, features = ["glow", "default_fonts"] }
rfd = "0.15"
tokio = { version = "1", features = ["rt-multi-thread", "net", "sync", "time", "macros", "io-util"] }
clap = { version = "4", features = ["derive"] }
parking_lot = "0.12"
```

`loop-win` 的 windows features（缺哪个按编译错误和 `cargo doc` 补，但下列先全开）：

```toml
windows = { workspace = true, features = [
  "Win32_Foundation",
  "Win32_UI_WindowsAndMessaging",
  "Win32_UI_Input_KeyboardAndMouse",
  "Win32_UI_Shell",
  "Win32_UI_HiDpi",
  "Win32_Graphics_Dwm",
  "Win32_Graphics_Gdi",
  "Win32_System_Threading",
  "Win32_System_LibraryLoader",
  "Win32_System_SystemServices",
  "Win32_System_Registry",
  "Win32_System_Com",
  "Win32_System_IO",
  "Win32_System_Pipes",
  "Win32_System_ProcessStatus",
  "Win32_System_Variant",
  "Win32_System_Ole",
] }
```

- `eframe`、`rfd` 仅 `loop-app`；`tiny-skia`、`windows` 仅 `loop-win`/`loop-app`/`loop-cli`（CLI 只需要管道客户端，可只用 `tokio` 或 `std` 的 `File` 打开管道）。
- 依赖「最小可信」：禁止引入 UI 框架以外的重型依赖（如 tauri、Qt 绑定）。新增依赖需登记。

## 5. 公共接口契约（必须实现的名字/签名）

> 类型可加 `#[derive(Debug, Clone, PartialEq)]`；错误用 `thiserror`；应用层用 `anyhow` + `.context()`。
> 字段/JSON 细节见 `03-data-model.md`（正式版，含主代理裁决附录）；算法见 `04-core-engine.md`；输入/UI 见 `05-input-ui.md`；协议见 `06-automation-cli.md`。

### 5.1 `loop-core::geom`

```rust
#[derive(Copy, Clone, Debug, PartialEq, Default)] pub struct Point { pub x: f64, pub y: f64 }
#[derive(Copy, Clone, Debug, PartialEq, Default)] pub struct Size  { pub width: f64, pub height: f64 }
#[derive(Copy, Clone, Debug, PartialEq, Default)] pub struct Rect  { pub origin: Point, pub size: Size }
pub struct Edges(u8); // TOP|BOTTOM|LEFT|RIGHT；contains/insert/remove/all/empty/subtract
impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self;
    pub fn min_x(&self)->f64; pub fn max_x(&self)->f64; pub fn min_y(&self)->f64; pub fn max_y(&self)->f64;
    pub fn mid_x(&self)->f64; pub fn mid_y(&self)->f64; pub fn center(&self)->Point; pub fn area(&self)->f64;
    pub fn is_finite(&self)->bool;
    pub fn contains(&self, p: Point)->bool;            // 含边界
    pub fn contains_rect(&self, r: Rect)->bool;
    pub fn intersects(&self, other: Rect)->bool;       // 面积>0 的交集
    pub fn intersection(&self, other: Rect)->Rect;     // 无交集→零矩形（语义见 04）
    pub fn inset(&self, edges: Edges, amount: f64)->Rect;
    pub fn inset_xy(&self, dx: f64, dy: f64)->Rect;
    pub fn padding(&self, edges: Edges, amount: f64)->Rect; // 向外扩展/收缩（精确语义见 04）
    pub fn approx_eq(&self, other: &Rect, tol: f64)->bool;
    pub fn approx_eq_size(&self, s: Size, tol: f64)->bool;
    pub fn push_inside(&self, bounds: Rect)->Rect;
    pub fn edges_touching(&self, bounds: Rect)->Edges;
    pub fn normalized(&self, bounds: Rect)->Rect;
}
```

### 5.2 `loop-core::direction` / `loop-core::action`

```rust
pub enum WindowDirection { NoAction, NoSelection, Maximize, /* … 全部变体见 03 … */ }
impl WindowDirection {
    pub fn raw(self)->&'static str;
    pub fn automation_key(self)->String;               // NoAction -> "none"
    pub fn matching(name:&str)->Option<Self>;
    pub fn frame_multiply_values(self)->Option<Rect>;
    pub fn is_no_op(self)->bool; pub fn will_change_screen(self)->bool;
    pub fn switches_desktop(self)->bool; pub fn will_change_space(self)->bool;
    pub fn will_adjust_size(self)->bool; pub fn will_shrink(self)->bool; pub fn will_grow(self)->bool;
    pub fn will_move(self)->bool; pub fn will_focus_window(self)->bool;
    pub fn needs_window(self)->bool; pub fn will_center(self)->bool; pub fn is_customizable(self)->bool;
    pub fn opposite(self)->Option<WindowDirection>;
    pub fn has_target_frame(self)->bool; pub fn has_radial_menu_angle(self)->bool;
    pub fn should_fill_radial_menu(self)->bool;
    pub fn focus_direction(self)->Option<NavDirection>;
    pub fn space_destination(self)->Option<SpaceDestination>;
    pub fn is_runnable_on_its_own(self)->bool;
    pub fn stash_edge(self)->Option<StashEdge>;
}
pub struct WindowAction { pub id: Uuid, pub direction: WindowDirection, pub name: Option<String>, /* … 全字段见 03 … */ }
impl WindowAction {
    pub fn new(direction: WindowDirection)->Self;
    pub fn no_selection()->Self;                       // 全局固定 UUID (OnceLock)
    pub fn get_name(&self, resolve: &dyn Fn(Uuid)->Option<WindowAction>)->String;
    pub fn fill_defaults(&mut self);
    pub fn will_manipulate_existing_frame(&self)->bool;
    pub fn allows_rapid_repeat(&self)->bool;
    pub fn allows_repeated_selection(&self)->bool;
    pub fn is_inner_padding_applicable(&self)->bool;
    pub fn force_proportional_frame_on_screen_change(&self)->bool;
    pub fn with_id(&self, id: Uuid)->Self;
    pub fn detached(&self)->Self;
    pub fn radial_menu_angle(&self, normalized_target: Rect)->Option<f64>;
}
```

### 5.3 `loop-core::frame` / `padding`

```rust
pub struct PaddingConfiguration { pub window: f64, pub external_bar: f64, pub top: f64, pub bottom: f64, pub right: f64, pub left: f64, pub configure_screen_padding: bool }
impl PaddingConfiguration {
    pub fn total_top_padding(&self)->f64;
    pub fn apply_to_bounds(&self, bounds: Rect)->Rect;
    pub fn apply_to_window(&self, frame: Rect, padded_bounds: Rect, action:&WindowAction, props: Option<&ResolvedProps>)->Rect;
}
pub struct ResolvedProps { pub frame: Rect, pub is_resizable: bool, pub is_fullscreen: bool }
pub struct ComputedFrame { pub raw: Rect, pub normalized: Rect, pub padded: Rect }
pub struct ResizeContext { /* 字段与语义见 04 §3：window_id, screen_id, bounds, padding, padded_bounds, action, parent_action, cached_target_frame, needs_recompute, sides_to_adjust, last_applied_frame, resolved_props, resolved_record, cycle_coordinator, initial_mouse */ }
impl ResizeContext {
    pub fn new(window: Option<WindowId>, initial_frame: Option<Rect>, bounds: Rect, padding: PaddingConfiguration, action: WindowAction, parent: Option<WindowAction>, initial_mouse: Point)->Self;
    pub fn set_screen(&mut self, screen_id: Option<ScreenId>, bounds: Rect, padding: PaddingConfiguration);
    pub fn set_action(&mut self, action: WindowAction, parent: Option<WindowAction>);
    pub fn refresh(&mut self, props: Option<ResolvedProps>, record: Option<ResolvedRecord>);
    pub fn commit_window_target(&mut self, window: Option<WindowId>, props: Option<ResolvedProps>, record: Option<ResolvedRecord>, base_frame: Option<Rect>);
    pub fn get_target_frame(&mut self)->ComputedFrame;
    pub fn derived(&self, action: WindowAction, bounds: Rect)->ResizeContext;
    pub fn propose_cycle_action(&mut self, in_cycle: &WindowAction, restart: bool, mode: CycleMode)->Option<CycleProposal>;
    pub fn commit_cycle_action(&mut self, proposal: CycleProposal, in_cycle: &WindowAction)->Option<WindowAction>;
}
pub fn compute_frame(ctx: &mut ResizeContext)->(Rect, Option<Edges>); // ≡ WindowFrameResolver.getFrame
```

### 5.4 `loop-core` 其余模块

```rust
pub struct WindowRecords { /* key: WindowId */ }
impl WindowRecords {
    pub fn record_first_if_needed(&mut self, id: WindowId, frame: Rect);
    pub fn record(&mut self, id: WindowId, frame: Rect, action: &WindowAction, screen_bounds: Rect, padding: &PaddingConfiguration);
    pub fn remove_last(&mut self, id: WindowId);
    pub fn get_last_action(&self, id: WindowId)->Option<WindowAction>;
    pub fn get_current_action(&self, id: WindowId)->Option<WindowAction>;
    pub fn get_initial_frame(&self, id: WindowId)->Option<Rect>;
    pub fn erase(&mut self, id: WindowId);
    pub fn should_store_as_final_frame(action: &WindowAction)->bool;
}
pub struct CycleProgressStore;
pub struct CycleActionCoordinator;
// automation（见 06）
pub enum LoopRoute { List(LoopListSubject), Run(LoopTarget) }
pub enum LoopTarget { Action(String), Binding { kind: LoopBindingKind, id: String } }
pub struct LoopTargetOptions { pub window_id: Option<u32>, pub bundle_id: Option<String>, pub screen_id: Option<u32> }
pub fn kebab_case(s: &str)->String;
```

### 5.5 `loop-win` 关键 API

```rust
pub fn enable_per_monitor_v2();
pub struct WinWindow { pub hwnd: HWND }            // Copy, Eq, Hash; fn id(&self)->WindowId
pub fn list_top_level_windows() -> Vec<WinWindow>;
pub fn foreground_window() -> Option<WinWindow>;
pub fn window_at_point(point: Point) -> Option<WinWindow>;
// WindowRegistry（daemon 拥有）：协议 u32 id ↔ HWND 映射；id 从 1 递增且不复用
pub struct WindowRegistry; // id_of(hwnd)->u32, hwnd_of(id)->Option<HWND>, on_destroyed(hwnd)
pub fn visible_frame(hwnd: HWND) -> anyhow::Result<Rect>;   // DWM extended bounds，失败回退 GetWindowRect
pub fn window_rect(hwnd: HWND) -> anyhow::Result<Rect>;
impl WinWindow {
    pub fn process_id(&self)->u32; pub fn process_path(&self)->Option<PathBuf>;
    pub fn title(&self)->String; pub fn is_minimized(&self)->bool; pub fn is_maximized(&self)->bool;
    pub fn is_visible(&self)->bool; pub fn is_cloaked(&self)->bool; pub fn is_resizable(&self)->bool;
    pub fn is_fullscreen(&self)->bool; pub fn is_own_window(&self)->bool;
    pub fn props(&self)->ResolvedProps;
    pub fn set_frame(&self, visible: Rect)->anyhow::Result<Rect>;   // 换算 + SetWindowPos；返回实际 visible frame
    pub fn minimize(&self)->anyhow::Result<()>; pub fn restore(&self)->anyhow::Result<()>;
    pub fn maximize(&self)->anyhow::Result<()>; pub fn close(&self)->anyhow::Result<()>;
    pub fn hide_minimize_all_siblings(&self)->anyhow::Result<()>;
    pub fn toggle_fullscreen_borderless(&self)->anyhow::Result<()>;
    pub fn focus(&self)->anyhow::Result<()>;
    pub fn corner_radius(&self)->Option<u32>;
}
pub struct MonitorInfo { pub id: u32, pub name: String, pub frame: Rect, pub work_area: Rect, pub is_main: bool, pub dpi: u32 }
pub fn list_monitors() -> Vec<MonitorInfo>;
pub fn monitor_from_window(hwnd: HWND) -> Option<MonitorInfo>;
pub fn monitor_from_point(p: Point) -> Option<MonitorInfo>;
pub fn primary_monitor() -> MonitorInfo;
pub enum HookEvent { Key { down: bool, vk: u16, scan: u16, extended: bool, injected: bool, repeat: bool },
                     MouseMove { pt: Point, injected: bool },
                     MouseButton { down: bool, button: MouseButton, pt: Point, injected: bool } }
pub enum Decision { Pass, Swallow }
pub struct InputHook;      // spawn(handler, snapshot_provider) -> handle
pub enum OverlayMsg { ShowRadial(RadialState), ShowPreview(PreviewState), HideRadial, HidePreview, HideAll, SetStyle(StyleSnapshot) }
pub fn spawn_overlay_thread(rx: Receiver<OverlayMsg>) -> JoinHandle<()>;
pub fn spawn_pipe_server(handler: impl Fn(PipeRequest) + Send + 'static);
pub fn send_request(req: &str) -> anyhow::Result<String>;
pub fn set_autostart(enabled: bool, exe: &Path) -> anyhow::Result<()>;
pub fn register_loop_url_scheme(exe: &Path) -> anyhow::Result<()>;
pub fn accent_color_argb() -> u32;
```

## 6. Win32 API 映射表（源 → Win）

| 源（macOS） | Windows 实现（windows-rs） |
|---|---|
| `CGWindowListCopyWindowInfo` / `AXUIElement` | `EnumWindows` + `GetWindowLongW(GWL_EXSTYLE)` + `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS / DWMWA_CLOAKED)` + `IsWindowVisible` + `GetWindowThreadProcessId` |
| `AXUIElement` frame | `visible_frame()` = DWM extended bounds；失败回退 `GetWindowRect` |
| `AXUIElement` setFrame | `window_rect` 与 `visible_frame` 差值换算后 `SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER \| SWP_NOACTIVATE)`；最大化/最小化先 `ShowWindow(SW_RESTORE)` |
| `AXUIElement` isResizable | `GetWindowLongW(GWL_STYLE) & WS_THICKFRAME != 0`（见 04 §13） |
| `AXUIElement` minimized | `IsIconic(hwnd)`；切换 `ShowWindow(SW_MINIMIZE / SW_RESTORE)` |
| `AXUIElement` fullScreen | 启发式（04 §13）：visible_frame ≈ monitor.rcMonitor（±2px）且无 WS_CAPTION，或 `IsZoomed` 且覆盖满屏 |
| `app.hide()` | 无对应：`.hide` = 按 PID 最小化全部顶层可见窗口（差异表 W-01） |
| `NSWindow.performClose` | `PostMessageW(hwnd, WM_CLOSE, 0, 0)` |
| `NSRunningApplication.activate` / 强制前台 | `ShowWindowAsync(SW_RESTORE)`（若最小化）+ 强制前台序列（04 §13 第 14 条） |
| `NSScreen.screens` / frame | `EnumDisplayMonitors` + `GetMonitorInfoW(MONITORINFOEXW)`（rcMonitor / rcWork） |
| `NSScreen.main` / screenWithMouse | `MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY)` / `MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)` |
| `CGEventTap` 全局键鼠 | `SetWindowsHookExW(WH_KEYBOARD_LL / WH_MOUSE_LL, …)`（同线程消息泵）；忽略 `LLKHF_INJECTED`/`LLMHF_INJECTED` 事件 |
| `CGWarpMouseCursorPosition` | `SetCursorPos(x, y)` |
| `CGEvent` 鼠标位置 | `GetCursorPos` |
| `NSHapticFeedbackManager` | 空实现 |
| 浮层 `NSPanel`（screenSaver 级） | `CreateWindowExW(WS_EX_LAYERED \| WS_EX_TRANSPARENT \| WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE \| WS_EX_TOPMOST, "LoopOverlay", …)` + `ShowWindow(SW_SHOWNOACTIVATE)` + `SetWindowPos(HWND_TOPMOST, …, SWP_NOACTIVATE\|SWP_SHOWWINDOW)` |
| 透明绘制（SwiftUI） | `tiny-skia` → 预乘 BGRA → `CreateDIBSection` → `UpdateLayeredWindow(ULW_ALPHA, BLENDFUNCTION{AC_SRC_OVER,0,255,AC_SRC_ALPHA})` |
| `MenuBarExtra` | `Shell_NotifyIconW(NIM_ADD)` + 隐藏消息窗口 + `TrackPopupMenuEx` |
| `CGDirectDisplayID` | `HMONITOR as u32`（会话内稳定，差异表 W-06） |
| `Space` / Mission Control | §8 虚拟桌面 |
| `Defaults`（UserDefaults） | `%APPDATA%\Loop4Win\settings.json`；写 `.tmp` 再 `MoveFileExW(MOVEFILE_REPLACE_EXISTING)`；监听线程 500ms 轮询 mtime+len+hash |
| `loop://` URL scheme | `HKCU\Software\Classes\loop`（`"URL:Loop Protocol"`、`"URL Protocol"=""`、`shell\open\command`=`"<exe>" "%1"`）；daemon 解析 argv 中的 `loop://…` 转发 |
| 登录项 `SMAppService` | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 值 `Loop` = `"<Loop4Win.exe>" --daemon --start-hidden` |
| `NSWorkspace.frontmostApplication` | `GetForegroundWindow()` → `GetWindowThreadProcessId` |

## 7. 关键平台实现细节

### 7.1 启动顺序（daemon）

1. **任何窗口/坐标 API 之前**：`enable_per_monitor_v2()`（`SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)`）。
2. 日志初始化（`%LOCALAPPDATA%\Loop4Win\logs\loop.log`，按天滚动 + 启动清理 >7 天；`RUST_LOG` 默认 `loop_app=info,loop_win=warn`）。
3. 单实例互斥体；失败则退出（若 argv 有 `loop://` 或 `reload` 之类，先尝试经管道转发再退出）。
4. 读取配置 `%APPDATA%\Loop4Win\settings.json`；不存在 → 落盘默认配置；解析失败 → 备份 `settings.json.bad-<ts>` 并用默认值（写日志）。
5. 启动 overlay 线程 → 起 hook 线程（在 hook 线程装 WinEvent hook 或单开事件线程）→ 起配置监听 → 起 IPC 服务 → 托盘图标。
6. 进入协调器事件循环。

### 7.2 可见矩形换算（D5）

```
window_rect  = GetWindowRect(hwnd)                                // 含不可见边框
visible_rect = DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS) // 失败 → visible_rect = window_rect
dx = window_rect.x - visible_rect.x;  dy = window_rect.y - visible_rect.y
dw = window_rect.w - visible_rect.w;  dh = window_rect.h - visible_rect.h
设置可见目标 T：
    SetWindowPos(hwnd, None, T.x - dx, T.y - dy, T.w + dw, T.h + dh, SWP_NOZORDER|SWP_NOACTIVATE)
```
每次设置前重读两侧矩形（窗口可能换 DPI/样式）。`visible_frame` 结果必须为有限正尺寸，否则返回错误。

### 7.3 动作应用

见 `04-core-engine.md` §6（源 `WindowEngine`）：restore-maximized → record → target = `context.get_target_frame().padded` → size-first 或 size-then-move → 重读 visible_frame 核对（tol 2px，最多 2 次设置 + 跨屏 25ms 延迟重试）→ 尺寸约束修正 `anchored_frame` → post-record/undo 出栈 → 更新 context.last_applied_frame → stash 通知。

### 7.4 事件与钩子

- `SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_DESTROY, OUTOFCONTEXT)` → `DaemonMsg::WindowDestroyed(WindowId)`（清 records/全屏状态/cycle 进度/stash）。
- `EVENT_SYSTEM_FOREGROUND` → 更新前台快照 + stash hover 检查触发。
- 拖拽吸附（P1）：`EVENT_SYSTEM_MOVESIZESTART/MOVESIZEEND` 或协调器收到 `WH_MOUSE_LL` 左键按下后跟进光标移动（05 §6）；结束事件触发吸附动作应用。
- 钩子线程：`SetWindowsHookExW(WH_KEYBOARD_LL, …)` + `SetWindowsHookExW(WH_MOUSE_LL, …)` + `GetMessageW` 泵；回调只发 `try_send`（容量 1024；满则计数丢弃并日志）并依据 `HookSnapshot` 返回吞/放行。看门狗：协调器每 5s 检查钩子线程心跳（`AtomicU64` 计数），超过 10s 未跳则 `DaemonMsg::RestartHooks`（重建钩子线程）。
- 修饰键左右区分：`VK_LCONTROL/VK_RCONTROL/VK_LSHIFT/VK_RSHIFT/VK_LMENU/VK_RMENU/VK_LWIN/VK_RWIN`；`side_dependent_trigger_key=false` 时折叠为通用集合。
- 吞键：命中的 keybind 序列的按下与对应抬起要吞掉（返回 1），其余放行。

### 7.5 浮层

- 两个常驻分层窗口（径向菜单、预览）或按需创建；`WS_EX_TRANSPARENT` 点击穿透 + `WS_EX_NOACTIVATE`；`ShowWindow(SW_SHOWNOACTIVATE)`。
- 每帧：`tiny-skia::Pixmap`（预乘 RGBA）→ 转 BGRA 预乘 → `UpdateLayeredWindow`（位置/尺寸用目标矩形，或窗口固定 180×180 局部绘制并把窗口移到鼠标中心）。
- 不要每帧重建窗口；只在尺寸/位置变化时 `SetWindowPos`。隐藏用 `ShowWindow(SW_HIDE)`。

## 8. 虚拟桌面（Space 语义）

- `switch_to_next_space` / `previous`：`SendInput` 发 `Win+Ctrl+Right/Left`（顺序：LWIN↓、LCONTROL↓、方向键↓、方向键↑、LCONTROL↑、LWIN↑；方向键带 `KEYEVENTF_EXTENDEDKEY`）。daemon 必须忽略自己注入的事件（INJECTED 标志），且注入时 `HookSnapshot` 暂停触发。
- `switch_to_spaceN`：要求枚举桌面 → 通过 COM `IVirtualDesktopManagerInternal`（`ImmersiveShell`）手动声明 vtable（IID 依 Windows build 变化，做成可覆盖常量表）；不可用时返回 `failed`/no-op 并记入差异表。
- `moveToSpaceN`/`nextSpace`/`previousSpace`：`IVirtualDesktopManager::MoveWindowToDesktop(hwnd, guid)`（需桌面 GUID 列表同上）；退化路径 = 模拟 `Win+Ctrl+Shift+←/→` 重复；无法精确定位时返回 `failed`。全部集中在 `loop-win::vdesk`，可单独测试与降级。
- 首次实现（P0）允许只保证 next/previous 切换（热键模拟），其余登记为待办（P1 补 COM）。

## 9. 平台差异登记表（初始；实现时只增不改）

| ID | 项 | macOS 行为 | Windows 行为 | 原因 |
|---|---|---|---|---|
| W-01 | `.hide` | 隐藏整个 App | 最小化该 PID 所有顶层可见窗口 | 无 app hide API |
| W-02 | `.fullscreen` | 原生全屏空间 | 无边框全屏（去边框覆盖显示器）；不保证对游戏有效/可逆 | Win32 无统一全屏 |
| W-03 | 触控板手势 | MultitouchSupport 私有框架 | P2（Raw Input）；P0 开启 `enableGestures` 时忽略并日志 | 平台差异 |
| W-04 | 窗口动画 | `setFrameAnimated` 逐帧 | P2；`animateWindowResizes` 仅记录不生效 | 成本 |
| W-05 | 默认 triggerKey | `fn` | `RAlt`（首次向导可改 F24/自定义；见 09 U-01/U-13） | Windows 无 fn 扫描码 |
| W-06 | 屏幕 ID | CGDirectDisplayID 跨会话稳定 | HMONITOR（u32，会话内稳定） | API 差异 |
| W-07 | 自动化 windowID | CGWindowID | **WindowRegistry 分配的稳定 u32 id**（hwnd 不进入协议；见 06 §15 裁决 10） | API 差异 |
| W-08 | 自动化 bundleID | bundle identifier | exe 完整路径（小写）；CLI 选项 `--bundle-id`（`--app` 为隐藏别名）匹配完整路径或 exe 文件名 | API 差异 |
| W-09 | 权限 | Accessibility 授权 | 无；受 UIPI 限制（不能操作提权窗口） | 平台模型 |
| W-10 | `ignoreNotch`/`suppressMissionControlOnTopDrag`/`respectStageManager`/`stageStripSize` | 有语义 | 不进 v1 JSON（忽略） | 无对应 |
| W-11 | hapticFeedback | 触觉反馈 | 忽略（键保留、行为空） | 无对应 |
| W-12 | 配置文件位置/格式 | Defaults + iCloud | `%APPDATA%\Loop4Win\settings.json`，camelCase 同名键，不做字节兼容 | 见 D7 |
| W-13 | `stashedFrame` 基准 | 用 raw 展开帧算露出量 | 统一用 padded 帧（04 裁决 B-4） | 修复源不一致 |
| W-14 | CLI 可执行校验 | 要求 `/usr/local/bin/loop` 符号链接存在，否则 `unavailable` | 无此限制，任意同用户 `loop.exe` 可连 daemon（06 §15 裁决 3） | 平台差异 |
| W-15 | 自动化窗口/屏幕 id | CGWindowID / CGDirectDisplayID | WindowRegistry 的 u32 / `HMONITOR as u32`（06 §15 裁决 10、11） | API 差异 |
| W-16 | `fillAvailableSpace` 负候选 | 允许入选 | 过滤 `width<=0 \|\| height<=0` 的候选（04 裁决 B-3） | 修复源缺陷 |
| W-17 | 方向焦点导航 `.top` 判定 | 两处源码 y 比较相反 | 统一窗口中心向量判定（04 裁决 B-5） | 修复源不一致 |
| W-18 | `triggerDelay` 生效阈值 | 运行时 `>0.1`、设置页 `!=0` 不一致 | 统一 `>0`（05 裁决 1/2） | 修复源不一致 |
| W-19 | 拖拽吸附顶部内缩 | `topInset = max(menubarHeight/2, inset)` | `topInset = inset`（无 menubar） | 05 裁决 14 |
| W-20 | 系统快捷键强制关闭 Loop | 依赖 macOS 系统快捷键清单 | 不实现 | 05 裁决 18 |
| W-21 | 径向菜单单方向槽 | 外环分支提前 return（缺陷） | 修复：外环选中该唯一方向槽 | 05 裁决 12 |
| W-22 | 屏幕排序坐标系 | `ScreenOrder` 假定 y 向上（输入前已 flipY） | 全系统 y 向下重写排序/方向选择（03 裁决 1） | 统一坐标 |
| W-23 | 键位匹配主键 | CGKeyCode/VK | 物理扫描码 + extended；VK 兜底/显示名（09 U-03） | IME/布局无关 |
| W-24 | 默认 trigger + 首次向导 | fn；无向导 | `RAlt`；Onboarding 4 步（09 U-01/U-13） | Win 习惯 |
| W-25 | 设置窗口页签 | 10 页签（含 Icon/Accent Color） | 8 页签 | 09 U-12 |
| W-26 | `previewBackgroundEnableBlur` | 毛玻璃 | 忽略（日志一次） | 分层窗口限制（09 U-11） |
| W-27 | 系统动画关闭 | 无对应 | 径向菜单/预览立即动作 | 09 U-11 |
| W-28 | 右键拖拽径向手势 | 无 | P2 可选，默认关（`rightDragGesture`） | 09 U-04 |
| W-29 | 系统快捷键冲突提示 | 无 | Windows 保留组合表警告 | 09 U-02/U-10 |
| W-30 | 全屏恢复 | 系统空间自动 | 自存 placement/style/exStyle/topmost 并恢复 | 09 U-06 |
| W-31 | 高对比度 | 无 | 预览 alpha 0.35 / 选中描边 3px | 09 U-17 |
| W-32 | 命名管道模块与 `spawn_pipe_server` 签名 | 02 §3/§5.5：`loop-win/src/pipe.rs`，`spawn_pipe_server(handler: impl Fn(PipeRequest) + Send + 'static)` | 模块为 `loop-win/src/ipc.rs`；`spawn_pipe_server(handler: impl Fn(String) -> String + Send + Sync + 'static) -> anyhow::Result<()>`，另有 `send_request_to`/`spawn_pipe_server_named`；请求以 `request + "\n"` 分帧，服务端写完响应即关闭管道，客户端读到 EOF 为响应结束 | 需把 JSON 响应文本交回管道层并允许测试替换管道名（06 §2.6 推荐做法） |
| W-33 | 命名管道 ACL / 对端校验 | 06 §2.6 建议：显式仅当前用户 ACL（`D:P(A;;GA;;;<userSID>)`）或 `GetNamedPipeClientProcessId` + `TokenUser` 校验（对应 macOS `0600` + `getpeereid`） | 未设显式安全描述符，也无对端 UID 校验；使用 tokio `ServerOptions::new().first_pipe_instance(true)` 默认 DACL | P0 未加固（同机其他用户理论上可打开管道）；按 06 §2.6 留作后续加固 |
| W-34 | 按键触发的绑定标识 | `WindowAction.id`（`Uuid`）标识触发的绑定/动作 | `InputOutcome::{OpenLoop,ChangeSelection}` 等携带 `keybind_index: Option<usize>`（`HookSnapshot::keybinds` 下标）；`HookSnapshot::keybind(index)` 取回 `Keybind`，动作仍带 `Uuid`（`Keybind::resolved_action`） | `loop-app` 不直接依赖 `uuid`（02 §4 最小依赖）；下标在同一快照内唯一，行为等价 |
| W-35 | `ResizeContext` 在动作应用路径上不跨动作复用 | `WindowEngine` 持有并使用同一个 `ResizeContext`（`cached_target_frame`/`last_applied_frame`/`resolved_props` 跨动作累积，04 §3/§6） | 协调器会话保留 `session.context`（coordinator.rs `apply_current_action`），但 `WindowApplier::apply` → `daemon/apply.rs::apply_action` 每次动作用 `compute_padded_target_frame` 新建局部 `ResizeContext` 计算目标帧，且不回写 `last_applied_frame`/`resolved_props`（apply.rs 注释明确「为下一动作重建」）；应用后由协调器按 `records.resolved()` 重新 `refresh` 会话 context | 状态只在协调器线程并由 `WindowRecords` + 每次重读实际帧驱动，避免缓存过期；帧计算结果一致 |
| W-36 | `moveCursorWithWindow`（04 §6.11 步骤 11） | 动作后光标随窗口移动（`CGWarpMouseCursorPosition`，02 §6 映射 `SetCursorPos`） | 不实现：`crates/` 无任何 `SetCursorPos` 调用，`loop-win` 未暴露光标移动 API；apply.rs 在该步骤处注明跳过 | 平台层未提供该 API；不影响窗口几何，光标留在原处 |
| W-37 | 模块布局偏差（B2/B3 实现） | 02 §3/§5.5：`loop-win::WindowRegistry` 顶层类型、`loop-app/src/daemon/ipc.rs` 内含 AutomationRunner 等价、`loop-cli/src/{client,format}.rs` | `WindowRegistry` 在 `loop-win::win_ops::utils::window_registry`（`lib.rs` 未 re-export）；AutomationRunner 等价与目录构建拆到 `loop-app/src/daemon/runner.rs`（`daemon/ipc.rs` 只做管道消息转发与超时）；`loop-cli` 为单文件 `src/main.rs`，用 `std::fs::File` 自实现管道客户端、不依赖 `loop-win`（§4 允许） | 按文件体量拆分；公共名称与协议行为不变 |
## 10. 风险与对策

| 风险 | 影响 | 对策 |
|---|---|---|
| 最大化窗口 SetWindowPos 无效 | 动作失败 | 先检查 `IsZoomed`/`IsIconic` → `ShowWindow(SW_RESTORE)`；设置后核对，最多重试 2 次 |
| 应用最小尺寸/比例约束 | 不贴边、漂移 | 移植 `anchored_frame`（04 §6.7）；依赖结果校正 |
| 混合 DPI 多屏 | 坐标错位 | PerMonitorV2 + 全物理像素；禁止混用逻辑坐标 |
| UWP/WinUI 窗口（ApplicationFrameWindow） | 边框/尺寸异常 | DWM extended bounds；真机测试记事本/计算器/终端 |
| 前台锁（SetForegroundWindow 被拒） | focus 失败 | 04 §13 第 14 条的强制前台序列 |
| 低级钩子超时（LowLevelHooksTimeout 默认 300ms） | 键盘卡顿/钩子丢失 | 回调只 try_send + 查快照；5s 心跳 watchdog 重建钩子 |
| 管理员窗口 | 无法控制 | README 注明 UIPI；不自动提权 |
| 长按重复触发 cycle 过快 | 连跳 | repeat 仅对 `allows_rapid_repeat` 动作生效（01 §2） |
| 多实例/管道竞态 | 双份钩子 | daemon 互斥体；IPC 服务绑定唯一管道名 |
| 配置热重载与正在保存冲突 | 读到半截 JSON | 写入端 `.tmp` + 原子替换；监听端解析失败重试 200ms 后再决定回退 |

## 11. 安全与隐私

- P0 无网络请求；更新器（P2）默认关闭。
- 日志只记录 hwnd、exe 名、动作、坐标；**不记录**键盘文本、剪贴板，不读取剪贴板。
- 钩子仅匹配配置，不落盘按键序列。
- 配置/日志位于用户目录，继承默认 ACL。
