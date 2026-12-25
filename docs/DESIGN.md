# Lumen 设计说明（原生桌面窗口 + 系统托盘版）

> 对应版本：`0.1.0`（以 `Cargo.toml` 与 `src/` 实际实现为准）。Lumen 的主界面是原生桌面窗口与系统托盘，不是网页应用；本文描述当前实现，不把规划中的能力写成已有功能。

## 1. 总览与进程模型

Lumen 是一个单可执行文件（`lumen.exe`，Linux 下为 `lumen`）的机箱灯光管家。同一个二进制按调用方式充当这些角色：

- **桌面界面进程（默认）**：不带子命令、`lumen gui`、`lumen open`（未运行时）、`lumen install` / `lumen start` 启动的都是 `lumen.exe ... gui [--minimized]`。主线程用 eframe/egui 绘制原生窗口，`tray-icon` 管理托盘，`rfd` 弹出系统文件选择框；Windows 上窗口可收进系统托盘（最小化为工具窗口）继续工作，非 Windows 回退为视口隐藏。
- **无界面守护进程**（`lumen daemon`）：仅用于服务器/调试等高级场景，提供同一套 Core、本地 API 与调度循环，但没有窗口、托盘或 `GuiSignals`；此时 `POST /api/gui/show` 返回 `409`。
- **短命 CLI**：`status`、`on/off`、`schedule ...` 等通过本机 HTTP API 操作已运行的实例；`devices` 直连后端；`schedule` 在无实例时可离线读写配置。
- **安装器**（`install` / `uninstall`）：写配置、登记或移除开机自启、启动后台实例或请求退出。

灯光策略的默认行为是只接管主板、机箱、机箱风扇、灯带、电源、散热器六类（`include_kinds` 默认值），其他设备可见但默认不写入；每台被接管设备可独立选择「跟随全局 / 自定义颜色与亮度 / 保持熄灭」。解析与写入规则见 4.4、5.4。

```text
┌──────────────────── lumen.exe（界面进程，单实例）──────────────────────┐
│ 主线程：eframe/egui 原生窗口（自绘 WinUI/Fluent 风格）+ rfd 文件选择     │
│            │ 短时间持锁读取 status_json 快照 / 执行快速 Core 操作       │
│            ▼                                                           │
│     Arc<Mutex<Core>> ◄──────────────► lumen-api 后台线程（tokio，2 worker）
│            ▲                             ├─ 本地 HTTP API（仅 127.0.0.1） │
│            │                             └─ 300 ms 调度循环 + 状态机      │
│            │                                      │                     │
│     tray worker（60 ms 轮询）                      ├─ OpenRGB SDK TCP 6742│
│     托盘菜单/点击、GuiSignals、快捷开关             │                     │
│                                                   └─ OpenRGB.exe 托管     │
│                                                                          │
│ 文件：config.toml、state.json、daemon.log；另可切换 Mock 演示后端        │
└──────────────────────────────────────────────────────────────────────────┘
        ▲ 本地 HTTP API（仅回环，校验 Host/Origin/Sec-Fetch-Site）
   CLI（lumen status/on/schedule…）或第二个 lumen.exe（open/gui）
```

### 1.1 启动与退出流程

- **`cmd_gui(paths, minimized)`**（无子命令、`gui`）：
  1. `winutil::hide_console_if_exclusive()`：双击 exe 或由登录项拉起时若当前进程独占终端黑窗口，将其隐藏；在已有终端中共享时不动终端。
  2. 先用 `resolve_running_port`（配置端口 + `state.json.http_port`）查找已运行的 Lumen：存在则 POST 该实际端口的 `/api/gui/show` 后退出（无论实例在配置端口还是端口刚被热改前的旧端口，都不会再启动第二个 GUI/Core）；若对方是无界面 `daemon`（409），报错提示先 `lumen stop` 再重新运行。
  3. 没有存活实例时：若配置不存在，创建 `Config::initial(true)`（Mock 演示后端、默认两条每日规则）并保存；存在则加载并校验。
  4. 构造 `Core`（立即做启动同步），创建 `GuiSignals`，调用 `server::spawn_gui_backend` 在后台线程绑定端口并启动 API + 调度；随后调用 `gui::run` 进入桌面窗口/托盘事件循环。
  5. `gui::run` 返回后，请求 quit、POST `/api/shutdown` 通知后台线程收尾并 `join`，最后返回错误或成功。
- **`cmd_open`**：读取配置（不存在则报错，提示先直接运行 `lumen` 或 `init`），`ensure_background(..., minimized=false)`：已有实例则 POST `/api/gui/show` 显示窗口；没有则以可见窗口启动 `gui` 并等待 `/api/health` 的 PID 与子进程一致。
- **`cmd_start`**：同样确保后台运行，但 `minimized=true`，只驻留系统托盘；输出提示用 `lumen open` 或托盘图标显示窗口。
- **`cmd_daemon`**：加载配置、构造 Core、在 Tokio 运行时里运行 `server::run`（`gui=None`）；无窗口/托盘。
- **退出**：桌面窗口的关闭按钮默认被拦截并收进系统托盘（Windows 上由托盘工作线程改为最小化 + 工具窗口，不真正隐藏；非 Windows 回退为视口隐藏）；托盘「退出」、`/api/shutdown`（`lumen stop` / `uninstall` / 关闭时收尾）或 `GuiSignals::quit_requested()` 才真正退出。后台 API 线程的 `wait_for_shutdown` 在有 GUI 时同时等待 `shutdown.notified()` 或每 120 ms 检查 `gui.quit_requested()`。
- **进程派生**（`spawn_background`）：以当前 exe 加 `--config <config> gui [--minimized]` 启动新进程，标准流接空设备，Windows 下使用 `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`；派生前后处理标准句柄继承（`winutil::detach_stdio_inheritance`），避免调用方管道被子进程继承而等不到 EOF。等待健康检查最多 12 秒，并要求返回的 PID 等于本次子进程 PID，防止并发启动时误认其它实例。
- **单实例**：`cmd_gui`（无子命令 / `gui`）先用 `resolve_running_port`（配置端口 + `state.json.http_port`）判断是否存在存活实例；存在则 POST 该实例实际端口的 `/api/gui/show` 后退出（包括仍监听旧端口的实例），不会再起第二个 Core。`ensure_background`（`open` / `start` / `install`）先检查配置端口上的实例：存在且 `minimized=false` 时 POST 显示窗口；若只发现 `state.json` 记录的旧端口实例，则先 `/api/shutdown` 停掉它，再按新配置端口启动新实例。两条路径都不会留下两个同时控制灯光的实例。

### 1.2 模块分工

| 模块 | 职责 |
| --- | --- |
| `src/main.rs` | CLI 定义、无子命令默认 GUI、配置初始化、install/uninstall、进程管理、状态打印、离线定时编辑；`mod gui;` |
| `src/gui.rs` | 原生窗口与自绘控件、四个页面（设备页逐台接管与独立方案）、系统托盘与托盘事件线程、后台耗时任务、主题/字体 |
| `src/guictl.rs` | `GuiSignals`：`show`（一次性）、`quit`（粘性）原子标志 |
| `src/config.rs` | 配置模型与校验（含 `include_kinds`、`device_settings`）、路径解析、TOML 渲染、原子写入、FNV-1a 哈希、设备通配符匹配、`effective_device` 接管/方案解析 |
| `src/schedule.rs` | 无副作用的定时引擎、时间/星期解析、事件键与冲突裁决 |
| `src/core.rs` | 共享状态机：真实到点判定、手动接管、规则编辑、热重载、单设备接管/独立方案、后端轻量重建或切换、同步与重试、状态/日志 |
| `src/backend/mod.rs` | 后端 trait、`LightFrame`、设备类别映射、`apply_device_settings` 与 `device_led_color` |
| `src/backend/openrgb.rs` | OpenRGB SDK 最小客户端、控制器/模式解析、按设备方案逐灯写入 |
| `src/backend/openrgb_service.rs` | OpenRGB 可执行文件解析、子进程守护与指数退避 |
| `src/backend/mock.rs` | 三台固定演示设备（默认接管主板与机箱风扇，共 72 LED；内存条可选） |
| `src/server.rs` | 仅回环的 REST API、请求守卫、`spawn_gui_backend`、无界面 `run` 与调度循环 |
| `src/client.rs` | CLI 使用的最小 HTTP/1.1 客户端与响应解析 |
| `src/service.rs` | Windows 计划任务 / HKCU Run 启动项 / systemd 用户服务 |
| `src/winutil.rs` | Windows 标准句柄继承处理、独占终端黑窗口隐藏 |

## 2. 原生桌面窗口、系统托盘与线程模型

### 2.1 窗口、主题与字体

- 窗口标题 `Lumen · 机箱灯光管家`，初始内尺寸 1080×720，最小内尺寸 900×600，居中、垂直同步；窗口/托盘图标由程序按像素生成（蓝色渐变圆角方块 + 白色电源符号），不依赖外部图片。
- **渲染后端**：Windows 构建使用 eframe 的 `wgpu`（DX12）与默认字体特性（`Cargo.toml` 注释记录本机实测 `glow`/OpenGL 只能得到空白窗口）；非 Windows 使用 eframe 默认特性。
- **不用浏览器、不用 WebView，也不加载任何网页资源**；全部控件由 egui 的 painter 自绘或用 egui 控件组合，托盘菜单由 `tray-icon` 提供，文件选择由 `rfd` 调用系统对话框。
- **配色**走 WinUI 3 / Fluent 风格：浅色背景 `#F3F3F3`、卡片 `#FFFFFF`、强调色 `#005FB8`；深色背景 `#202020`、卡片 `#2B2B2B`、强调色 `#60CDFF`。启动时主题跟随系统（`ctx.system_theme()`）；右上角主题按钮在浅色/深色间切换，用户手动切换后本次运行不再跟随系统（不持久化主题选择）。
- **字体**从系统加载：Windows 优先 Segoe UI、微软雅黑/黑体/宋体（常规与粗体），找不到时回退到 egui 默认字体；Linux/macOS 尝试 Noto CJK、文泉驿、Droid、苹方、华文黑体等路径。找不到任何中文字体时仍可运行，但中文可能显示为方块。不下载网络字体。
- 自绘控件包括卡片、圆角按钮、图标按钮、ToggleSwitch（带平移动画）、亮度滑条、颜色色块、星期选择块、分段按钮、徽章、InfoBar、标签—值行、矢量图标等。

### 2.2 布局与四个页面

- 左侧为自绘 `NavigationView` 风格侧栏（非紧凑 208 px；屏幕宽度小于 880 px 时收窄为 64 px 图标栏）：顶部 Logo 与「Lumen / 机箱灯光管家」，四个导航项「概览 / 定时 / 设备 / 日志」，底部显示“守护运行中/未运行”“已同步/同步中/后端未连接”徽章与版本、本地 API 端口。
- 顶部页头：当前页面标题与副标题、右上角后端状态胶囊（演示模式 / `<后端> 已连接` / 后端未连接；点击跳到设备页）与主题切换按钮。
- 页头下方按需显示全局 InfoBar：错误（可关闭）、后台操作进行中提示、成功通知（约 6 秒后自动消失）。

**概览（默认页）**：

- 左侧「实际灯光状态」卡：自绘灯光光晕预览（点亮时按亮度/颜色变化，熄灭时显示灰色电源图案）、状态标题「灯光已点亮/已熄灭」、亮度与颜色、模式徽章（自动模式/手动接管）与同步徽章（已同步/同步中…/后端未连接）。下方是 ToggleSwitch「点亮灯光」（操作 `set_power_at`，反映 `desired_on`），手动接管时出现「恢复自动」按钮（`clear_override_at`），右侧提示自动或手动状态。
- 左侧「亮度」卡：1–100 滑条，松开/点击结束时才提交 `set_brightness_at`；这是**全局亮度**，只影响方案为「跟随全局」的接管设备，不覆盖自定义设备。灯光熄灭时显示 InfoBar 提示修改将在下次点亮生效。
- 左侧「颜色」卡：9 个预设色块（蓝 `#005FB8`、青 `#00B7C3`、绿 `#00CC6A`、琥珀 `#FFB900`、橙 `#FF7A00`、红 `#E81123`、玫红 `#E3008C`、紫 `#8764B8`、暖白 `#FFE9C7`，提示文字带名称与色值），点击即 `set_color_at`；下方「自定义」输入框接受 `#RRGGBB`（`#` 可省）并可用「应用」或回车提交，格式错误在卡内显示错误 InfoBar。这里设置的是**全局颜色**，只影响「跟随全局」的接管设备。
- 右侧「下次定时」卡：下一次触发的时间、点亮/熄灭徽章与规则名、中文日期与倒计时；无启用规则时显示「默认点亮」与「去添加规则」。
- 右侧「规则预览」卡：列出前 4 条规则（时间、动作色点、名称、下一条/已停用标签），点击行或「查看全部」进入定时页；超过 4 条有提示。
- 右侧「运行环境」卡：后端标签与演示/真实、端点、接管设备数/总设备数/受控 LED 数、运行时长、本地 API `127.0.0.1:<port>`。

**定时页**：

- 左侧「定时规则」卡：规则列表（时间、名称、点亮/熄灭徽章、重复星期、“下一条”标签；下一条高亮）。每条规则右侧有 ToggleSwitch（启用/停用，`set_schedule_enabled_at`）和垃圾桶按钮（删除，`remove_schedule_at`）。当前 UI 只支持新增、启停、删除，不提供原地编辑已有规则，也没有排序按钮。
- 右侧「添加规则」卡：名称输入框（最多 40 字符，占位“例如：晚安熄灯”）、动作分段按钮（点亮/熄灭）、24 小时制时间文本框（`HH:MM` 校验）、七个星期选择块（一 至 日）与快捷「每天 / 工作日 / 周末」、「添加后立即启用」ToggleSwitch、错误 InfoBar、「添加规则」主按钮（名称/时间框回车也可提交）。提交调用 `add_schedule_at`，成功后清空名称并刷新列表。

**设备页（逐台接管与独立灯光方案）**：

- 页首 InfoBar 说明默认策略：“默认仅接管主板、机箱、机箱风扇、灯带、电源、散热器类灯光；显卡、内存、键盘、手柄等其他设备可在下方逐台打开「接管」，并为每台已接管设备选择「跟随全局 / 自定义 / 保持熄灭」方案。”
- 演示模式且当前 `backend.mock` 时，显示警告 InfoBar「当前为演示模式」，提供「选择 OpenRGB.exe…」按钮（`rfd` 文件对话框，标题“选择 OpenRGB.exe”，过滤 `.exe`）以及（若 `resolve_openrgb_executable("")` 找到）的「使用已检测到的 OpenRGB」快捷按钮，并显示检测到的路径或未找到提示。
- 真实后端连接失败时显示错误 InfoBar；尚未连接且无错误时显示「正在连接后端」提示。
- 「后端连接」卡：状态徽章（演示模式/已连接/未连接）、「刷新设备」按钮（后台调用 `refresh_now`）与（真实后端时）「切换到演示模式」按钮；字段包括后端类型、服务端点、进程托管（无需托管/由 Lumen 托管 OpenRGB PID N/等待启动/未托管连接外部 Server）、接管设备数 / 总设备数与受控 LED 数（由 `devices[]` 计算）、配置文件路径。切换到演示模式会先在此卡上方显示确认 InfoBar「切换到演示模式？」（确认切换/取消）。
- 统计与设备区：标题「灯光设备」、说明“已接管的设备按各自方案输出；未纳入接管的设备不会收到 Lumen 的灯光指令。”与统计胶囊“已接管 X/Y 台 · N 颗 LED”；设备以纵向可滚动的卡片列表展示，每台一张卡片：
  - **未纳入设备**：图标、名称、`厂商 · 类别 · N 颗 LED`、右侧「接管」ToggleSwitch 与「未纳入」徽章，下方提示“未纳入接管：Lumen 不会向这台设备写入灯光。打开右侧「接管」即可将它纳入，并能为它单独设置方案。”关闭接管只会停止写入，不会替设备写黑。
  - **已接管设备**：显示「已接管」徽章；分隔线下是「灯光方案」分段按钮「跟随全局 / 自定义 / 保持熄灭」与“当前生效：…”摘要（跟随全局显示全局色值与亮度；自定义显示该设备色值与亮度；保持熄灭显示说明）。
    - 点击「跟随全局」或「保持熄灭」会立即启动后台任务调用 `set_device_scheme_at(name, mode, None, None, now)`；成功后清除该设备草稿并按 Core 重建。
    - 点击「自定义」只切换本地草稿的 `selected_mode`，不会立即写 Core；下方展开自定义编辑器：9 个颜色预设色块、`#RRGGBB` 输入框与颜色预览方块、「应用方案」主按钮（当前生效方案不是自定义时还有「取消」）、1–100 亮度滑块（标明“只作用于这台设备”）与错误 InfoBar。未应用前显示警告“自定义方案尚未应用：选好颜色与亮度后点击「应用方案」，这台设备才会切换到自定义方案。”点击「应用方案」会校验 `#RRGGBB` 并启动后台任务调用 `set_device_scheme_at(name, Custom, Some(hex), Some(brightness), now)`；成功后提示“已应用自定义方案：#XXXXXX · N%”。
  - **草稿同步**：`DeviceDraft` 按设备名保存 `selected_mode`、颜色文本、亮度、`dirty`、最近同步 seed 与错误；`sync_device_drafts` 只为当前已接管设备保留草稿，未编辑（`!dirty`）的草稿随 Core 最新状态更新，正在编辑或待应用的草稿不会被 220 ms 轮询覆盖；设备取消接管后其草稿被移除。后台任务成功时 `poll_task` 移除 `pending_device` 对应草稿并按 Core 重建；失败时保留草稿与错误信息以便修正重试。
  - **后台执行**：接管开关（`set_device_enabled_at`）、方案切换（`set_device_scheme_at`）、「应用方案」均通过 `spawn_task` 在后台线程执行；期间 `busy` 置位，全部设备卡片控件暂时禁用并显示进度 InfoBar。重复接管/方案操作在 Core 中只触发后端对象原地重建（见 2.5 与 4.4），OpenRGB 进程保持运行。
- 空设备列表时显示“暂未发现设备”及根据演示/真实后端给出的检查提示。

**日志页**：

- 「最近日志」卡：显示状态快照中最多 80 条日志，`时间 + 消息`，最新在上，可滚动；空时显示说明。

### 2.3 数据流与耗时操作

- `read_snapshot` 在短时间持有 Core 锁并调用 `status_json`，再反序列化为只读 `Snapshot`；界面绘制期间不持锁。窗口可见时约每 220 ms 刷新一次（`request_repaint_after` 250 ms；后台任务进行中为 80 ms），托盘动作通过脏标志立即请求刷新。
- 快速 Core 操作（开关、恢复自动、亮度、颜色、规则增删/启停）用 `core_try` 同步执行，成功后立即刷新快照；失败把错误文本放到页面 InfoBar 或 `global_error`。
- 可能耗时数秒的操作（刷新设备、切换 OpenRGB/演示后端、逐台接管/取消接管、切换「跟随全局/保持熄灭」、应用自定义方案）用 `spawn_task` 放到名为 `lumen-gui-task` 的后台线程：线程内获取 Core 锁、`catch_unwind` 包裹执行，通过 mpsc 把结果传回界面线程并 `request_repaint`；期间 `busy` 置位，控件禁用、显示进度 InfoBar，界面不阻塞在 Core 锁上。设备类任务还会记录 `pending_device`，成功后清除对应草稿、失败时保留草稿。
- 后端切换成功后界面提示可能需稍等几秒再点「刷新设备」；每次后台任务完成后会重新探测本机 OpenRGB 路径并刷新快照。仅修改设备接管范围或独立方案时，`commit_config` 走轻量后端重建路径，不调用 `supervisor.terminate_child()`，因此托管的 OpenRGB 进程不会重启或中断（详见 4.4）。

### 2.4 系统托盘、收托盘最小化与 GuiSignals

- 托盘创建：`tray-icon` 图标（32×32 程序生成 RGBA）、提示文字 `Lumen · 机箱灯光管家`、菜单项依次为「显示 Lumen」、分隔线、「开灯」「关灯」「恢复自动」、分隔线、「退出」。左键单击/双击图标显示窗口，右键弹出菜单（`with_menu_on_left_click(false)`）。
- 托盘事件线程 `lumen-tray-worker` 每 60 ms 轮询：`MenuEvent`、`TrayIconEvent`、`GuiSignals`、`hide_request` 与启动计时。它独立于 egui 重绘，因此窗口最小化到托盘、界面不再重绘时，托盘操作、显示与退出仍然可靠生效。
  - 「开灯/关灯/恢复自动」直接短持 Core 锁调用 `set_power_at(true/false)` / `clear_override_at`，设置 `dirty` 并请求重绘；
  - 「显示 Lumen」、左键单击/双击、`signals.take_show()` 触发 `worker_show`；
  - `signals.quit_requested()` 或托盘「退出」触发 `need_quit` 退出流程；
  - 进程启动满 3 秒后执行一次 `win32::trim_working_set()`；
  - 发现 `hide_request.swap(false)` 为真时，在工作线程执行 `win32::enter_tray(hwnd)`，等待 120 ms 后再次 `win32::trim_working_set()`。
- **为什么原生窗口操作必须由工作线程执行**：实测在 egui `update` 内直接调用 `ShowWindow` / `SetWindowLongPtr` 等 Win32 窗口 API 会重入 winit 的窗口过程并卡死 UI 线程（进程无响应）。因此 UI 线程只置位原子标志 `hide_request`，收托盘、恢复、置前、工作集回收与投递 `WM_CLOSE` 全部在 `lumen-tray-worker` 中完成。
- **关闭到托盘（Windows 新实现）**：`handle_window_events` 捕获 `close_requested`。若 `quitting` 或 `tray.is_none()`，不拦截关闭，允许真正退出。否则发送 `CancelClose`、置位 `hide_request`；**不再**向 Windows 发送 `ViewportCommand::Visible(false)`（非 Windows 仍保留 `Visible(false)` 回退），记录 `hidden_to_tray` / `visible_flag=false`、清空亮度草稿并取消未确认的切换演示。随后托盘工作线程调用 `win32::enter_tray`：
  - 读取 `GWL_EXSTYLE`，设置 `(ex & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW`，使窗口不出现在任务栏与 Alt-Tab；
  - `ShowWindow(hwnd, SW_MINIMIZE /* 6 */)` 最小化窗口，窗口本身并未真正隐藏，从而让 `wgpu`/DX12 停止空转；
  - 约 120 ms 后调用 `SetProcessWorkingSetSize(GetCurrentProcess(), -1, -1)`（代码中为 `usize::MAX, usize::MAX`）回收工作集。
- **恢复窗口**：`worker_show` 先置 `visible_flag=true`，向 egui 发送 `ViewportCommand::Visible(true)` 与 `ViewportCommand::Focus` 以同步 winit 的可见缓存；随后取缓存或通过 `win32::find_window(APP_TITLE)` 查找窗口句柄（`EnumWindows`，只匹配**当前进程 PID + 完整标题**，避免误操作第二个 Lumen 实例的窗口），执行 `win32::show_and_focus`：恢复 `(ex & !WS_EX_TOOLWINDOW) | WS_EX_APPWINDOW`；若 `IsIconic` 则 `SW_RESTORE (9)`，再 `SW_SHOW (5)` 与 `SetForegroundWindow`。最后 `request_repaint`。找不到原生句柄或非 Windows 时只依赖 egui 的可见/聚焦指令。
- **退出流程**：`need_quit` 时置位 `quit_flag` 并 `signals.request_quit()`。如果当前 `visible_flag=false`，先执行一次 `worker_show` 恢复显示并让 winit 的可见状态同步（否则最小化窗口收不到绘制消息，eframe 不会运行 `update` 来处理关闭）；然后 `worker_close` 查找句柄并 `PostMessageW(hwnd, WM_CLOSE, 0, 0)`（找不到句柄时退回 `ViewportCommand::Close` + `request_repaint`）。下一次 `update` 看到 `quitting=true` 的 `close_requested` 后发送 `ViewportCommand::Close` 结束事件循环。
- `GuiSignals`（`guictl.rs`）：`show` 是一次性标志（`swap(false)` 读取并清除），`quit` 是粘性标志。`/api/gui/show` 调用 `request_show()`；`/api/shutdown`、程序退出路径或托盘「退出」调用 `request_quit()`。托盘线程与 egui 主循环都会处理显示/退出信号；`Drop for LumenApp` 停止 worker 并释放托盘图标。
- **`--minimized` 启动**：`NativeOptions` 始终使用 `with_visible(true)` 正常创建窗口，不再用 `with_visible(!minimized)` 隐藏启动。首帧 `first_frame` 时若 `start_minimized && tray.is_some() && !visible_flag`，只置位 `hide_request`（非 Windows 同时发送 `Visible(false)`）、记录 `hidden_to_tray` / `visible_flag=false`，由托盘工作线程收进托盘；若首帧前已有显示请求（`visible_flag=true`）则不隐藏。托盘不可用时发送 `Visible(true)` + `Focus`、保持 `visible_flag=true`，并在 `global_error` 中说明“系统托盘不可用…关闭窗口将直接退出”。
- 窗口/托盘不可用时不影响后台调度与本地 API；`lumen open` 对已有可见或托盘最小化的桌面实例只是 POST `/api/gui/show`；若当前实例是 `lumen daemon`（`gui=None`），该接口返回 409，命令提示先 `lumen stop` 再用 `lumen` 启动桌面界面。

### 2.5 后端切换（Core 与界面）

- `Core::apply_openrgb_path_at(executable, now)`：先检查路径是文件；复制配置后设置 `backend.kind = OpenRgb`、`backend.host = "127.0.0.1"`、`backend.manage_server = true`、`backend.executable = <路径>`，记录日志并 `commit_config(..., force_apply=true)`。
- `Core::apply_mock_backend_at(now)`：把 `backend.kind` 设为 `Mock`，记录日志并 `commit_config(..., force_apply=true)`；保留其它 backend 字段，切回 OpenRGB 时仍使用已保存的路径/主机配置。
- 两者都通过 `commit_config` 持久化配置（规范 TOML、原子写入、更新已知哈希）并强制同步；`kind` 改变属于连接/进程字段变化，`adopt_backend_change` 会调用 `switch_backend`：先 `supervisor.terminate_child()` 结束并回收当前由 Lumen 拉起的旧 OpenRGB 子进程，再重建后端与 supervisor、清空设备快照并置 `backend_ok=false`，随后尝试连接/拉起。
- **轻量后端重建与完整切换的区分**：`backend_connection_changed(old, new)` 只比较 `kind`、`host`、`port`、`manage_server`、`executable`、`server_args`。`Core::set_device_enabled_at` 与 `Core::set_device_scheme_at` 只改 `device_settings`，`commit_config(..., force_apply=true)` 后发现连接字段未变，`adopt_backend_change` 只执行 `create_backend(&new_cfg)`、清空 `applied_spec`/`backend_error` 并记录“设备接管范围/独立灯光方案已更新（reason）”，不触碰 supervisor，也不会结束 OpenRGB 进程；随后 `reconcile_at(..., force=true)` 立即用新后端重写灯光并刷新设备快照。

### 2.6 性能与资源回收（托盘 CPU 与工作集）

**旧问题的根因**：旧实现用 `ViewportCommand::Visible(false)` 真正隐藏窗口。在 Windows + `wgpu`/DX12 下，隐藏窗口仍持续重绘，托盘状态实测 CPU 约 1 个核心满载（5 秒消耗 5.02 秒 CPU 时间），Working Set 仍约 367 MB。

**新实现的资源回收路径**（细节见 2.4）：

- UI 线程不调用原生窗口 API，只置位 `hide_request`；`lumen-tray-worker` 调用 `win32::enter_tray`（`WS_EX_TOOLWINDOW`、去除 `WS_EX_APPWINDOW`、`SW_MINIMIZE`），120 ms 后调用 `trim_working_set`（`SetProcessWorkingSetSize(GetCurrentProcess(), -1, -1)`）。
- 进程启动满 3 秒（窗口与 wgpu 初始化稳定）后，工作线程额外执行一次 `trim_working_set`；即使直接可见启动也降低常驻物理内存。
- `worker_show` 恢复 `WS_EX_APPWINDOW`、`SW_RESTORE`/`SW_SHOW`、`SetForegroundWindow`，并同步 egui 的 `Visible(true)`/`Focus`；重新打开会按需调回页面，工作集合理回升。
- `--minimized` 不再隐藏创建，始终 `with_visible(true)` 正常创建，首帧再请求工作线程收托盘；托盘不可用时保持可见。
- 非 Windows 平台：Win32 收托盘/工作集回收函数为空操作，仍走 `ViewportCommand::Visible(false)` 回退；未做等价测量。

**实测**（最终 release 构建、Windows x64 + `wgpu` DX12、4K 桌面、OpenRGB 1.1 环境；数据来自 Task Manager / Working Set）：

| 状态 | 优化前 | 优化后 |
| --- | --- | --- |
| 新启动可见窗口（约 8 秒后） | WS ≈ 367 MB；私有 ≈ 408 MB | WS ≈ 14 MB |
| 关闭收进托盘 | CPU ≈ 1 个核心满载（5 秒消耗 5.02 秒 CPU 时间）；WS ≈ 367 MB | WS ≈ 2 MB；4 秒仅 0.02 秒 CPU 时间（约 0.5% 单核） |
| 从托盘重新打开 | — | WS ≈ 26 MB；CPU ≈ 0.02 秒 / 4 秒 |
| 稳定性 | — | 进程稳定、窗口渲染正常（已截图验证） |

同环境参考：OpenRGB 进程 WS ≈ 33 MB、私有 ≈ 10.7 MB。最终 Windows x64 release 为 12,308,480 字节，SHA-256 `9022bbfcc3b447d6baef970f05e858b9281044b4937c2f4571ac654237f3d25e`。

**口径**：工作集（Working Set，常驻物理内存）显著下降，但私有提交量/Commit 在收托盘后仍约 400 MB（`wgpu`/DX12 与 显卡驱动/渲染栈的虚拟提交与驱动保留），不随工作集回收而消失；Task Manager 的“提交大小/Commit size”仍会显示约 400 MB。工作集不是私有内存，不能写成“总内存只有 2 MB”。CPU 为单核占比；不同 GPU/驱动、分辨率/刷新率、Windows 版本与实际状态会得到不同数值。

## 3. 定时引擎、事件键与手动接管状态机

### 3.1 求值规则

`schedule::evaluate(schedules, now)` 是纯函数，输入本地无时区的 `NaiveDateTime`。对每条**启用**规则，在 `now` 所在日向前、向后各搜索 8 天，找到：

- `latest`：不晚于 `now` 的最近一次触发；
- `next`：严格晚于 `now` 的下一次触发。

自动目标 `auto_on()` 等于 `latest.action == On`；若 `latest` 为 `None`（没有规则、全部停用或无有效星期），自动目标为**点亮**。因此“跨夜”不需要单独的结束时间：默认每天 23:30 熄灭、07:00 点亮，凌晨时段最近一次触发是前一天的 23:30，自然保持熄灭。

比较规则：

- `latest` 排序键为 `(触发本地时间, action == Off, 规则下标)`，越大越新。同一分钟同时有 on/off 时**熄灭优先**；同为熄灭或同为点亮时取下标更大的规则。
- `next` 取 `(触发时间, 下标)` 最小者。
- 时间解析接受 `H:MM` 或 `HH:MM`，规范为两位小时；范围 00:00–23:59。星期序列化为小写 `mon`…`sun`；CLI 的 `--days` 额外接受 `monday` 等别名与中文星期、以及 `all`/`weekdays`/`weekend`；重复星期会被拒绝。
- 规则 `build_schedule` 会 trim 名称、限制 1–40 字符、拒绝控制字符、规范化时间、拒绝空星期/重复星期、按周一至周日排序；名称忽略大小写不能重复。

### 3.2 事件键与“真实到点”窗口

每次触发的事件键：

```text
事件键 = <规则数组下标>:<本地日期 YYYY-MM-DD>T<本地时间 HH:MM>:<动作 on|off>
示例   = 0:2026-12-25T23:30:off
```

事件键不包含规则名称，包含下标、触发时刻与动作。但**现在事件键变化不再清除手动接管**；`state.json` 新增：

```text
last_tick_at = <上次判定的本地日期时间 YYYY-MM-DDTHH:MM:SS>
```

`reconcile_at` 中的到点判定：

```text
previous_tick = 解析 last_tick_at（可能为空）
triggered = previous_tick 存在 && now > previous_tick
            && latest 存在 && latest.at > previous_tick
```

即只有触发时刻落在 `(上次判定时刻, 本次判定时刻]` 内的最新定时点，才算**真实到点**。`last_event_key` 仍保存最近已处理触发，用于日志/状态与识别规则是否变化，但不再作为清除手动接管的开关。

| 变更或事件 | `last_event_key` | 手动接管 | `triggered` |
| --- | --- | --- | --- |
| 仅重命名最近规则 | 不变 | 保留 | 否 |
| 运行中通过 CLI/界面/API 新增/删除/启停/修改规则（时间、动作、星期等），即使最近点身份或下标改变、即使新增一条已过去的更晚规则 | 可能更新 | **保留** | 否（规则编辑方法先写入 `last_tick_at = now`） |
| 同一时刻真正到达某启用规则的触发时刻 | 更新为该点 | 结束，按该点动作执行并回到自动 | 是 |
| 启动/唤醒时发现停机期间已有定时点过去 | 更新 | 结束（若有手动接管），按最近点补齐 | 是（上次持久化的 `last_tick_at` 早于该点） |
| `lumen auto`、界面/托盘「恢复自动」 | 不变 | 显式清除 | 不适用 |

定时规则管理方法（`add_schedule_at`、`set_schedule_enabled_at`、`remove_schedule_at`）在 `commit_config` 之前先把 `last_tick_at` 设为当前时刻并保存状态，因此编辑后的下一次 reconcile 中 `previous_tick == now`，不会把编辑误判为真实到点。若没有手动接管且 `last_event_key` 变化，只记录“定时规则已变化…”并让自动目标随新配置更新；若有手动接管，则记录“保持手动接管，直到下一个定时点到达”。

### 3.3 状态变量

- 持久化状态 `state.json`：`last_event_key`、`last_tick_at`、`override_state`（`null` 自动 / `true` 手动点亮 / `false` 手动熄灭）、`lights_on`（最近一次成功写入硬件的开关）、`http_port`（进程实际绑定的内部 API 端口）、`updated_at`。
- 进程内变量：`desired_on`（当前期望开关）、`applied_spec`（最近成功应用的 `Spec`）、`bound_port`、`Config`、后端与 supervisor、`pending_config_hash` 等。
- `Spec` 为 `(on, color, brightness)`；`on == false` 时比较忽略颜色与亮度，因此熄灯期间改颜色/亮度不会重写硬件，但会写入配置并在下次点亮时使用。
- `status_json`：`desired_on = override_state.unwrap_or(auto_on)`；`mode = manual` 当且仅当 `override_state.is_some()`；`on = persisted.lights_on`（最近成功值）；`in_sync = backend_ok && applied_spec == 当前目标 Spec`。

### 3.4 状态机

```text
                 ┌───────────────────────────────┐
                 │ 自动模式 Auto                  │
                 │ override_state = None         │
                 │ 目标 = auto_on(latest)         │
                 └───────┬───────────────▲───────┘
        手动 on/off 且与自动目标不同 │               │ 手动值与自动目标一致 → 保持/回到自动
                         ▼               │
         ┌───────────────────────────────┴───────┐
         │ 手动接管 Manual(on 或 off)             │
         │ override_state = Some(true/false)      │
         │ 目标 = 手动值；规则编辑不清除          │
         └───────┬───────────────────────────────┘
                 │ ① 定时点真实到达（triggered） ② lumen auto / 界面或托盘“恢复自动”
                 ▼
         清除 override；① 按该定时点动作执行并记录“结束手动接管”，② 立即按自动目标同步
```

具体入口：

- `set_power_at(on, now)`（CLI `on`/`off`、托盘开/关灯、界面总开关、`/api/power`）：先求值当前最新事件并写入 `last_event_key`，同时令 `last_tick_at = now`；若请求值与当前自动目标相同则 `override_state = None`，否则为 `Some(on)`。随后保存状态并立即尝试应用。因为到点窗口的下界已被推进到 now，这次手动操作本身不会被当作到点。
- `toggle_at`：以最近一次成功状态 `lights_on` 取反后调用 `set_power_at`。
- `clear_override_at`（CLI `auto`、托盘/界面「恢复自动」、`/api/auto`）：清空 `override_state` 并立即按自动目标同步；不改颜色、亮度或定时规则。
- 规则编辑方法与 `reconcile_at` 的交互见 3.2；`tick()` 每个调度周期先热重载配置再 reconcile。

边界语义：

- **无启用规则**时 `latest = None`、自动目标为点亮；手动 `off` 仍进入手动接管（`override_state = Some(false)`），之后规则编辑不会清除它，直到 `auto` 或某条启用规则的时间真实到达。
- **重启后的手动接管**：`last_tick_at` 与 `override_state` 都持久化。若停机期间没有定时点过去（即使配置文件里规则被改过），重启后保留手动接管；若停机期间有启用定时点已经过去，启动时 `triggered = true`，清除手动接管并按最近点补齐。首次运行（无 `last_tick_at`）不会误判为到点，但 `Core::new` 仍会执行启动同步把硬件置于当前目标。
- 亮度/颜色不属于 on/off 手动接管，不改变 `mode`；灯光熄灭时只更新配置，点亮时立即尝试应用。
- 手动接管并不阻止后台每 2 秒的重试或每 60 秒的重同步，它们始终写入当前期望的手动目标。

## 4. 同步、失败重试与持久化

### 4.1 reconcile 决策

```text
tick():
  maybe_reload_config()   # 连续两次相同哈希才采纳；空文件忽略
  reconcile_at(now, force=false, initial=false):
    outcome = evaluate(schedules, now); latest = outcome.latest
    triggered = last_tick_at 存在 && now > last_tick_at && latest.at > last_tick_at
    if triggered:
        last_event_key = latest.key; override_state = None; force = true; state_changed = true
        log_event_transition(triggered=true, was_override, initial)
    else if last_event_key != latest.key:
        last_event_key = latest.key; state_changed = true
        保持 override；按是否初启记录“保持手动接管”或“定时规则已变化…”
    else if initial: 记录启动时的自动/手动状态
    last_tick_at = now; 若 state_changed 或 initial 则保存状态
    desired_on = override_state.unwrap_or(outcome.auto_on())
    target = Spec { on: desired_on, color, brightness }
    spec_changed = applied_spec != target
    retry_due    = !backend_ok && 距上次尝试 ≥ 2 秒
    periodic_due =  backend_ok && 距上次成功 ≥ 60 秒
    if force || (spec_changed && backend_ok) || retry_due || periodic_due: apply_target(...)
```

- **`force=true` 的来源**：启动同步、手动 on/off、`auto`、`/api/refresh`、真实到点 triggered、backend 配置差异或热重载/界面切换 OpenRGB/Mock、界面逐台接管或应用方案（`commit_config(force_apply=true)`）。其中任何 backend 差异都会把 `force` 置为 true；只有连接/进程字段变化才走 `switch_backend`，设备筛选/独立方案变化仅走轻量后端重建后再强制应用。规则编辑本身不直接 force，但若自动目标 Spec 改变且后端正常会走 `spec_changed` 立即应用；若后端异常则等重试窗口。
- **失败重试**：应用失败后 `backend_ok=false`，此后每次达到 ≥2 秒间隔就重试，直到成功；期间目标变化会在下一次重试时带上最新目标。
- **周期幂等同步**：后端正常且距上次成功 ≥60 秒时，重新发现设备并把当前整帧目标再写一遍；内容未变、未恢复时不重复写日志。
- 应用成功：更新 `lights_on`、`applied_spec`、清空错误、刷新设备快照、`last_success = now`，调用 `supervisor.maintain(true)` 回收已退出子进程并保存状态；恢复/变化时记录日志。失败：保留上次成功的 `applied_spec`/`lights_on`，记录 `backend_error`、`in_sync=false`；仅当错误为 `BackendError::Unavailable`（TCP 连接失败）时调用 `supervisor.maintain(false)` 尝试拉起 OpenRGB；协议错误或设备无 Direct 模式不会触发重启。
- 设备发现只在后端 `apply`（含周期重同步）或独立命令 `lumen devices` 时进行；预览校验失败不写入任何硬件。

### 4.2 持久化与日志

- 配置/状态/日志放在同一目录（`Paths::resolve`）。`--config <FILE>` 显式指定时状态/日志跟随该文件所在目录；否则由 `LUMEN_HOME` 或系统配置目录决定。
- `state.json` 用“同目录临时文件 + 原子重命名”写入（Windows 失败短暂重试一次）。`Core::new` 启动时先写入带 `http_port` 的状态，再执行启动同步。
- `state.json` 损坏时备份为 `state.json.corrupt`，记录警告并使用默认状态，不阻止启动。状态用于恢复最近事件键、`last_tick_at`、手动接管、最近成功开关与实际端口，不用于恢复硬件；每次启动都重新应用当前目标。
- 日志同时写内存环形队列（最多 300 条）并追加 `daemon.log`。每次写日志前若文件已超过 2 MiB，先滚动为 `daemon.log.1`（覆盖旧备份）；进程启动时也会检查一次。`/api/status` 返回最新 80 条（新的在前）。写日志或保存状态失败不会终止主流程，状态保存失败会记日志。

### 4.3 端口持久化与旧实例处理

- `Core` 保存 `bound_port`（启动时实际绑定端口）；`/api/status` 的 `port` 返回它。热改 `server.port` 只更新 `Core.config` 并记录提示，不迁移监听器。
- `state.json.http_port` 记录实际绑定端口。`resolve_running_port` 先尝试当前配置端口，再尝试 `state.json.http_port`，返回第一个 `/api/health` 可达的端口；`running_client`、`status`、`open`、`stop`、`restart`、`uninstall` 与在线 `schedule` 都受益：配置暂时写坏或端口热改后仍能操作存活实例。
- `lumen start`/`open`/`install` 的 `ensure_background`：若配置端口已有健康实例则复用（`minimized=false` 时 POST `/api/gui/show`）；否则若 `state.json.http_port` 与配置端口不同且在旧端口上发现存活实例，先 `/api/shutdown` 停掉它，再启动新端口，避免双实例。

### 4.4 单设备接管与独立灯光方案

**配置模型**：`BackendConfig` 新增 `include_kinds: Vec<String>` 与 `device_settings: Vec<DeviceSetting>`。`include_kinds` 默认 `["主板","机箱","机箱风扇","灯带","电源","散热器"]`（旧配置缺该字段时由 serde 默认值补齐），每项 trim 后不能为空。`DeviceSetting` 字段：`key: String`、`enabled: Option<bool>`（默认 `None`）、`mode: DeviceSchemeMode`（默认 `Inherit`，序列化为 `inherit`/`custom`/`off`）、`color: String`（默认 `#4FC3F7`）、`brightness: u8`（默认 `80`）。校验：`key` trim 后非空、≤160 字符、忽略大小写不能重复；`color` 必须可解析为 6 位十六进制、`brightness` 必须在 1–100，**无论 `mode` 是 inherit/custom/off 或 `enabled=false` 都校验**。

**有效接管与方案解析**（`BackendConfig::effective_device(vendor, name, kind)`）：

```text
setting = 在 device_settings 中按数组顺序找第一条精确匹配：
            key 忽略大小写等于设备 name，或等于 "vendor name"
          找不到再按数组顺序找第一条通配符匹配：
            key 以 * / ? 通配符匹配 name 或 "vendor name"（忽略大小写）
any_filter = include 非空 || include_kinds 非空
included = !any_filter
        || 任一 include 模式匹配 name 或 full
        || 任一 include_kinds 项忽略大小写等于 kind
excluded = 任一 exclude 模式匹配 name 或 full
base = included && !excluded
selected = setting.enabled.unwrap_or(base)
若 !selected：scheme = inherit，custom_color = None，custom_brightness = None
否则 mode = setting.mode（无 setting 时为 inherit）
    scheme = mode
    仅当 mode == custom：custom_color = Rgb::parse(setting.color)
                        custom_brightness = setting.brightness.clamp(1, 100)
    否则两者为 None
```

- 关键顺序：**`exclude` 高于 `include`/`include_kinds`，但显式 `setting.enabled` 最终覆盖三者**。`enabled=Some(true)` 可强行纳入默认类别之外的设备（即使被 exclude 排除）；`enabled=Some(false)` 可强行排除默认类别或 include 命中的设备；`enabled=None` 沿用 `base`。
- 精确匹配优先于通配符，与规则在数组中的先后无关；多条通配符同时命中时按配置顺序取第一条。`include`/`exclude` 与 `device_settings.key` 的通配符都同时尝试设备名称与 `"厂商 名称"`；`include_kinds` 只与类别字符串比较（忽略大小写）。
- `include` 与 `include_kinds` 都为空的含义是“不按名称/类别设限”，即所有类别 base 命中；任一个非空就按“或”组合。默认 `include=[]`、`include_kinds=[六类]`，因此默认只接管主板、机箱、机箱风扇、灯带、电源、散热器；内存条、显卡、键盘、鼠标、手柄等需要显式 `enabled=true` 或加入 `include`/`include_kinds`。
- `DeviceInfo` 增加 `scheme: String`、`scheme_color: Option<String>`、`scheme_brightness: Option<u8>`；`backend::apply_device_settings` 对每台设备写入解析结果。未接管设备始终报告 `scheme="inherit"` 且无自定义字段（即使保存了自定义设置）。

**Core 的设备操作方法**（GUI 直接调用，不经 HTTP）：

- `set_device_enabled_at(device_name, enabled, now)`：trim 设备名并拒绝空名；在 `device_settings` 中按 `key.eq_ignore_ascii_case(device_name)` 找现有精确条目并取出；没有则用当前全局 `lighting.color/brightness` 新建 `DeviceSetting::new(name, color, brightness)`（`mode=inherit`、`enabled=None`）。设置 `enabled=Some(enabled)` 后追加到数组末尾，`commit_config(cfg, now, "设备接管设置", true)` 写回并立即同步，再记录“已纳入接管/已取消接管”日志。
- `set_device_scheme_at(device_name, mode, color: Option<&str>, brightness: Option<u8>, now)`：trim 设备名并拒绝空名；可选颜色先经 `Rgb::parse` 规范为大写 `#RRGGBB`，可选亮度必须在 1–100；同样按精确 key 查找，没有则由当前全局颜色/亮度新建。设置 `mode`；仅在参数为 `Some` 时覆盖 `color`/`brightness`；若 `mode==Custom` 再校验一次颜色。**仅当新建条目时**自动设 `enabled=Some(true)`，避免对默认不接管的设备设置方案后仍被排除；已有条目保留原 `enabled` 与未传入的字段。追加到末尾后 `commit_config(..., true)`，记录“跟随全局/自定义颜色/保持熄灭”日志。
- 两个方法都走配置校验、规范 TOML 原子写入、更新已知哈希并立即强制应用；在 Core 测试中，逐台接管内存条并应用 `#FF8800 / 55%` 后，配置落盘、状态立即变为 `selected=true`、`scheme=custom`、`scheme_color=#FF8800`、`scheme_brightness=55`，全局 `color/brightness` 和其他设备方案不变，日志出现“设备接管范围/独立灯光方案已更新”而不出现“切换灯光后端”。

**每台设备的最终颜色**（`backend::device_led_color(frame, effective)`）：

```text
if !frame.on || effective.scheme == Off: 返回 [0, 0, 0]
else if effective.scheme == Custom:
    返回 effective.custom_color.scale(effective.custom_brightness)
else (Inherit): 返回 frame.led_color() = global_color.scale(global_brightness)
```

- 全局帧 `on=true`：`inherit` 用全局颜色/亮度缩放；`custom` 用设备自己的颜色/亮度缩放；`off` 写全黑。全局帧 `on=false`（定时熄灯、手动关灯、`/api/power` off 等）：所有被接管设备（包括 custom 与 off）写 `[0,0,0]`。
- 全局颜色/亮度只属于 `[lighting]` 与 `LightFrame`；自定义方案保存在各自 `DeviceSetting`，互不影响。全局调色/调亮度不会重写或清除单设备自定义值。
- OpenRGB 后端仍先对所有被接管设备（含方案 `off`）预校验可直控模式，再按各自最终颜色写整条 LED；`leds_updated`、`selected_device_count`、`led_count` 都按“已接管”设备统计（包含方案 `off` 的接管设备，不含未接管设备）。取消接管后该设备不再收到任何模式/LED 写入，其原有灯光不会被 Lumen 复位。

**仅设备配置变化时不重启 OpenRGB**：`adopt_backend_change(old_backend, reason)` 通过 `backend_connection_changed` 判断——仅 `kind`、`host`、`port`、`manage_server`、`executable`、`server_args` 任一不同才 `switch_backend`（终止旧托管子进程并重建 supervisor）；否则只重建 `backend` 对象、清空 `applied_spec` 与 `backend_error`、记录“设备接管范围/独立灯光方案已更新（reason）”，保留 supervisor 与 OpenRGB 子进程，随后由强制 reconcile 立即应用。

## 5. OpenRGB 后端与线协议

### 5.1 帧格式

每个 TCP 包由 16 字节小端头部 + 负载组成：

```text
偏移  长度  字段
0     4     magic = ASCII "ORGB"
4     4     device_id / 控制器下标 (u32 LE)
8     4     packet_id (u32 LE)
12    4     payload_len (u32 LE)
16    N     payload（N = payload_len）
```

字符串编码为 `u16 LE 长度`（包含结尾 NUL）+ UTF-8 字节 + `0x00`；空字符串长度为 0。接收端读取后若末字节为 NUL 则去掉。单个包上限 16 MiB。

### 5.2 数据包

| packet_id | 方向 | device_id | 负载要点 |
| --- | --- | --- | --- |
| 40 | 请求/响应 | 0 | 请求协议版本：负载为 `5u32`；响应负载为服务端版本 `u32`。客户端取 `min(服务端, 5)`，版本 0 视为协议错误。 |
| 50 | 客户端 → 服务端 | 0 | 设置客户端名：`Lumen\0`（裸字节，无长度前缀）。 |
| 0 | 请求/响应 | 0 | 请求控制器数量；响应负载为 `count u32`，上限 512。 |
| 1 | 请求/响应 | 控制器下标 | 请求控制器数据；请求负载为协商后的协议版本 `u32`。 |
| 1101 | 客户端 → 服务端 | 控制器下标 | 更新模式：`total_size u32` + `mode_index u32` + 编码后的 Mode。无响应。 |
| 1050 | 客户端 → 服务端 | 控制器下标 | 更新整条 LED：`total_size u32` + `led_count u16` + `led_count × [R,G,B,0]`。无响应。 |

`total_size` 为包含该 `u32` 自身在内的负载总长度（`4 + inner_len`）。服务端主动推送的事件包（51–53、100–103、157–160、304、1150）在等待响应时被忽略；最多跳过 64 个无关包，其它不匹配的 packet_id 或 device_id 直接报协议错误。

### 5.3 控制器数据与模式解析

`parse_controller` 按协议 v3–v5 布局读取并跳过不需要的字段：

- 头部：`data_size u32`、`device_type u32`、`name/vendor/description/version/serial/location` 六个字符串。
- 模式：`num_modes u16`、`active_mode i32`，随后每个模式依次为 `name`、`value i32`、`flags u32`、`speed_min/speed_max`、`brightness_min/brightness_max/brightness`、`colors_min/colors_max/speed/direction/color_mode`（均为 u32）、`color_count u16` 与 `color_count × 4 字节`。
- 区域：`zone_count u16`；每区读 `name`、`type u32`、`leds_min/leds_max/leds_count`（u32），`leds` 总数累加 `leds_count`。`matrix_len u16` 非 0 时跳过 `height u32`、`width u32` 与 `height*width × u32`（单元格上限 1,000,000）。协议 ≥4 时读并跳过 `segments u16`（每段 name、type、start、count）；协议 ≥5 时读并跳过区域 `flags u32`。
- 尾部：LED 描述列表 `u16 count`（每项 name + value u32）与颜色列表 `u16 count` + `count × 4 字节`。v5 多出的 LED 名称/flags 在末尾，本实现不需要，解析到颜色列表即结束。

模式数/区域数上限 4096，LED 描述数上限 65535，异常尺寸返回协议错误而不是 panic。

### 5.4 选择设备与写入

- **连接**：每次 `discover()`/`apply()` 新建短 TCP 连接（解析地址，逐个 1.5 秒连接超时，读取/写入超时 3 秒，`TCP_NODELAY`），避免 OpenRGB 重启后遗留半开连接。连接失败映射为 `Unavailable`；其余解析/长度/超时错误归为 `Protocol`。
- **过滤与接管**：`selected_infos` 先生成全部 `DeviceInfo`，再调用 `apply_device_settings(&mut devices, &self.cfg)`，逐台用 `effective_device(vendor, name, kind)` 解析最终 `selected` 与方案。匹配对象是设备名称或 `"{vendor} {name}"`；`*` 匹配任意长度，`?` 匹配单个字符，大小写不敏感。`include`/`include_kinds` 为“或”，两者都空才表示所有设备；`exclude` 优先于它们；`device_settings.enabled` 最终覆盖（详见 4.4）。未接管设备不会被写入。
- **模式选择**：优先找名称大小写不敏感等于 `Direct` 的模式；否则选第一个带 `MODE_FLAG_HAS_PER_LED_COLOR (1 << 5)` 标志的模式。
- **预校验**：遍历所有选中设备，跳过 LED 数为 0 的设备；剩余设备中只要有一台找不到可直控模式，就整体返回错误且**不写入任何设备**。若最终没有可控制的 LED，同样报错。
- **写入顺序**：对每台被接管设备（`selected=true`，含方案 `off`）先发 1101 切到选定模式，再发 1050 写该设备全部 LED；同一设备的全部 LED 使用同一 RGB，不同设备可使用不同颜色/亮度。若模式带 `MODE_FLAG_HAS_BRIGHTNESS (1 << 4)`，回写模式时把设备自身亮度设为 `max(brightness_max, 当前 brightness)`，避免与 Lumen 的软件亮度双重衰减；其余模式字段原样回写。
- **最终颜色**：每台设备按 4.4 的 `device_led_color` 计算：全局关灯或方案 `off` → `[0, 0, 0]`；方案 `custom` → 设备颜色按设备亮度缩放；方案 `inherit` → 全局颜色按全局亮度缩放。缩放公式为 `(channel × brightness + 50) / 100`（截断到 255，亮度 1–100）；alpha 固定为 0。全局 `on=false` 时所有被接管设备均为全黑。
- **失败影响**：先校验后写入，因此模式缺失不会产生半套灯光；若写入多台设备途中 TCP 出错，已写的设备不会回滚，后续重试重写整帧。整帧写入是幂等的。

### 5.5 Mock 后端

- 固定三台设备：`演示主板 · Aura Addressable`（Demo ASUS，主板，24 LED）、`演示机箱风扇 ×3`（Demo Lian Li，机箱风扇，48 LED）、`演示内存条 · RGB`（Demo G.SKILL，内存，10 LED）。
- 复用同一套 `apply_device_settings`/`effective_device` 规则：默认 `include_kinds` 只命中主板与机箱风扇，因此默认接管 2/3 台、共 72 颗 LED；内存条默认不接管但显示在列表中，可单台 `enabled=true` 打开。
- 打开内存条并设 `mode=custom`、`color=#FF8800`、`brightness=42` 时，`discover()` 返回 3 台全部 `selected=true`，内存条 `scheme=custom`、`scheme_color=#FF8800`、`scheme_brightness=42`，`apply` 的 `leds_updated=24+48+10=82`。
- 没有接管设备时 `apply` 返回错误“没有设备被接管，请检查 include/include_kinds/exclude 或单设备接管设置。”；只把最近一帧保存在内存里用于演示/测试，不访问硬件或系统灯光接口。CLI 与界面都会明确标记演示模式。

## 6. OpenRGB 托管（OpenRgbSupervisor）

`OpenRgbSupervisor` 在 Core 内持有 `Option<Child>`、子进程启动时间、连续失败计数、`next_attempt` 与最近错误。仅在 `backend.kind == "openrgb"`、`manage_server == true` 且 `host` 为本机（`127.0.0.1`/`localhost`/`::1`，允许 IPv6 方括号）时工作；远程地址只在 `maintain(false)` 时返回明确错误，不尝试拉起。

维护时机与退避：

- 每次 `apply_target` 结束后调用 `maintain(backend_ok)`：成功后主要用于回收已退出的子进程并清零失败状态；失败时按情况拉起。
- 已有子进程仍在运行：直接返回，等待后续连接重试；子进程已退出：回收并计算运行时长 `ran_for`。若 `ran_for ≥ 30 秒`，视为新故障，先把失败计数清零；随后失败计数 +1、计算退避 `next_attempt = now + delay`。若此时 `backend_ok` 为 true（端口上已有健康 OpenRGB），则清零失败计数与 `next_attempt`。
- `backoff_delay(failures)`：`5s, 10s, 20s, 40s, 60s, 60s…`（`5 × 2^(n-1)` 封顶 60 秒）。`next_attempt` 未到时不再拉起；找不到可执行文件、启动 `spawn` 失败都会失败计数 +1 并写入带秒数与次数的日志；成功 `spawn` 会清零失败计数与 `next_attempt`。
- 子进程以 `stdin/stdout/stderr = null` 启动，Windows 下 `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`；启动前调用 `winutil::detach_stdio_inheritance()`，避免 OpenRGB 继承 Lumen 调用方的管道句柄。使用 `backend.server_args`，空数组回退到 `--server`；直接 `Command::new(exe).args(args)`，不经过 shell。错误信息用 `last_error` 去重，避免刷屏。
- **默认参数为 `["--server"]`（不再是 `["--server","--no-gui"]`）**：实测 OpenRGB 1.1 在 Windows 上额外传 `--no-gui` 会在约 9 秒后以退出码 -1 异常退出；只传 `--server` 即可以无界面 Server 模式稳定运行。当前真实部署环境中 OpenRGB 1.1 便携版位于 `%LOCALAPPDATA%\Programs\OpenRGB\OpenRGB.exe`，由 Lumen 自动托管 `OpenRGB.exe --server` 稳定运行；在默认类别策略下只接管识别到的 测试主板 主板。

可执行文件解析 `resolve_openrgb_executable`：

- 配置了非空 `executable`：仅当它是文件时使用；不存在也**不会**回退搜索。
- 未配置时依次查找：`PATH` 中的 `OpenRGB.exe`/`openrgb.exe`（类 Unix 为 `openrgb`/`OpenRGB`）；Lumen 可执行文件同目录、`OpenRGB/` 子目录、`openrgb/` 子目录；Windows 还查 `%ProgramFiles%\OpenRGB\OpenRGB.exe`、`%ProgramFiles(x86)%\OpenRGB\OpenRGB.exe`、`%LOCALAPPDATA%\Programs\OpenRGB\OpenRGB.exe`、`C:\OpenRGB\OpenRGB.exe`；类 Unix 查 `/usr/bin/openrgb`、`/usr/local/bin/openrgb`、`/opt/openrgb/openrgb`。

生命周期边界：

- `status.backend.managed` 只表示配置中 `manage_server` 为 true；`backend.managed_pid` 仅在本次进程自己拉起并持有子进程句柄时非空。手动启动或上次遗留的 OpenRGB 可连接使用，但 `managed_pid` 为 `null`。
- 只有 backend 的**连接/进程字段**（`kind`/`host`/`port`/`manage_server`/`executable`/`server_args`）变化时，`switch_backend` 才调用 `supervisor.terminate_child()`：仅结束并回收由当前 supervisor 自己拉起的子进程，重置启动时间、失败计数与 `next_attempt`；外部启动的 OpenRGB 不受影响。仅修改设备筛选或独立方案时，supervisor 完全不动，OpenRGB 进程持续运行。
- 守护进程/桌面界面正常退出、`lumen stop`、`lumen uninstall` **不会**终止由 Lumen 拉起的 OpenRGB；这是为了让灯光保持当前状态，避免 OpenRGB 退出后固件/厂商软件接管导致突然亮灯。需要彻底退出时请手动结束该 `OpenRGB.exe`。

## 7. 配置热重载

- 触发：调度循环每 300 ms 调一次 `Core::tick`，先执行 `maybe_reload_at` 再 reconcile；无文件监控依赖。
- 空文件（全 ASCII 空白字节）：记入坏哈希并记录“配置文件为空或仅含空白，已忽略并继续使用上一份有效配置”；不会把非原子保存的瞬时清空误当成配置。
- 去抖：读取整个文件并计算 FNV-1a 64 位哈希；与 `known_config_hash` 相同则清 pending 并跳过；与 `bad_config_hash` 相同则清 pending、记录一次错误后跳过（同一坏内容不重复刷日志）。否则第一次见到的新哈希只记入 `pending_config_hash`，**下一次轮询读到相同哈希**才采纳；因此有效修改通常约 0.6–1 秒后生效。
- 采纳时：非法 UTF-8 或 `Config::from_toml_str` 失败 → 记入 `bad_config_hash`，保留旧配置；成功 → 清空坏/待定哈希、更新已知哈希、替换内存配置。若 backend 有任何差异，先 `adopt_backend_change(&old_backend, "配置文件热重载")`：**连接/进程字段变化**才走 `switch_backend`（结束旧托管子进程、重建后端与 supervisor、清空设备快照并置 `backend_ok=false`）；**仅设备筛选/方案变化**只重建后端对象并清空 `applied_spec`/`backend_error`，保留 supervisor 与 OpenRGB 进程。记录“已热重载”；`server.port` 与 `bound_port` 不同则只记录提示“本地 API 端口已改为 …，需重启 Lumen（lumen stop 后重新运行，或 lumen restart）后生效”。随后 reconcile（backend 有差异时 force）。
- 文件暂时读不到时自动 tick 静默保留旧配置；手动 `/api/reload` 会记录读取失败/未变化/仍有错误等结果。
- 通过 CLI/界面/API 修改配置走 `commit_config`：校验 → 渲染规范 TOML → 原子写入 → 更新内存配置与已知哈希（避免被当成外部变更再次热重载）→ 视需要切换后端并同步。`Config::render` 会去掉手工注释。
- 配置保存的校验与加载一致；`server.port` 变更不迁移监听器，`status.port` 始终是实际绑定端口。

## 8. 本地 API 与安全

服务只监听 `127.0.0.1`，端口来自配置（默认 47821）。它**只供本机 CLI、桌面界面后台线程与第二个 `lumen` 实例使用**；根路径也只返回 JSON 说明，不托管网页或静态资源。除根路径外，业务响应均为 JSON；“状态”指完整 `GET /api/status` 结构。

| 方法 | 路径 | 请求 | 成功响应 | 错误 |
| --- | --- | --- | --- | --- |
| GET | `/` | 无 | `200 {"service":"lumen","ok":true,"interface":"native-desktop","message":"…"}`；`message` 说明 Lumen 使用原生桌面窗口与系统托盘，此端口仅供本机命令行 API 使用 | —（根路径不在 API 守卫范围内） |
| GET | `/api/health` | 无 | `200 {"ok":true,"service":"lumen","version":"0.1.0","pid":<u32>}` | `403` Host 非本机/端口不符 |
| GET | `/api/status` | 无 | `200`，完整状态 JSON（见下） | `403` Host 守卫 |
| POST | `/api/power` | `{"on": true 或 false}` | `200`，状态；进入/保持自动或手动接管并立即尝试应用 | `400` 缺少布尔 `on`；`403` 跨站写/坏 Host |
| POST | `/api/toggle` | 无（忽略请求体） | `200`，状态；按最近成功状态取反并立即尝试应用 | `403` |
| POST | `/api/auto` | 无（忽略请求体） | `200`，状态；清除手动接管并尝试按自动目标同步 | `403` |
| POST | `/api/brightness` | `{"value": 1..100}` 整数 | `200`，状态；写配置并在点亮时尝试应用 | `400` 缺少/非整数/超范围；`403` |
| POST | `/api/color` | `{"value": "#RRGGBB"}`（`#` 可省） | `200`，状态；规范化为大写十六进制并在点亮时尝试应用 | `400` 缺少字段或颜色非法；`403` |
| POST | `/api/refresh` | 无（请求体忽略） | `200`，状态；记录日志并强制发现设备/重新同步 | 应用失败不返回 HTTP 错误，体现在 `backend.ok=false` 与 `backend.error`；`403` |
| POST | `/api/reload` | 无（请求体忽略） | `200`，状态；立即检查配置并同步 | 加载失败体现在日志，旧配置继续使用；`403` |
| POST | `/api/gui/show` | 无（请求体忽略） | GUI 进程：`200 {"ok":true,"message":"已请求显示 Lumen 桌面窗口"}`，置位 `GuiSignals.show` | 无界面 `daemon`：`409 {"error":"当前运行的是无界面后台进程，没有可显示的桌面窗口；请先执行 `lumen stop`，再用 `lumen` 启动桌面界面。"}`；`403` |
| POST | `/api/schedules` | `{"name":str,"action":"on" 或 "off","at":"HH:MM","days":["mon",…],"enabled":bool?}` | `200`，状态；追加规则并写回配置 | `400` 字段/规则非法或重名（忽略大小写）；`403` |
| PATCH | `/api/schedules/{index}` | `{"enabled": true 或 false}` | `200`，状态；写回配置并同步 | `400` 缺少布尔 `enabled`；`404` 下标不存在；`403` |
| DELETE | `/api/schedules/{index}` | 无 | `200`，状态；删除并写回配置 | `404` 下标不存在；路径参数非整数由框架拒绝；`403` |
| POST | `/api/shutdown` | 无（请求体忽略） | `200 {"ok":true,"message":"Lumen 正在停止"}`；GUI 模式同时置位 `GuiSignals.quit` 并唤醒后台退出流程 | `403` |

### 8.1 请求守卫（Host / Origin / Sec-Fetch-Site）

`serve_on` 为整个 Router 加上 `request_guard` 中间件，但只拦截路径等于 `/api` 或以 `/api/` 开头的请求；`GET /` 只返回固定 JSON 说明。

- **Host**：`/api*` 请求必须带 `Host` 头，且小写去空白后严格等于 `127.0.0.1:<实际绑定端口>` 或 `localhost:<实际绑定端口>`；否则 `403 {"error":"仅允许通过本机回环地址访问 Lumen API"}`。这用于抵御 DNS rebinding 等借非回环主机名访问本机 API 的情况。
- **写请求的 Origin**（方法不是 GET/HEAD/OPTIONS）：若带 `Origin` 头，必须精确等于 `http://127.0.0.1:<port>` 或 `http://localhost:<port>`；否则 `403 {"error":"拒绝跨站写请求：请从 Lumen 桌面界面或 lumen 命令行操作"}`。
- **写请求的 Sec-Fetch-Site**：若带该头，只允许 `same-origin` 或 `none`；`cross-site`、`same-site` 等返回同样的 `403`。
- **缺省头**：CLI/脚本通常不带 `Origin` 与 `Sec-Fetch-Site`（`client.rs` 只发 `Host: 127.0.0.1:<port>` 等），守卫在头缺失时放行；带合法回环 Origin 的同源请求也允许。GET/HEAD/OPTIONS 只检查 Host，不检查 Origin/Sec-Fetch-Site。
- 守卫不替代身份认证：它只限制“Host 必须是回环地址、带 Origin/Sec-Fetch-Site 的跨站写请求必须来自允许的回环 Origin/同源上下文”。本机任意进程或未带这些安全头的本地 HTTP 客户端仍可调用 API。

### 8.2 错误与状态字段

- 业务层错误统一为 `{"error":"..."}`：`Core` 层错误经 `ApiError::from_core` 映射，消息含“不存在”为 `404`，其余为 `400`；参数缺失/超范围在 handler 内直接 `400`；`gui_show` 无 GUI 时 `409`；守卫拒绝为 `403`。
- Axum 的 JSON/路径提取器拒绝（Content-Type 不是 JSON、JSON 语法错误、字段类型不匹配、路径参数无法解析等）由框架返回 `400/415/422` 等，不保证是 `{"error":...}` 包装；`GET /` 不在守卫范围内，始终返回固定说明 JSON。
- 无请求体 POST（`/api/toggle`、`/api/auto`、`/api/refresh`、`/api/reload`、`/api/gui/show`、`/api/shutdown`）未声明 JSON 提取器，任意请求体（包括空）都可调用。

`GET /api/status` 主要字段：

| 字段 | 含义 |
| --- | --- |
| `version`, `pid`, `port`, `now`, `started_at`, `uptime_seconds`, `updated_at` | 版本、进程 PID、**实际绑定**的内部 API 端口、本地时间与启动/最近更新时间 |
| `on`, `desired_on`, `in_sync`, `brightness`, `color` | 最近成功应用的开灯状态、当前期望状态、后端是否正常且已同步、亮度与规范色值 |
| `mode`, `override`, `auto_on` | `auto`/`manual`；`override` 为 `null`/`"on"`/`"off"`；当前自动目标布尔值 |
| `current_event`, `next_event` | 最近/下一次定时点（`name`、`action`、`at`、`date`、`time`、`action_label`、`in_seconds`；`next_event` 另有 `in_human`） |
| `schedules[]` | `index`、`name`、`action`、`at`、`days`、`days_label`、`enabled`、`is_next` |
| `backend` | `kind`、`label`、`endpoint`、`ok`、`error`、`mock`、`device_count`、`selected_device_count`、`led_count`、`managed`、`managed_pid` |
| `devices[]` | 全部发现到的设备（含未接管）：`name`、`vendor`、`kind`、`leds`、`selected`（结合全局规则与单设备 `enabled` 后的最终接管状态）、`scheme`（`"inherit"`/`"custom"`/`"off"`）、`scheme_color`（仅 `custom` 时为 `#RRGGBB`，否则 `null`）、`scheme_brightness`（仅 `custom` 时为 1–100，否则 `null`）；未接管设备 `scheme` 固定为 `inherit` |
| `logs[]` | 最新 80 条 `{time, message}`（新的在前） |
| `paths` | 当前 `config`、`state`、`log` 路径 |

CLI `lumen status --json` 会在 HTTP 状态基础上追加 `autostart: {installed, mechanism, detail}`。`backend.managed_pid` 仅在本次进程自己拉起 OpenRGB 并持有子进程句柄时非 `null`。

逐台接管/独立方案没有新增 HTTP 路由：原生界面在后台线程直接调用 `Core::set_device_enabled_at` 与 `Core::set_device_scheme_at`；其它程序如需同样效果可编辑 `[[backend.device_settings]]` 等待热重载，或重新加载配置。`devices[]` 来自最近一次成功应用/发现的快照，因此 `selected`、`scheme*` 与界面/`lumen devices` 的最终结果一致。

### 8.3 安全设计

- **仅回环监听**：HTTP 服务绑定 `127.0.0.1:<server.port>`；CLI 客户端与健康探针也只连 `127.0.0.1`。不提供远程监听配置，不要通过端口转发、反向代理或隧道暴露该端口。
- **无网页界面**：不托管任何页面或静态资源，也没有网页图标路由；根路径只有 JSON 说明。界面是本机原生窗口，不依赖任何外部资源。
- **Host 校验**：`/api*` 仅接受回环主机名与实际端口完全匹配的 Host 头（含端口），拒绝其它 Host、缺 Host 或端口不符的请求，降低 DNS rebinding 风险。
- **跨站写防护**：写请求若带 `Origin`/`Sec-Fetch-Site`，只允许 Lumen 自己的回环源与 `same-origin`/`none`；其它网页发起的带这些安全头的跨站请求被拒绝。GET/HEAD/OPTIONS 不检查这两项。
- **本地信任模型与限制**：无 Token、Cookie、会话或 CSRF 令牌；CLI 与本机脚本依靠“缺省 Origin/Sec-Fetch-Site + 正确 Host”通过守卫，本机任意进程也可伪造这些头调用 API。它面向单用户桌面环境，不是多用户、网络服务或不可信本机进程环境下的安全边界。
- **命令执行**：OpenRGB 可执行文件由配置/安装/文件选择校验后的路径直接 `Command` 启动，参数以数组传递，不经 shell。自启通过 `schtasks.exe` 或直接 Win32 注册表 API `RegSetValueExW` 写入带引号的命令行；不执行 `.bat`/`.ps1` 或 `reg.exe`。
- **数据落盘**：配置/状态/日志位于当前用户配置目录；日志可能包含设备名、OpenRGB 路径与本地路径；未额外加密或设置专门 ACL，共享账户需保护用户目录。
- **硬件边界**：软件熄灯不是电气断电；Lumen 不直接访问 USB/SMBus/EC，所有真实灯光写入都经 OpenRGB，权限与设备识别由 OpenRGB 与操作系统决定。

## 9. 后台常驻与开机自启

### 9.1 Windows：计划任务优先，HKCU Run 回退

`service.rs` 生成统一命令行：`"<exe 绝对路径>" --config "<config 绝对路径>" gui --minimized`（`autostart_command_line`；路径来自 `fs::canonicalize`，失败时退回原路径并去掉 `\\?` 前缀）。

1. **最高权限计划任务**：调用 `schtasks.exe /Create /TN "Lumen Lighting Daemon" /TR <命令> /SC ONLOGON /RL HIGHEST /F`（`CREATE_NO_WINDOW`）。成功即完成；若检测到旧的 HKCU Run 值存在，则尝试 `run_remove` 删除并在结果中说明“已移除旧的当前用户启动项，避免重复启动”。
2. **已有任务但本次创建失败**：若 `task_query()` 查到同名任务（例如普通权限的旧任务），不写 Run 值；若存在重复 Run 值则删除；返回“保留现有任务…若需最高权限，请在管理员终端重新运行 lumen install”。
3. **普通权限回退**：直接调用 `advapi32` 的 `RegOpenKeyExW` / `RegSetValueExW` 写入 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，值名 `Lumen`、类型 `REG_SZ`、数据为上述命令行（UTF-16LE，含 NUL）；不调用 `reg.exe` 或 shell。成功返回“HKCU Run，普通权限”及“若 OpenRGB 无法识别 USB 灯光设备，请以管理员身份重新打开终端运行 `lumen install` 升级”的提示。
4. **全部失败**：返回包含 `schtasks` 失败详情（仅在输出是有效 UTF-8 时附带原文，避免中文 Windows OEM 输出乱码）、Run 写入错误与拟登记命令的错误，提示以管理员终端重试。

- **状态查询**：先 `task_query`；存在则 `installed=true`、`mechanism="Windows 计划任务（登录时触发）"`，按输出小写是否含 `highest`/`最高` 给 `detail`；否则 `run_value_exists`（读取注册表值存在性）→ `installed=true`、`mechanism="Windows 当前用户启动项（HKCU Run）"`、`detail="已安装，普通权限（登录时启动到系统托盘）"`；否则未安装。
- **卸载**：`uninstall` 若 Run 值存在则删除；若任务存在则 `schtasks /Delete /TN ... /F`；收集错误，任何错误汇总后提示以管理员重试；两者都不存在返回“本来就不存在”；成功信息列出移除的项。`cmd_uninstall` 先按实际端口停止 Lumen，再调用卸载自启，最后打印保留的配置目录。
- 自启启动的是 `gui --minimized`，不是无界面 `daemon`：登录后无窗口、驻留托盘，后台 API/调度随 GUI 进程启动。只在该用户登录后触发，不提供登录前服务。

### 9.2 Linux：systemd 用户服务

- unit 路径：`$XDG_CONFIG_HOME/systemd/user/lumen.service`，未设置则为 `~/.config/systemd/user/lumen.service`。
- unit 文本：`[Unit] Description=Lumen case lighting scheduler`、`After=graphical-session.target`；`[Service] Type=simple`、`ExecStart=<autostart_command_line>`（`gui --minimized`）、`Restart=on-failure`、`RestartSec=3`；`[Install] WantedBy=default.target`。
- 安装：写 unit → `systemctl --user daemon-reload` → `systemctl --user enable --now lumen.service`；失败提示确认 systemd 用户会话。卸载：`systemctl --user disable --now lumen.service` → 删除 unit → `daemon-reload`。
- 注意：Linux 下 `lumen install --no-start` 仍会调用 systemd 的 `enable --now`，服务仍会启动；`--no-start` 只跳过 Lumen 自身再次派生进程。

### 9.3 `lumen install` 与 `--no-start`

`cmd_install` 流程：互斥检查（`--demo` 与 `--openrgb-path`）→ 读取现有配置或默认配置 → 应用 `--openrgb-path`（校验文件存在、规范化绝对路径、设置 kind/manage_server/executable）或 `--demo`（kind=mock）→ 新配置需要 OpenRGB 且未托管时自动搜索可执行文件，找不到报错；已有配置且托管但 executable 为空时尝试补全 → 校验并在变化时原子保存 → 安装自启 → 除非 `--no-start` 否则 `ensure_background(..., minimized=true)`（已有实例复用；配置修改在约 1 秒内热重载）→ 打印后端类型与提示。没有打开浏览器的步骤，也没有 `--no-open` 参数。

## 10. 测试策略与验证边界

`cargo test` 运行各模块单元测试与 `tests/e2e.rs` 集成测试：

- **单元测试（当前 62 个）**：
  - 定时引擎：默认跨夜、睡眠补齐、仅工作日规则周末保持熄灭与周一恢复、无规则默认点亮、同分钟熄灭优先、事件键名称不变/动作变化、解析与规范化、重复星期拒绝等。
  - 配置：默认配置 TOML 往返、内置 `EXAMPLE_TOML` 校验、非法颜色/亮度/时间/重名/空星期拒绝、通配符、颜色缩放、日期序列化；默认只接管主板/机箱等六类（显卡、内存、键盘、手柄不接管）；`device_settings` 的 `enabled` 强制纳入/排除、自定义方案与通配符匹配；重复 key、空 key/类别、非法颜色或亮度（含 `mode=inherit/off`）被拒绝；`device_settings` 序列化往返。
  - 核心状态机（Mock + 临时目录）：自动/手动切换与真实到点恢复、手动值等于自动目标时不进入手动、toggle、恢复自动、新增规则不误清手动接管、增删启停不靠事件键结束手动接管、新增已过去的规则不会翻转手动熄灭且次日真实到点才结束、非法/重复规则无副作用、亮度/颜色持久化与熄灭时不重写、空文件忽略、连续两次相同哈希才热重载、坏配置保留旧值并修复恢复、状态往返与状态 JSON 结构；逐台接管内存条、设自定义 `#FF8800/55%`、切到保持熄灭、取消风扇接管，验证状态字段、配置落盘、全局颜色/亮度不变、日志走“设备接管范围/独立灯光方案已更新”而非“切换灯光后端”。
  - OpenRGB 后端：内置 `FakeServer`（真实 TCP 套接字的假 SDK 服务端）验证帧，覆盖控制器/模式解析、只读 discover 不写硬件、Direct 选择与逐灯缩放、设备亮度拉满、熄灭写全黑、无 Direct 时回退逐灯模式、无可控模式时报设备名且不写任何模式/LED、include/exclude 仅写选中设备、连接失败错误。
  - OpenRGB 托管：本机地址判断、默认关闭、远程主机不拉起并报错去重、缺失可执行文件只报告一次且不启动、健康时不拉起、指数退避序列等。
  - 本地 API：`host_allowed` 仅允许回环 Host 与实际端口、`allowed_origins` 仅回环源等。
  - 其他：Mock 后端（默认只接管主板与机箱风扇 72 LED、内存条显式纳入并自定义、`include` 在白名单时清空 `include_kinds`、显式 `enabled=false` 排除默认设备、无接管时报错）、自启命令行引号与 `gui --minimized`、自启状态返回、HTTP 客户端响应解析（Content-Length/chunked/错误/不可用/溢出保护）、`GuiSignals` 一次性 show 与粘性 quit、Windows 标准句柄分离安全性等。
- **集成测试（当前 7 个，`tests/e2e.rs`）**：只使用 Mock 后端、`target/test-tmp` 下独立临时目录与随机端口。前 6 个以**无界面 `lumen daemon`** 运行，覆盖健康检查与状态、on/off/auto/brightness/color 与持久化、CLI schedule CRUD 及离线/在线路径、配置热重载（有效/坏配置/空文件/修复恢复）、HTTP 端点及校验（含无界面模式下 `/api/gui/show` 返回 409）、`stop` 停止并释放端口等，每个 daemon 由 Drop guard 兜底关闭。第 7 个测试用库 API 直接驱动 `spawn_gui_backend + GuiSignals + Mock Core`（**不创建窗口/托盘**），验证 GUI 模式的 `/api/gui/show` 一次性信号、Host/Origin/Sec-Fetch-Site 防护（含 CLI 与同源请求不被误伤），以及 `/api/shutdown` 后后台线程无需 GUI 循环也能自行退出并释放端口。**不调用 `install`/`uninstall`，不创建原生窗口，不触碰真实硬件。**

### 验证边界（诚实说明）

- OpenRGB 线协议既有内置 **Fake OpenRGB server** 自动测试，也已在当前真实部署环境完成真实 OpenRGB 托管、主板与显卡写入验证（见下）；**其它 OpenRGB 版本、其它主板/机箱与更多真实 RGB 硬件的完整兼容性未验证**。
- **真实部署环境已验证的事实**：OpenRGB 1.1 便携版安装于 `%LOCALAPPDATA%\Programs\OpenRGB\OpenRGB.exe`，由 Lumen 自动托管 `OpenRGB.exe --server` 稳定运行（不带 `--no-gui`）；OpenRGB 识别到主板、显卡、键盘、手柄（具体型号不公开）；默认类别策略下只接管主板（4 台中 1/4）；已用 `lumen off` / `lumen auto` 验证真实写入路径；隔离无界面测试实例连接真实 OpenRGB，对真实主板应用独立自定义方案 `#FF8800 · 60%` 并成功同步（`scheme=custom, scheme_color=#FF8800, scheme_brightness=60, in_sync=true`），随后停止测试实例并由正式实例刷新恢复全局 `#4FC3F7 · 80%`。验证中还通过界面把显卡打开接管并重启保留配置：主板 + 显卡共 5 颗 LED，均 `scheme=inherit`、全局 `#4FC3F7 · 80%`、`in_sync=true`；键盘与手柄未接管。**尚未对键盘/手柄执行接管写入，也未在真实显卡上测试独立自定义方案，其它硬件/OpenRGB 版本未验证。**
- **Windows 计划任务 / Linux systemd 的验证边界**：自动化测试不调用 `install`/`uninstall`。本机正式安装时 `install` 已成功注册登录计划任务 `Lumen Lighting Daemon`（`State=Ready`、`RunLevel=Highest`、动作 `lumen.exe --config ... gui --minimized`）并移除了旧 HKCU Run 值；但**本次没有注销/重启实测登录自动触发**。HKCU Run 普通权限回退路径此前已在 `%LOCALAPPDATA%` 副本上人工烟测通过（写入与移除）；Linux systemd 用户服务未验证。
- **原生 GUI / 托盘已在实机验证的事实**：窗口真实启动，`docs/screenshot-native.png` 已更新为新版真实 OpenRGB 后端截图（深色主题、OpenRGB SDK 已连接、真实设备、默认仅接管主板 1/2 台）；窗口、中文字体与四个视图的基础布局正常。**收托盘新实现**：对窗口执行 `CloseMainWindow`（`WM_CLOSE`）后，进程仍存活且 `Responding=true`，窗口被最小化并带 `WS_EX_TOOLWINDOW` 工具窗口样式，任务栏不显示 Lumen 图标，CPU 空闲、WS 约 2 MB；运行 `lumen open` 后恢复 `WS_EX_APPWINDOW`、执行 `SW_RESTORE` 并置前，任务栏图标与标题恢复、`Responding=true`。**`--minimized` 启动**实测处于最小化/工具窗口状态（iconic、扩展样式 `0x190`）、CPU 约 0.02 秒 / 4 秒、本机 API 正常，`lumen open` 可恢复。`/api/gui/show`、连续收托盘→显示多次、托盘最小化状态下 `/api/shutdown` 干净退出并释放端口均已验证；GUI 运行期间用 CLI 改颜色/亮度、开关、恢复自动、新增定时均写入同一个 Core 并出现在日志。**新「设备」页验证边界**：设备卡片、接管 Toggle、三种方案分段按钮、自定义颜色/亮度编辑器与「应用方案/取消」布局已在隔离 Mock 测试实例中渲染检查（`docs/screenshot-devices.png` 为其中的设备卡片示意，状态为测试数据）；真实 OpenRGB 的逐台接管/独立方案底层链路由 62 个单元测试、上述真实 主板自定义方案测试，以及本次用户通过界面真实点击打开 独立显卡 接管、重启后保留配置并与主板一起按全局颜色点亮（5 LED、`in_sync=true`）验证。**我方自动化 CUA 授权超时，未完成真实鼠标逐项点击**新设备页的 Toggle、色块、输入框、滑块与「应用方案」按钮；托盘菜单/图标点击与 rfd 文件选择框同样未逐项通过真实鼠标验证（收托盘流程通过 `CloseMainWindow`/`WM_CLOSE` 实测）。GUI 没有自动化像素/截图回归测试，集成测试不创建窗口。
- 开发环境注意：在受限策略下，源码目录等受限位置构建的未签名原生程序写入 `%APPDATA%` 或注册表可能被拒绝；把 exe 复制到 `%LOCALAPPDATA%\Programs\Lumen` 运行是已验证可用的方式，也是内置测试把临时目录放在 `target/test-tmp` 的原因之一。

## 11. 已知限制

- 每台被接管设备只支持**单一静态颜色**（可跟随全局、独立自定义颜色/亮度，或在全局开灯时保持熄灭）+ 软件亮度 + 定时/手动全局 on/off；**不支持**硬件灯效、音乐律动、多区渐变、逐 LED 图案或同一设备内多色。应用时会把被接管设备切到 Direct（或逐灯）模式，可能覆盖厂商软件当前灯效。
- “关闭”是写全黑，不是切断主板 5V ARGB 供电或电源；待机供电、设备固件行为与厂商软件抢占不在 Lumen 控制范围。
- 使用系统本地时间，没有时区/夏令时专用处理；系统时间错误会直接影响定时。
- 未接入系统睡眠/唤醒通知；调度以 300 ms 轮询，睡眠期间不执行，唤醒/启动后按最近一次已发生触发一次补齐。
- 仅内置 OpenRGB 与 Mock 两种后端；不直接驱动 USB/SMBus/EC 或厂商私有 SDK。OpenRGB 必须支持设备且设备需有 Direct 或带逐灯标志的模式；否则只能在 `exclude` 中排除。
- `manage_server` 仅支持本机 OpenRGB；远程 SDK Server 需自行保持运行；Lumen 不安装 OpenRGB 或其驱动。
- 退出/卸载 Lumen 不结束托管的 OpenRGB 进程，需要时手动退出；切换后端或热重载改后端时会结束当前 supervisor 自己拉起的旧 OpenRGB，但不会结束外部启动的进程。
- 原生窗口/托盘是 Windows 主要路径；Linux/macOS 下托盘与窗口显示/隐藏部分依赖 egui 视口指令（非 Windows 的 Win32 显示/关闭辅助为空操作），未做与 Windows 等价的完整验证；字体缺失时中文可能显示为方块。
- 当前 UI 不支持原地编辑已有定时规则（只能新增、启停、删除），也不提供系统托盘以外的最小化/自启设置页面；主题手动切换只在本次运行内生效。
- 当前真实部署环境已验证 OpenRGB 1.1 托管、设备识别、默认仅接管主板、主板真实写入（含隔离实例的独立自定义方案写入与恢复）、通过界面接管独立显卡并在重启后保留配置（与主板一起按全局颜色点亮，5 LED、`in_sync=true`），以及收托盘后的 CPU/工作集优化。**尚未逐项验证**：键盘/手柄/更多设备兼容性、真实显卡的独立自定义方案、新型号/厂商硬件、新设备页全部控件的真实鼠标操作、注销重登后计划任务自动触发、Linux systemd 安装。请先在演示模式确认定时与设备方案，再在目标机器上逐步验证。当前版本 `0.1.0`，许可 MIT（见仓库 `LICENSE`）。
