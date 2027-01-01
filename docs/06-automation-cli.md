# 06 — 自动化 / CLI / 协议 + 其余模块（正式版 · 经主代理审阅）

> 来源：源码分析员 D 的草稿 `docs/drafts/06-automation-cli.md`（1751 行），主代理审阅后固化。正文「待确认问题」的裁决见文末 **§15 主代理裁决**，裁决优先。
> 关键事实（与初版设想不同，实现务必照此）：**线上请求载荷是 `loop://…` URL 文本，不是 JSON**；CLI 选项是 `--bundle-id`（不是 `--app`）；`loop launch` 无选项。

# 06 — 自动化 / CLI / 协议 + 其余模块（规格草稿）

> 目标：为 Rust 移植提供**可直接落地的精确规格**。JSON 示例与 `Shared/Automation/LoopAutomationModels.swift` 完全一致（键排序为 `JSONEncoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]`；`sortedKeys` 下键按 ASCII 升序；`prettyPrinted` 为 2 空格缩进、`" : "` 分隔）。
> 行号格式：`相对仓库根路径:行`。
> 「移植建议」段落是 Windows 设计建议，**不是**源实现事实。
>
> **重要勘误（相对 `docs/01-source-analysis.md` §11）**：
> 1. 线上请求**不是 JSON**，而是一条 `loop://...` URL 文本（`LoopSocketManager.swift:13-18`、`LoopSocketClient.swift:23`）。`noLaunch` 是 CLI 本地参数，绝不发给 Loop。
> 2. socket 路径不是 `~/Library/Application Support/Loop/…`，而是 `confstr(_CS_DARWIN_USER_TEMP_DIR)` + `loop.socket`（每用户临时目录，`LoopSocketPath.swift:12-14,37-46`）。
> 3. `loop run` 的 app 选项名是 `--bundle-id`（`LoopCLI.swift:168-169`），不是 `--app`。
> 4. `loop launch` **没有** `--no-launch` 或任何选项（`LaunchCommand.swift:10-21`）。

---

## 1. 自动化请求的精确形状

### 1.1 结论：线上是 URL 文本，不是 JSON

| 事实 | 依据 |
|---|---|
| 客户端写出的就是 `route.url(queryItems:).absoluteString` 的 UTF-8 字节 | `Loop/Loop/CLI/LoopSocketClient.swift:23`、`CLIRequest.init` (`:122-128`) |
| 服务端把整段文本（trim 空白/换行后）当作 `URL(string:)` 解析 | `Loop/Loop/Automation/LoopSocketManager.swift:160-163, 190` |
| 语法：`loop://<route>[?windowID=<u32>][&bundleID=<str>][&screenID=<u32>]` | `LoopSocketManager.swift:17-18, 13` |
| `noLaunch`（`--no-launch`）只在 CLI 内部使用，决定连不上时是否自动启动 Loop，不进入请求 | `LoopCLI.swift:153-156, 109`；`LoopSocketClient.swift:78-109` |
| `AutomationRequest` 是**解析产物**（`command` + `options`），不是从 JSON 反序列化 | `Loop/Automation/AutomationRequest.swift:12-25, 51-75` |

### 1.2 请求文本语法（BNF 近似）

```
request      := "loop://" path [ "?" query ]
path         := segment "/" segment              ; 恰好 2 段（LoopRoute.init(components:) 要求 count==2）
segment      := 1*( unreserved / pct-encoded )   ; "/" 必须编码为 %2F
query        := param *( "&" param )
param        := name "=" value
name         := "windowID" | "bundleID" | "screenID"   ; 比较时大小写不敏感
legacy       := 旧版命令路由（见 §8.2）
```

- path 段数≠2 → `invalidRequest`（`LoopRoute.swift:71-75`）。
- 路由第 1 段小写化后必须是 `list` 或 `run`（`LoopRoute.swift:76-89`）。
- `list` 第 2 段：`windows|screens|actions|keybinds|gestures|radial-menu`（小写化后匹配 `LoopListSubject.rawValue`）。
- `run` 第 2 段交给 `LoopTarget.init?(_:)`（§4.2）。
- **先切分再百分号解码**（`LoopRoute.pathComponents(of:)` `LoopRoute.swift:101-111`）：`?` 之后被丢弃；空段被忽略；因此编码的 `/`（`%2F`）留在同一个段内。

### 1.3 编码细节（客户端发出的字节）

| 位置 | 规则 | 依据 |
|---|---|---|
| scheme | `loop` | `LoopRoute.swift:57` |
| host | `components[0]`（`list`/`run`） | `:58` |
| path | `"/" + components[1..]` 逐段用 `CharacterSet.urlPathAllowed` **去掉 `/`** 后编码，再以 `/` 连接；失败即 `preconditionFailure` | `:52-68` |
| 未编码字符 | `:`（`keybind:portrait` 里的冒号）属于 `urlPathAllowed`，**原样出现**；空格→`%20`；`/`→`%2F`；`+`、`'`、`(`、`)`、`,`、`-`、`_`、`.`、`~`、`$`、`&`、`*`、`;`、`=`,`@`,`!` 亦原样 | `:53-61`；测试 `LoopAutomationTests.swift:45-62, 490-499` |
| query | 仅 `LoopTargetOptions.queryItems`（顺序固定 `windowID`,`bundleID`,`screenID`，缺省不出现）；`URLComponents` 标准 query 编码（空格→`%20`） | `LoopTargetOptions.swift:49-55` |
| 空 query | `queryItems` 为空时 `urlComponents.queryItems = nil`（不带 `?`） | `LoopRoute.swift:62` |

### 1.4 `LoopTargetOptions` 如何从 query 还原

`LoopTargetOptions.swift:58-98`：

1. 任一 query 名（大小写不敏感）不属于 `{windowID, bundleID, screenID}` → `invalidRequest`，消息 `Unknown parameter: <原名>`。
2. 只取每个名字的**第一个**出现；`value` 为 nil（写 `?bundleID` 不带 `=`）按空串处理。
3. `windowID` 非 `UInt32` → `invalidRequest`，`Invalid window ID: <值>`，`replacementRoute = loop://list/windows`。
4. `screenID` 非 `UInt32` → `invalidRequest`，`Invalid screen ID: <值>`，`replacementRoute = loop://list/screens`。
5. `windowID` 与 `bundleID` 同时出现 → `invalidRequest`，`windowID and bundleID can’t be used together`。
6. `bundleID` trim 后为空 → `invalidRequest`，`Empty bundle ID`。
7. `list` 路由 + 任一 options 非空 → `invalidRequest`，`list doesn’t take windowID, bundleID or screenID`（`AutomationRequest.swift:70-72`）。

### 1.5 真实请求示例（客户端写到 socket 的原始文本）

```
loop://list/windows
loop://list/radial-menu
loop://run/right-half
loop://run/keybind:portrait?windowID=1234
loop://run/keybind:it%27s?windowID=1234
```

补充形态：

```
loop://list/actions
loop://list/keybinds
loop://list/gestures
loop://list/screens
loop://run/next-screen
loop://run/maximize?windowID=1234
loop://run/left-half?screenID=2
loop://run/radial-menu:top-cycle?bundleID=com.apple.Safari
loop://run/keybind:left%201%2F3            // id = "left 1/3"
loop://run/keybind:portrait?windowID=12&screenID=3
// legacy（旧文档形态，见 §8.2）
loop://direction/right
loop://direction/customLayout
loop://screen/next
loop://list/all
loop://action/Portrait
loop://keybind/Portrait
```

CLI 选项 → 请求文本映射（`RunCommand.swift:42-44` + `LoopCLI.swift:163-188`）：

| CLI | 请求 |
|---|---|
| `loop list windows` | `loop://list/windows`（不接受 target 选项） |
| `loop run maximize --window-id 1234` | `loop://run/maximize?windowID=1234` |
| `loop run left-half --screen-id 2` | `loop://run/left-half?screenID=2` |
| `loop run maximize --bundle-id com.apple.Safari` | `loop://run/maximize?bundleID=com.apple.Safari` |
| `loop run maximize --window-id 1 --screen-id 2` | `loop://run/maximize?windowID=1&screenID=2` |
| `loop launch` | 不发请求（只启动/前置 app） |

### 1.6 限制 / 超时 / 退出码总表

| 常量 | 值 | 位置 |
|---|---|---|
| 请求最大字节数（服务端读上限） | **4096**；超过 → `throw POSIXError(.EMSGSIZE)` | `LoopSocketManager.swift:42`；`LoopSocketIO.swift:37-57` |
| 服务端读/写超时（`SO_RCVTIMEO`/`SO_SNDTIMEO`，同时禁 `SIGPIPE`） | **5 s** | `LoopSocketManager.swift:46-47,158`；`LoopSocketIO.swift:14-21` |
| 服务端读分块 | 4096 字节 | `LoopSocketIO.swift:40` |
| 监听 backlog | 5 | `LoopSocketManager.swift:44` |
| 命令执行超时（队列 deadline） | **10 s**（`LoopAutomationJSON.commandTimeout`） | `LoopAutomationJSON.swift:12`；`AutomationQueue.swift:32-35` |
| CLI 收响应超时 | **15 s**（10 s + 5 s） | `LoopSocketClient.swift:11-12` |
| CLI 收响应上限 | **16 MiB** | `LoopSocketClient.swift:13-14` |
| CLI 自动启动总等待 | **10 s**（`deadline(start:) = start + 10`），轮询间隔 `min(0.1, 剩余)` | `AutoStartPolicy.swift:26-33`；`LoopSocketClient.swift:80,96-107` |
| 按 bundleID 启动 app 后等窗口 | 3 s，100 ms 轮询 | `AutomationRunner.swift:17-18, 295-310` |
| 桌面切换手势窗口 | 1.1 s（settle 与 gesture 各一份） | `SpaceSwitcher.swift:163,185` |
| Dock 搬窗等桌面变化 | 2 s，50 ms 轮询 | `DockWindowMover.swift:198-205` |
| 退出码 | 0 成功 / 1 失败 / 64 `EX_USAGE` / 69 `EX_UNAVAILABLE` / 75 `EX_TEMPFAIL` | `LoopAutomationModels.swift:199-206`；`LoopCLI.swift:74-78` |

超时语义（重要）：队列 deadline 已过的命令**不会执行**，直接返回 `timeout` `"Command timed out before it started, so it didn’t run"`；已开始但超时返回 `timeout` `"Command timed out, so the action may still complete"`，且任务**不被取消**（取消可能中断一次 resize）——`AutomationQueue.swift:40-67`。

---

## 2. 服务端 `LoopSocketManager`

### 2.1 路径与权限（`LoopSocketPath.swift`）

| 项 | 规则 | 行 |
|---|---|---|
| 路径 | `confstr(_CS_DARWIN_USER_TEMP_DIR)` 的字符串 + `"loop.socket"`；`confstr` 失败回退 `NSTemporaryDirectory()`（不追加分隔符，依赖系统返回值以 `/` 结尾） | `12-14, 37-46` |
| 为什么不用 `/tmp` | 每用户临时目录，别的用户无法抢占该路径或连接 | `11` |
| 长度限制 | `sun_path` 字节容量（含结尾 NUL）；超长时 `withSocketAddress` 返回 `nil`，服务端记 `Socket path too long: …` 并放弃监听；CLI 抛 `unavailable` `Loop’s socket path is too long: <path>` | `16-35`；`LoopSocketManager.swift:68-72`；`LoopSocketClient.swift:68-71` |
| 权限 | `bind` 成功后 `chmod(path, 0o600)`（仅属主读写） | `LoopSocketManager.swift:80-81` |
| 对端校验 | 每条连接 `getpeereid` 并要求 `peerUID == getuid()`，否则记 `Rejected socket connection from another user` 并关闭 | `LoopSocketManager.swift:149-156` |
| 陈旧 socket | `start()` 先 `unlink(path)` | `:55-56` |
| 关闭时删除 | 只在 `(dev, ino)` 与本实例 bind 时记录的一致时才 `unlink`，避免删掉新实例的 socket | `:27-28, 83-86, 116-121` |

### 2.2 `LoopSocketIO.configure` 与读写常量（`LoopSocketIO.swift`）

- `configure(fd, timeout:)`：`SO_RCVTIMEO` 与 `SO_SNDTIMEO` 都设为 `tv_sec = timeout.components.seconds`（`tv_usec = 0`），并 `SO_NOSIGPIPE = 1`（写已关闭对端时不产生 `SIGPIPE`）——`:14-21`。
- `write(_:to:)`：`Array(string.utf8)` 循环 `Darwin.write`，`EINTR` 重试，`< 0` 抛 `POSIXError(errno)`——`:23-35`。
- `readToEnd(from:limit:)`：循环 `read` 到 4096 字节缓冲；`EINTR` 重试；`count == 0`（对端关闭写端）→ 返回 `String(decoding:data, as: UTF8.self)`（**非严格 UTF-8 解码**）；超过 `limit` 抛 `EMSGSIZE`；超时由 `SO_RCVTIMEO` 产生 `EAGAIN`——`:38-57`。
- `errnoDescription(_:)` = `strerror(code)`；`description(of:)` 对 `POSIXError` 用前者，否则 `localizedDescription`——`:60-67`。
- 错误映射：`EAGAIN`（超时）、`EMSGSIZE`（超长）、`EPIPE` 等（写失败）。

### 2.3 `start()` / `shutdown()`（`LoopSocketManager.swift:51-125`）

`start()`（`@MainActor`，幂等：`guard listener == nil`）：
1. `unlink(path)` 清陈旧 socket。
2. `socket(AF_UNIX, SOCK_STREAM, 0)`；失败记 `Failed to create socket: <errno>` 返回。
3. `bind`；路径过长/失败分别记日志并 `close`。
4. `chmod 0600`。
5. `lstat` 记录 `(st_dev, st_ino)`。
6. `listen(serverFD, 5)`；失败 `close + unlink`。
7. 设 `O_NONBLOCK`（避免事件到达后客户端已放弃时 `accept` 阻塞）。
8. `DispatchSource.makeReadSource(fd, queue: acceptQueue)`；事件 → `acceptConnection`；取消 → `close(serverFD)`。
9. 日志 `Listening on <path>`。

`shutdown()`：取消 listener、置 nil、按 inode 校验后 unlink、清 `boundSocketFile`、日志 `Server stopped`。

### 2.4 单连接处理流程（`handleConnection(_:) ` `:148-200`）

1. `getpeereid` 同用户校验（§2.1）→ 失败直接 `close`，**不回响应**。
2. `LoopSocketIO.configure(clientFD, timeout: 5s)`。
3. `readToEnd(limit: 4096)` 并 `trimmingCharacters(in: .whitespacesAndNewlines)`。
   - `EAGAIN` → 响应 `invalidRequest` `Loop didn’t receive the full request in time`
   - `EMSGSIZE` → 响应 `invalidRequest` `The request is too long`
   - 其他 → `invalidRequest` `Couldn’t read the request: <errno 描述>`
4. **CLI 工具安装校验**（读请求之后才做，否则在 CLI 写完前关闭会被对方看成写错误）：`commandLineToolRejectionReason()`：
   - `CommandLineToolStatus.current()` 抛错 → `Couldn’t check <symlink path>: <desc>`
   - `.notInstalled` / `.installedStale` / `.installedMissing` / `.installedWithoutAdministrator` / `.blocked` → 各自文案（见 `CommandLineToolStatus.swift:39-57`）
   - 命中则响应 `unavailable` + reason。`installedCurrent` 才算通过。
   - 注释明确：这不是安全边界（同用户任何 app 都能发 `loop://` URL）——`:175-177`。
5. 空请求 → `invalidRequest` `Empty request`。
6. `Task { @MainActor in … }`：
   - `URL(string: request)` 为 nil → `invalidRequest` `Invalid request URL: <request>`
   - `AutomationRequest.parse(url)` 失败 → 直接包成 `LoopAutomationResponse(error:)`
   - 成功 → `await AutomationQueue.shared.run(request)`
7. `respond(clientFD, LoopAutomationJSON.encodeString(response))`：写回 JSON 文本，**关闭连接即表示响应结束**（`:213-221`）。写失败只记日志。

### 2.5 并发 / 多请求 / 错误处理

- **一条连接 = 一个请求 = 一个响应**（`LoopSocketIO.swift:10`；`LoopSocketManager.swift:13-15`）。响应的完整性靠服务端 `close` 表达，没有长度前缀，没有分帧。
- 多个连接：`connectionQueue` 是 `.concurrent`，慢客户端不阻塞其他连接（`:35-40`）；`acceptQueue` 串行专管 `accept`。
- 多条命令的执行顺序：`AutomationQueue.shared` 串行 FIFO（`AutomationQueue.swift:12-51`），原因：两条命令不能挑到同一个 cycle 下一步。
- 任何读/写/解析失败都转成一条 `LoopAutomationResponse` JSON 返回（除 §2.4 步骤 1 的 UID 拒绝）；写失败无补救。
- app 退出时 `LoopSocketManager.shared.shutdown()`（`AppDelegate.swift:175`）。

### 2.6 Windows 映射（移植建议）

- **通道**：命名管道 `\\.\pipe\loop4win`（默认 `PIPE_ACCESS_DUPLEX`，`PIPE_TYPE_BYTE | PIPE_READMODE_BYTE`，`nMaxInstances ≥ 8`，`PIPE_REJECT_REMOTE_CLIENTS`）。
- **权限**：命名管道默认可被同机其他用户打开，需显式 ACL：仅当前用户 `FILE_ALL_ACCESS`（`ConvertStringSecurityDescriptorToSecurityDescriptorW("D:P(A;;GA;;;<userSID>)")`）——对应 macOS 的 `0600` + `getpeereid`。可用 `GetNamedPipeClientProcessId` + `OpenProcessToken`/`GetTokenInformation(TokenUser)` 做对端 UID 校验。
- **单连接单请求**：客户端 `CreateFileW` → `WriteFile(request)` → `FlushFileBuffers` + `DisconnectNamedPipe`-无关的「写端关闭」语义用**消息模式**或长度前缀容易实现；若坚持「写到 EOF」语义，可改为：客户端写完请求后 `FlushFileBuffers` 并发送半关闭无法在管道上表达 → **建议协议加 4 字节小端长度前缀**，或逐字节读到 `\0`（但请求是 URL 文本，不含 NUL）——**推荐**：客户端写 `request + "\n"`，服务端读头（`PeekNamedPipe`/读到 `\n` 为止，上限 4096），随后写响应并 `FlushFileBuffers`，然后 `DisconnectNamedPipe`。响应用「服务端关闭管道句柄」表达结束，客户端读 `ERROR_BROKEN_PIPE` 即完成，与源语义等价。
- **超时**：`SetNamedPipeHandleState` 不支持直接超时；用 `CreateFileW` 的 `lpOverlapped` + `WaitForSingleObject(timeout)` 实现 5 s / 15 s；请求上限 4096、响应上限 16 MiB 由读循环硬限制。
- **一次一连接**：保留 `CreateNamedPipe` 实例池 + `ConnectNamedPipe`；并发连接用线程池，命令执行仍用串行队列。
- **陈旧实例**：管道不存在即自动「清理」，不需要 unlink；但仍需单实例互斥（见 §10.7）。
- **CLI 安装校验**：Windows 无符号链接提权问题，可去掉；但需要等价保护：若 `loop.exe` 不在 app 目录同侧则报 `unavailable`（或直接允许，见 §14 问题 3）。

---

## 3. 完整响应模型

### 3.1 信封 `LoopAutomationResponse`（`LoopAutomationModels.swift:235-257`）

| 字段 | 类型 | 规则 |
|---|---|---|
| `version` | Int | 恒为 `1`（`currentVersion`，`:237`） |
| `success` | Bool | `true` 且 `result != null` 且 `error == null`；或 `false` 且反向 |
| `result` | `LoopAutomationResult?`，`@NullEncoded` | 缺失时编 `null` |
| `error` | `LoopAutomationError?`，`@NullEncoded` | 缺失时编 `null` |

四个键**永不缺失**（`@NullEncoded` 把 `nil` 编成 `null`，`NullEncoded.swift:25-32`）。

### 3.2 result kind 与字段（`LoopAutomationModels.swift:15-177`）

`result` 对象 = `{ "kind": <kind>, ...payload 的键平铺 }`（`encode(to:)` 先编 `kind`，再让 payload 编进同一个 encoder，`:160-176`）。

| kind | 键（排序后） | 字段定义 |
|---|---|---|
| `windowList` | `kind`, `windows` | `windows: [LoopWindowSummary]` |
| `screenList` | `kind`, `screens` | `screens: [LoopScreenSummary]` |
| `actionList` | `actions`, `kind` | `actions: [LoopActionSummary]` |
| `bindingList` | `bindingKind`, `bindings`, `kind` | `bindingKind: LoopBindingKind`, `bindings: [LoopBindingSummary]` |
| `run` | `action`, `kind`, `target`, `window` | `LoopRunResult` |

元素模型：

| 模型 | 字段（类型；可空性） |
|---|---|
| `LoopRect` | `x`,`y`,`width`,`height`：`CGFloat`（JSON 数字，可小数） |
| `LoopWindowSummary` | `id`: u32 窗口号（CGWindowID）; `bundleID`: string\|null; `appName`: string\|null; `title`: string\|null; `frame`: LoopRect |
| `LoopScreenSummary` | `id`: u32（`displayID ?? 0`）; `name`: string; `frame`: LoopRect; `isMain`: bool |
| `LoopActionSummary` | `key`: string; `name`: string; `category`: string |
| `LoopBoundAction` | `key`: string（内置动作 key，或 `custom`/`cycle`/`stash`）; `name`: string |
| `LoopBindingSummary` | `kind`: `"keybind"\|"gesture"\|"radial-menu"`; `id`: string\|null; `target`: string\|null; `action`: `LoopBoundAction`\|null; `linkedTarget`: string\|null; `trigger`: string\|null; `isActive`: bool; `note`: string\|null |
| `LoopRunResult` | `target`: string; `action`: LoopBoundAction; `window`: LoopWindowSummary\|null |

稳定字段 vs 展示字段（`LoopAutomationModels.swift:12`）：`key`,`id`,`target`,`code` 稳定；`name`,`title`,`category`,`trigger`,`note` 是展示文本（会本地化/随设置变化）。

### 3.3 各 kind 完整 JSON 示例（所有键都在，缺失为 `null`）

**windowList**

```json
{
  "error" : null,
  "result" : {
    "kind" : "windowList",
    "windows" : [
      {
        "appName" : "Safari",
        "bundleID" : "com.apple.Safari",
        "frame" : {
          "height" : 900,
          "width" : 1440,
          "x" : 0,
          "y" : 0
        },
        "id" : 1234,
        "title" : "Apple – Start"
      },
      {
        "appName" : null,
        "bundleID" : null,
        "frame" : {
          "height" : 300,
          "width" : 400,
          "x" : 100,
          "y" : 120
        },
        "id" : 5678,
        "title" : null
      }
    ]
  },
  "success" : true,
  "version" : 1
}
```

**screenList**

```json
{
  "error" : null,
  "result" : {
    "kind" : "screenList",
    "screens" : [
      {
        "frame" : {
          "height" : 982,
          "width" : 1512,
          "x" : 0,
          "y" : 0
        },
        "id" : 1,
        "isMain" : true,
        "name" : "Built-in Retina Display"
      },
      {
        "frame" : {
          "height" : 1080,
          "width" : 1920,
          "x" : 1512,
          "y" : 0
        },
        "id" : 2,
        "isMain" : false,
        "name" : "DELL U2720Q"
      }
    ]
  },
  "success" : true,
  "version" : 1
}
```

**actionList**（截断示意，真实含全部可运行动作）

```json
{
  "error" : null,
  "result" : {
    "actions" : [
      { "category" : "Halves", "key" : "left-half", "name" : "Left Half" },
      { "category" : "Halves", "key" : "right-half", "name" : "Right Half" },
      { "category" : "Screen Switching", "key" : "next-screen", "name" : "Next Screen" }
    ],
    "kind" : "actionList"
  },
  "success" : true,
  "version" : 1
}
```

**bindingList**（见 §5.7 完整示例）

**run**

```json
{
  "error" : null,
  "result" : {
    "action" : {
      "key" : "custom",
      "name" : "Portrait"
    },
    "kind" : "run",
    "target" : "keybind:portrait",
    "window" : {
      "appName" : "Safari",
      "bundleID" : "com.apple.Safari",
      "frame" : {
        "height" : 600,
        "width" : 740,
        "x" : 0,
        "y" : 0
      },
      "id" : 1234,
      "title" : "Apple – Start"
    }
  },
  "success" : true,
  "version" : 1
}
```

**run（桌面切换动作 → `window` 为 null）**

```json
{
  "error" : null,
  "result" : {
    "action" : {
      "key" : "switch-to-next-space",
      "name" : "Switch to Next Desktop"
    },
    "kind" : "run",
    "target" : "switch-to-next-space",
    "window" : null
  },
  "success" : true,
  "version" : 1
}
```

**失败示例（无可用路由提示）**

```json
{
  "error" : {
    "availableRoutes" : null,
    "code" : "notFound",
    "message" : "Unknown action: sideways",
    "replacementRoute" : "loop://list/actions"
  },
  "result" : null,
  "success" : false,
  "version" : 1
}
```

**失败示例（带 `availableRoutes`，来自 `LoopRoute` 扩展 `LoopRoute.swift:124-132`）**

```json
{
  "error" : {
    "availableRoutes" : [
      "loop://list/windows",
      "loop://list/screens",
      "loop://list/actions",
      "loop://list/keybinds",
      "loop://list/gestures",
      "loop://list/radial-menu",
      "loop://run/right-half",
      "loop://run/next-screen",
      "loop://run/keybind:<id>",
      "loop://run/radial-menu:<id>"
    ],
    "code" : "invalidRequest",
    "message" : "Unknown command: dance",
    "replacementRoute" : null
  },
  "result" : null,
  "success" : false,
  "version" : 1
}
```

> 各消息的 `availableRoutes` 规则见 `AutomationRequest.swift:77-102`：`list` 错误 → 6 个 list 路由；`run` 错误 → 4 个示例 run 路由；无命令/未知命令 → 两者拼接。

### 3.4 错误对象 `LoopAutomationError` 与错误码表

字段（`LoopAutomationModels.swift:215-233`，排序后键为 `availableRoutes`, `code`, `message`, `replacementRoute`）：

| 键 | 类型 | 说明 |
|---|---|---|
| `code` | enum 字符串 | 见下表 |
| `message` | string | 人类可读，可能本地化 |
| `replacementRoute` | string\|null | 建议改用的路由（`loop://…` 形式），可为 null |
| `availableRoutes` | [string]\|null | 可用路由列表（`loop://…` 形式），可为 null；空数组编成 `null` |

错误码（`LoopAutomationModels.swift:180-213`）与退出码：

| code | 含义（注释原文摘要） | exitCode |
|---|---|---|
| `invalidRequest` | 不是合法命令或某个值畸形 | 64 `EX_USAGE` |
| `notFound` | 动作/绑定/窗口/屏幕/app 不存在 | 1 `EXIT_FAILURE` |
| `noWindow` | 动作需要窗口但没有 | 1 |
| `excludedApp` | 窗口来自设置里排除的 app | 1 |
| `fullscreenWindow` | 窗口全屏且 Loop 设为忽略 | 1 |
| `unavailable` | Loop 无法执行命令（未运行、CLI 工具未安装、缺 Accessibility） | 69 `EX_UNAVAILABLE` |
| `timeout` | 未按时完成，可能仍在完成 | 75 `EX_TEMPFAIL` |
| `failed` | 执行了但没成功 | 1 |

### 3.5 版本兼容规则

1. **编解码两端都不严格**（`NullEncoded.swift:10-23,37-42`）：
   - 编码：`nil` → `null`。
   - 解码：`null`、缺键、或该版本读不懂的值（例如新版 Loop 的 result kind）→ `nil`，响应其余部分仍能读出。
2. **未知错误码 → `failed`**（`LoopAutomationErrorCode.init(from:)` `LoopAutomationModels.swift:209-212`）。
3. **未知 result kind → `result = nil`**（`LoopAutomationResult` 解码时 `kind` 解不出来会抛错，但 `@NullEncoded` 用 `try?`吞掉 → `result = null`，而 `success` 仍为 `true`）；测试 `LoopAutomationTests.swift:338-346` 证明此契约。
4. **未知多余键** → 忽略（`JSONDecoder` 默认行为）。
5. 版本号策略（`LoopAutomationModels.swift:13, 236-237`）：version 1 只增键/增 result kind/增错误码；破坏性变化才升 `version`；**读者应忽略自己不认识的东西**。
6. 编码失败的兜底字符串（硬编码，字段齐全）：`LoopAutomationJSON.swift:21-23`：
   ```json
   {"error":{"availableRoutes":null,"code":"failed","message":"Couldn’t encode the response","replacementRoute":null},"result":null,"success":false,"version":1}
   ```
7. 解码用 `JSONDecoder()` 默认配置（非严格日期等无日期字段）——`LoopAutomationJSON.swift:32-34`。

### 3.6 编码器约定（`LoopAutomationJSON.swift`）

- `makeEncoder()`：`outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]`（`:14-18`）。**`withoutEscapingSlashes` 很重要**：`loop://list/windows` 不会写成 `loop:\/\/list\/windows`。
- `encodedFailure(_:message:)`：一行快捷构造失败响应（`:28-30`）。
- `commandTimeout = .seconds(10)`：既是队列 deadline 基准，也是 CLI 客户端超时基准（`:11-12`）。

### 3.7 Windows 映射（移植建议）

- 用 `serde_json` 序列化时对齐：`to_string_pretty` 为 4 空格且 `"key": value`，若要逐字节兼容 mac 输出，需自定义 `PrettyFormatter`（2 空格 + `" : "`）；**建议**对齐语义（键排序、null 保留、不转义 `/`），不追求空白字节一致（脚本应 `json.loads`）。若必须逐字节（可能有人 `diff` 断言），实现自定义 formatter 即可。
- `NullEncoded<T>` → `Option<T>` 配 `#[serde(default)]` 且 `skip_serializing_if` **禁止使用**（必须输出 `null`）。
- 未知 kind → `result: None`；未知 code → `failed`：手写 `Deserialize`（`#[serde(other)]` 只能用于单元变体，无法携带 message，所以应用 `String` 反序列化后 `FromStr`）。

---

## 4. 路由与目标解析

### 4.1 `LoopRoute`（`LoopRoute.swift`）

```
enum LoopRoute { case list(LoopListSubject); case run(LoopTarget) }
```

| 成员 | 规则 | 行 |
|---|---|---|
| `components` | `.list(s)` → `["list", s.rawValue]`；`.run(t)` → `["run", t.description]` | `37-44` |
| `displayString` | `"loop://" + components.joined("/")`（**不编码**，给人看；id 含 `/` 时不能反向解析） | `46-49` |
| `url(queryItems:)` | scheme `loop`、host `components[0]`、`percentEncodedPath = "/" + components[1..]`（编码字符集 = `urlPathAllowed` 去掉 `/`）、空 query 时不设 `queryItems`；`URLComponents.url` 失败即 `preconditionFailure` | `52-69` |
| `init?(components:)` | 必须恰好 2 段；`components[0].lowercased()` ∈ {`list`,`run`}；`list` 用 `LoopListSubject(rawValue: components[1].lowercased())`；`run` 用 `LoopTarget(components[1])`（**id 大小写保留**） | `71-90` |
| `init?(string:)` | 先 `pathComponents(of:)` 再 `init(components:)` | `93-99` |
| `pathComponents(of:)` | 必须以 `loop://` 开头（**锚定、大小写不敏感**）；丢弃 `?` 之后；按 `/` 切分（忽略空段）；每段 `removingPercentEncoding` | `102-111` |
| `commandLineInvocation(executableName:)` | `([exe] + components.map(shellQuoted)).joined(" ")` | `113-115` |
| `shellQuoted(_:)` | 若串中含**空白**或 `'` `"` `\` `$` `` ` `` 之一 → `'…'` 包裹并把内部 `'` 替换为 `'\''`；否则原样 | `117-121` |

实测契约（`LoopAutomationTests.swift:490-499`）：

| route | invocation（exe=`loop`） |
|---|---|
| `.list(.radialMenu)` | `loop list radial-menu` |
| `.run(.binding(.keybind, id:"portrait"))` | `loop run keybind:portrait` |
| `.run(.binding(.keybind, id:"my layout"))` | `loop run 'keybind:my layout'` |
| `.run(.binding(.keybind, id:"it's"))` | `loop run 'keybind:it'\''s'` |

> `LoopRoute(string:)` 同时接受 `displayString` 与编码 URL；`loop://run`（1 段）→ `nil`（测试 `:60-61`）。

### 4.2 `LoopTarget` / `LoopBindingKind`（`LoopTarget.swift`）

`LoopBindingKind: String, CaseIterable, Codable`：`keybind`、`gesture`、`radial-menu`（rawValue 带连字符）。附加：`noun` = `keybind`/`gesture`/`radial menu action`（`:17-23`）；`listSubject` = `keybinds`/`gestures`/`radialMenu`（`:25-31`）。

`LoopTarget`：`.action(String)`（内置动作 kebab key）| `.binding(LoopBindingKind, id: String)`。

`init?(_ string:)`（`:41-58`）：
1. `trimmingCharacters(in: .whitespaces)`（**仅两端空白**，非换行）；空 → `nil`。
2. 找**第一个** `:`；没有 → `.action(trimmed)`（**不做小写化、不校验**；key 的匹配推迟到 `builtInAction(named:)`，大小写/连字符不敏感）。
3. 有 `:`：`id` = 之后全部（**原样保留大小写和空格**）；`kind` = 之前部分 `.lowercased()` 必须是 `keybind`/`gesture`/`radial-menu`，且 `id` 非空，否则 `nil`。
4. `description`：action → `key`；binding → `"\(kind.rawValue):\(id)"`。

测试（`LoopAutomationTests.swift:35-43`）：`left-half`→`.action`；`keybind:portrait`→binding；`Radial-Menu:top-cycle`→binding（kind 小写化）；`gesture:left-half` 的 description 原样；`menu:top-cycle` → `nil`；`keybind:` → `nil`；`" "` → `nil`。

### 4.3 `LoopListSubject`（`LoopRoute.swift:11-30`）

| 取值（rawValue，CLI/route 用） | `pluralNoun`（用于 "No …" 文案与 `list` 的 abstract） |
|---|---|
| `windows` | `windows` |
| `screens` | `screens` |
| `actions` | `actions` |
| `keybinds` | `keybinds` |
| `gestures` | `gestures` |
| `radial-menu` | `radial menu actions` |

`CaseIterable`，声明顺序即 `allCases` 顺序（`windows, screens, actions, keybinds, gestures, radialMenu`），影响 `availableRoutes` 顺序与 `list` 帮助文案。

### 4.4 `LoopTargetOptions`（`LoopTargetOptions.swift`）

- 字段：`windowID: UInt32?`、`bundleID: String?`、`screenID: UInt32?`；默认全 nil。
- `isEmpty`：三者皆 nil（`:33-35`）。
- `problem`（`:37-47`）：`windowID != nil && bundleID != nil` → `.windowAndBundleID`；`bundleID` trim 后为空 → `.emptyBundleID`；否则 nil。**注意校验顺序**：冲突先于空串。
- `queryItems`（`:49-55`）：固定顺序 `windowID`, `bundleID`, `screenID`，只输出非 nil 项，值为十进制字符串。
- 往返契约：`try LoopTargetOptions(queryItems: options.queryItems) == options`（`AutomationExecutionTests.swift:12-22`）。
- `init(queryItems:)` 抛错行为见 §1.4；`throws(LoopAutomationError)`（Swift 类型化 throws）。

### 4.5 `LoopAutomationIdentity`（`LoopAutomationIdentity.swift`）—— 与 settings 文件 id 一致

**`kebabCase(_:)`**（`:14-43`）：
1. 先 `folding(options: .diacriticInsensitive, locale: nil)` 去变音符（`Café`→`Cafe`）。
2. 逐字符：非 ASCII 或非字母/数字 → 断词并跳过（所以 CJK、空格、`+`、`/` 都是分隔符）。
3. 断词条件（当前 `word` 非空时）：`(character.isUppercase && 下一个字符是 ASCII 小写)` 或 `当前字符与 word 末字符「数字↔字母」性质变化`。
4. 字符 `lowercased()` 追加进 word。
5. 以 `-` 连接所有 word。

契约（`LoopAutomationTests.swift:15-27`）：

| 输入 | 输出 |
|---|---|
| `HTTPServer` | `http-server` |
| `macOSCenter` | `macos-center` |
| `MoveToSpace12` | `move-to-space-12` |
| `Top Cycle` | `top-cycle` |
| `Maximize + macOS Center` | `maximize-macos-center` |
| `Café Layout` | `cafe-layout` |
| `Left 1/3` | `left-1-3` |
| `日本語` | `""`（空串） |

**`isValidID(_:)`**（`:46-48`）：非空，且每个字符都是 ASCII 字母/数字/`-`/`_`。

**`nextFreeID(_:taken:)`**（`:51-61`）：`id` 未被占用则返回 `id`；否则从 `2` 起找第一个不在 `taken` 的 `"\(id)-\(n)"`。

**`ids(for:reserving:)`**（`:78-89`）：`taken = reserved ∪ 所有非 nil configID`；遍历绑定：有 `configID` 就直接用（**不与 taken 查重**），否则 `nextFreeID(idStem(binding.bindingTarget), taken:)` 并加入 `taken`。

**`idStem(_:)`**（`:92-105`）：无 action → `"link"`；action 的方向属于 `{custom, stash, cycle}` 且 `name` 非 nil → `kebabCase(name)`（非空时用它）；否则 `action.direction.automationKey`。

**`cliIDs(of:in:)`**（`:64-71`）：`reserved = resolver.linkedIDs(of: kind)`；`.keybind` → 全部 `resolver.keybinds`；`.gesture` → **仅 `bindingTarget != nil` 的** gestures；`.radialMenu` → 全部 `radialMenuActions`；返回 `[UUID: String]`（UUID 来自 `binding.id`；重复键取第一个）。

**`WindowDirection.automationKey`**（`LoopAutomationCatalog.swift:239-241`）：`noAction` → `"none"`，其余 `kebabCase(rawValue)`。契约值（`LoopAutomationTests.swift:66-76`）：

| direction | key |
|---|---|
| `leftHalf` | `left-half` |
| `macOSCenter` | `macos-center` |
| `moveToSpace12` | `move-to-space-12` |
| `focusNextInStack` | `focus-next-in-stack` |
| `topTwoThirds` | `top-two-thirds` |
| `maximize` | `maximize` |
| `noAction` | `none` |

**`WindowDirection.matching(_:)`**（`LoopAutomationCatalog.swift:244-251`）：`compact = name.lowercased().removing("-")`；`compact == "noaction"` → `.noAction`；否则遍历 `allCases`，比较 `automationKey` 去 `-` 后是否等于 `compact`。契约（`LoopAutomationTests.swift:84-96`）：`lefthalf`/`left-half`/`LeftHalf` → `.leftHalf`；`macoscenter`/`MacOSCenter` → `.macOSCenter`；`movetospace12`/`move-to-space12` → `.moveToSpace12`；`noaction`/`none` → `.noAction`；`sideways` → `nil`。

**`WindowDirection.isRunnableOnItsOwn`**（`LoopAutomationCatalog.swift:254-256`）：`!isNoOp && !isCustomizable && self != .cycle`，其中 `isNoOp = [.noSelection, .noAction].contains(self)`（`WindowDirection.swift:125`），`isCustomizable = [.custom, .stash].contains(self)`（`:137`）。

---

## 5. `LoopAutomationCatalog` 构建规则

结构：`init(resolver: BindingLinkResolver = .current, triggerKey: Set<CGKeyCode> = Defaults[.triggerKey])`；缓存 `conflictingKeybindIDs`（`Keybind.conflictingIDs(in:triggerKey:)`）与 `ids: [LoopBindingKind: [UUID: String]]`（每 kind 用 `LoopAutomationIdentity.cliIDs`）——`LoopAutomationCatalog.swift:50-54`。

`Binding` 结构（`:15-44`）：`identity: BindingIdentity`、`id: String?`、`action: WindowAction?`、`linkedTarget: LoopTarget?`、`trigger: String?`、`isActive: Bool`、`note: String?`。`target = id.map { .binding(identity.kind, id: $0) }`。`summary` 直接映射到 `LoopBindingSummary`（`linkedTarget?.description`、`target?.description`、`action.map(boundAction)`）。

### 5.1 builtInActions（actionList 数据源）——`LoopAutomationCatalog.swift:59-70`

```swift
PickerSection.windowDirections(allDesktops: true).flatMap { section in
    section.items.filter(\.isRunnableOnItsOwn).map { ($0, section.title) }
}
```

- 每个 action 的三个字段：`key = direction.automationKey`、`name = direction.name`（本地化展示名，`Loop/Automation/AutomationRunner.swift:42-45`）、`category = section.title`。
- **分节 → category 映射**（`Loop/Utilities/PickerList.swift:184-218`，`allDesktops: true` 时 `desktopCount = nil`，不做数量裁剪）：

| 顺序 | category（英文源串） | 该节内容（`WindowDirection` 静态组，`WindowDirection.swift:88-122`） | 经 `isRunnableOnItsOwn` 过滤后 |
|---|---|---|---|
| 1 | `General` | fullscreen, maximize, almostMaximize, maximizeHeight, maximizeWidth, fillAvailableSpace, center, macOSCenter, minimize, minimizeOthers, hide, close | 全部保留 |
| 2 | `Halves` | topHalf, verticalCenterHalf, bottomHalf, leftHalf, horizontalCenterHalf, rightHalf | 全部保留 |
| 3 | `Quarters` | topLeftQuarter, topRightQuarter, bottomLeftQuarter, bottomRightQuarter | 全部保留 |
| 4 | `Horizontal Thirds` | rightThird, rightTwoThirds, horizontalCenterThird, leftTwoThirds, leftThird | 全部保留 |
| 5 | `Vertical Thirds` | topThird, topTwoThirds, verticalCenterThird, bottomTwoThirds, bottomThird | 全部保留 |
| 6 | `Horizontal Fourths` | firstFourth, secondFourth, thirdFourth, fourthFourth, leftThreeFourths, rightThreeFourths | 全部保留 |
| 7 | `Screen Switching` | nextScreen, previousScreen, leftScreen, rightScreen, topScreen, bottomScreen | 全部保留 |
| 8 | `Move Window to Desktop`（仅 macOS ≥ 14 且组非空） | desktopMoves：nextSpace, previousSpace, moveToSpace1…16 | 全部保留 |
| 9 | `Switch Desktop`（组非空时） | desktopSwitches：switchToNextSpace, switchToPreviousSpace, switchToSpace1…16 | 全部保留 |
| 10 | `Size Adjustment` | larger, smaller, scaleUp, scaleDown | 全部保留 |
| 11 | `Shrink` | shrinkTop…shrinkVertical | 全部保留 |
| 12 | `Grow` | growTop…growVertical | 全部保留 |
| 13 | `Move` | moveUp, moveDown, moveRight, moveLeft | 全部保留 |
| 14 | `Focus` | focusUp, focusDown, focusRight, focusLeft, focusNextInStack | 全部保留 |
| 15 | `Stash` | [stash, unstash] | **只留 `unstash`**（`stash` 是 customizable） |
| 16 | `Go Back` | [initialFrame, undo] | 全部保留 |

- `allDesktops: true` 保证不管当前有几张桌面都列出全部编号动作（测试 `LoopAutomationTests.swift:123-135`）；macOS < 14 时第 8 节整体消失（测试里对应断言 `WindowDirection.desktopSwitches` 必有）。
- 顺序即 actionList 顺序。

### 5.2 `builtInAction(named:)`（`:68-70`）

`WindowDirection.matching(name).flatMap { $0.isRunnableOnItsOwn ? $0 : nil }`。契约（`:137-142`）：`left-half` → `.leftHalf`；`custom` → nil；`cycle` → nil；`none` → nil。

`boundAction(_:)`（`:72-74`）：`LoopBoundAction(key: action.direction.automationKey, name: action.getName())`；`nonisolated`。

### 5.3 keybindRows（`:78-101`）

对 `resolver.keybinds` 逐项（保持顺序）：

| 字段 | 取值 |
|---|---|
| `identity` | `keybind.identity`（kind = `.keybind`） |
| `id` | `ids[.keybind][identity.id]`（keybind 恒有） |
| `action` | `keybind.resolvedAction(with: resolver)`（链接未解析时为 nil） |
| `linkedTarget` | `linkedTarget(keybind.target.link)` |
| `trigger` | `keybind.isAssigned ? keybindDescription(keybind) : nil`；`keybindDescription = bypassTriggerKey ? keyCombinationDescription : "Trigger + \(combination)"`（`:229-232`） |
| `isActive` | `keybind.isAssigned && !hasConflict`，`hasConflict = conflictingKeybindIDs.contains(keybind.id)` |
| `note`（按优先级短路） | ① `missingLinkNote(keybind.target.link)`；② `!isAssigned` → `"No keys"`；③ `hasConflict` → `"Conflicts with another keybind"`；④ 否则 `nil` |

### 5.4 radialMenuRows（`:113-128`）

对 `resolver.radialMenuActions` 逐索引：

| 字段 | 取值 |
|---|---|
| `identity` | `action.identity`（kind = `.radialMenu`） |
| `id` | `ids[.radialMenu][identity.id]` |
| `action` | `action.resolvedAction(with: resolver)` |
| `linkedTarget` | `linkedTarget(action.target.link)` |
| `trigger` | `index == actions.count - 1 ? "Center" : "Slot \(index + 1)"`（**最后一个就是中心槽**） |
| `isActive` | 恒 `true` |
| `note` | `missingLinkNote(action.target.link)` |

### 5.5 gestureRows（`:130-157`）

- `activeIDs = Set(GestureBinding.activeGestures(in: resolver.gestures).map(\.id))`；`isActive = activeIDs.contains(gesture.id)`。
- 各字段：

| 字段 | 取值 |
|---|---|
| `identity` | `gesture.identity`（kind = `.gesture`） |
| `id` | `ids[.gesture][identity.id]`；**`bindingTarget == nil` 的（如打开径向菜单的手势）没有 id → nil**（`LoopAutomationIdentity.swift:68`） |
| `action` | `gesture.resolvedAction(with: resolver)`；`bindingTarget == nil` → nil |
| `linkedTarget` | `linkedTarget(gesture.bindingTarget?.link)` |
| `trigger` | `gestureDescription`：`displayName` 为 nil → nil；否则 `"\(displayName), \(effectiveActivationZone.displayName)"`（`:221-227`） |
| `note`（按优先级） | ① `bindingTarget == nil` → `"Can’t be run"`；② `missingLinkNote(bindingTarget?.link)`；③ `!isAssigned` → `"No gesture"`；④ `!isActive` → `"Conflicts with another gesture"`；⑤ `nil` |

### 5.6 `missingLinkNote` / `linkedTarget` / `activeRadialMenuSlot`（`:179-217`）

`missingLinkNote(_ link:)`：
1. `link == nil` 或 `resolver.resolvedAction(for: link) != nil` → `nil`。
2. 否则若 `resolver.identity(of: link)` 存在：
   - `resolver.target(of: identity) != nil` → `"Links to something that doesn’t run an action"`
   - 否则 → `"Links to a gesture that opens the radial menu"`
3. 否则（目标已删）按 `link.kind`：
   - `.keybind` → `"Links to a keybind that was removed"`
   - `.gesture` → `"Links to a gesture that was removed"`
   - `.radialMenu` → `"Links to a radial menu action that was removed"`

`linkedTarget(_ link:)`：
- `link == nil` 或 `resolver.identity(of: link) == nil`（目标已删）→ `nil`。
- `identity.kind == .radialMenu` → 先 `activeRadialMenuSlot(for: identity)`，再 `id(of: slot.identity).map { .binding(.radialMenu, id: $0) }`；找不到活跃槽 → `nil`。
- 其他 → `id(of: identity).map { .binding(identity.kind, id: $0) }`。

`activeRadialMenuSlot(for:)`：
1. `saved = resolver.savedRadialMenuActions.first { $0.id == identity.id }`；无 → `nil`。
2. `resolver.radialMenuActions.first { $0 == saved }` 命中 → 返回它。
3. 否则（自定义关闭时未改动的默认槽可能有不同运行时 UUID）：要求 `saved.configID != nil`、`saved.target.action != nil`，在 `radialMenuActions` 中找 `configID == saved.configID` 且 `active.target.action?.semanticKey == saved.action.semanticKey` 的活跃槽；找到返回，否则 `nil`。

### 5.7 `legacyKeybind(named:scope:)`（`:104-111`）

```swift
let name = name.lowercased()
let index = resolver.keybinds.firstIndex { keybind in
    guard let action = keybind.target.action, action.name?.lowercased() == name else { return false }
    return scope == .keybinds || action.direction.isCustomizable
}
return index.map { keybindRows[$0] }
```

要点：匹配的是**keybind 自身保存的 action name**（不是解析后的链接目标、不是 configID）；大小写不敏感；`.customOrBuiltIn` 只允许 `custom`/`stash`（即 `isCustomizable`），`.keybinds` 允许任意方向；取**第一个**匹配；返回 `keybindRows` 同一索引的行。

`binding(of:id:)`（`:167-170`）：`id.lowercased()` 与各行的 `id.lowercased()` 比较，取第一个。

### 5.8 `keybindRows` id 契约（测试）

`LoopAutomationTests.swift:159-175`：输入 6 个 keybind → id `["portrait","portrait-2","halves","left-half","custom","custom-2"]`，target `keybind:…`，isActive `[true,false,false,true,false,false]`。
`:204-215`：非拉丁名的 cycle（`上側サイクル`/`右側サイクル`）→ id `["cycle","cycle-2"]`（回退到 action key）。
`:276-284`：显式 `configID = "left-half"` 保留，其它按顺序避让 → `["left-half-2","left-half","maximize"]`。
`:296-301`：改名后仍用 configID 查（`configID:"portrait"` 可查到，`"landscape"` 查不到）。
`:303-310`：两个 keybind 用同一 Return 键 → 两者 `!isActive` 且 note = `"Conflicts with another keybind"`。
`:177-191`：径向行 `id = ["link","maximize"]`、`linkedTarget = keybind:portrait`、`action.name = "Portrait"`、`trigger = ["Slot 1","Center"]`。
`:193-202`：链接到已删 keybind → `action == nil`、note = `"Links to a keybind that was removed"`；正常行 note nil。
`:217-230`：手势行 id `[nil,"left-half","left-half-2"]`；第 3 行（未分配）`isActive == false`。
`:232-250`：跨类型链接：keybind→gesture 得 `id "link"`、`linkedTarget "gesture:top-half"`、`action.direction == .topHalf`；径向→keybind(link) 得 `linkedTarget "keybind:link"` 且 note `"Links to something that doesn’t run an action"`；径向→已删 gesture note `"Links to a gesture that was removed"`。
`:252-274`：自定义关闭时未改动的默认径向槽仍能解析（`linkedTarget = radial-menu:top-cycle`），改过的则 `linkedTarget == nil` 且 action 为 `maximize`。

### 5.9 bindingList 完整 JSON 示例（keybinds）

```json
{
  "error" : null,
  "result" : {
    "bindingKind" : "keybind",
    "bindings" : [
      {
        "action" : {
          "key" : "maximize",
          "name" : "Maximize"
        },
        "id" : "maximize",
        "isActive" : true,
        "kind" : "keybind",
        "linkedTarget" : null,
        "note" : null,
        "target" : "keybind:maximize",
        "trigger" : "Trigger + ↩"
      },
      {
        "action" : {
          "key" : "cycle",
          "name" : "Halves"
        },
        "id" : "halves",
        "isActive" : false,
        "kind" : "keybind",
        "linkedTarget" : null,
        "note" : "No keys",
        "target" : "keybind:halves",
        "trigger" : null
      },
      {
        "action" : {
          "key" : "custom",
          "name" : "Portrait"
        },
        "id" : "portrait",
        "isActive" : true,
        "kind" : "keybind",
        "linkedTarget" : null,
        "note" : null,
        "target" : "keybind:portrait",
        "trigger" : "Trigger + P"
      },
      {
        "action" : null,
        "id" : "link",
        "isActive" : true,
        "kind" : "keybind",
        "linkedTarget" : "gesture:top-half",
        "note" : null,
        "target" : "keybind:link",
        "trigger" : "Trigger + L"
      }
    ],
    "kind" : "bindingList"
  },
  "success" : true,
  "version" : 1
}
```

gesture bindingList 中「打开径向菜单」的行形态：

```json
{
  "action" : null,
  "id" : null,
  "isActive" : true,
  "kind" : "gesture",
  "linkedTarget" : null,
  "note" : "Can’t be run",
  "target" : null,
  "trigger" : "2-finger Radial Menu, Title bar"
}
```

径向槽（Center）行形态：`"target" : "radial-menu:top-cycle"`，`"trigger" : "Center"`，`"kind" : "radial-menu"`，`"isActive" : true`。

---

## 6. `AutomationRunner`

`@MainActor struct AutomationRunner`；`response(for:) async -> LoopAutomationResponse`（`AutomationRunner.swift:16-29`）：

```
.route(.list(subject))            → listResponse(subject)
.route(.run(target))              → await run(target, options: request.options)
.legacyNamedAction(name, scope)   → await runKeybind(named: name, scope: scope, options: request.options)
```

### 6.1 list 数据来源（`:33-77`）

| subject | 来源 | 备注 |
|---|---|---|
| `windows` | `WindowUtility.windowList()` 过滤：`window.nsRunningApplication != nil`、`app.activationPolicy == .regular`、`!window.isApplicationHidden`、`!window.minimized` | 排除后台 app、隐藏 app、最小化窗口（`:67-77`） |
| `screens` | `NSScreen.screens.map(screenSummary)`（顺序即系统顺序） | `id = displayID ?? 0`、`isMain = (screen == NSScreen.main)`（`:364-371`） |
| `actions` | `LoopAutomationCatalog.builtInActions()`，映射 `LoopActionSummary(key: automationKey, name: direction.name, category: $0.category)` | 见 §5.1 |
| `keybinds` | `LoopAutomationCatalog().bindings(of: .keybind).map(\.summary)` | `bindingKind: "keybind"` |
| `gestures` | 同上 `.gesture` | |
| `radial-menu` | 同上 `.radialMenu` | |

`windowSummary`（`:353-362`）：`id = window.cgWindowID`；`bundleID = app?.bundleIdentifier`；`appName = app?.localizedName`；`title = window.title`；`frame = LoopRect(window.frame)`。

### 6.2 run 主流程（`:81-217`）

**入口分支（`:81-106`）**

1. `.action(key)`：
   - `builtInAction(named: key)` 为 nil → `notFound` `Unknown action: <key>`，`suggesting: .list(.actions)`。
   - 成功 → `run(WindowAction(direction), target: .action(direction.automationKey), options:)`（target 用**规范化后的 key**）。
2. `.binding(kind, id)`：
   - `binding(of: kind, id: id)` 为 nil → `notFound` `Unknown <kind.noun>: <id>`，`suggesting: .list(kind.listSubject)`。
   - `binding.action == nil || action.direction.isNoOp` → `failed` `"<target> doesn’t run an action"`。
   - **副作用**：若 `binding.id != nil`，`BindingStore.keep(id, for: binding.identity)` —— 把 CLI 调用的 id 固化，改名后仍可寻址（`:99-102`）。
   - 成功 → `run(action, target: target, options:)`（target 用调用方原文）。

**`run(action:target:options:)`（`:126-217`），逐条守卫**

| # | 条件 | 结果 |
|---|---|---|
| 1 | `AccessibilityManager.shared.isGranted == false` | `unavailable` `Loop needs Accessibility access to move windows. Grant it in System Settings, then try again.` |
| 2 | `action.direction.switchesDesktop` 且（`windowID != nil` 或 `bundleID != nil`） | `invalidRequest` `"<actionKey> switches the desktop under the cursor, so it can’t target a window or app"` |
| 3 | 窗口解析（`resolveWindow`）；`switchesDesktop` 时直接 `window = nil`（不解析） | 见 §6.3 |
| 4 | `resolveCycle(action, for: window)` 为 nil 或解析后 `direction.isNoOp` | `failed` `"<target> has nothing to run"` |
| 5 | 解析后 `resolvedAction.direction.switchesDesktop` 且带 windowID/bundleID | 同 #2 的 `invalidRequest`（针对解析后的 actionKey） |
| 6 | `WindowUtility.rejection(for: window)`（`switchesDesktop` 时跳过） | `.appExcluded` → `excludedApp` `"<app 本地化名或 “This app”> is excluded in Loop’s settings"`；`.fullscreenWindow` → `fullscreenWindow` `The window is in full screen, and Loop is set to ignore those` |
| 7 | `window == nil && !willFocusWindow && !switchesDesktop` | `noWindow` `No window to act on` |
| 8 | 屏幕解析（`resolveScreen`，§6.4） | 见 §6.4 |
| 9 | `willChangeScreen && window != nil` 时的动作修正（§6.5） | 仅修正 `appliedAction` |
| 10 | `WindowActionEngine.shared.apply(appliedAction, window: window, screen: screen)` | 抛错 → `failed` `Couldn’t run <target>: <错误描述>` |
| 11 | `result.success == false` | `failed`，消息按 `appliedAction.direction`：`willFocusWindow` → `No window to focus in that direction`；`switchesDesktop` → `Couldn’t switch to that desktop`；`spaceDestination != nil` → `There’s no desktop to move the window to`；否则 `Couldn’t run <target>` |
| 12 | 成功 | `LoopRunResult(target: target.description, action: boundAction(action), window: actedOn)`，其中 `actedOn = appliedAction.direction.switchesDesktop ? nil : (result.newTargetWindow ?? window)` |

**是**走 `WindowActionEngine.shared.apply(action, window, screen)`（第 10 步，`:189`）；`boundAction` 用的是**原始** `action`（不是 appliedAction，因此 cycle 的 key 仍是 `cycle`、name 是 cycle 的名字）。

### 6.3 目标窗口解析（`resolveWindow`，`:254-311`）

| 选项 | 行为 | 失败码 |
|---|---|---|
| `windowID` | `Window.fromWindowID(id)` | 失败 → `notFound` `No window found with ID <id>`，`suggesting: .list(.windows)` |
| `bundleID` | 见下 | |
| 都没有 | `WindowUtility.userDefinedTargetWindow()`（尊重 `resizeWindowUnderCursor`：先取鼠标下窗口，否则前置窗口；可能为 nil） | 不要窗口的动作（focus/screen/desktop）在有 nil 时仍可继续 |

`resolveWindow(bundleID:)`（`:269-311`）：
1. `NSWorkspace.shared.runningApplications.filter { $0.bundleIdentifier == bundleID }`。
2. 有在跑的：优先 `isActive` 的那个，否则第一个；`Window(pid:)` 成功 → 返回；失败 → `noWindow` `"<app 名> has no open windows"`。
3. 没在跑：`urlForApplication(withBundleIdentifier:)` 找不到 → `notFound` `No app found with bundle ID <bundleID>`。
4. 找到就 `openApplication`（`activates = true`）；抛错 → `failed` `Couldn’t open <bundleID>: <desc>`。
5. 轮询 `Window(pid:)` 最多 3 s（100 ms 间隔，`Task.sleep` 失败即跳出）→ 超时 `noWindow` `"<app 名> opened, but didn’t show a window in time"`。

### 6.4 屏幕解析（`resolveScreen`，`:313-349`）

| 情况 | 规则 | 失败码 |
|---|---|---|
| `action.direction.willChangeScreen` | ① `options.screenID != nil` → `invalidRequest` `"<key> picks its own screen, so it can’t be combined with a screen ID"`；② 需要 `window != nil` 且 `ScreenUtility.screen(for:window:)` 与 `ScreenUtility.targetScreen(for:window:)` 都非 nil，否则 `failed` `No other screen to move to` | |
| `switchesDesktop` 且带 `screenID` | `invalidRequest` `"<key> switches the desktop under the cursor, so it can’t be combined with a screen ID"` | |
| `screenID` 给定 | `NSScreen.screens.first { $0.displayID == screenID }` | 找不到 → `notFound` `No screen found with ID <id>`，`suggesting: .list(.screens)` |
| 默认 | `ScreenUtility.screen(for: action, window: window)` | nil → `failed` `No screen found` |

### 6.5 屏幕切换/桌面切换的动作修正（`:174-183`）

```swift
var appliedAction = resolvedAction
if resolvedAction.direction.willChangeScreen, let window {
    if let nextAction = Self.cycleAction(after: resolvedAction, in: action) {
        appliedAction = nextAction
    } else if let currentScreen = ScreenUtility.screen(for: resolvedAction, window: window) {
        appliedAction = await ScreenUtility.actionAfterScreenSwitch(for: window, from: currentScreen)
    }
}
```

原因注释（`:174-175`）：引擎没有屏幕切换动作的帧；像键位一样，cycle 会接着在新屏幕上做下一步，否则窗口保持现状。

### 6.6 cycle 解析

- **`static func cycleAction(after action: WindowAction, in cycle: WindowAction) -> WindowAction?`**（`:220-230`）：仅当 `cycle.direction == .cycle`、`cycle.cycleActions` 非 nil、`action.id` 在列表中时，取**下一项**（回绕 `% count`）；若下一项 `willChangeScreen` 或 `isNoOp` → 返回 `nil`（键位同样在下一个屏幕切换动作前停住）。契约测试 `AutomationExecutionTests.swift:79-92`。
- **`resolveCycle(_:for:)`**（`:232-250`）：非 `.cycle` 原样返回；否则 `ResizeContext(window:)` → `refreshResolvedState()` → `proposeCycleAction(in:, restartAtBeginningWhenInterrupted: Defaults[.cycleModeRestartEnabled], mode: .advance(.forward))`；无提案 → `nil`；有 → `commitCycleAction(proposal, in:)`。语义注释：每个命令都是新会话（像单独按了一次键位），因此遵循 `cycleModeRestartEnabled`。

### 6.7 `AutomationRequest.LegacyNameScope`（`Loop/Automation/LegacyRoutes.swift:13-18`）

| 值 | 语义 | 来源命令 |
|---|---|---|
| `.customOrBuiltIn` | `action/<name>`：先按 keybind 自身的**自定义/stash 动作名**匹配（`isCustomizable`），匹配不到再回退到内置动作名 | `loop://action/<name>`、`loop://direction/custom…`/`direction/stash…` |
| `.keybinds` | `keybind/<name>`：匹配任意 keybind 的名字 | `loop://keybind/<name>` |

`runKeybind(named:scope:options:)`（`AutomationRunner.swift:110-124`）：
1. `legacyKeybind(named:scope:)` 命中且 `binding.target != nil`：`action` 为 nil 或 `isNoOp` → `failed` `"<target> doesn’t run an action"`；否则执行（**不保存 id**，因为调用方按名字找）。
2. 否则若 `scope == .customOrBuiltIn` 且 `builtInAction(named: name)` 命中 → `run(.action(direction.automationKey), options:)`。
3. 否则 `notFound` `Unknown keybind: <name>`，`suggesting: .list(.keybinds)`。

注释解释了为什么 `action/` 只匹配 custom/stash：避免 cycle 抢过内置动作的名字（`LoopAutomationCatalog.swift:103`、`AutomationRunner.swift:108-109`）。

### 6.8 执行结果模型约束

- `LoopRunResult.target` = 调用方传入的 target 描述（如 `keybind:portrait`、`right-half`）；对 `.action(key)` 分支用的是规范化 key（`right-half`），对 legacy named 用的是 keybind 的 `keybind:<id>`。
- `action` = 原始 `WindowAction` 的 `{key, name}`（`custom`/`cycle`/`stash` 是常见 key）。
- `window`：桌面切换动作为 `null`；否则 `result.newTargetWindow ?? window` 的摘要（focus 类动作可能换了窗口）。

---

## 7. CLI 规格

### 7.1 可执行入口与命令树

- 入口：`LoopEntryPoint.main()` 按 `LaunchMode.current()` 选择 CLI 或 GUI（`Loop/App/LoopEntryPoint.swift:11-22`）。CLI 与 app **同一个二进制**。
- 顶层命令 `LoopCLICommand`（`LoopCLI.swift:11-34`）：
  - `commandName` = `executableName`：`ProcessExecutable.invokedName`，若它等于真实可执行文件名（如从 `Loop.app/Contents/MacOS/Loop` 直接调用）则显示为 `loop`（`:13-16`）。
  - `discussion`（无 `abstract`，所以帮助第一行是标语）：`Window management made elegant.` + `Run 'loop launch' to open Loop.` + 4 条示例。
  - `version` = `<CFBundleShortVersionString> (<CFBundleBuild>)`，来自包含该 CLI 的 `Loop.app`（向上找 bundle）；不在 app 内 → `unknown (not inside Loop.app)`（`:80-94`）。
  - 子命令：`ListCommand`、`RunCommand`、`LaunchCommand`。
- 顶层帮助特殊处理（`:38-62`）：解析出错且 `exitCode == .success`、消息第二行起以 `OVERVIEW:` 开头时，删除 `OVERVIEW:` 行；若 stdout 是 tty 则打印蓝色（可禁色）ASCII banner + 余下帮助；否则原样 `exit(withError:)`。

**全部选项**（ArgumentParser）：

| 命令 | 位置参数 | 选项 | 依据 |
|---|---|---|---|
| `list` | `subject: LoopListSubject`（`windows\|screens\|actions\|keybinds\|gestures\|radial-menu`，rawValue 精确匹配） | `--json`；`--no-launch` | `ListCommand.swift:10-36`；`LoopListSubject: ExpressibleByArgument` `:38` |
| `run` | `target: LoopTarget`（`right-half`、`keybind:portrait`、`gesture:<id>`、`radial-menu:<id>`） | `--window-id <u32>`；`--bundle-id <string>`；`--screen-id <u32>`；`--json`；`--no-launch` | `RunCommand.swift:10-51`；`LoopTarget.init?(argument:)` = `init?(_:)` |
| `launch` | 无 | **无** | `LaunchCommand.swift:10-21` |

`--json` 帮助：`Print JSON instead of human-readable text`；`--no-launch` 帮助：`Fail if Loop is not listening instead of starting it automatically`（`LoopCLI.swift:153-161`）。
`--window-id` 值名 `id`；`--bundle-id` 值名 `bundle-id`；`--screen-id` 值名 `id`（`:163-176`）。

### 7.2 参数校验

- `TargetArguments.validate()`（`LoopCLI.swift:178-187`）：
  - `--window-id` 与 `--bundle-id` 同时给出 → `ValidationError("--window-id and --bundle-id can’t be used together")`
  - `--bundle-id` 为空串 → `ValidationError("--bundle-id can’t be empty")`
  - ArgumentParser 的 `ValidationError` → **退出码 64（EX_USAGE）**，消息打到 **stderr**。
- `run` 的 `target` 解析失败（如 `menu:top-cycle`、`keybind:`）→ ArgumentParser 的「无法解析参数值」错误 → 退出码 64，stderr。
- `list` 的 `subject` 不是 6 个 rawValue 之一 → 退出码 64，stderr。
- 未知子命令/未知选项 → 64，stderr（ArgumentParser 默认）。
- `--window-id` 不是 `UInt32` → 64，stderr（ArgumentParser 解析失败）。

### 7.3 输出规则（`LoopCLI.swift:105-143`、`CLIOutputFormatter.swift`）

`CLIRequestCommand.run()`：

1. 调 `LoopSocketClient().send(makeRequest(), noLaunch: launchOptions.noLaunch)`。
2. **本地失败**（连接/超时/响应不可解析）时：
   - `--json`：把 `LoopAutomationResponse(error: error)` 编码后的 JSON 打到 **stdout**（注意不是 stderr），`exit(error.code)`。
   - 否则：`printCLIError(error.message)` 到 **stderr**（前缀 `Error:` 用 `.failure` 红色，仅当 stderr 支持颜色），`exit(error.code)`。
3. 拿到响应后：
   - `--json`：**原样**打印 Loop 返回的 `rawOutput`（不重新编码、不裁剪）到 stdout；`!response.isSuccess` → `exit(code ?? .failed)`。
   - 文本模式：`!response.isSuccess` → stderr 打印 `formatter.errorMessage(from:)` → `exit(code)`。
   - 文本模式成功：`formatter.format(response)`；为 `nil`（空输出，例如管道的空列表）时**什么都不打印**。
4. 文本模式成功一律 stdout；错误一律 stderr（`--json` 的 Loop 错误例外：stdout）。

`printCLIError`（`:139-143`）：`"<红色/纯 Error:> <message>\n"` 写 `STDERR_FILENO`。

**颜色**（`CLIOutputFormatter.usesColor(on:)` `:32-44`）：
1. `NO_COLOR` 非空 → 否；`TERM` 小写为 `dumb` → 否。
2. `CLICOLOR_FORCE` 非空且 ≠ `0` → 是。
3. 否则 `isatty(fd)`。stdout 与 stderr 各自独立判断。

**布局**（`:18-30`）：stdout 是 tty → `.table(maxWidth: 终端列数)`（`ioctl(TIOCGWINSZ).ws_col > 0`，否则 env `COLUMNS` 能解析成 Int 则用它，否则 nil）；不是 tty → `.tabSeparated`。

**错误信息拼装**（`errorMessage(from:)` `:61-87`）：
```
<error.message 或 rawOutput 或 "Command failed">
Try: <replacementRoute 转成 CLI 调用>            // 仅当 replacementRoute 非空
Available commands: <路由1>, <路由2>, …          // 仅当 availableRoutes 非空
```
路由转 CLI 调用用 `LoopRoute(string:)?.commandLineInvocation(executableName:)`，解析不了就原样显示（`:85-87`）。

**表格渲染**（`LoopAutomationFormatter.swift`）：

- 列定义：

| 结果 | 列标题（顺序） | flexible |
|---|---|---|
| windows | `ID`, `APP`, `BUNDLE ID`, `SIZE`, `POSITION`, `TITLE` | APP、BUNDLE ID、TITLE（`:138-159`） |
| screens | `ID`, `NAME`, `SIZE`, `POSITION`, `MAIN` | NAME（`:161-180`） |
| actions | `ACTION`, `NAME`, `CATEGORY` | NAME、CATEGORY（`:182-193`） |
| bindings | `TARGET`, `ACTION`, `TRIGGER`, `LINKED TO`, `NOTE` | ACTION、TRIGGER、NOTE（`:195-218`） |

- 单元格取值：windows → `id`、`appName`、`bundleID`、`W×H`、`x,y`、`title`；screens → `id`、`name`、`W×H`、`x,y`、`yes`/`no`；actions → `key`、`name`、`category`；bindings → `target`、`action.name ?? (手势且 id==nil ? "Opens the radial menu" : "No action")`、`trigger`、`linkedTarget`、`note`。
- 文本净化：`nonEmpty(_:)`（`:257-269`）把 `\t` 换成空格、按换行切开、逐行 trim、非空行用单空格拼接；结果为空 → `nil`。
- 数字格式（`:238-254`）：`Double(value).formatted(.number.precision(.fractionLength(0...2)).grouping(.never).locale(en_US_POSIX))`；尺寸 `"\(w)×\(h)"`（`×` 为 U+00D7），位置 `"\(x),\(y)"`。
- 空列表：tty → `"No <pluralNoun>"`（`.secondary` 样式）；tab 模式 → **空文本**（脚本可以数行）——`:65-69`。
- tab 模式（`:72-76`）：每行 `cells.map { ($0 ?? "").replace("\t", " ") }.joined("\t")`，**无表头**；列数固定为定义的列数（不裁剪空列）。
- 表格模式（`:82-134`）：
  - 隐藏「所有行都为空」的列，但**保留第 0 列**（`:83-86`）。
  - 首列空值显示 `—`（U+2014），其他列空值显示空串（`:88-93`）。
  - 列宽 = max(标题宽度, 各单元格宽度)，用 `displayWidth` 计（`:95-97`）。
  - `maxWidth` 生效时：从**后往前**压缩 flexible 列（最小 12），直到不溢出（`:99-108`）。
  - 行尾最后一个非空单元格之后不留空格（`:110-121`）。
  - 样式：表头全 `.secondary`；行内：`row.isDimmed || cell == "—"` → `.secondary`；第 0 列 → `.bold`；其余 `.plain`。binding 行 `isDimmed = !isActive || target == nil || action == nil`（`:214`）。
  - `columnGap = "   "`（3 空格）；`minimumFlexibleWidth = 12`。
- 宽度与截断（`:274-315`）：`displayWidth` 逐字符累计；emoji（`isEmojiPresentation` 或含 U+FE0F）→2；East Asian Wide 区间 →2；其余 1。`truncated(_:toWidth:)`：若超宽，逐字符累加到不超过 `width - 1`，trim 右空格后加 `…`（U+2026）。
- `run` 结果文本（`:224-234`）：`"Ran <action.name ?? action.key><on appName?>"`；tty 前缀 `"✓ "`（`.success`）；tab 模式无 ✓。
- ANSI 样式码（`LoopAutomationText.swift:60-68`）：bold `\e[1m`、faint `\e[2m`、normalIntensity `\e[22m`、green `\e[32m`、red `\e[31m`、defaultColor `\e[39m`；每个样式只重置自己设置的属性。

### 7.4 输出示例

**`loop list windows`（终端）**

```
ID     APP      BUNDLE ID          SIZE       POSITION   TITLE
1234   Safari   com.apple.Safari   1440×900   0,0        Apple – Start
5678   Notes    com.apple.Notes    800×600    1440,0     Groceries
```
（列宽由内容计算，上例中宽度依次 4/6/16/8/8/13，间隔 3 空格；表头为 faint 样式。）

**`loop list windows | cat`（管道，tab 分隔、无表头）**

```
1234	Safari	com.apple.Safari	1440×900	0,0	Apple – Start
5678	Notes	com.apple.Notes	800×600	1440,0	Groceries
```

**`loop list keybinds`（终端；与测试 `LoopAutomationTests.swift:385-392` 完全一致的样例）**

```
TARGET             ACTION     TRIGGER       NOTE
keybind:maximize   Maximize   Trigger + ↩
keybind:halves     Halves                   No keys
```
（`trigger == nil` 的行该列为空；空列 `LINKED TO` 被隐藏。）

**`loop list gestures`（终端，空列保留首列）**（测试 `:405-416`）

```
TARGET   ACTION                  TRIGGER                           NOTE
—        Opens the radial menu   2-finger Radial Menu, Title bar   Can’t be run
```

**`loop list gestures`（管道，空列表）** → 无任何输出，退出码 0。

**`loop list radial-menu --json`**

```json
{
  "error" : null,
  "result" : {
    "bindingKind" : "radial-menu",
    "bindings" : [
      {
        "action" : {
          "key" : "maximize",
          "name" : "Maximize"
        },
        "id" : "maximize",
        "isActive" : true,
        "kind" : "radial-menu",
        "linkedTarget" : null,
        "note" : null,
        "target" : "radial-menu:maximize",
        "trigger" : "Slot 1"
      },
      {
        "action" : {
          "key" : "cycle",
          "name" : "Top Cycle"
        },
        "id" : "top-cycle",
        "isActive" : true,
        "kind" : "radial-menu",
        "linkedTarget" : null,
        "note" : null,
        "target" : "radial-menu:top-cycle",
        "trigger" : "Center"
      }
    ],
    "kind" : "bindingList"
  },
  "success" : true,
  "version" : 1
}
```

**`loop run right-half`（终端）** → `✓ Ran Right Half`（有窗口时 `✓ Ran Right Half on Safari`）。

**`loop run right-half --json`** → §3.3 的 run 示例（`action.key = "right-half"`，`target = "right-half"`）。

**`loop run sideways`（终端失败）** → stderr：

```
Error: Unknown action: sideways
Try: loop list actions
```
退出码 1。

**`loop run keybind:nope --json`（失败）** → stdout 打印 §3.3 的 notFound 示例（`replacementRoute = "loop://list/keybinds"`），退出码 1。

**`loop run maximize --window-id 1 --bundle-id com.apple.Safari`** → stderr：

```
Error: --window-id and --bundle-id can’t be used together
```
退出码 64（ArgumentParser 的 usage 帮助可能一并输出到 stderr）。

**Loop 未运行且 `--no-launch`**：

```
Error: Couldn’t reach Loop. Run 'loop launch' to open it, and make sure it’s up to date.
```
退出码 69。

### 7.5 退出码

| 情况 | 码 | 依据 |
|---|---|---|
| 成功（含空列表） | 0 | `LoopCLI.swift:42,60`；ArgumentParser 正常返回 |
| Loop 返回 `notFound`/`noWindow`/`excludedApp`/`fullscreenWindow`/`failed` | 1 | `LoopAutomationModels.swift:204` |
| Loop 返回 `invalidRequest` | 64 | `:201` |
| Loop 返回 `unavailable`（CLI 工具未安装、缺无障碍） | 69 | `:202` |
| Loop 返回 `timeout` | 75 | `:203` |
| CLI 本地连接/读取失败（`unavailable`） | 69 | `LoopSocketClient.swift:26,35,39,45,59,70,115,117` |
| CLI 本地等不到 Loop 启动（`timeout`） | 75 | `LoopSocketClient.swift:108` |
| CLI 本地读响应超时（`timeout`） | 75 | `:33` |
| CLI 参数/选项错误 | 64 | ArgumentParser `ValidationError` / `EX_USAGE` |
| `loop launch` 启动失败 | 1 | `LaunchCommand.swift:18-19` |

### 7.6 CLI 自动启动 Loop 的策略

`LoopSocketClient.connectToLoop(noLaunch:)`（`LoopSocketClient.swift:78-109`）+ `AutoStartPolicy`（`AutoStartPolicy.swift`）：

1. 起点 `deadline = AutoStartPolicy.deadline(start: 当前 systemUptime) = start + 10`（在打开 Loop **之前**记，慢的 LaunchServices 也算在这 10 s 内）。
2. 先 `connectOnce()`（`socket(AF_UNIX)` + `connect`）：
   - 成功 → 返回 fd。
   - 失败 → `AutoStartPolicy.action(errno:noLaunch:otherInstanceRunning: LoopLauncher.otherRunningInstance() != nil)`：
     - `noLaunch == true` 或 errno 不是 `ENOENT`/`ECONNREFUSED` → `.fail` → 立即抛错。
     - 否则：有另一个 Loop 实例在跑 → `.wait`；没有 → `.open`。
   - `.open`：`LoopLauncher.open(inBackground: true, waitingAtMost: max(0, 剩余时间))` —— `inBackground: true` 时 `NSWorkspace.OpenConfiguration.activates = false` 且 `arguments = ["-LoopStartedByCommandLine"]`（`LoopLauncher.swift:26-30`）；等待完成信号最多到 deadline，超时就直接返回（交给后面的重试循环）；若 LaunchServices 报错 → `unavailable` + 错误描述。
   - `.wait`：什么都不做。
3. 重试循环：`while let delay = AutoStartPolicy.retryDelay(now:, deadline:)`（`min(0.1, 剩余)`）→ `Thread.sleep(delay)` → 若已过 deadline 则 break → 再 `connectOnce()`；连接失败若 errno 不是 `ENOENT`/`ECONNREFUSED` → 立即抛 `connectionError`。
4. 超时 → `timeout` `Loop didn’t start in time`。
5. `connectionError(errno:)`：`ENOENT`/`ECONNREFUSED` → `unavailable` `Couldn’t reach Loop. Run 'loop launch' to open it, and make sure it’s up to date.`；其余 → `unavailable` `Couldn’t connect to Loop at <socket path>: <errno 描述>`，码 69。

`LoopLauncher.otherRunningInstance()`（`LoopLauncher.swift:14-17`）：在 bundle id 为 `com.MrKai77.Loop.app`（`PrivilegedHelperConstants.appBundleIdentifier`）的运行中 app 里取第一个 pid ≠ 自己且未终止的实例（跳过 CLI 自身，防止 LaunchServices 把 CLI 也列成该 bundle）。

`loop launch`（`LaunchCommand.swift:13-21`）：`LoopLauncher.open(otherRunningInstance()?.bundleURL, inBackground: false)` —— 有实例就「打开」那个实例的 URL（等价于重新激活，会触发其 settings 窗口，因为 `applicationShouldHandleReopen` 会 `show()`，`AppDelegate.swift:164-167`），没有实例则打开自身所在 app；`inBackground: false` → 前台弹出设置窗口。失败 → stderr `Error: <message>` + 退出码 1。

### 7.7 `LoopSocketClient.send` 的其它失败路径（`:16-49`）

| 步骤 | 失败 | 错误 |
|---|---|---|
| `connectToLoop` | 见 §7.6 | `unavailable` / `timeout` |
| `LoopSocketIO.configure(fd, timeout: 15s)` | — | |
| 写请求 + `shutdown(fd, SHUT_WR)` | 抛错 | `unavailable` `Couldn’t send the command to Loop: <errno 描述>` |
| `readToEnd(limit: 16 MiB)` | `EAGAIN` | `timeout` `Loop didn’t respond in time, so the action may still complete` |
| | 其他 | `unavailable` `Couldn’t read Loop’s response: <errno 描述>` |
| 响应空串 | | `unavailable` `Loop closed the connection without responding` |
| `CLIResponse.automationResponse == nil`（截断/异版本） | | `unavailable` `Loop’s response couldn’t be read. Make sure Loop is up to date, then try again.` |

`CLIResponse`（`:130-150`）：保存 `rawOutput` 与原串解码出的 `automationResponse`（`try?`）；`isSuccess = automationResponse?.success == true`。

### 7.8 Windows 映射（移植建议）

- 同一 exe 双模式：`Loop4Win.exe` 兼作 `loop`（与源一致）或用两个入口（`loop.exe` + `loop-app.exe`）；判定顺序参考 `LaunchMode`（§10.3）改为：`argv[0]` 文件名 / 父进程为 explorer / 环境变量 `LOOP_BE_CLI` / 是否存在控制台（`GetConsoleWindow() != null`）。**建议**：显式 `--daemon`、`--settings` 子命令比环境嗅探更稳。
- 用 `clap` 复刻命令树与 `--json/--no-launch/--window-id/--bundle-id/--screen-id`；`clap` 的 `ArgGroup` 或自定义 `conflicts_with` 复刻「window-id 与 bundle-id 互斥」；usage 错误退出码需显式设 64（`clap` 默认 2）——用 `Command::error` 映射或 `try_parse` 后手动 `process::exit(64)`。
- 表格对齐：需要自己的 `display_width`（CJK/emoji=2）；Rust 里用 `unicode-width` crate 即可（`unicode-width` 对 emoji 的处理与源的 `isEmojiPresentation` 略有差异，见 §14 问题 5）。
- 颜色：遵循 `NO_COLOR`/`CLICOLOR_FORCE`/`TERM=dumb`/tty 检测；不要无条件上色。
- 自动启动：连不上命名管道时 `CreateProcessW("<app>", "--daemon --start-hidden")`（`SW_SHOWNOACTIVATE`/`CREATE_NO_WINDOW`），10 s 内 100 ms 轮询；`--no-launch` 时直接 69。
- `loop launch`：向已运行实例投递「显示设置窗口」请求（见 §10.7 单实例转发），无实例则启动 `--settings`。

---

## 8. `loop://` URL 协议

### 8.1 注册与入口

- `Loop/Info.plist:5-15`：`CFBundleURLTypes` = `{ CFBundleURLName: com.MrKai77.loop, CFBundleURLSchemes: ["loop"] }`。
- 事件来源：
  - `application(_:open urls:)`（`AppDelegate.swift:179-183`）——所有 URL 逐一 `processIncomingURL`。
  - `NSAppleEventManager` 注册 `kInternetEventClass`/`kAEGetURL` → `handleGetURLEvent`（`AppDelegate.swift:54-60, 149-157`）：取 `keyDirectObject` 的字符串 → `URL(string:)` → `processIncomingURL`。
- `processIncomingURL(_:)`（`:185-200`）：`Task { @MainActor }`；先 `SettingsWindowManager.shared.hideDockIconIfUnused()`（macOS 因非 `LSUIElement` 会给 Dock 图标）；`AutomationRequest.parse(url)`：
  - 成功 → `AutomationQueue.shared.run(request)` → `URLSchemePresenter.present(response, for: request)`
  - 失败 → `URLSchemePresenter.present(LoopAutomationResponse(error: error), for: nil)`

### 8.2 路由形态与 legacy 全映射（`LegacyRoutes.swift`）

标准路由：见 §1.2 / §4.1。**解析顺序**（`AutomationRequest.parse` `:51-75`）：
1. scheme 小写必须为 `loop`；`LoopRoute.pathComponents(of:)` 必须成功 → 否则 `invalidRequest` `URLs must start with loop://`（`https://run/maximize` 也走这条）。
2. 解析 query（§1.4）——**先于**路由校验。
3. `LoopRoute(components:)` 成功则 `.route`；否则 `legacyCommand(from:)`；都失败 → `invalidRouteError(components)`。
4. `showsOutput && !options.isEmpty` → `invalidRequest`。

`invalidRouteError`（`:77-102`）消息表：

| 输入形态 | message | availableRoutes |
|---|---|---|
| 无段（如 `loop://`） | `No command given` | list(6) + exampleRun(4) |
| `list` 无参数 | `No list type given` | list(6) |
| `list/x/y` | `Unknown list type: x/y` | list(6) |
| `run` 无参数 | `No action given` | exampleRun(4) |
| `run/<坏目标>` | `Invalid action: <参数以 / 连接>` | exampleRun(4) |
| 其他 | `Unknown command: <小写命令>` | list(6) + exampleRun(4) |

`legacyCommand(from:)`（`LegacyRoutes.swift:20-45`）——**全部映射**：

| URL（`loop://` 之后） | 结果 | 依据 |
|---|---|---|
| `direction/<arg>` 且 `<arg>` 小写后以 `custom` 或 `stash` 开头 | `.legacyNamedAction(<arg>, scope: .customOrBuiltIn)` | `:29-31` |
| `direction/<arg>` 其余 | `WindowDirection.matchingDirectionCommand(arg)` 命中 → `.run(.action(<key>))`，否则无路由 | `:55-57` |
| `screen/next` | `.run(.action("next-screen"))` | `:59-60` |
| `screen/previous` | `.run(.action("previous-screen"))` | `:61` |
| `screen/<其他>` | 无路由 | `:62` |
| `list/actions` 或 `list/all` | `.list(.actions)` | `:65-66` |
| `list/<其他>` | 无路由（注意：`list/windows` 等已在 `LoopRoute(components:)` 解析，不落到这里） | `:67` |
| `action/<arg>` | `.legacyNamedAction(<arg>, scope: .customOrBuiltIn)` | `:38-39` |
| `keybind/<arg>` | `.legacyNamedAction(<arg>, scope: .keybinds)` | `:40-41` |
| 其他命令（含 `right-half` 这种单段） | 无路由 → `invalidRequest` `Unknown command: <cmd>` | `:42-43`；`AutomationRequest.swift:99-101` |

`matchingDirectionCommand(_:)`（`:77-89`）：先 `matching(name)`；否则别名 `left`→`.leftHalf`、`right`→`.rightHalf`、`top`→`.topHalf`、`bottom`→`.bottomHalf`；否则 `matching(name.lowercased().replacingOccurrences(of: "half", with: ""))`（因此 `horizontalcenterhalf` → 去 `half` → `horizontalcenter` → 匹配 `horizontal-center-half` 的 key 去连字符后是 `horizontalcenterhalf`… 实测测试 `LoopAutomationTests.swift:98-103` 断言 `horizontalcenterhalf` → `.horizontalCenterHalf`，走的是第一条 `matching` 已命中）。

契约测试（`:105-121`）：`direction/right`→run right-half；`direction/LeftHalf`→run left-half；`direction/maximize`→run maximize；`screen/next`→run next-screen；`screen/previous`→run previous-screen；`list/all`→list actions；`direction/sideways`、`screen/sideways` → nil。

`AutomationRequest.title`（`:33-40`）：`.route` → `components.joined(" ")`（如 `list windows`）；legacy → name 原文。

### 8.3 `URLSchemePresenter`（`URLSchemePresenter.swift:12-49`）

`present(_ response:, for request: AutomationRequest?)`：

| 条件 | 行为 |
|---|---|
| `request != nil && request.showsOutput`（仅 `.route(.list(...))`，含 `loop://list/all`） | 弹**输出窗口**：`title = "Loop Output: <request.title>"`；文本 = `response.result` 存在 ? `LoopAutomationFormatter()`（默认 `.table(maxWidth: nil)`）格式化结果 : `response.error?.message ?? json`；`json` = 完整响应 JSON。**成功与失败都弹窗口** |
| 否则且 `response.error != nil` | 弹 **NSAlert**：`messageText = "The command couldn’t be run."`，`informativeText = error.message`，`.warning`，按钮 `OK`；先 `NSApp.activate()`（macOS 14+）/`activate(ignoringOtherApps:)`；有 key/main window 则 `beginSheetModal`，否则 `runModal` |
| 否则（run 成功） | **无 UI**（静默执行） |

`CommandOutputWindowManager`（`:19-26`）：`show(title:text:json:)` 创建 `CommandOutputWindowController` 并 append 到数组保活；关窗回调时移除。

`CommandOutputWindowController`（`:48-107, 151-207`）：窗口标题 `title`，`contentRect 720×560`、`minSize 480×320`、`[.titled, .closable, .resizable, .miniaturizable, .fullSizeContentView]`、`isReleasedWhenClosed = false`、`NSVisualEffectView(material: .popover, behindWindow, active)`；只读 `NSTextView`（等宽 12pt，可选中、`usesFindBar`、不可编辑）；工具栏：`Format` 分段控件（`Text`/`JSON`）+ `Copy`（把**当前显示的**文本或 JSON 复制到剪贴板）；窗口先移到鼠标所在屏幕原点再 `center()`；`show()` 时 `NSApp.activate()` + `showWindow` + `orderFrontRegardless()`。

### 8.4 Windows 映射（移植建议）

- **注册**：`HKCU\Software\Classes\loop`（默认值 `"URL:Loop Protocol"`，`"URL Protocol"=""`）、`HKCU\Software\Classes\loop\shell\open\command` = `"<path>\Loop4Win.exe" "%1"`。用 `HKCU` 免提权；也可用 `HKEY_CLASSES_ROOT` 但需管理员。
- **接收**：`main` 启动时若 `argv` 里有 `loop://` 参数（Windows 以命令行传参而非 AppleEvent），先解析再进入单实例转发（不显示设置窗口）。注意 URL 会带引号与可能的空格，需 `std::env::args()` 天然处理。
- **单实例转发**：推荐复用同一个命名管道 `\\.\pipe\loop4win`：
  - 第二个实例连不上（`ERROR_FILE_NOT_FOUND`）说明自己是主实例。
  - 若管道已存在：把 `loop://...` 文本（或 JSON 信封 `{"kind":"url","url":"…"}`）发给主实例，随后退出（退出码 0）。主实例在管道服务端循环里先判断文本以 `loop://` 开头 → 按 URL 流程处理；否则按命令流程。这与源「每连接一个请求」兼容。
  - 若要把「显示设置窗口」也走这条通道，建议增加 `loop://settings`（源没有，属新增；或 `loop.exe launch` 直接向主实例发 `WM_SHOW_SETTINGS` 自定义消息）。**移植建议**：直接走管道 `loop://launch` 之类，或 `FindWindowW` + `PostMessageW(WM_USER+1)`。
- **输出窗口**：Windows 用只读多行控件（或 WebView 显示文本），保留 Text/JSON 切换 + 复制按钮；无输出（run 成功）不弹窗；失败用 `MessageBoxW`（或自绘对话框）——对应 NSAlert。
- **注册表变更时不要缓存**：`hideDockIconIfUnused` 对应 Windows「无设置窗口时隐藏托盘/不显示任务栏按钮」，可在收到 URL 后按需创建且不激活。

---

## 9. Spaces（虚拟桌面）

> 源实现依赖私有 SkyLight/CoreDock API，此处只记录**行为语义与守卫**，Windows 需重做（见 §9.5）。

### 9.1 `SpaceDestination`（`SpaceDestination.swift`）

```swift
enum SpaceDestination { case previousSpace; case nextSpace; case desktop(UInt) }
```
- `description`：`"previous space"` / `"next space"` / `"desktop <n>"`。
- `desktopNumber`：仅 `.desktop(n)` 返回 `n`，否则 nil。
- 由 `WindowDirection.spaceDestination` 映射而来（`WindowDirection.swift:240-260`）：`nextSpace`/`switchToNextSpace` → `.nextSpace`；`previousSpace`/`switchToPreviousSpace` → `.previousSpace`；`moveToSpaceN`/`switchToSpaceN` → `.desktop(N)`，N ∈ 1…16。
- `switchesDesktop`（**仅**切桌面、不移动窗口）= `rawValue.hasPrefix("SwitchTo")`（`WindowDirection.swift:127`）；`spaceSwitching = desktopMoves + desktopSwitches`（`:115`）；`willChangeSpace = spaceSwitching.contains(self)`（`:128`）。

### 9.2 `SpaceSwitcher`（桌面切换，`SpaceSwitcher.swift`）

- 单例，监听 `NSWorkspace.activeSpaceDidChangeNotification` 校正预测状态（`:93-110`）。
- **入口** `switchDesktop(_ destination:) async -> Bool`（`:145-158`）：串行化（`lastRequest` 链：本次任务先 `await 上一次`），支持取消传播。
- `switchDesktop(target:)`（`:160-216`）：
  1. **守卫**（任一不满足直接 false）：未取消；`!DockWindowMover.shared.isDragging`；`!MissionControl.isShowing`；`cursorDisplay()` 非 nil。
  2. `cursorDisplay()`（`:122-129`）：优先鼠标所在屏幕对应的显示；`allowFallback` 时回退到当前活跃 space 所在显示或第一个显示。
  3. `deadline = now + 1.1`：先等旧预测 settle（≥1 s 的未稳定窗口），期间每 25 ms 重查守卫与「鼠标显示器未变」，超时 → false。
  4. `targetIndex(in:current:destination:)`（`:131-143`）：
     - `.nextSpace`：`current` 之后第一个 `isDesktop` 的 space；没有 → `current`（停在边缘）。
     - `.previousSpace`：`current` 之前最后一个 `isDesktop`；没有 → `current`。
     - `.desktop(n)`：`n == 0` 或无桌面 → nil（失败）；否则 `min(n, desktopCount) - 1` 在桌面列表中的索引（**超出会被钳到最后一个**）。
  5. 目标 == 当前 → 直接 true（`:183`）。
  6. 手势循环（`:187-214`），`gestureDeadline = now + 1.1`：
     - 每轮重验：未取消、不在拖窗、非 Mission Control、鼠标显示器不变、**space 列表未变**（否则 false）。
     - `PredictionState.nextStep(...)`（`:63-80`）：返回 `.complete` / `.wait`（等待未稳定、队列越界、需要反向） / `.swipe(to:)` / nil（失败）。
     - 若外部切换已经把预测带到目标之外 → 直接 true（不再回头，`:205`）。
     - 发一次合成手势 `postSwipe(right:velocity:)`，`velocity = 2000 * |目标-当前|`；成功记 hop；到目标即 true。
  7. 失败返回 false。
- `boundedSteps(from:to:possibleIndices:count:)`（`:219-226`）限制一次突发不越过边界。`Prediction`/`PredictionState`（`:20-88`）用 1 秒窗口校正「已发出但未落地」的 hop 队列。

### 9.3 `DockWindowMover`（把窗口搬到别的桌面，`DockWindowMover.swift`）

- `moveWindow(_ window: Window, toSpace spaceID: UInt64) async -> Bool`（`:48-62`，macOS 14+）：
  1. `bridgedMoveAvailable(version:)`（`:30-32`）：`major < 27 || (major == 27 && minor < 3)` → 走直接移动 `SkyLightToolBelt.moveWindow(cgWindowID, toSpace:)`。
  2. 否则：目标 space 已在窗口所在 space 列表里（`copySpaces(forWindows:)` 包含）→ true（无需动作）。
  3. 否则 `carry(windowID, toDesktop:)`（经 Dock 拖拽），成功后 `await window.focus()`（Dock 搬运像鼠标拖拽，会把窗口留在新桌面但无 key focus）。
- `performCarry`（`:79-104`）：**守卫**：未取消、`!MissionControl.isShowing`；先置 `isDragging = true`（让 instant switch 排队等待）；`await SpaceSwitcher.shared.waitUntilSettled()`；再查守卫；拿到包含目标 space 的显示、当前/目标索引、`CoreDockToolBelt.canDragWindows`；目标已在当前 → 仅校验窗口是否真在目标 space；`canSwitchOnDisplay(display)`；执行 `carry`；最后用 `copySpaces(forWindows:)` **验证窗口确实到了目标桌面**（`:101-103`）。
- `canSwitchOnDisplay`（`:107-112`）：显示必须持有**当前活跃 space**；只有一块显示 → OK；多显示时要求「菜单栏所在显示 == 该显示」且「鼠标所在显示 == 该显示」。
- `carry(windowID:display:spaceID:)`（`:114-164`）：
  1. `desktopNumber = 该 space 在 display.desktops 中的索引 + 1`。
  2. `numberedShortcut(desktopNumber:displayCount:isMenuBarDisplay:usable:)`（`:35-38`）：**只有单显示、是菜单栏显示、符号热键可用、desktopNumber 非 nil** 才返回编号热键。
  3. `beginDraggingWindow(windowID)` … `defer endDraggingWindow`。
  4. 编号热键优先：`.switched` → true；`.failed` → 记日志后直接 false（不重试，热键可能还在动画）；`.unavailable` → 落到相对热键。
  5. 相对热键循环（最多 `display.spaces.count` 次）：每次按下前重新取 live 显示并重验 `canSwitchOnDisplay`、重算当前/目标索引；已到目标 → true；否则向左/右一步（`.moveRightASpace` / `.moveLeftASpace`），等切换结果；到目标 → true。
  6. 到不了 → 日志 + false。
- `switchNatively`（`:177-207`）：若符号热键未启用则临时启用（`setSymbolicHotKey(enabled: true)`）并在 `defer` 里恢复为禁用；发 `CGEvent` key down/up 到 `.cghidEventTap`（`nativeShortcutEvents` 会把事件标记为 Loop 自己发出，避免被自己的事件 tap 再触发）；等待 space 变化计数 + 当前 space 变为目标，最长 2 s（即使被取消也要等，否则 Dock 可能切了桌面但没带窗口，`:203` 注释）。
- `spaceChangeCount`：监听 `activeSpaceDidChangeNotification` 自增（`:21-27`）。

### 9.4 限制 / 可用性守卫汇总

| 守卫 | 位置 |
|---|---|
| 全屏 space 不是 `isDesktop`，`nextSpace/previousSpace/desktop(n)` 都会跳过它们（相对切换在 Dock 路径会经过它们，因此每步重新定位） | `SpaceSwitcher.swift:134-141`；`DockWindowMover.swift:142-152` |
| Dock 正在拖动窗口（`isDragging`）时拒绝切换桌面与新的搬运 | `SpaceSwitcher.swift:161,175,187`；`DockWindowMover.swift:83` |
| Mission Control 显示中一律拒绝 | `SpaceSwitcher.swift:161,187`；`DockWindowMover.swift:80,86` |
| 鼠标所在显示与开始时的显示不同 → 失败 | `SpaceSwitcher.swift:176,188` |
| space 列表在操作中变化（用户增删桌面）→ 失败 | `SpaceSwitcher.swift:189` |
| 多显示时编号热键禁用（只用相对热键） | `DockWindowMover.swift:35-38, 118-123` |
| 多显示时目标显示必须同时是菜单栏显示与鼠标显示 | `DockWindowMover.swift:107-112` |
| 目标桌面不存在/编号 0 → 失败；编号超范围被钳到最后一张 | `SpaceSwitcher.swift:138-142` |
| 已在目标桌面 → 成功但不发手势 | `SpaceSwitcher.swift:183`；`DockWindowMover.swift:92-94` |
| 搬运后必须校验窗口真的在新桌面 | `DockWindowMover.swift:101-103` |
| 动作在引擎层没有帧（`hasTargetFrame == false`） | `WindowDirection.swift:175-178` |
| 自动化层：桌面切换动作不接受 windowID/bundleID/screenID | `AutomationRunner.swift:132-135, 333-335` |

### 9.5 Windows 映射（移植建议）

- **SpaceDestination → 虚拟桌面序号**：`.previousSpace` / `.nextSpace` 用 `SendInput` 发 `Win + Ctrl + ←/→`（VK_LWIN + VK_CONTROL + VK_LEFT/VK_RIGHT）。风险：用户可能禁用了该热键；远程桌面/虚拟机里可能被拦截；连续发多次会因动画丢步——建议每次发送后 `IVirtualDesktopManager::IsWindowOnCurrentVirtualDesktop` 或等待一小段时间（源是 25 ms 轮询 + 1.1 s 上限，可照搬）。
- **指定桌面（`desktop(n)`）**：Win32 没有「切到第 n 个桌面」的公开 API。可选：
  1. 用未文档化 COM `IVirtualDesktopManagerInternal`（`CLSID_ImmersiveShell` → `QueryService(CLSID_VirtualDesktopManagerInternal)`）：`GetDesktops`/`GetCount`/`SwitchDesktop`；风险：Windows 11 各 build（22000/22621/22631/24H2/25H2）接口签名多次变化，需按 build 分支或做 `GetCurrentDesktop`+循环 `Win+Ctrl+→` 的折中（先回到第一个桌面未知 → 只能相对移动，且无法回「第一个」）。**建议**：P1 实现 `next/previous`（可靠），`desktop(n)` 先按「从当前相对移动 min(|n-当前序号|) 步」近似并文档化限制，P2 再考虑 COM。
  2. 读/写注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops`（`VirtualDesktopIDs` 二进制 + `CurrentVirtualDesktop`）只能读当前，不能切换。
- **把窗口搬到指定桌面**：`IVirtualDesktopManager::MoveWindowToDesktop(hwnd, desktopGUID)` 是文档化 API（`shobjidl_core.h`）但**桌面 GUID 需从未文档化接口获得**；`IVirtualDesktopManager` 只能 `IsWindowOnCurrentVirtualDesktop` 与 `GetWindowDesktopId`。**建议**：P1 实现「把窗口移到下一个/上一个桌面」= 先记录窗口当前桌面 → 发 `Win+Ctrl+→` → `MoveWindowToDesktop(目标GUID)`（或用未文档化 `MoveWindowToDesktop` 的内部版）+ 视情况把桌面切回；P2 再打磨。
- **权限**：`SendInput` 在管理员进程与前台进程完整性不同时可能被 UIPI 丢弃（Loop 若以普通权限运行、目标窗口为管理员则无影响，但若 Loop 以管理员运行发键到普通窗口相反方向没问题；关键是 Windows 的「UIPI」会阻止低完整性进程向高完整性窗口 SendInput，一般无碍）。
- **失败语义对齐**：返回 false → `AutomationRunner` 映射为 `failed` 且消息 `Couldn’t switch to that desktop`（`switchesDesktop`）或 `There’s no desktop to move the window to`（`spaceDestination != nil` 的移动类）（`AutomationRunner.swift:194-204`）。

---

## 10. App 生命周期

### 10.1 启动顺序（`AppDelegate.applicationDidFinishLaunching` `AppDelegate.swift:28-80`）

1. `configureLogging()`（Scribe：`includeFileAndLineNumber = false`）（`:145-147`）。
2. `DefaultsiCloudSyncRegistrar.register()`（`:30`）。
3. `registerTerminateObserver()` —— **在广播之前**注册 `DistributedNotificationCenter` 的 `com.MrKai77.Loop.terminate`，用来响应「更新实例启动后让旧实例退出」（`:33, 83-99`）。
4. 启动 `dataPatcherTask`：`await Defaults.iCloud.waitForSyncCompletion()` → `DataPatcher.run()`（`:35-38`）。
5. 窗口显示策略（`:41-46`）：`launchedByUser && !Defaults[.startHidden]` → `SettingsWindowManager.shared.show()`；否则 `SettingsWindowManager.shared.close()`（同时按需隐藏 Dock 图标）。
   - `launchedByUser`（`:19-26`）：命令行**不含** `-LoopStartedByCommandLine`，且当前 AppleEvent 是 `kAEOpenApplication`，且 `keyAEPropData != keyAELaunchedAsLogInItem`（登录项启动不算用户启动）。
6. `IconManager.refreshCurrentAppIcon()`（`:48`）。
7. `LaunchAtLoginManager.shared.start()`（`:49`）。
8. 通知：设 `UNUserNotificationCenter.current().delegate = self` 并 `requestNotificationAuthorization()`（`:51-52`）。
9. 注册 URL 处理（AppleEvent `kAEGetURL`）（`:54-60`）。
10. 异步序列（`:63-79`）：
    1. `await dataPatcherTask.value`（等数据迁移完成）。
    2. `requestPriorInstancesToQuit()`：找出 `isEarlierInstance(than: current)` 的同 bundle 运行实例（按 `launchDate` 比较，缺失或相同不算更早），向 `com.MrKai77.Loop.terminate` 广播 `userInfo: ["pid": currentPID]`（`:102-122`）。
    3. `waitForInstancesToExit(prior, timeout: 3s)`：每 100 ms 检查 `isTerminated`；到点强制 `forceTerminate()`（`:125-142`）。
    4. `LoopManager.shared.start()`（事件 tap 等）。
    5. `LoopSocketManager.shared.start()`（**在旧实例退出之后**，因为旧实例退出时会删自己的 socket）（`:69-70`）。
    6. `WindowDragManager.shared.addObservers()`。
    7. `StashManager.shared.start()`（内部 `Task { await store.restore() }`，`StashManager.swift:83-87`）。
    8. `AccessibilityManager.requestAccess()`。
    9. `try? await Task.sleep(for: .seconds(5))` → `await Updater.shared.fetchLatestInfo()` → `await Updater.shared.showUpdateWindowIfEligible()`（`:75-78`）。

其它生命周期回调：

| 回调 | 行为 | 行 |
|---|---|---|
| `applicationShouldTerminateAfterLastWindowClosed` | 关设置窗口，返回 `false`（关窗不退出） | `:159-162` |
| `applicationShouldHandleReopen` | 显示设置窗口，返回 `true` | `:164-167` |
| `applicationShouldTerminate` | **按序**：`LoopManager.shutdown()`、`WindowDragManager.shutdown()`、`StashManager.shutdown()`（→ `restoreAllStashedWindows()`，`StashManager.swift:99-105`）、`LoopSocketManager.shutdown()`；返回 `.terminateNow`（不延迟退出） | `:169-177` |
| `application(_:open urls:)` | URL 处理 | `:179-183` |
| 收到其他实例的 terminate 广播 | 仅当 `current.isEarlierInstance(than: sender)` 时 `NSApp.terminate(nil)` | `:88-98` |

菜单栏（`LoopApp.swift:16-66`）：`MenuBarExtra(appName, image: "menubarIcon", isInserted: !hideMenuBarIcon)`，菜单项：`Donate`（打开 GitHub sponsors）、`Version <full>`（小字）、`Update…`/`Check for Updates…`（触发 `fetchLatestInfo` + `showUpdateWindowIfEligible`）、`Settings…`（⌘,）、`Quit <app>`（⌘Q）；`menuBarExtraStyle(.menu)`。

### 10.2 通知（`AppDelegate+UNNotifications.swift`）

- 授权只申请 `.alert`（`:35-47`）；被拒只记日志。
- `willPresent` 恒返回 `[.banner]`（前台也显示通知，`:27-33`）。
- 点击 `setIconAction` 动作 → `IconManager.setAppIcon(to: userInfo["icon"])`（`:13-24`）。
- `sendNotification(_ title:_ body:)`：用 UUID 作 identifier、无 trigger（立即投递）、`categoryIdentifier` 也是 UUID（每次都注册一个类别，`:78-100`）；`registerNotificationCategories` 注册 `icon_unlocked` 类别 + `Use This Icon` 动作（`.destructive`，`:49-61`）。
- `areNotificationsEnabled()`：同步 `DispatchGroup` 等 `getNotificationSettings`，`authorizationStatus != .denied`（`:63-76`）。

### 10.3 `LaunchMode`（`LaunchMode.swift:11-57`）

按**顺序**判定，命中即返回（测试 `LaunchModeTests.swift`）：

1. `realExecutableName != nil && invokedName != realExecutableName`（即通过 `loop` 符号链接调用）→ `.cli`。
2. `parentPID == 1`（launchd 启动：LaunchServices 或登录项）→ `.gui`。
3. `forcesCLI`（环境变量 `LOOP_BE_CLI` 为 `1`/`true`/`yes`，`ProcessInfo+Extensions.swift:12-15`）→ `.cli`。
4. `arguments.contains("-NSDocumentRevisionsDebugMode")`（Xcode Run）→ `.gui`。
5. 环境变量中任一 `SHLVL`/`TERM`/`TERM_PROGRAM`/`PS1` 非空 → `.cli`。
6. 否则 `.gui`。

`ProcessExecutable.invokedName` = `CommandLine.arguments[0]` 的 lastPathComponent（缺省用 app 可执行名）；`resolvedURL` = `_NSGetExecutablePath` 后 `resolvingSymlinksInPath()`（`:60-73`）。

### 10.4 `LaunchAtLoginManager`（`LaunchAtLoginManager.swift`）

- `@MainActor` 单例；`init` 里订阅 `Defaults.updates(.launchAtLogin, initial: false)`，值变化 → `setLaunchAtLogin`（`:19-26`）。
- `start()`（`:32-36`）：`Task { await setLaunchAtLogin(Defaults[.launchAtLogin]) }` —— 启动时**对账**一次（不依赖外部事件）。
- `setLaunchAtLogin(_:)`（`:38-55`）：与 `SMAppService.mainApp.status == .enabled` 比较，相同则直接返回（幂等，避免每次启动重复注册）；不同则 `register()`（同步）或 `await unregister()`；失败只记日志。

### 10.5 `DataPatcher`（不移植，`DataPatcher.swift`）

- 每个 patch 用 `Patches: OptionSet`（`Defaults[.patchesApplied]`）记录是否已执行；`runPatchIfNeeded` 只执行一次并把位写入（`:90-97`）。
- 6 个 patch（`:99-119`）：`changeToAccentColorMode`(1<<0)、`removeRevealedStashedWindows`(1<<1)、`changeTohideOnNoSelection`(1<<2)、`splitRadialMenuPresentationPolicies`(1<<3)、`keepCustomizedPreviewBackground`(1<<4)、`fnReturnAsReturn`(1<<5，唯一有逻辑的：把用 Fn+小键盘 Enter 的键位改成 Fn+Return，且不产生重复键位，`:71-88`)。
- 结论：均为老版本设置迁移；Windows v1 无历史数据 → **不移植**（与 `01` §12 一致）。

### 10.6 日志/环境变量的跨模块约定

| 名称 | 用途 | 位置 |
|---|---|---|
| `LOOP_BE_CLI`（`1`/`true`/`yes`） | 强制 CLI 模式 | `LaunchMode.swift:33,52`；`ProcessInfo+Extensions.swift` |
| `LOOP_SKIP_UPDATE_CHECK`（`1`/`true`/`yes`） | 关闭更新检查 | `Updater.swift:72-77` |
| `-LoopStartedByCommandLine`（argv） | CLI 后台启动 app 时传入，抑制设置窗口 | `LoopLauncher.swift:29`；`AppDelegate.swift:20` |
| `-NSDocumentRevisionsDebugMode`（argv） | 判为 GUI | `LaunchMode.swift:37` |
| 通知名 `com.MrKai77.Loop.terminate`（distributed） | 新旧实例交接 | `AppDelegate.swift:15` |

### 10.7 Windows 映射（移植建议）

- **启动模式**：`Loop4Win.exe`（无参数）= 守护 + 托盘；`Loop4Win.exe --settings` = 打开/前置设置窗口；`Loop4Win.exe --daemon --start-hidden` = 登录自启；`Loop4Win.exe --version`/`--help`（CLI 模式用 `loop` 别名或 `Loop4Win.exe cli …`）。
- **自启注册**：`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，值名 `Loop`，数据 `"<exe path>" --daemon --start-hidden`；`launchAtLogin` 键变化时写/删（对应 `SMAppService.mainApp.register/unregister`）；启动时按设置对账（写或删）以自愈。注意路径含空格要加引号；不要在 MSIX/Store 打包下用 Run 键（应改为 StartupTask）。检测「当前是否已启用」= 读注册表值且路径等于自身。
- **单实例**：`CreateMutexW(nullptr, TRUE, L"Local\\Loop.SingleInstance")`（`Local\` 保证按会话隔离）+ 命名管道转发（§8.4）。第二实例：若 `GetLastError() == ERROR_ALREADY_EXISTS` → 把 `loop://` 参数（或「显示设置」请求）发给主实例后 `exit(0)`。
- **启动顺序**（对齐源语义）：init 日志 → 迁移（可选，无）→ 托盘 → 自启对账 → 注册 URL 处理（不需要）→ 等旧实例退出（`--daemon` 新实例可向旧实例发「退出」请求并等最多 3 s，超时 `TerminateProcess`；**建议改为**互斥量等待而非强杀）→ 键鼠钩子（`SetWindowsHookEx` 低层键盘/鼠标，或 Raw Input）→ 命名管道服务器 → 拖拽吸附观察者 → Stash 恢复 → 权限检查（无）→ 延迟 5 s 后检查更新 → 可选弹更新窗口。
- **退出**：WM_QUERYENDSESSION/WM_ENDSESSION 与托盘「退出」都走：停钩子（`UnhookWindowsHookEx`）→ 停拖拽吸附 → 恢复所有 stashed 窗口 → 关闭管道服务器并断开连接 → 删除 Run 键（不删，保持用户设置）→ 退出。
- **托盘**：`Shell_NotifyIconW`（`hideMenuBarIcon` → 移除/添加图标）；菜单项对齐 `LoopApp`（Donate、版本、更新检查、设置…、退出）；双击托盘 = 设置窗口。
- **通知**：可选；Windows 用 `Shell_NotifyIconW(NIF_INFO)` 或 toast（`ToastNotificationManager`）。

---

## 11. `NSScreen` 扩展的几何量（`Loop/Extensions/NSScreen+Extensions.swift`）

| 成员 | 公式 / 含义 | 行 |
|---|---|---|
| `displayID` | `deviceDescription[NSScreenNumber] as? CGDirectDisplayID` | `12-15` |
| `displayBounds` | `CGDisplayBounds(displayID)`（**全局显示坐标，顶层左原点、y 向下**）；取不到 displayID 时记日志并回退 `frame.flipY(screen: self)` | `93-100` |
| `menubarHeight` | `frame.maxY - visibleFrame.maxY`（屏幕高 − 可见区顶部，即菜单栏（含刘海）高度；AppKit 坐标 y 向上） | `102-104` |
| `safeScreenFrame` | `visibleFrame`，若 `respectStageManager` 且 Stage Manager 开启且显示中：`origin.x += stageStripSize`（position == .leading 时）且 `size.width -= stageStripSize` | `77-91` |
| `cgSafeScreenFrame` | 供帧解析用的「CG 坐标安全区」：`size` 取 `visibleFrame`（先 `flipY(screen: screens[0])` 转成全局 y 向下），`origin = cgbounds.origin`，然后 `origin.y += menubarHeight`，`origin.x -= (cgbounds.minX - visibleFrame.minX)` | `60-75` |
| `diagonalSize`（英寸） | `unitsPerInch` 两份：`25.4 * NSScreen.size.width / CGDisplayScreenSize(displayID).width`（mm→inch）；`screenSizeInInches = (frame.width/uwi, frame.height/uhi)`；`sqrt(w² + h²)`；无 deviceDescription 时 `72.0/72.0`（CG 的假定） | `110-146` |
| `screenWithMouse` | 优先 `SkyLightToolBelt.bestManagedDisplayID(forCGPoint:)`（匹配 WindowServer 的边界归属），否则按闭区间判断鼠标落在哪块 `frame` | `39-58` |

含义要点：`cgSafeScreenFrame` 是**窗口帧解析的边界**（`WindowFrameResolver.swift:87,503`、`WindowFrameResolver`、`ResizeContext.swift:63,81`、`WindowRecords.swift:91`）；`displayBounds` 用于找窗口所在屏幕与预览定位（`ScreenUtility.swift:47`、`PreviewViewModel.swift:41`）；`menubarHeight` 用于 padding 的顶边内缩（`PaddingConfiguration.swift:44`）与拖拽（`WindowDragManager.swift:274`）；`diagonalSize` 用于 `paddingMinimumScreenSize` 阈值（`PaddingConfiguration.swift:150`）。

### 11.1 Windows 映射（移植建议）

| 源 | Windows 对应 | 注意 |
|---|---|---|
| `displayBounds` | `EnumDisplayMonitors` + `GetMonitorInfoW` 的 `rcMonitor` | 物理像素、顶层左原点 y 向下——与 CG 坐标方向一致，可直接套公式（`01` §13 第 1 条） |
| `visibleFrame` / `safeScreenFrame` | `rcWork`（已扣除任务栏；`MONITORINFO` 不含 AppBar 外的自定义区域，可用 `SHAppBarMessage(ABM_GETTASKBARPOS)` 补充） | 任务栏可自动隐藏 → `rcWork == rcMonitor`；多显示器任务栏在副屏时源有两份 |
| `menubarHeight` | `rcMonitor.top - rcWork.top`（任务栏在顶部时）否则 0；若希望像 macOS 那样「窗口不覆盖顶部条」则按 `rcWork.top - rcMonitor.top` 取差值 | macOS 常年有菜单栏；Windows 顶部条可有可无，语义需在 04 的 padding 规则里重新定义 |
| `cgSafeScreenFrame` | `rcWork` 直接即可（Windows 无 Stage Manager 侧条；若实现 Stage/侧栏则用 `stageStripSize` 等价量） | DPI：必须用 per-monitor DPI aware 进程（`SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)`），全程用物理像素或全程用 `96` 逻辑像素，不要混用 |
| `diagonalSize` | 无直接 API：`GetDeviceCaps(hdc, HORZSIZE/VERTSIZE)` 给 mm，`HORZRES/VRES` 给像素 → `sqrt((px_w*25.4/mm_w)² + (px_h*25.4/mm_h)²)`；可由 `EnumDisplaySettings(ENUM_CURRENT_SETTINGS).dmPelsWidth/Height` 配 `GetDeviceCaps` 估算；不可靠时回退 96 DPI | 仅用于 `paddingMinimumScreenSize` 阈值；建议直接用「工作区对角线像素」或「逻辑对角线（96 DPI）」并在设置里标注 |

---

## 12. Updater 概要（供 P2 设计参考）

### 12.1 渠道（`UpdaterModels.swift:12-36`）

- `UpdateChannel: String, CaseIterable` = `stable` | `development`；`displayName` = `Stable`/`Development`；`isDevelopmentChannel`。
- Feed 端点：
  - stable → `https://api.github.com/repos/MrKai77/Loop/releases/latest`（单个 release 对象）
  - development → `https://api.github.com/repos/MrKai77/Loop/releases`（数组，取**第一个 `prerelease == true`** 的；`UpdateChecker.swift:36-44`）
- 渠道选择由 `Defaults[.includeDevelopmentVersions]` 决定（`Updater.swift:256-265`）；`updatesEnabled` 为 false 且未 bypass 时不检查（`:245-249`）；`LOOP_SKIP_UPDATE_CHECK` 环境变量强制关闭（`:72-77`）。
- 切换渠道的竞态处理 `Updater.checkCurrentChannel(selectedChannel:check:)`（`:201-217`）：循环直到「响应的渠道 == 当前选择的渠道」；渠道变了就丢弃结果**和错误**；选择变 nil（关闭更新）返回 nil。契约测试 `UpdateChannelTests.swift`（5 个用例见 §13.14）。

### 12.2 GitHub 响应解析（`UpdaterModels.swift:150-180`，`UpdateChecker.swift:22-141`）

- `GitHubRelease` 字段：`id`, `tag_name`, `name`, `body`, `assets[]`, `prerelease`, `created_at`, `updated_at`, `published_at`（ISO8601 解码）。
- `Asset`：`name`, `browser_download_url`, `size`, `digest`。
- 版本提取（`:124-141`）：prerelease → 从 `name` 用正则 `🧪\s+(\d+\.\d+\.\d+)\s+\((\d+)\)` 解析 `(version, build)`，不匹配 → `("0.0.0", 0)`；stable → `tagName`，build = 0。
- 资产选择（`:80-83`）：第一个 `name` 以 `.zip` 结尾的 asset；没有 → 返回 nil（不算错误）。
- 校验和（`:85-91`）：`asset.digest` 必须以 `sha256:` 开头，否则返回 nil（避免下载完才发现无法校验）；去掉前缀即 `checksums.zip`。
- `UpdateManifest` 字段（`UpdaterModels.swift:40-65`）：`version`, `buildNumber`, `downloadUrl`, `releaseNotes{title,body}`, `checksums{zip}`, `compatibility{minimumOS,maximumOS,supportedArchitectures}`, `channel`（= prerelease ? dev : stable）, `publishedAt`（= release.createdAt）, `size`。
- 兼容性从 `body` 文本用正则解析（`:15-20, 159-216`，**从后往前**逐行扫描，首次命中即用）：
  - `Minimum macOS version:\s*(major)(.minor)?(.patch)?`（忽略大小写）
  - `Maximum macOS version:\s*…`
  - `Supported architectures:\s*(.+)` → 含 `arm64` / `x86_64` 则分别加入；没匹配到 → 全部架构
- 系统校验（`:218-252`）：`minimumOS` 必须 `isOperatingSystemAtLeast`；`maximumOS` 视为**闭区间**（实现为 `maximum.patch + 1` 再判断「不早于」）；当前架构必须在支持列表；失败抛 `UpdateError.incompatibleSystem(...)` → `updateState = .osNotSupported`。

### 12.3 版本比较（`UpdateChecker.swift:143-157`）

- `newVersion.compare(currentVersion, options: .numeric)`：降序 → 更新；升序 → 不更新；相等 → 仅当 `buildNumber > 0 && buildNumber > currentBuild` 才算更新（这样 stable 的 build=0 不会把 dev build 当成要更新）。
- 当前版本来源（`Updater.swift:252-254`）：`Bundle.main.appVersion` 过滤 ASCII、trim、缺省 `"0.0.0"`；`Bundle.main.appBuild ?? 0`。

### 12.4 检查流程（`Updater.swift`）

| 项 | 事实 | 行 |
|---|---|---|
| 周期 | 每 **6 小时**（21600 s）检查一次，启动后由 AppDelegate 延迟 5 s 触发首次 | `:138-147`；`AppDelegate.swift:75-78` |
| 单任务共享 | 已有 `updateFetcherTask` 时复用；下载中不检查 | `:226-234` |
| 状态 | `updateState ∈ {available, unavailable, osNotSupported}` | `UpdaterModels.swift:253-268` |
| 有更新 | 解析 changelog（首节默认展开）、`updateManifest`、`updateState = .available`、日志 `Update available: <v> build <b>` | `:267-276` |
| 无更新 | `updateState = .unavailable`；若窗口可见且 `installState` 不是 `installing`/`readyToRestart` 则关窗 | `:277-286` |
| 失败 | `incompatibleSystem` → `.osNotSupported`，其余 → `.unavailable` | `:287-295` |
| 自动弹窗 | `installsAutomatically(enabled:location:)` 为真（`automaticallyUpdate && !location.requiresRelocation`）时**永不自动弹窗**，而是尝试静默安装；否则标记 `shouldAutoPresentUpdateWindow` 并设 6 小时定时器，期间无活动就自动弹窗 | `:79-89, 91-136` |
| 静默安装条件 | `!NSApp.isActive` 且所有窗口「不可见或（level == .statusBar 且不可成为 key）」 | `:84-89, 98-111` |
| 手动 | 菜单栏 `Check for Updates…` 调 `fetchLatestInfo()` + `showUpdateWindowIfEligible()` | `LoopApp.swift:34-51` |
| 进度 | 下载占 0～0.75，安装占 0.75～1.0；结束后 `updateState = .unavailable`、等 1 s、`installState = .readyToRestart` | `:349-365` |
| 重启 | `relaunchAfterUpdate()` 仅在 `readyToRestart` 时执行 | `:378-385` |
| 关窗清理 | `dismissWindow()` 清 manifest/progress/installState/自动弹窗标记 | `:187-196` |

### 12.5 下载与校验（`UpdateDownloader.swift`、`ChecksumVerifier.swift`）

- `updateState` 之外的 `installState ∈ {ready, installing, readyToRestart, failed(Error)}`（`UpdaterModels.swift:184-249`）；`isRetryable` 判定（`UpdateError`，`:131-145`）：网络类（`timedOut`/`cannotConnectToHost`/`networkConnectionLost`/`notConnectedToInternet`/`dnsLookupFailed`）、`.timeout`、HTTP ≥ 500 可重试。
- 下载（`UpdateDownloader.swift:18-84`）：并发闸（`isDownloading`）；`URLSessionConfiguration`：请求超时 30 s、资源超时 1 h、`reloadIgnoringLocalCacheData`、每主机 1 连接（`:40-44`）；非 2xx 删除临时文件并抛网络错（`:70-73`）；移动到 `<Loop 支持目录>/<原文件名>`（先 `<name>.tmp` 再改名，`:118-142`）；最后校验文件存在且非空（`:147-157`）。
- 进度来自 `task.progress.fractionCompleted` 的 KVO（`:90-112`）。
- SHA-256（`ChecksumVerifier.swift:16-66`）：**流式**按 1 MiB 块读，`CryptoKit.SHA256`，小写十六进制字符串；不匹配抛 `UpdateError.checksumMismatch`（"File integrity check failed"）。

### 12.6 解压与安装（`UpdateInstaller.swift`）

`installUpdate(from:manifest:progress:)` 7 步（`:50-85`，进度按 1/7…7/7 汇报）：
1. **下载完整性**（`:328-363`）：文件存在、可读、大小 > 0 且 > 1024 字节，然后 SHA-256 比对 manifest 校验和。
2. **解压**（`:367-370`）：`ZipExtractor.extract(from:)`（解到临时目录）。
3. **解压后完整性**（`:374-388`）：`BundleUtilities.findAppBundle` 递归找 `.app`；`validateAppBundle`；`validateAppCodeSignature`（同 team 要求，`kSecCSStrictValidate | kSecCSCheckAllArchitectures`，`CodeSigningIdentity.sameTeamRequirement()`；无 team → 只告警不校验签名者）。
4. **安全安装**（`:516-602`）：见下。
5. **最终校验**（`:1264-1276`）：可读 + `validateAppBundle(manifest:)`。
6. **清理**（`:1308-1329`）：删解压目录与下载 zip（失败只告警）。
7. **重启前检查**（`:1280-1304`）：app 存在、bundle 结构、可执行文件存在且有执行位。

`validateAppBundle`（`:390-430`）：bundle 结构（`Contents/Info.plist` + `Contents/MacOS`，`BundleUtilities.swift:14,48-60`）、`isSameApp`（要求 `CFBundlePackageType == "APPL"` 且 `CFBundleIdentifier` 相同，`:67-75`）、`CFBundleExecutable` 存在且有执行位、非 skip 时 `verifyVersionMatches(manifest:)`、`LSMinimumSystemVersion` 与 `LSArchitecturePriority` 校验（`:432-469`）。

**安装前的预检**（`prepareInstall`，`:137-176`）：
- `verifyDiskSpace`：`需要 = 3 × 当前 app 大小 + manifest.size`（当前 + 备份 + 新 app + 下载），取主目录卷可用空间（`:215-231`）。
- `verifyCurrentAppIntegrity`：验证当前 app bundle（跳过版本检查）。
- `verifyInstallationPermissions`：父目录与 bundle 本身可写 + 试写临时文件试探；不可写时看提权助手是否可用 → `.needsElevation` / `.notWritableNoElevationPossible`（`:238-306`）。
- `checkForConflictingRunningProcesses`：只记日志（bundle id 含 `updater`/`installer` 的进程）。
- `prepareInstallLocation`（`:142-176`）：`AppLocation.current`（`:1341-1397`）：
  - `.systemApplications`/`.userApplications` → 原地更新。
  - `.translocated`（`/AppTranslocation/` 且在只读卷）/`.readOnlyVolume` → 必须搬迁，弹窗说明，取消则返回 false。
  - `.other(path)` → 询问「装到 Applications / 保留当前位置 / 取消」。
  - `isOnReadOnlyVolume` = `statfs.f_flags & MNT_RDONLY`。

**原子交换**（`:836-999, 1067-1122`）：
- staging：`<Loop 支持目录>/staging/<目标名>.staging`；`copyToStaging` → `verifyStaged`（结构 + 版本匹配 + 可执行文件非空）→ `atomicSwap`。
- rollback 容器：`<Loop 支持目录>/rollback/rollback_<当前版本>_<yyyyMMdd_HHmmss>_<uuid>`（`:1230-1248`），备份放在 `<容器>/<app 名>`。
- `performSwapOperation`：优先 `BundleExchange.swap(current, staged)`（一次 `renameatx_np(RENAME_SWAP)` 交换），交换后旧 app 在 staging 路径 → 移到 backup 目录；若一步交换不可用，退回「旧→backup，staged→current」两步 move（`:1085-1095`）。
- 失败回滚：一步交换已成功则再交换回来；否则从 rollback 快照恢复（`:1114-1119, 1124-1139`）。
- 交换后校验 `verifySwapSuccess`：backup 存在且结构有效、新 app 存在且结构有效、体积 > 0、版本字段可读（`:1141-1206`）。
- 备份归档：`BackupManager.backup(rollbackURL)`（失败只告警，`:1250-1260`）。
- 提权路径：`PrivilegedHelperCoordinator.withPrivilegedSession(prompt:)` 取管理员会话 → `session.atomicSwap(rollbackID:)`，失败时 `reconcilePrivilegedSwapFailure`（校验所有权 uid == 0、尝试 `restoreFromBackup`）；用户取消授权或不可写 → 提供「装到 Applications」回退（`:537-594, 1001-1065`）。
- 搬迁安装 `performRelocationInstall`（`:652-788`）：目标 `/Applications/Loop.app`（可替换且目录可写）否则 `~/Applications/Loop.app`；安装后把原副本移到废纸篓（translocated/只读卷的原副本无法定位，留在原地）；`installedAppURL` 记录新位置供重启。
- Gatekeeper 预热：macOS ≥ 14.4 且 `/usr/bin/gktool` 存在 → `gktool scan <app>`，30 s 超时，失败只记日志（`:605-650`）。
- 重启（`:87-107`）：`/bin/sh -c 'sleep 0.5; open "<app path>"'` 后 `NSApp.terminate(nil)`。

`BundleUtilities` 其余辅助（`:20-43, 63-88, 92-156`）：`findAppBundle` 递归；`executablePath(for:)`；`readVersionInfo` 读 `CFBundleShortVersionString`/`CFBundleVersion`；`verifyVersionMatches`；`normalizedVersion` 去 `🧪`。

### 12.7 Windows 更新器设计要点（移植建议）

- Feed：同样用 GitHub Releases API（stable `/releases/latest`，development `/releases` 取第一个 prerelease）。资产：改成 `.zip` 或 `.msi`/`.exe`；校验和用 asset `digest`（`sha256:`）或额外 `SHA256SUMS.txt`。
- 版本比较：用 semver 三元组逐段比较 + build 号（资源里的 `FileVersion`/`ProductVersion` 或内嵌 version 文件），保留「同版本看 build」规则。
- 安装：不能原地替换运行中的 exe → 方案 A（推荐，与 `01` §12 一致）：下载 zip → 解压到 `%LOCALAPPDATA%\Loop4Win\updates\<version>\` → 释放 helper 批处理/启动新 exe `--apply-update <new> <old>` → 旧 exe 退出后由新进程 `MoveFileEx(old, old.bak)` + `MoveFileEx(new, old)`（或 rename-swap 两步，Windows 允许重命名运行中的 exe）→ 失败回滚 `old.bak` → 重启。方案 B：`msiexec /i` 走 MSI 升级（需签名）。
- 签名校验：`WinVerifyTrust`（`WINTRUST_ACTION_GENERIC_VERIFY_V2`）校验 exe/zip 内 exe 的 Authenticode 与发布者，等价于源的 `sameTeamRequirement`；无签名构建可跳过并告警。
- 前置检查：可用空间 ≥ 3× 安装大小 + 下载大小（`GetDiskFreeSpaceExW`）；只读/受保护目录 → 引导 UAC 或安装到 `%LOCALAPPDATA%\Programs\Loop4Win`；不要在安装目录不可写时静默失败。
- 自动更新条件：`automaticallyUpdate` && 安装位置可原地更新（对应 `requiresRelocation == false`）&& 无前台窗口/不活跃（Windows 用 `GetForegroundWindow()` + 检查窗口可见性；托盘不等于可见窗口）；否则 6 小时后提示。
- 清理：删除 `%LOCALAPPDATA%\Loop4Win\updates` 下旧版本目录；保留最近一个用于回滚。

---

## 13. 行为契约（测试文件提取）

### 13.1 `LoopAutomationIdentityTests`（`LoopAutomationTests.swift:14-63`）

| 测试 | 断言要点 |
|---|---|
| `kebabCaseSplitsWordsLikeTheSettingsFile` | 8 组输入/输出（见 §4.5 表） |
| `repeatedStemsGetNumberedInOrder` | `ids(for: [halves, halves, portrait, halves]) == ["halves","halves-2","portrait","halves-3"]` |
| `targetsParseLikeSettingsFileActions` | `left-half`→action；`keybind:portrait`→binding；`Radial-Menu:top-cycle`→radialMenu（kind 小写化）；`gesture:left-half` description 保真；`menu:…`/`keybind:`/`" "` → nil |
| `routesRoundTripThroughURLs` | 3 条路由带 `?windowID=12` 往返成功（含 id `"left 1/3"`）；`displayString` 仅在 id 不含 `/` 时可往返；`loop://list/keybinds` → `.list(.keybinds)`；`loop://run`（1 段）→ nil |

### 13.2 `WindowDirectionAutomationKeyTests`（`:65-143`）

| 测试 | 断言要点 |
|---|---|
| `keysAreTheSettingsFileSpellings` | 7 组 direction→key（§4.5 表） |
| `everyKeyIsUnique` | 全部 `automationKey` 互不相同 |
| `namesMatchWithOrWithoutHyphensAndInAnyCase` | 9 组（去连字符、任意大小写、`noaction`/`none`） |
| `unknownNamesDontMatch` | `sideways` → nil |
| `directionCommandsKeepTheirAliases` | `left`→leftHalf、`bottom`→bottomHalf、`RightHalf`→rightHalf、`horizontalcenterhalf`→horizontalCenterHalf |
| `urlsFromEarlierVersionsMapOntoCurrentRoutes` | 6 组 legacy URL → 路由（§8.2） |
| `unknownOlderURLsDontMap` | `direction/sideways`、`screen/sideways` → nil |
| `everyDesktopIsListedWhateverTheCurrentCount` | `builtInActions()` 必含全部 `spaceSwitching`（macOS≥14）或 `desktopSwitches`（<14）；key 无重复 |
| `onlyStandaloneActionsAreRunnableBuiltIns` | `left-half` 命中；`custom`/`cycle`/`none` → nil |

### 13.3 `LoopAutomationCatalogTests`（`:145-311`）

| 测试 | 断言要点 |
|---|---|
| `keybindIDsComeFromNamesThenActionKeys` | 6 个 keybind → id/target/isActive 三组断言（`["portrait","portrait-2","halves","left-half","custom","custom-2"]`；isActive `[true,false,false,true,false,false]`） |
| `radialMenuLinksPointAtTheirKeybind` | 径向行 id `["link","maximize"]`、`linkedTarget == keybind:portrait`、`action.name == "Portrait"`、`action.id == link.id`、trigger `["Slot 1","Center"]` |
| `linksToRemovedKeybindsSayWhy` | 已删链接行 `action == nil`、note `"Links to a keybind that was removed"`；正常行 note nil |
| `namesWithoutLatinLettersFallBackToTheActionKey` | 非拉丁名 cycle → id `["cycle","cycle-2"]`（径向那条为 `["cycle"]`，独立 catalog） |
| `gesturesThatOpenTheRadialMenuCantBeRun` | 手势行 id `[nil,"left-half","left-half-2"]`；第 0 行 `action == nil`；第 2 行 `isActive == false` |
| `theCLIShowsLinksBetweenEveryKind` | keybind→gesture：id `"link"`、linkedTarget `gesture:top-half`、action.direction `.topHalf`；径向→keybind(link)：linkedTarget `keybind:link`、note `"Links to something that doesn’t run an action"`；径向→已删 gesture：note `"Links to a gesture that was removed"` |
| `theCLIShowsUnchangedRadialLinksWhenCustomizationIsOff`（参数化 false/true） | 未改动默认槽（即使 UUID 不同）→ `linkedTarget == radial-menu:top-cycle` 且 `binding(of:.radialMenu,id:"top-cycle")?.identity == defaults[0].identity`；改动过的槽 → `linkedTarget == nil` 且 action `.maximize` |
| `theCLIKeepsConfigIDsAndDerivesTheRest` | 显式 configID 优先 → `["left-half-2","left-half","maximize"]` |
| `legacyNamesOnlyMatchActionsOwnedByKeybinds` | `legacyKeybind(named:"portrait", scope:.keybinds)` 与 `(named:"Portrait", scope:.customOrBuiltIn)` 都指向那个 keybind（不含链接到 gesture 的 keybind） |
| `cliLookupUsesTheConfigIDAfterRename` | `binding(of:.keybind,id:"portrait")` 命中（configID），`id:"landscape"` 不命中 |
| `conflictingKeybindsAreInactive` | 冲突两行都 `!isActive` 且 note `"Conflicts with another keybind"` |

### 13.4 `LoopAutomationJSONTests`（`:313-369`）

| 测试 | 断言要点 |
|---|---|
| `everyKeyIsPresentWithNullsForMissingValues` | 根键集合恰为 `{version, success, result, error}`；`version == 1`；`error is NSNull`；result 键集合恰为 `{kind, target, action, window}`；`kind == "run"`；`window is NSNull`；能重新解码且 `success`、`error == nil` |
| `responsesFromANewerLoopStillDecode` | 未知 code `somethingNew` → `.failed`；未知 kind `somethingNew` → `success == true` 且 `result == nil` |
| `missingKeysDecodeAsNil` | 缺 `result`/`replacementRoute`/`availableRoutes` 键 → 全 nil |
| `failuresCarryAStableCode` | `encodedFailure(.notFound, …)`：`result is NSNull`；`error.code == "notFound"`；`replacementRoute`/`availableRoutes` 为 NSNull；可解码回 `.notFound` |

### 13.5 `LoopAutomationFormatterTests`（`:371-433`）

| 测试 | 断言要点 |
|---|---|
| `tablesAlignUnderAHeaderAndHideEmptyColumns` | 精确字符串：`TARGET/ACTION/TRIGGER/NOTE` 表头 + 两行（空 `LINKED TO` 列隐藏） |
| `pipedOutputIsTabSeparatedWithStableColumns` | 精确串 `"keybind:maximize\tMaximize\tTrigger + ↩\t\t\nkeybind:halves\tHalves\t\t\tNo keys"`（**保留空列的 tab**） |
| `emptyListsOnlyExplainThemselvesInATable` | 空 gesture 列表：表格 → `No gestures`；tab → `isEmpty` |
| `theFirstColumnStaysEvenWithoutAnyValues` | 首列空显示 `—`；ACTION 列回退 `"Opens the radial menu"`；精确两行文本 |
| `wideCharactersCountAsTwoColumns` | `displayWidth("日本語") == 6`；`displayWidth("🪟 ↩") == 4`；`truncated("Built-in Retina Display", 10) == "Built-in…"`；`truncated("日本語レイアウト", 7) == "日本語…"` |
| `flexibleColumnsShrinkToFitTheTerminal` | `maxWidth = 80` 时所有行显示宽度 ≤ 80，且最后一行以 `…` 结尾 |

### 13.6 `AutomationRequestTests`（`:435-488`）

| 测试 | 断言要点 |
|---|---|
| `routesAndTheirParametersParse` | `loop://run/keybind:portrait?windowID=12&screenID=3` → command + `options == (windowID:12, screenID:3)`；`loop://list/windows` → `.route(.list(.windows))` |
| `parameterNamesIgnoreCase` | `?BUNDLEID=…` 可解析 |
| `invalidRequestsSayWhy`（9 组参数化） | 每条 URL 的 `code == .invalidRequest` 且 `message` 精确匹配（见 §1.1/§8.2 表） |
| `errorsPointAtWhatExists` | `loop://run/maximize?screenID=main` → `replacementRoute == "loop://list/screens"` |
| `olderNameRoutesStillMatchKeybinds` | `action/Portrait`、`keybind/Portrait`、`direction/customLayout`、`direction/right` 四种 command |

### 13.7 `LoopCommandLineTests`（`:490-508`）

| 测试 | 断言要点 |
|---|---|
| `routesBecomeShellSafeInvocations` | 4 组 invocation（§4.1 表） |
| `exitCodesFollowSysexits` | `invalidRequest == 64`、`unavailable == 69`、`timeout == 75`、`notFound == 1`、`failed == 1` |

### 13.8 `LoopSocketIOTests`（`:510-551`）

| 测试 | 断言要点 |
|---|---|
| `aRequestIsReadUntilTheClientStopsWriting` | 客户端写后 `shutdown(SHUT_WR)` → 服务端读到完整串 |
| `requestsPastTheLimitAreRejected` | 100 字节 + `limit: 10` → 抛 `POSIXError(.EMSGSIZE)` |
| `aStalledClientTimesOut` | `configure(timeout: 1s)` 后无人写入 → 抛 `POSIXError(.EAGAIN)` |
| `writingToAClosedPeerThrowsInsteadOfRaisingSIGPIPE` | 对端关闭后写 → 抛 `POSIXError`（进程不崩） |

### 13.9 `LoopTargetOptionsTests`（`AutomationExecutionTests.swift:12-22`）

| 测试 | 断言要点 |
|---|---|
| `optionsSurviveTheTripFromTheCLIToLoop`（4 组参数化） | `LoopTargetOptions(queryItems: options.queryItems) == options`，含空、仅 windowID、bundleID+screenID、windowID+screenID |

### 13.10 `AutomationQueueTests`（`AutomationExecutionTests.swift:24-77`）

| 测试 | 断言要点 |
|---|---|
| `commandsRunInTheOrderTheyArrive` | 第一条睡 100 ms，第二条 10 ms 后提交 → 执行顺序 `[1, 2]` |
| `aSlowCommandTimesOut` | deadline 50 ms、命令 300 ms → `error?.code == .timeout` |
| `aCommandWhoseCallerGaveUpDoesntRun` | 阻塞命令 + 第二个 deadline 50 ms 的命令 → 第二个 `timeout` 且**未执行**（`ran == 2` 含之后那次） |

### 13.11 `AutomationRunnerTests`（`AutomationExecutionTests.swift:79-92`）

| 测试 | 断言要点 |
|---|---|
| `aCycleStopsAtAnotherScreenSwitch` | cycle `[nextScreen, previousScreen]`，在 nextScreen 之后的下一项是 screen 切换 → `cycleAction` 返回 nil |
| `aCycleGoesOnToItsNextStepAfterAScreenSwitch` | cycle `[nextScreen, leftHalf]` → 返回 `.leftHalf` |

### 13.12 `AutoStartTests`（`AutoStartTests.swift:12-35`）

| 测试 | 断言要点 |
|---|---|
| `startsOrWaitsWhenNothingIsListening`（ENOENT、ECONNREFUSED） | `noLaunch=false, other=false` → `.open`；`other=true` → `.wait`；`noLaunch=true`（任意 other）→ `.fail` |
| `unrelatedConnectionErrorsFailImmediately`（EACCES、EINTR、ETIMEDOUT、EINVAL） | 恒 `.fail` |
| `retryDeadline` | `deadline(100) == 110`；`retryDelay(100,110)==0.1`；`(109)==0.1`；`(109.9375)==0.0625`；`(110)`/`(111)==nil` |

### 13.13 `LaunchModeTests`（`LaunchModeTests.swift:12-60`）

| 测试 | 断言要点 |
|---|---|
| `invokedNameTakesPrecedence` | `invokedName:"loop", parentPID:1` → cli；`invokedName:"custom-alias"` → cli；`realExecutableName:nil, parentPID:1` → gui；`realExecutableName:nil, env TERM` → cli |
| `launchdTakesPrecedence` | `parentPID:1, forcesCLI:true, TERM` → gui |
| `overrideForcesCLI` | `forcesCLI:true` → cli；同时带 `-NSDocumentRevisionsDebugMode` → 仍 cli（forcesCLI 在 debug 参数之前判定） |
| `documentDebuggingTakesPrecedence` | `-NSDocumentRevisionsDebugMode YES` + TERM → gui |
| `shellEnvironmentSelectsCLI`（SHLVL/TERM/TERM_PROGRAM/PS1） | 值 `"value"` → cli；值 `""`（空串）→ gui |
| `defaultsToGUI` | 全默认 → gui；`realExecutableName:nil` → gui |

### 13.14 `UpdateChannelTests`（`UpdateChannelTests.swift:6-78`）

| 测试 | 断言要点 |
|---|---|
| `optingOutDiscardsTheDevelopmentOffer` | 第一次请求 dev 时切换为 stable → 重试 stable → `requests == [.development, .stable]` 且结果 nil |
| `switchingAgainDuringTheRetryUsesTheFinalChannel` | `requests == [dev, stable, dev]`；结果 channel == dev |
| `switchingChannelsDiscardsAnObsoleteError` | stable 请求期间抛 `incompatibleSystem` 且渠道已切 dev → 丢弃错误，返回 dev manifest |
| `disablingUpdatesDiscardsThePendingOffer` | 选择变 nil → 结果 nil |
| `currentChannelErrorsStillReachTheUpdater` | 渠道未变时错误照常抛出 |

---

## 14. 待确认问题清单

> 本节为分析员原始问题（保留供追溯）；全部 18 条已被 §15 裁决解决，实现以 §15 为准。

1. **`--app` 还是 `--bundle-id`？** 源实现是 `--bundle-id`（`LoopCLI.swift:168`）。`01` §11 写了 `--app BUNDLE`。建议以源为准，若想更短可加别名 `--app`（**新增**，需在 07 计划里登记）。
2. **`loop launch` 是否应支持 `--no-launch`？** 源没有；`01` §11 写了 `loop launch [--no-launch]`。Windows 单实例转发下 `launch` 需要能「不启动只转发」，建议保留源形态（无选项）。
3. **CLI 工具「安装」校验在 Windows 是否保留？** 源要求 `/usr/local/bin/loop` 符号链接由管理员创建，否则 socket 一律 `unavailable`（`LoopSocketManager.swift:175-182`）。Windows 没有等价物；建议**去掉该限制**（任何用户可运行同目录 `loop.exe` 或 PATH 中的 `loop.exe`），或保留一个开关。需确认。
4. **`LoopListSubject` 的 CLI 输入是否要接受大小写？** 源 `ExpressibleByArgument` 用 enum `init(rawValue:)`（精确匹配，`RADIAL-MENU` 会报 64），而 URL 路径会 `lowercased()`。建议 Rust 侧同样「CLI 严格、URL 宽松」。
5. **`displayWidth` 与 `unicode-width` 的差异**：源把 `isEmojiPresentation` 或含 `U+FE0F` 的字符记 2 列，区间表是手写的 East Asian Wide/Fullwidth 列表（`LoopAutomationFormatter.swift:291-295`）。`unicode-width` 更新（Unicode 15+）可能对部分新 emoji 给不同结果；若要对齐测试（`🪟 ↩` == 4），需在 Rust 里手写同样的判定或对 emoji 统一按 2 列。
6. **JSON 空白字节是否要逐字节复刻**（`" : "` + 2 空格 + `sortedKeys`）？语义兼容只需键排序、null 保留、`/` 不转义；字节兼容会影响所有 CLI golden test。建议：语义兼容 + 可选 `--legacy-format` 不做。请主代理定。
7. **`boundAction` 用的 name 是本地化名**（`direction.name`/`action.getName()`）。Windows 中文环境下 `actionList`/`bindingList`/`run` 的 `name` 会是中文（或英文若未本地化）。测试 golden 若断言英文名，需固定英文或改用 `key` 断言。
8. **`LoopAutomationCatalog` 的 `activationPolicy == .regular` 过滤**（只列常规 app 的窗口）在 Windows 的对应：是否排除 `WS_EX_TOOLWINDOW` / 无标题窗口 / 无 `WS_VISIBLE` 窗口？建议：`IsWindowVisible` + 非 `WS_EX_TOOLWINDOW` + 有 `DWMWA_CLOAKED == 0`（排除 UWP 后台/其他虚拟桌面上的窗口）+ 属于有主窗口的进程。
9. **`bundleID` 语义 → Windows 进程标识**：query 参数沿用 `bundleID` 还是改成 `appId`/`exePath`？协议兼容要求沿用 `bundleID` 字段名；值语义建议用「exe 文件名（不含扩展名）」或「AUMID」。需要协议层定名（建议保留字段名，文档说明取值）。
10. **`windowID` 语义**：源是 `CGWindowID`（u32，重启后会变）。Windows 用 `HWND`（u64，且指针值可能超过 u32）→ 协议里的 `id: u32` 会溢出。**必须决定**：(a) 维护 32 位单调 id → HWND 映射表（推荐，协议不变）；(b) 把协议里的 id 改成 u64（`version` 仍 1 但字段类型变宽；JSON 数字本身支持，读端兼容，但 `loop://...?windowID=` 与 `UInt32` 校验需放宽）。这是 `version 1` 契约的最大风险点。
11. **`screenID` 语义**：源是 `CGDirectDisplayID`，Windows 无等价；建议用显示器序号（1-based，按 `EnumDisplayMonitors` 顺序）或 `\\.\DISPLAYn` 的设备号；需在 04/05 的显示器模块里统一。
12. **桌面动作的 `automationKey`**：`switch-to-next-space` 等名称来自 `WindowDirection` rawValue。若 Rust 的动作枚举重命名，必须保持 kebab key 完全一致（`move-to-space-12`、`switch-to-space-16` 等），否则脚本破坏兼容。
13. **`Desktop(n)` 在 Windows 的上限**：源固定 `moveToSpace1…16` / `switchToSpace1…16`（`WindowDirection.swift:52-62`）。Windows 虚拟桌面数通常 ≤ 桌面数无硬上限，协议保持 16 个 key 即可，但超出实际桌面数时行为需定义（源：切换钳到最后一张，移动则失败）。
14. **Updater 的 `GitHubRelease.digest` 字段**：GitHub 的 `digest` 仅在较新 API 存在；若改用自建 feed（Windows 可能用 GitHub 之外的更新通道），需自定 `SHA256SUMS`。另外源**强制** `sha256:` 前缀，没有 digest 的资产会被跳过——Windows 更新器是否同样严格（建议是）。
15. **`UpdaterModels` 里 `GitHubRelease.publishedAt` 解析为 Date 但 manifest 用 `createdAt`**（`UpdateChecker.swift:113`）；`UpdaterModels.swift:159` 声明了 `publishedAt`。是否笔误需上游确认，Windows 实现用哪个字段需明确（建议 `published_at`，缺省回退 `created_at`）。
16. **§10.1 第 10 步的 `AccessibilityManager.requestAccess()`**：Windows 无等价权限；`01` §12 已定删除权限引导。但若将来要用 SendInput/`SetWindowsHookEx` 也不需要权限，故 §10.7 的建议里去掉了这一步。若将来引入 UIAccess（`uiAccess="true"` 清单 + 签名安装到 Program Files），需重新评审。
17. **`launchAtLogin` 是否要在设置窗口里显示「已启用」的真实状态？** 源用 `SMAppService.mainApp.status` 对账（`LaunchAtLoginManager.swift:39-42`）；Windows 需读 Run 键并比较路径，路径迁移（用户移动 exe）后应视为未启用并修正。
18. **`DataPatcher` 不移植确认**：§10.5 列出 6 个 patch 都是旧设置迁移。若 P2 允许从 macOS Loop 导入配置（`01` §10 的设置键），则 `fnReturnAsReturn` 之类的键位迁移可能需要重做——需要主代理确认「是否支持导入 mac 配置」。

---

## 15. 主代理裁决（对 §14 待确认问题 1–18 的规范决定）

| # | 裁决 | 落地要求（写进 02/03/07 的对应处） |
|---|---|---|
| 1 | 正式选项名 **`--bundle-id`**（照源）。同时接受隐藏别名 `--app`（等价于 `--bundle-id`，不进 help） | `loop-cli` clap：`long = "bundle-id"`, `alias = "app"`；测试 `--bundle-id` 主路径 |
| 2 | `loop launch` **无任何选项**（照源）。Windows 下 `launch` = 经管道发 `reload`/唤醒并打开设置窗口（见 §10.7 建议）；daemon 未运行时直接 spawn `Loop4Win.exe --settings` | `LaunchCommand` 无参数；退出码 0 |
| 3 | **删除** macOS 的 `/usr/local/bin/loop` 符号链接校验；任意 `loop.exe` 均可连接同用户 daemon。daemon 未运行且未给 `--no-launch` → 自动启动（`%LOCALAPPDATA%\Programs\Loop4Win\Loop4Win.exe` 或同目录 `Loop4Win.exe`），给 `--no-launch` → `unavailable`(69) | 记录为差异 W-14 |
| 4 | CLI 的 `list <subject>` **严格匹配** 6 个 rawValue（大小写敏感，`RADIAL-MENU` → 64）；URL 路径段先 `lowercased()` 再匹配（宽松）。与源一致 | `loop-cli` 用 `value_parser` 精确枚举；`route` 解析用 lowercase |
| 5 | 文本宽度：用 `unicode-width`（`UnicodeWidthChar`）为基；按源规则：含 `U+FE0F` 的字符记 2 列，`0x1F000..=0x1FAFF` 区间记 2 列；其它以 `unicode-width` 结果为准。golden 测试只用 ASCII（避免版本差异） | `format.rs::display_width`；单测含 `🪟` → 2、`↩` → 2（源测试值） |
| 6 | JSON 输出**语义兼容**即可：键排序（`BTreeMap`/按名排序序列化）、所有键存在（缺省 `null`）、`/` 不转义、UTF-8、紧凑输出（无多余空白）。**不做**字节级空白复刻 | `automation` 序列化器；测试用 `serde_json::Value` 比较，不比字符串 |
| 7 | 动作 `name` 固定输出**英文**（`direction` 英文显示名/`action.getName()`），不随系统 locale 变；UI 文案 P0 也英文 | `direction::display_name()` 返回 `&'static str` 英文；本地化 P2 |
| 8 | `list windows` 过滤（与 daemon 目标窗口判定共用 `window_list::is_listable`）：`IsWindowVisible` && `!WS_EX_TOOLWINDOW` && `DWMWA_CLOAKED == 0` && 非自身进程 && 有非空标题 &&（`GW_OWNER` 为空 或 `WS_EX_APPWINDOW`） | `loop-win::window_list`；单测/示例覆盖记事本、计算器、资源管理器 |
| 9 | 协议字段名沿用 **`bundleID`**；值为 **exe 完整路径**（小写，`GetModuleFileNameExW` 结果）；`--bundle-id`/`?bundleID=` 匹配规则：与完整路径（忽略大小写）相等，或与 exe 文件名（带/不带 `.exe`、忽略大小写）相等。多窗口匹配取最上层（`GetTopWindow` 顺序第一个匹配） | `daemon/ipc.rs::resolve_window`；`WindowSummary.bundleID` = exe 路径 |
| 10 | **引入 `WindowRegistry`**：daemon 内维护 `HashMap<WindowId /*hwnd*/, u32 /*protocol id*/>` 与反向表；protocol id 从 1 单调递增（首次在 list/事件中见到 hwnd 时分配），daemon 生命周期内稳定；窗口销毁后其 id 不再复用。协议里的 `id`/`windowID` 一律是该 u32。`HWND` 永不出现在协议 JSON | `loop-win::window_registry` 或 `daemon/registry.rs`：`id_of(hwnd)->u32`, `hwnd_of(id)->Option<HWND>`, `on_destroyed(hwnd)`；`LoopWindowSummary.id = registry.id_of(hwnd)`；`--window-id` 解析走 `registry.hwnd_of`，不存在 → `notFound`；差异表 W-15 |
| 11 | `screenID` = `HMONITOR as u32`（会话内稳定，见 02 W-06）；`--screen-id` 按此解析，不存在 → `notFound` | `loop-win::monitor::MonitorInfo.id` |
| 12 | 动作 `automationKey` 必须与源 kebab 完全一致（`move-to-space-12`、`switch-to-space-16`、`macos-center`、`no-action`→`none` 等）；以 `03-data-model.md` 的全表为准，写往返测试 | `direction::automation_key` 单测穷举 |
| 13 | `Desktop(n)`：`switchToSpaceN` 超出实际桌面数 → 切到最后一张（源行为；热键模拟退化时按 02 §8 返回 failed）；`moveToSpaceN` 目标不存在 → `failed`；动作枚举仍固定 1..16 | 按 02 §8 实现，单测只测 key 解析 |
| 14 | 更新器（P2）要求资产必须带 `sha256:` digest，缺失即跳过；自建 feed 则用 `SHA256SUMS` | P2 任务 |
| 15 | P2 更新器读取 `published_at`，缺失回退 `created_at` | P2 |
| 16 | 不引入 UIAccess/提权清单；daemon 以普通权限运行（UIPI 限制在 README 写明） | — |
| 17 | `launchAtLogin` 状态：读 `HKCU\...\Run` 的 `Loop` 值并与当前 `Loop4Win.exe` 路径比对（忽略大小写）；不一致 → 视为未启用，下次保存该设置时改写为当前路径 | `loop-win::registry::is_autostart_enabled(exe)` |
| 18 | **不支持**导入 macOS Loop 配置（DataPatcher 不移植）；如未来要做，单独立项，不进入 v1 | — |

### 15.1 协议与 02 的衔接（补充）

- IPC 载荷：请求 = `loop://…` 文本（§1），响应 = §3 的 JSON 信封文本；命名管道名 `\\.\pipe\loop4win`；单连接单请求，客户端写请求后 `DisconnectFile/SHUT` 语义 → 服务端读到 EOF 后写响应 → 关闭。实现可用 `tokio::net::windows::named_pipe`（服务端 `ServerOptions`）或同步 `CreateNamedPipeW`（见 §2.6 建议）。
- 内部 `reload`：CLI/设置窗口可发 `loop://internal/reload`（**新增**、仅内部使用，不在 list/help 暴露）；服务端收到后重读配置并返回 `{"version":1,"success":true,"result":null,"error":null}` 形状或直接关闭；必须在 §1 语法之外做显式白名单（`internal/reload`），其它 `internal/*` 一律 `invalidRequest`。
- `loop://` URL scheme 注册写到 `HKCU\Software\Classes\loop`，值指向 `"<dir>\Loop4Win.exe" "%1"`；daemon 从 argv 收到 URL 后按同一路由处理并写输出窗口（无 CLI 时）。
