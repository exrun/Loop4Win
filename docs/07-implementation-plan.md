# 07 — 实施计划与验收主清单（Checkbox · 并行泳道）

> 依据：`00`（范围/ADR）、`01`（行为基线）、`02`（架构契约/接口签名/差异表）、`03`/`04`/`05`/`06`（详细规格+主代理裁决）、`09`（Windows 操作习惯适配 UX 规格 U-01…U-17）。
> 本文件是**唯一验收台账**：每个任务、每个门禁都可打勾。

## 0. 勾选规则（强制）

- 状态：`[ ]` 未开始/未通过；`- [x]` 完成并通过验收；`- [!]` 阻塞（**必须在同任务下写一行** `阻塞：<原因>；已尝试：<…>`）。
- 勾选 `- [x]` 前必须把「验收命令」的输出摘要写入 `docs/PROGRESS.md`（任务 ID、命令、结果、时间）。
- 一个任务的**所有** checkbox 都勾上才算完成；未通过的任务不得勾。
- 禁止跳过门禁：批次门禁未全勾，下游泳道不得开写。
- 文档冲突时的优先级（见 `08` §1）：正式文档（含裁决附录与 `09`）> `drafts/` 草稿 > 源 Swift > 直觉。

---

## 1. 并行执行协议（多智能体）

### 1.1 角色

| 角色 | 职责 | 允许写 |
|---|---|---|
| **Coordinator**（1 个） | 跑门禁命令、合并与修复编译冲突、维护 `docs/PROGRESS.md`、裁决 BLOCKER、勾选门禁 checkbox | `docs/PROGRESS.md`、根配置（`Cargo.toml` 等）；不直接改业务模块（除非修 merge 冲突） |
| **Worker**（每泳道 1 个） | 只做本批次分配给该泳道的任务；只写自己的文件 | 仅本泳道文件清单内文件 + PROGRESS 对应行 |
| **UX Worker**（可选） | 负责 `09` 的 U 项落地与验收 | 分配给它的任务对应文件 |

### 1.2 规则

1. **文件所有权**：同一批次内不同泳道不得写同一个文件（见各批次「泳道文件」）。跨文件依赖按 `02 §5` 的**冻结签名**写；编译错误若来自他人未完成文件，允许暂时存在，由 Coordinator 在门禁时统一跑通。
2. **接口冻结**：`02 §5` 的公共名称/签名在实现中不得改；必须改时 → Worker 在 PROGRESS 写 `BLOCKER: signature change request <模块>`，由 Coordinator 先改 `02` 再放行。
3. **交付报告**（Worker 结束时返回）：`DONE <任务ID列表>` + 每个任务的「验收命令输出摘要」+ `BLOCKERS:`。
4. **失败策略**：同一任务修 3 轮仍失败 → 标 `- [!]`，写阻塞行，交还 Coordinator；不得无限尝试。
5. **合并门禁**：每个批次结束由 Coordinator 顺序跑：`cargo fmt --all --check` → `cargo clippy --workspace --all-targets -- -D warnings` → `cargo test --workspace` → 该批次 DoD；全绿才勾门禁。
6. **进度同步**：Worker 不 poll 其他泳道；只按批次顺序推进。

### 1.3 批次与泳道总览

| 批次 | 前置门禁 | 泳道（可并行） | 任务 |
|---|---|---|---|
| B0 | — | 单泳道（Coordinator） | M0-1…M0-5 |
| B1a | B0 | 单泳道（顺序） | M1-1 → M1-2 → M1-3 → M1-4 → M1-15 |
| B1b | B1a | L1 配置/绑定/自动化；L2 帧/记录/Stash；L3 循环/排序/吸附 | M1-5,6,14 ｜ M1-7,8,9,13 ｜ M1-10,11,12 |
| B2 | B1 门禁 | L1 钩子/事件/桌面；L2 窗口/显示器/单实例；L3 窗口操作/焦点；L4 浮层/托盘/注册表 | M2-6,7,8 ｜ M2-1,2,3,11 ｜ M2-4,5 ｜ M2-9,10,12 |
| B3 | B2 门禁 | 预步骤 M3-1（Coordinator）→ L1 会话；L2 输入；L3 执行/浮层；L4 IPC/CLI | M3-2,5,8 ｜ M3-3,4 ｜ M3-6,7 ｜ M3-9,10 |
| B4 | B3 门禁 | L1 窗口行为补齐；L2 开关/热重载/UIPI；L3 回归脚本/文档 | M4-1,2,3,5 ｜ M4-4,6,9 ｜ M4-7,8 |
| B5 | B4 门禁 | L1 设置窗口；L2 托盘/向导/校验；L3 系统集成 | M5-1,7 ｜ M5-2,8,10 ｜ M5-3,4,5,6 |
| B6 | B5 门禁 | 按需（P2） | M6-1…M6-6 |

---

## 2. 批次 0 — 脚手架

### M0-1 workspace 与依赖
- [x] 按 `02 §3/§4` 创建 `Cargo.toml`（4 members：`loop-core` / `loop-win` / `loop-app` / `loop-cli`）与 `crates/*` 骨架
- [x] `02 §4` 的 workspace 依赖写入（`windows` 0.61、`tiny-skia`、`eframe`、`tokio`、`clap`…），`cargo check --workspace` 解析成功并提交 `Cargo.lock`
- [x] `loop-core` 不依赖 `windows`/`eframe`（`cargo tree -p loop-core` 核对）
- [x] 验收：`cargo check --workspace` 通过
- [x] 证据写入 PROGRESS

### M0-2 工具链 / lint / fmt / CI
- [x] `rust-toolchain.toml`（stable，components: rustfmt, clippy）
- [x] 根 `Cargo.toml` 写 `[workspace.lints]`（clippy correctness=deny，suspicious/style/complexity/perf=warn；rust 同）
- [x] `.github/workflows/ci.yml`（windows-latest：fmt --check / clippy -D warnings / test / build）
- [x] 验收：`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` 全绿
- [x] 证据写入 PROGRESS

### M0-3 LICENSE / README
- [x] 复制 `MrKai77/Loop\LICENSE` 到根 `LICENSE`（GPL-3.0 全文）
- [x] `README.md`：来源声明（移植自 MrKai77/Loop，GPL-3.0）、构建/运行命令、架构一句话、UIPI 限制、平台差异表链接
- [x] 验收：文件存在且含 GPL 来源说明
- [x] 证据写入 PROGRESS

### M0-4 .gitignore
- [x] 忽略 `/target`、`*.pdb`、`dist/`；保留 `docs/`、`docs/drafts/`
- [x] 验收：`git status`（若有 git）不显示 target
- [x] 证据写入 PROGRESS

### M0-5 PROGRESS.md
- [x] 按 `08 §6` 模板创建 `docs/PROGRESS.md`（环境、里程碑状态、任务清单、裁决记录、阻塞）
- [x] 验收：文件存在
- [x] 证据写入 PROGRESS

### 批次 B0 门禁（Coordinator）
- [x] `cargo fmt --all --check` 绿
- [x] `cargo clippy --workspace --all-targets -- -D warnings` 绿
- [x] `cargo test --workspace` 绿
- [x] `cargo tree -p loop-core` 无 `windows`/`eframe`

---

## 3. 批次 B1 — `loop-core`（规格：03 / 04 §1–§9 / 06 模型 / 09 §U-01,U-03,U-16）

### B1a（单泳道，顺序：类型层）
#### M1-1 `geom`
- [x] 实现 `crates/loop-core/src/geom.rs`（`Rect/Point/Size/Edges`，接口见 `02 §5.1`，公式见 `04 §1`）
- [x] 单测：inset / padding / intersection（含空交集语义）/ push_inside / edges_touching / approx_eq / overflow / normalized
- [x] 验收：`cargo test -p loop-core geom` 通过
- [x] 证据写入 PROGRESS

#### M1-2 `direction`
- [x] 实现 `direction.rs`：113 变体（表见 `03 §1`）、`raw`、`automation_key`（`no_action→"none"` 等）、`matching`、`frame_multiply_values`、全部性质方法、`opposite`、`focus_direction`、`space_destination`、`stash_edge`、`is_runnable_on_its_own`
- [x] 单测：每个变体 `raw` 往返 + `automation_key` 穷举 + 性质分组穷举 + frameMultiply 全表核对
- [x] 验收：`cargo test -p loop-core direction` 通过
- [x] 证据写入 PROGRESS

#### M1-3 `action`
- [x] 实现 `action.rs`：`WindowAction`、`CustomSize` 四枚举、`CycleStep`、`BindingTarget`、`get_name`、`fill_defaults`、`is_inner_padding_applicable`、`allows_*`、`with_id/detached/linked`、`radial_menu_angle`、serde（v1 形状见 `03 §9.2`）
- [x] 单测：`03 §9.2` 的 JSON 形态往返（custom/keybind/cycle/link/radial）；fillDefaults 分支
- [x] 验收：`cargo test -p loop-core action` 通过
- [x] 证据写入 PROGRESS

#### M1-4 `keycode`
- [x] 实现 `keycode.rs`：KeyCode 枚举（`03 §9.1-12` 全表）、名称↔枚举、modifier 判断、侧折叠、默认键位表；**键名使用 `RAlt` 为默认 trigger**（`09 U-01`）
- [x] 单测：全往返、侧折叠、默认 `triggerKey == ["RAlt"]` 与默认 10 条 keybind 的 configID 列表
- [x] 验收：`cargo test -p loop-core keycode` 通过
- [x] 证据写入 PROGRESS

#### M1-15 `keycode` 扫描码表（UX U-03）
- [x] 实现美式扫描码表：每个 KeyCode → `(scan_code, extended)`；`match_key(scan, extended, vk)` 纯函数（scan=0 时回退 VK）
- [x] 单测：A–Z、0–9、F1–F24、方向、修饰键分左右、OEM 标点全部往返
- [x] 验收：`cargo test -p loop-core keycode` 包含新增测试通过
- [x] 证据写入 PROGRESS

### B1b（3 条并行泳道）

**泳道 L1（文件：`config.rs`、`bindings.rs`、`automation.rs`）**

#### M1-5 `config`
- [x] `Settings` 全字段（键全集见 `03 §9.3`）、`Default`（`03 §6` 默认值 + `09 §3` trigger=`RAlt`）、JSON 读写（tmp + 原子替换）、未知键丢弃并日志、缺键补默认、`version` 校验（`09 U-16`：>1 备份并默认启动，<1/缺失按 v1 补全）
- [x] 默认 id 用固定 UUID 字面量（`03 §9.3` 规则）；默认 keybinds 10 条、radialMenuActions 9 槽、gestures 1 条
- [x] 单测：默认配置快照、坏 JSON 回退、缺键补全、version=2 处理、`triggerKey==["RAlt"]`
- [x] 验收：`cargo test -p loop-core config` 通过
- [x] 证据写入 PROGRESS

#### M1-6 `bindings`
- [x] 实现 `bindings.rs`：`Keybind`/`GestureBinding`/`RadialMenuBinding`、链接解析器（`BindingLinkResolver` 等价）、`is_assigned`、`effective_keys`、`can_match`（字面实现，`03 §9.1-5`）、`conflict_key`/`conflicting_ids`、configID/CLI id 生成
- [x] 单测：03 §4 规则逐条；冲突分组；链接断链语义；`radialMenuBinding` 独立 id
- [x] 验收：`cargo test -p loop-core bindings` 通过
- [x] 证据写入 PROGRESS

#### M1-14 `automation`
- [x] 实现 `automation.rs`：`LoopRoute`/`LoopTarget`/`LoopTargetOptions`（未知参数与互斥校验）/响应模型全字段/错误码/`kebab_case`（与 03/06 一致）/路由解析与格式化
- [x] 单测：06 §3/§4/§5 的 JSON 示例往返；kebab（`HTTPServer`→`http-server`、`macOSCenter`→`macos-center`）；`loop://run/keybind:portrait?windowID=7`
- [x] 验收：`cargo test -p loop-core automation` 通过
- [x] 证据写入 PROGRESS

**泳道 L2（文件：`padding.rs`、`records.rs`、`frame.rs`、`stash.rs`）**

#### M1-7 `padding`
- [x] 实现 `padding.rs`（`apply_to_bounds`、`apply_to_window`、inner padding、`total_top_padding`、`configure_screen_padding` 保留不参与计算）
- [x] 单测：`04 §4` 规则 + `04 §12` V8/V9/V11
- [x] 验收：`cargo test -p loop-core padding` 通过
- [x] 证据写入 PROGRESS

#### M1-9 `records`
- [x] 实现 `records.rs`：`record_first_if_needed`、`should_store_as_final_frame`、`record`（`autogenerated_record_<name>` 百分比换算）、`remove_last`、查询、`erase`
- [x] 单测：`04 §7` 规则 + undo 栈行为
- [x] 验收：`cargo test -p loop-core records` 通过
- [x] 证据写入 PROGRESS

#### M1-8 `frame`
- [x] 实现 `frame.rs`：`ResizeContext` + `compute_frame` 全部 12 分支（`04 §3–§6`、裁决 B-1…B-8；含 undo 递归、fillAvailableSpace 过滤负候选、stash 帧）
- [x] 单测：`04 §12` V1–V48 全部向量
- [x] 验收：`cargo test -p loop-core frame` 全绿
- [x] 证据写入 PROGRESS

#### M1-13 `stash`
- [x] 实现 `stash.rs`：StashedWindowInfo 帧计算（padded 帧，裁决 B-4）、reveal 规则、节流、overlap、确定性选择（B-15）
- [x] 单测：`04 §11` 规则 + B-11/B-12/B-15 测试
- [x] 验收：`cargo test -p loop-core stash` 通过
- [x] 证据写入 PROGRESS

**泳道 L3（文件：`cycle.rs`、`screen_order.rs`、`snap.rs`）**

#### M1-10 `cycle`
- [x] 实现 `cycle.rs`：`CycleProgressStore` + `CycleActionCoordinator`（`04 §9`；含 `remove_window` 清理 B-9）
- [x] 单测：正向/反向/中断重启/外部进入/resume/刷新/窗口销毁清理
- [x] 验收：`cargo test -p loop-core cycle` 通过
- [x] 证据写入 PROGRESS

#### M1-11 `screen_order`
- [x] 实现 `screen_order.rs`：zShaped/clockwise（y 向下重写，`03 §9.1-1`）、`screen_containing`、`directional_screen`、`action_after_screen_switch`
- [x] 单测：5 屏布局（主/右/下/上/左）的 next/previous/left/right/top/bottom；确定性 tie-break
- [x] 验收：`cargo test -p loop-core screen_order` 通过
- [x] 证据写入 PROGRESS

#### M1-12 `snap`
- [x] 实现 `snap.rs`：`get_snap_direction`（95 分数阈值、simpleMode、中心区循环、processTopSnap；`05 §6`）、`topInset = inset`（`09` / 05 裁决 14）
- [x] 单测：四边 × 8 区边界表 + 近方屏 vs 长轴 + 中心区 currentDirection 切换
- [x] 验收：`cargo test -p loop-core snap` 通过
- [x] 证据写入 PROGRESS

### 批次 B1 门禁（Coordinator）
- [x] `cargo fmt --all --check` 绿
- [x] `cargo clippy -p loop-core --all-targets -- -D warnings` 绿
- [x] `cargo test -p loop-core` 全绿；`cargo llvm-cov -p loop-core --summary-only` 覆盖率 ≥80%
- [x] `grep -rn "\.unwrap()" crates/loop-core/src` 无生产路径未处理项（测试 mod 除外）
- [x] 所有 M1 任务 checkbox 已勾

---

## 4. 批次 B2 — `loop-win`（平台层；规格：02 §5.5/§6/§7、04 §13、09）

**泳道 L1（文件：`hooks.rs`、`winevent.rs`、`vdesk.rs`）**
#### M2-7 `hooks`
- [x] `InputHook` 线程 + `GetMessageW` 泵 + `WH_KEYBOARD_LL`/`WH_MOUSE_LL`；`HookEvent::Key` 携带 `scan/extended/vk`（`09 U-03`）；过滤 `INJECTED`；回调非阻塞 + `try_send`（容量 1024）
- [x] 示例 `examples/hooks.rs`：打印按键/鼠标事件（含 scan/extended）
- [x] 验收：`cargo run -p loop-win --example hooks` 输出含 scan/extended；`SendInput` 注入事件被标记 injected
- [x] 证据写入 PROGRESS

#### M2-8 `winevent`
- [x] `SetWinEventHook`（DESTROY/FOREGROUND/MOVESIZESTART/MOVESIZEEND）+ 消息泵 + 回调
- [x] 示例 `examples/winevent.rs`：关闭窗口/切换前台时打印事件
- [x] 验收：示例输出正确；`cargo check` 无警告
- [x] 证据写入 PROGRESS

#### M2-6 `vdesk`
- [x] `switch_to_desktop_next/prev`（SendInput `Win+Ctrl+←/→`，按 09 §U-07）；其余动作按 `02 §8` 返回 Unsupported/Failed（COM 接口留骨架）
- [x] 示例 `examples/vdesk.rs`
- [x] 验收：示例切换虚拟桌面成功；注入事件带 INJECTED 标志
- [x] 证据写入 PROGRESS

**泳道 L2（文件：`dpi.rs`、`monitor.rs`、`win.rs`、`window_list.rs`、`window_props.rs`、`single_instance.rs`）**
#### M2-1 `dpi`
- [x] `enable_per_monitor_v2()`；文档注释要求最先调用
- [x] 验收：`cargo test -p loop-win` 编译通过（真机示例在 M2-2 验证）
- [x] 证据写入 PROGRESS

#### M2-2 `monitor`
- [x] `MonitorInfo{id(HMONITOR as u32), name, frame(rcMonitor), work_area(rcWork), is_main, dpi}`；`list_monitors`/`monitor_from_window`/`monitor_from_point`/`primary_monitor`
- [x] 示例 `examples/monitors.rs`
- [x] 验收：示例打印的显示器数量/分辨率/工作区与「显示设置」一致
- [x] 证据写入 PROGRESS

#### M2-3 `win` + `window_list` + `window_props`
- [x] `WinWindow`、`visible_frame`（DWM extended bounds，回退 GetWindowRect）、`window_rect`、`list_top_level_windows`（`06 §15` 裁决 8 过滤：visible、非 toolwindow、非 cloaked、非自身、有标题、无 owner 或有 APPWINDOW）、`foreground_window`、`window_at_point`、`process_path`、`is_resizable`（WS_THICKFRAME && !WS_DISABLED）、`is_minimized/maximized/fullscreen`、`corner_radius`
- [x] 示例 `examples/list_windows.rs`
- [x] 验收：示例列出记事本/计算器/资源管理器/浏览器；浮层/工具窗不出现；记录 visible vs window_rect 差值（约 7px）
- [x] 证据写入 PROGRESS

#### M2-11 `single_instance`
- [x] `CreateMutexW(Local\Loop4WinDaemon)` 封装
- [x] 验收：二次获取返回 `false`
- [x] 证据写入 PROGRESS

**泳道 L3（文件：`win_ops.rs`、`focus_nav.rs`）**
#### M2-4 `win_ops`
- [x] `set_frame`（换算 + 最大化/最小化先 `SW_RESTORE` + SetWindowPos）；`minimize/restore/maximize/close`；`hide_minimize_all_siblings`（.hide 语义）；`toggle_fullscreen_borderless`（保存/恢复 placement + style + exStyle + topmost，`09 U-06`）；`focus`（AttachThreadInput 强制前台序列）；`utils::window_registry` 预定义
- [x] 示例 `examples/ops.rs <hwnd> <action>`（leftHalf/maximize/fullscreen/focus/close）
- [x] 验收：对记事本逐动作验证通过；fullscreen 两次恢复原样；最大化窗口 set_frame 生效
- [x] 证据写入 PROGRESS

#### M2-5 `focus_nav`
- [x] `directional_window`（04 §10 规则 + 裁决 B-5 窗口中心向量）、`next_stacked_window`
- [x] 示例 `examples/focus_nav.rs`：打印候选窗口
- [x] 验收：四方向候选正确（人工核对 2 个窗口场景）
- [x] 证据写入 PROGRESS

**泳道 L4（文件：`overlay.rs`、`render_radial.rs`、`render_preview.rs`、`tray.rs`、`registry.rs`）**
#### M2-12 `overlay` + `render_preview` + `render_radial`
- [x] 分层窗口（`WS_EX_LAYERED|WS_EX_TRANSPARENT|WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE|WS_EX_TOPMOST`）+ `UpdateLayeredWindow`（预乘 BGRA）
- [x] `OverlayMsg` 通道 + overlay 线程；`render_preview`（圆角/描边/半透明黑/强调色；`previewBackgroundEnableBlur` 忽略并日志一次，`09 U-11`）；`render_radial`（180×180、槽位角度、选中高亮、系统强调色；高对比度分支）
- [x] 示例 `examples/overlay.rs`：预览框 + 占位径向环；点击穿透；不抢焦点
- [x] 验收：示例可见、穿透、不抢焦点（前台窗口不变）
- [x] 证据写入 PROGRESS

#### M2-9 `tray`
- [x] `Shell_NotifyIconW` 图标 + 隐藏消息窗口 + 左键单击/右键菜单骨架；退出 `NIM_DELETE`
- [x] 示例 `examples/tray.rs`
- [x] 验收：托盘图标出现；菜单退出后无残留
- [x] 证据写入 PROGRESS

#### M2-10 `registry`
- [x] `set_autostart` / `is_autostart_enabled`（`06 §15` 裁决 17）、`register_loop_url_scheme`、`accent_color_argb`、`apps_use_light_theme`、`keyboard_is_altgr_layout`（`09 U-01`）
- [x] 示例 `examples/registry.rs`
- [x] 验收：写/读/删与 `reg query` 一致；无残留
- [x] 证据写入 PROGRESS

### 批次 B2 门禁（Coordinator）
- [x] `cargo fmt --all --check` + `cargo clippy --workspace --all-targets -- -D warnings` 绿
- [x] `cargo test --workspace` 绿
- [x] 所有 `examples/*` 手动示例已跑并记录 PROGRESS
- [x] 所有 M2 任务 checkbox 已勾

---

## 5. 批次 B3 — daemon 核心（规格：01 §2、02 §2/§7、04 §6/§8、05 §1–§4/§7/§8、06 §15、09）

### 预步骤（Coordinator 先行，M3-1）
#### M3-1 app 骨架
- [x] `loop-app`：arg 分发（`--daemon`/`--settings`/`--start-hidden`/`loop://…`）、`DaemonMsg` 枚举（含 `Delayed`）、线程引导骨架、日志初始化、配置加载、单实例
- [x] 验收：`Loop4Win.exe --daemon` 常驻并写日志；第二次启动直接退出
- [x] 证据写入 PROGRESS

### 并行泳道（依赖 M3-1 完成）
**泳道 L1（文件：`daemon/coordinator.rs`、`daemon/mod.rs` 的状态部分）**
#### M3-2 会话状态机
- [x] `open_loop`/`close_loop`/`change_action`、noSelection 初始、`allows_repeated_selection` 判定、cycle propose/commit、`TriggerSource`（keybind/mouse/middle/gesture）决定 hideOnNoSelection（`05 §12` 裁决 5）
- [x] 单测（纯状态）+ 手动：`RAlt`+`Space` → maximize；松开 → 应用
- [x] 验收通过后勾选
- [x] 证据写入 PROGRESS

#### M3-5 屏幕切换
- [x] `targetScreen`（`screen_order`）、`action_after_screen_switch` 接入 coordinator；双屏按比例迁移
- [x] 手动：`loop run next-screen`（M3-9 之后才可测；可先用内部调试命令）或双屏拖拽验证
- [x] 证据写入 PROGRESS

#### M3-8 记录清理
- [x] `EVENT_OBJECT_DESTROY` → 清 records / 全屏状态 / cycle 进度 / stash / WindowRegistry 标记
- [x] 手动：关闭再重开窗口后 undo 不回溯旧记录
- [x] 证据写入 PROGRESS

**泳道 L2（文件：`daemon/input.rs`）**
#### M3-3 键盘输入
- [x] `HookSnapshot` 构建/发布（triggerKey、按扫描码索引的 keybind 表）；pressedKeys 维护；resolver（吞/放行、抬起关闭、repeat 规则、左右修饰键折叠、bypassTriggerKey、冲突禁用、delay/doubleClick/timeout）；自身窗口输入隔离（`09 U-15`）
- [x] 匹配以**扫描码+extended 为主**（`09 U-03`）
- [x] 手动矩阵：默认 10 条键位；cycle 连按 3 次；Shift 反向；普通打字不吞；冲突不触发
- [x] 证据写入 PROGRESS

#### M3-4 鼠标径向 + 中键
- [x] 移动选方向（50/10 阈值、`50-thickness` 外环、扇区 index、四方向单测 `05 §12-21`、边缘补偿、rapid-repeat 去抖）、左键推进、中键（默认 false，`09 U-04`）
- [x] 手动：`RAlt` 打开后鼠标四方向预览对应动作；左键推进 cycle
- [x] 证据写入 PROGRESS

**泳道 L3（文件：`daemon/apply.rs`、`daemon/actions.rs`、`daemon/overlay_bridge.rs`）**
#### M3-6 执行引擎 + 动作分派
- [x] `actions.rs`：noOp/cycle、focus、switchDesktop、stash（占位到 M4-1）、quick actions（hide/close/minimize/fullscreen/minimizeOthers）、resize 分派
- [x] `apply.rs`：restore-maximized → record → target=padded → size-first/size-then-move → 重读核对（tol 2px，最多 2 次）→ 约束补偿 `anchored_frame` → post-record/undo → last_applied_frame → stash 通知；`Maximize` 在 padding 全 0 时用 `SW_MAXIMIZE`（`09 U-05`）；`Fullscreen` 走 `toggle_fullscreen_borderless`（`09 U-06`）；UIPI access denied 记录（`09 U-09`）
- [x] 手动矩阵（记事本/资源管理器/计算器/Chrome）：leftHalf/quarter/maximize/larger/smaller/grow/shrink/move/undo/initialFrame
- [x] 证据写入 PROGRESS

#### M3-7 浮层桥接
- [x] `overlay_bridge`：RadialState/PreviewState 生成与样式快照（强调色/圆角/高对比度/系统动画开关，`09 U-11/U-17`）；无目标帧隐藏；预览起始帧 80%
- [x] 手动：径向菜单出现在鼠标处；图标/名称/角度随动作更新；预览跟随动作
- [x] 证据写入 PROGRESS

**泳道 L4（文件：`daemon/ipc.rs`、`loop-cli/*`、`WindowRegistry`（daemon 侧））**
#### M3-9 IPC + 自动化 Runner + CLI
- [x] 管道服务端 `\\.\pipe\loop4win`：读请求（`loop://` 文本）→ 解析 → Runner → 写 JSON 信封 → 关闭；`internal/reload` 白名单（`06 §15.1`）；请求大小/超时限制
- [x] `WindowRegistry`（u32↔HWND，从 1 递增不复用，`06 §15` 裁决 10）；`bundleID` 匹配（exe 路径/文件名）
- [x] Runner：list windows/screens/actions/keybinds/gestures/radial-menu；run action/binding；错误码/退出码；`LoopTargetOptions` 校验
- [x] `loop-cli`：clap `list/run/launch`、`--json`/`--no-launch`/`--window-id`/`--bundle-id`（隐藏别名 `--app`）/`--screen-id`、表格/tab/JSON 输出、自动启动策略（`06 §15` 裁决 3）
- [x] 验收命令（06 §7 / 06 §15）：`loop list actions`、`loop list windows --json`、`loop list screens`、`loop list keybinds --json`、`loop run right-half`、`loop run top-left-quarter --window-id <id>`、坏命令 64、daemon 未运行 69（`--no-launch`）
- [x] 证据写入 PROGRESS

#### M3-10 自动化 catalog
- [x] `actions` 清单（分类/键/英文名）、bindings 行（id/target/action/linkedTarget/trigger/isActive/note 全条件分支）
- [x] 验收：`loop list keybinds --json` 与 06 §5 示例一致；`loop run keybind:maximize` 有效
- [x] 证据写入 PROGRESS

### 批次 B3 门禁（Coordinator）
- [x] `cargo fmt --all --check` + `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` 全绿
- [x] M3 手动矩阵全部记录在 PROGRESS；`loop` CLI 全部示例通过
- [x] 所有 M3 checkbox 已勾

---

## 6. 批次 B4 — P0 补齐与端到端验收

**L1（文件：`daemon/stash.rs`、`daemon/actions.rs` 的桌面分支、`daemon/coordinator.rs` 的 padding/excluded 接线）**
#### M4-1 Stash 最小可用
- [x] stash 动作（左/右/下边按 anchor；`get_stashed_frame` 贴边留 peek）；再次触发 = reveal/hide 切换；`stashManagerStashed` 持久化 + 启动 restoreAll
- [x] 手动：记事本贴右边留 20px；再次触发恢复；退出 daemon 恢复
- [x] 证据写入 PROGRESS

#### M4-2 桌面动作
- [x] next/previous space 热键模拟（`09 U-07`）；指定编号桌面降级（failed/日志）；动作选择器标注
- [x] 验收：`loop run switch-to-next-space` 生效；`loop run switch-to-space-2 --json` 行为符合 09 §U-07
- [x] 证据写入 PROGRESS

#### M4-3 Padding 全部生效
- [x] enablePadding/padding 六字段、previewPadding 参与 minSize；`configure_screen_padding` 忽略
- [x] 手动：padding 12 各边 → 左半窗四周留 12（内侧 6）
- [x] 证据写入 PROGRESS

#### M4-5 排除应用
- [x] `excludedApps`：exe 路径/文件名匹配（大小写不敏感）；excludedApp 拒绝与自动化错误码
- [x] 手动：加入记事本 → 动作无效 + CLI `excludedApp`
- [x] 证据写入 PROGRESS

**L2（文件：`daemon/input.rs`（开关部分）、`daemon/mod.rs`（热重载）、`daemon/ux_notify.rs`）**
#### M4-4 行为开关矩阵
- [x] `ignoreFullscreen`、`resizeWindowUnderCursor`、`focusWindowOnResize`、`disableCursorInteraction`、`hideOnNoSelectionForKeybinds`、`cycleModeRestartEnabled`、`cycleBackwardsOnShiftPressed`、`triggerDelay`（>0 生效）、`doubleClickToTrigger`、`middleClickTriggersLoop`、`triggerKeyTimeout`、`enableGestures`（开启时日志提示 P2）
- [x] 每项 1 条手动验证记录（对照 05 §1/§2/§3）
- [x] 证据写入 PROGRESS

#### M4-6 热重载 + 配置健壮性
- [x] 配置监听 500ms（mtime+len+hash）；坏 JSON 保留上次有效配置并记录；解析失败重试 200ms；重置默认路径
- [x] 手动：`sizeIncrement=40` 生效；非法 JSON 仍用旧配置
- [x] 证据写入 PROGRESS

#### M4-9 UIPI 气泡（`09 U-09`）
- [x] 首次 access denied → 日志 + 每个 daemon 生命周期最多一次托盘气泡；状态字段
- [x] 验收：管理员记事本场景日志含 access denied、气泡一次
- [x] 证据写入 PROGRESS

**L3（文件：`scripts/smoke.ps1`、`docs/PROGRESS.md`）**
#### M4-7 端到端回归脚本
- [x] `scripts/smoke.ps1`：启动 daemon → 启动记事本 → 用 CLI 执行 ≥20 个动作 → P/Invoke `GetWindowRect`/`DwmGetWindowAttribute` 核对关键帧 → 退出码 0/1
- [x] 验收：运行脚本全绿并记录 PROGRESS
- [x] 证据写入 PROGRESS

#### M4-8 文档同步
- [x] PROGRESS 更新；实现中发现的偏差追加到 `02 §9` 差异表
- [x] 证据写入 PROGRESS

### 批次 B4 门禁（Coordinator）
- [x] `cargo fmt --check` / `clippy -D warnings` / `cargo test --workspace` 全绿
- [x] `scripts/smoke.ps1` 退出码 0；00 §3 P0 10 条逐项可用
- [x] 所有 M4 checkbox 已勾

---

## 7. 批次 B5 — P1 与 Windows 体验（规格：05 §7–§9、06、09）

**L1（文件：`loop-app/src/settings/**`）**
#### M5-1 设置窗口（8 页签）
- [x] 8 页签：Radial Menu / Preview / Behavior / Keybinds / Gestures / Advanced / Excluded Apps / About（`09 U-12`）；控件与设置键逐项对应（`05 §9` ∪ `09 §U-12`）
- [x] 即时保存（原子写）+ `loop://internal/reload` 通知 + 文件监听兜底；无 Apply 按钮；Reset to defaults（确认后删配置重启 daemon）；Open Config Folder；版本/GPL 声明（About）
- [x] 主题跟随系统（`AppsUseLightTheme`）；记住窗口尺寸/位置（`%LOCALAPPDATA%\Loop4Win\ui-state.json`）；窗口标题 `Loop4Win Settings`
- [x] 验收：逐页改设置 → settings.json 变化 → daemon 生效；关闭重开保持布局
- [x] 证据写入 PROGRESS

#### M5-7 编辑器
- [x] Keybind 录制器 / Trigger 录制器 / ActionPicker（分类与动作清单）/ Custom、Cycle、Stash 编辑器 / 径向菜单槽位编辑 / Padding 预览
- [x] 验收：新建 `RAlt+A → custom 50% 中心` 生效；录制器显示键名；Custom/Cycle/Stash 可建可删
- [x] 证据写入 PROGRESS

**L2（文件：`loop-app/src/onboarding/**`、`loop-win/src/tray.rs` 扩展、`loop-app/src/settings/validation.rs`）**
#### M5-2 托盘完整
- [x] 左键单击 = 打开设置；右键菜单 `Open Settings / Pause(Resume) / Reload Config / Open Config Folder / Quit Loop`（`09 U-08/U-14`）；`hideMenuBarIcon`；首次启动 `NIF_INFO` 气泡一次；退出恢复 stash（M4-1）后 `NIM_DELETE`
- [x] 验收：菜单 5 项全部有效；Pause 后触发键无反应，Resume 恢复；Quit 干净
- [x] 证据写入 PROGRESS

#### M5-8 首次运行向导（`09 U-13`）
- [x] 4 步向导：Welcome / Trigger key（RAlt 默认，F24 备选，Record…；AltGr 布局推荐 F24）/ options（中键、自启、默认键位）/ Done（写配置、注册 loop://、启动 daemon、提示）
- [x] 触发条件：`settings.json` 不存在或 `--first-run`；完成后才允许进入设置窗口
- [x] 验收：删配置后启动出现向导，走完写入配置、触发键即生效
- [x] 证据写入 PROGRESS

#### M5-10 设置校验与冲突警告（`09 U-01/U-02/U-10`）
- [x] validation.rs：trigger 空/普通字母警告；keybind 冲突（03 §4）；Windows 保留组合表（LWin+L 等）；AltGr 提示；单侧修饰键警告
- [x] 验收：冲突标红 + note；`LWin+L` 警告可保存；空 trigger 拒绝
- [x] 证据写入 PROGRESS

**L3（文件：`daemon/snap.rs`、`daemon/stash.rs`、`loop-app/src/daemon/ipc.rs`（URL）、`loop-win/src/registry.rs`（自启）、`loop-win/src/single_instance.rs`）**
#### M5-3 拖拽吸附
- [x] windowSnapping（拖拽窗口触发 + `get_snap_direction` + 预览 + 松开应用）；restoreWindowFrameOnDrag；`MOVESIZESTART/END` 或鼠标事件路径（`05 §6`、`09` topInset）
- [x] 验收：拖到屏幕左/左上/上缘出现预览并松手应用；关闭开关无效
- [x] 证据写入 PROGRESS

#### M5-4 Stash 完整
- [x] hover reveal、每桌面一个 revealed、throttle、overlap unstash、shiftFocusWhenStashed、onWindowResized 全分支、stash 动作在 keybind/automation 中工作
- [x] 验收：按 `04 §11` 手动清单逐项验证
- [x] 证据写入 PROGRESS

#### M5-5 `loop://` URL 协议与单实例转发
- [x] 注册表 `HKCU\Software\Classes\loop`；argv 中 URL 转发；`internal/reload`
- [x] 验收：`start loop://run/right-half` 生效；`loop://list/windows` 输出
- [x] 证据写入 PROGRESS

#### M5-6 自启
- [x] `launchAtLogin` 写/删 Run 键（`--daemon --start-hidden`）；设置页实时反映实际状态（路径比对，`06 §15` 裁决 17）
- [x] 验收：开关写/删值；`is_autostart_enabled` 与当前 exe 路径一致
- [x] 证据写入 PROGRESS

### 批次 B5 门禁（Coordinator）
- [x] `cargo fmt --check` / `clippy -D warnings` / `cargo test --workspace` 全绿
- [x] `09` 的 U-01/02/03/05/06/08/09/10/11/12/13/14/15/16/17 验收 checkbox 逐条打勾（落在 09 或 PROGRESS）
- [x] `/` 所有 M5 checkbox 已勾

---

## 8. 批次 B6 — P2 / 发布

#### M6-1 触控板手势（Raw Input；P2 前置：补读 `MultitouchGestureSession.swift` 并在 `05` 追加规格）
- [x] 前置规格已补充
- [x] Precision Touchpad Raw Input 识别（`05 §5` 阈值）
- [x] 验收：两指/三指滑动与捏合触发对应 GestureBinding
- [x] 证据写入 PROGRESS

#### M6-2 窗口尺寸动画
- [x] `animateWindowResizes` 补间（顶层帧插值，60fps 或系统帧率）；`SPI_GETCLIENTAREAANIMATION` 为 false 时禁用
- [x] 验收：开启动画平滑、关闭瞬时
- [x] 证据写入 PROGRESS

#### M6-3 更新器
- [x] GitHub Releases 检查（`updatesEnabled`/`automaticallyUpdate`/`includeDevelopmentVersions`）；`sha256:` 校验；zip 解压；非提权自替换（`%LOCALAPPDATA%\Loop4Win\updates`）
- [x] 验收：模拟 feed 完成检查/下载/校验/替换
- [x] 证据写入 PROGRESS

#### M6-4 打包与安装
- [x] `scripts/package.ps1` → `dist/Loop4Win-<ver>.zip`（Loop4Win.exe、loop.exe、assets、README.txt、LICENSE、install.ps1、uninstall.ps1）
- [x] install.ps1：复制到 `%LOCALAPPDATA%\Programs\Loop4Win`、开始菜单快捷方式、可选 PATH；uninstall 清理（保留 `%APPDATA%\Loop4Win` 除非 `-Purge`）
- [x] 验收：全新用户目录解压→安装→运行→卸载无残留进程
- [x] 证据写入 PROGRESS

#### M6-5 发布检查表
- [x] README 更新（特性、差异表链接、GPL 来源）；版本号；CHANGELOG；`Cargo.lock` 提交
- [x] 验收：核对清单全勾
- [x] 证据写入 PROGRESS

#### M6-6 右键拖拽径向手势（`09 U-04`，默认关）
- [x] 设置项 `rightDragGesture`（默认 false）；右键移动 ≥16px 打开径向菜单、松开应用；<16px 视为右键点击放行；关闭时不挂钩右键
- [x] 验收：09 §U-04 checkbox 通过
- [x] 证据写入 PROGRESS

### 批次 B6 门禁（Coordinator）
- [x] 全部 `cargo` 检查绿
- [x] M6 验收项 + 09 对应 UX 项打勾
- [x] 发布检查表全勾

---

## 9. 测试与风险（沿用）

### 9.1 测试汇总
- 单元：`04 §12` 向量；源 `LoopTests` 等价契约（KeybindResolver/Conflict/Cycle/SizeFirst/ScreenOrder/BindingLink/Automation 等）。
- 集成：管道 + CLI JSON 往返与退出码。
- 手动矩阵：窗口样本（记事本/计算器/资源管理器/Chrome/VS Code/Windows Terminal）× 场景（单屏 100%/150%、双屏不同 DPI、最大化后、最小化后、管理员窗口）× 动作全表。
- 性能：触发→预览 <16ms；动作 <15ms 均值。

### 9.2 风险登记（滚动）
| # | 风险 | 处置 |
|---|---|---|
| R1 | windows-rs API 差异 | 查 `cargo doc` 修正调用，不改设计 |
| R2 | 低级钩子超时被摘 | 心跳 watchdog，回调只 try_send + 快照 |
| R3 | UWP 窗口 frame 异常 | DWM extended bounds；真机测计算器 |
| R4 | 虚拟桌面 COM 随 build 变化 | `02 §8` / `09 U-07` 降级并登记 |
| R5 | eframe API 版本变化 | `cargo add eframe` 后看 `cargo doc` |
| R6 | 扫描码表与非常规键盘 | `keycode.rs` 美式表 + VK 回退；单测锁定 |
| R7 | 多智能体并行合并冲突 | 文件所有权 + 接口冻结 + 批次门禁 |
