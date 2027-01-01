# 08 — 执行 AI 操作手册（Runbook · Checkbox 版）

> 本文件写给**执行开发的 AI**（或严格按文档做事的人）。
> 主清单在 `07-implementation-plan.md`（每个任务/门禁都是可打勾的 `- [ ]`）。本手册说明如何按它开工、并行、验收、交还。

---

## 1. 开工前必读（按顺序）

- [ ] 读 `docs/00-README.md`（范围矩阵 + ADR）
- [ ] 读 `docs/02-architecture.md`（进程/线程模型、crate、接口契约、Win32 映射、差异表 W-01…W-31）
- [ ] 读 `docs/09-windows-ux-adaptation.md`（Windows 习惯与体验优化 U-01…U-17；**优先级高于 05 的 macOS 样式部分**）
- [ ] 读本批次要做的规格：`03`（模型/配置）、`04`（算法）、`05`（输入/UI，含 §13 修订）、`06`（协议/CLI）
- [ ] 读 `docs/07-implementation-plan.md` 的「并行执行协议」（§1）与当前批次任务
- [ ] 有歧义才回看源仓库 `MrKai77/Loop`（只读！）

**真相优先级**：`09`（UX 修订） > `03/04/05/06` 正式规格（含裁决附录） > `02` 架构契约 > `01` 源码分析 > 源 Swift > 直觉。
遇到规格 vs 源 Swift 冲突：以源 Swift 为准并写一行到 `docs/PROGRESS.md` 的「裁决记录」；不得默默偏离。

## 2. 硬性禁止

- 禁止修改 `MrKai77/Loop`。
- 禁止做当前批次任务之外的功能。
- 禁止写分配给你泳道之外的文件（见 `07 §1.2`）。
- 禁止未经记录地更换 `02 §4` 的 crate。
- 禁止 `unwrap()`/`expect()` 出现在生产路径（测试、`OnceLock` 除外）。
- 禁止在协调器线程 `sleep`；延迟用延迟消息。
- 禁止在 `loop-core` 引入 `windows` 依赖或调用 Win32。
- 禁止在钩子回调里做耗时操作或访问协调器状态（只读 `HookSnapshot` + `try_send`）。
- 禁止跳过失败测试提交；禁止勾未通过的 checkbox。
- 禁止修改 `docs/drafts/`。

## 3. 工作循环（每个任务一遍）

- [ ] 在 `07` 找到任务 ID / 泳道 / 文件 / 验收命令
- [ ] 读对应规格章节
- [ ] 只改自己泳道的文件
- [ ] 跑验收命令并把输出摘要写入 `docs/PROGRESS.md`
- [ ] 失败：定位→修复→重跑；同一任务 3 轮失败 → 在 `07` 标 `- [!]` 并在 PROGRESS 写阻塞行
- [ ] 通过：在 `07` 里把该任务**全部** `- [ ]` 改为 `- [x]`（含「证据写入 PROGRESS」那项）

## 4. 每步必跑命令（仓库根）

```powershell
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
平台示例（B2）：
```powershell
cargo run -p loop-win --example monitors
cargo run -p loop-win --example list_windows
cargo run -p loop-win --example hooks
cargo run -p loop-win --example overlay
cargo run -p loop-win --example ops -- <hwnd> leftHalf
```

## 5. 批次流程（多智能体）

### 5.1 角色
- **Coordinator**：接收 Worker 报告 → 跑批次门禁 → 勾门禁 checkbox → 释放下一批次。
- **Worker**：只看自己泳道的任务；只写自己泳道的文件；结束报告固定格式：
  ```
  DONE <任务ID,...>
  - <任务ID> 验收：<命令> → <结果摘要>
  BLOCKERS: <无 / 列表>
  ```

### 5.2 Coordinator 操作序列
- [ ] 批次开始前：确认前置门禁 checkbox 全 `[x]`（否则不派活）
- [ ] 向泳道 Worker 发送任务（引用 `07` 的批次/泳道 + 文件清单 + 规格章节）
- [ ] 收齐所有 Worker 的 `DONE` 后，顺序跑：`cargo fmt --all --check` → `cargo clippy --workspace --all-targets -- -D warnings` → `cargo test --workspace` → 批次 DoD（`07` 对应门禁列表）
- [ ] 修复合并冲突（只改必要处）；任何设计偏差写入 `02 §9` 差异表 + PROGRESS 裁决记录
- [ ] 把 `07` 中该批次门禁的 `- [ ]` 全部改为 `[x]`，记录 PROGRESS
- [ ] 释放下一批次

### 5.3 并行批次一览（详见 `07 §1.3`）
| 批次 | 入口 | 泳道数 | 主要产出 |
|---|---|---|---|
| B0 | — | 1 | workspace/CI/LICENSE/PROGRESS |
| B1a | B0 门禁 | 1（顺序） | geom/direction/action/keycode(+scan) |
| B1b | B1a | 3 | config+bindings+automation ｜ padding+records+frame+stash ｜ cycle+screen_order+snap |
| B2 | B1 门禁 | 4 | hooks+winevent+vdesk ｜ window/monitor/list ｜ win_ops+focus_nav ｜ overlay+tray+registry |
| B3 | B2 门禁 | 1 预步骤 + 4 | M3-1 先行；会话/输入/执行/浮层/IPC+CLI |
| B4 | B3 门禁 | 3 | stash/桌面/padding/excluded ｜ 开关/热重载/UIPI ｜ smoke 脚本/文档 |
| B5 | B4 门禁 | 3 | 设置窗口+编辑器 ｜ 托盘+向导+校验 ｜ 吸附/Stash 完整/URL/自启 |
| B6 | B5 门禁 | 按需 | 手势/动画/更新器/打包/右键手势 |

## 6. 验收命令速查（按批次）

**B0**：`cargo check --workspace`；`cargo fmt --all --check`；`cargo clippy --workspace --all-targets -- -D warnings`；`cargo test --workspace`；`cargo tree -p loop-core`。

**B1**：`cargo test -p loop-core`（覆盖 `04 §12` 全向量 + 03/06 契约）；`cargo llvm-cov -p loop-core --summary-only` ≥80%。

**B2**：各 `examples/*` 真机跑通（`monitors`/`list_windows`/`ops`/`hooks`/`winevent`/`vdesk`/`overlay`/`tray`/`registry`）。

**B3**：`loop.exe` 命令：
```powershell
.\target\debug\loop.exe list actions
.\target\debug\loop.exe list windows --json
.\target\debug\loop.exe list screens
.\target\debug\loop.exe run right-half
.\target\debug\loop.exe run top-left-quarter --window-id <id>   # id 取自 list windows
.\target\debug\loop.exe run keybind:maximize
```
并核对退出码：坏命令 64；daemon 未运行且 `--no-launch` → 69。

**B4**：`scripts/smoke.ps1` 退出码 0；`00 §3` P0 10 条逐项演示。

**B5**：`09` 各 U 项的验收 checkbox 打勾；设置窗口 8 页签逐页编辑生效；托盘 5 项菜单有效。

**B6**：`07` M6 各项；`scripts/package.ps1` 产物解压安装→运行→卸载无残留。

## 7. `docs/PROGRESS.md` 模板（B0 M0-5 创建）

```markdown
# PROGRESS

## 环境
- rustc: <version> / cargo: <version> / OS: Windows <build>

## 里程碑状态
| 批次/里程碑 | 状态 | 备注 |
|---|---|---|
| B0 | in-progress / done | |
| B1 | todo | |

## 任务清单
| 任务 | 状态 | 泳道 | 验收命令/结果摘要 | 时间 |
|---|---|---|---|---|
| M0-1 | ✅ | C | cargo check --workspace OK | 2026-.. |

## 批次门禁
| 批次 | fmt | clippy | test | DoD | 勾选时间 |
|---|---|---|---|---|---|
| B0 | ✅ | ✅ | ✅ | ✅ | 2026-.. |

## 裁决记录（规格 vs 源/环境的偏差）
- YYYY-MM-DD 文件/条目：结论（依据）

## 阻塞（与 07 的 [!] 同步）
- 任务：……；泳道：……；已尝试：……；需要：……；计划：Coordinator 裁决 / 改文档 / 降级
```

## 8. 常见故障速查

| 现象 | 排查 |
|---|---|
| `windows` crate 找不到常量/函数 | 属于另一个 `Win32_*` feature；在 `loop-win/Cargo.toml` 的 features 补齐；`cargo doc -p windows --no-deps` 搜索 |
| `SetWindowPos` 对某窗口无效 | 是否 `IsZoomed`（先 `SW_RESTORE`）；是否 UWP `ApplicationFrameWindow`；是否 UIPI（管理员窗口，日志 access denied） |
| 动作后约 7px 偏差 | 未做 `window_rect ↔ visible_frame` 换算（02 §7.2） |
| 多屏 150% 后坐标乱 | 是否在创建任何窗口前调用 `enable_per_monitor_v2()`；是否混用逻辑坐标 |
| 中文输入法下快捷键失效 | 键位匹配必须用 **scanCode + extended**（09 U-03），不能用 vkCode |
| 键盘钩子没收到事件 | 钩子线程是否有 `GetMessageW` 泵；`SetWindowsHookExW` 是否同线程调用；是否误把 `INJECTED` 当业务键 |
| 钩子导致系统卡顿 | 回调是否做耗时操作/打印；改为 `try_send` + 快照 |
| 浮层抢焦点/点到浮层 | 缺 `WS_EX_NOACTIVATE`/`WS_EX_TRANSPARENT`；用了 `SW_SHOW` 而非 `SW_SHOWNOACTIVATE` |
| 浮层全黑/不透明 | `UpdateLayeredWindow` 需**预乘 BGRA**；`BLENDFUNCTION{255, AC_SRC_ALPHA}` |
| 命名管道连接失败 | 服务端是否启动；管道名是否 `\\.\pipe\loop4win`；客户端是否「写 `loop://` 文本 → 结束写 → 读 JSON 到 EOF」 |
| CLI `--json` 混入日志 | 日志只走 stderr/文件；stdout 仅结果 |
| 配置改了不生效 | 500ms 监听；坏 JSON 保留旧配置；设置窗口需发 `loop://internal/reload` |
| eframe 启动报事件循环错误 | 设置 UI 必须独立进程（不要塞进 daemon） |
| 退出后托盘残留 | 退出前 `Shell_NotifyIconW(NIM_DELETE)` |
| 模拟热键（虚拟桌面）触发自身钩子 | 检查 `LLKHF_INJECTED`/`LLMHF_INJECTED` 过滤；注入期间暂停快照 |
| 并行合并后编译红 | 只改自己泳道文件不可行时，报告 Coordinator；不要擅自改别人文件 |

## 9. 完成标准（DoD）

一个任务只有同时满足才勾：
- [ ] 产出文件存在且只含任务要求内容
- [ ] 对应验收命令通过（输出已写入 PROGRESS）
- [ ] `cargo fmt --check` / `clippy -D warnings` / `cargo test --workspace` 绿
- [ ] 无生产路径 `unwrap/expect`，无未记录依赖，无超范围功能
- [ ] 平台差异/规格偏差已登记 `02 §9` 与 PROGRESS 裁决记录
- [ ] `07` 中该任务 checkbox 全部 `[x]`

## 10. 里程碑汇报格式

```
批次 Bx 完成
- 任务：<ID ✅ 列表>
- 门禁：fmt ✅ / clippy ✅ / test ✅ / DoD ✅
- 验收摘要：<命令与结果，手动项>
- UX（09）：U-xx ✅ …
- 偏差/裁决：<无 / 列表>
- 未决/阻塞：<无 / 列表>
- 下一步：By
```
