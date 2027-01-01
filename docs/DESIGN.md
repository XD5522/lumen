# Lumen 设计说明（原生桌面窗口 + 系统托盘版）

> 对应版本：`0.2.6`（以 `Cargo.toml` 与 `src/` 实际实现为准）。Lumen 的主界面是原生桌面窗口与系统托盘，不是网页应用；本文描述当前实现，不把规划中的能力写成已有功能。

## 1. 总览与进程模型

Lumen 是一个单可执行文件（`lumen.exe`，Linux 下为 `lumen`）的机箱灯光管家。同一个二进制按调用方式充当这些角色：

- **桌面界面进程（默认）**：不带子命令、`lumen gui`、`lumen open`（未运行时）、`lumen install` / `lumen start` 启动的都是 `lumen.exe ... gui [--minimized]`。主线程用 eframe/egui 绘制原生窗口，`tray-icon` 管理托盘，`rfd` 弹出系统文件选择框；Windows 上点右上角关闭按钮 × 会把窗口收进系统托盘通知区（工具窗口 + 先最小化再隐藏，任务栏与 Alt+Tab 都不显示，并消除桌面左下角小标题栏残影）；标题栏的“—”按钮才是普通最小化到任务栏；登录自启的 `gui --minimized` 仍只驻留托盘（最小化为工具窗口、不占任务栏）；非 Windows 的关闭/`--minimized` 回退为视口隐藏。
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
- **退出**：桌面窗口的关闭按钮（右上角 ×）默认被拦截并**收进系统托盘通知区**（egui `CancelClose` + `hide_request` → 托盘工作线程 `enter_tray` 切 `WS_EX_TOOLWINDOW` → `SW_MINIMIZE` → `SW_HIDE`；任务栏与 Alt+Tab 都不显示、桌面无残影，进程继续运行；非 Windows 回退视口隐藏）；标题栏的“—”按钮才是普通最小化到任务栏（保留任务栏按钮/Alt+Tab）；仅托盘「退出」、`/api/shutdown`（`lumen stop` / `uninstall` / 关闭时收尾）或 `GuiSignals::quit_requested()` 才真正退出。后台 API 线程的 `wait_for_shutdown` 在有 GUI 时同时等待 `shutdown.notified()` 或每 120 ms 检查 `gui.quit_requested()`。
- **进程派生**（`spawn_background`）：以当前 exe 加 `--config <config> gui [--minimized]` 启动新进程，标准流接空设备，Windows 下使用 `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`；派生前后处理标准句柄继承（`winutil::detach_stdio_inheritance`），避免调用方管道被子进程继承而等不到 EOF。等待健康检查最多 12 秒，并要求返回的 PID 等于本次子进程 PID，防止并发启动时误认其它实例。
- **单实例**：`cmd_gui`（无子命令 / `gui`）先用 `resolve_running_port`（配置端口 + `state.json.http_port`）判断是否存在存活实例；存在则 POST 该实例实际端口的 `/api/gui/show` 后退出（包括仍监听旧端口的实例），不会再起第二个 Core。`ensure_background`（`open` / `start` / `install`）先检查配置端口上的实例：存在且 `minimized=false` 时 POST 显示窗口；若只发现 `state.json` 记录的旧端口实例，则先 `/api/shutdown` 停掉它，再按新配置端口启动新实例。两条路径都不会留下两个同时控制灯光的实例。

### 1.2 模块分工

| 模块 | 职责 |
| --- | --- |
| `src/main.rs` | CLI 定义、无子命令默认 GUI、配置初始化、install/uninstall、进程管理、状态打印、离线定时编辑；`mod gui;` |
| `src/gui.rs` | 原生窗口与自绘控件、五个页面（定时规则编辑与多选目标、设备页逐台接管与独立方案、设置页开机自启与运行环境）、关闭收进托盘通知区（X）与普通最小化（—）的区分、首帧 HWND 缓存（`raw-window-handle` 0.6）、系统托盘与托盘事件线程、后台耗时任务、主题/字体 |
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
| `src/service.rs` | Windows 计划任务（含 `patch_task_xml`/`apply_task_limits`：取消 72 小时上限、失败自动重启、电池策略）/ HKCU Run 启动项 / systemd 用户服务 |
| `src/winutil.rs` | Windows 标准句柄继承处理、独占终端黑窗口隐藏 |

## 2. 原生桌面窗口、系统托盘与线程模型

### 2.1 窗口、主题与字体

- 窗口标题 `Lumen · 机箱灯光管家`，初始内尺寸 1080×720，最小内尺寸 900×600，居中、垂直同步；窗口/托盘图标由程序按像素生成（蓝色渐变圆角方块 + 白色电源符号），不依赖外部图片。
- **渲染后端**：Windows 构建使用 eframe 的 `wgpu`（DX12）与默认字体特性（`Cargo.toml` 注释记录本机实测 `glow`/OpenGL 只能得到空白窗口）；非 Windows 使用 eframe 默认特性。
- **不用浏览器、不用 WebView，也不加载任何网页资源**；全部控件由 egui 的 painter 自绘或用 egui 控件组合，托盘菜单由 `tray-icon` 提供，文件选择由 `rfd` 调用系统对话框。
- **配色**走 WinUI 3 / Fluent 风格：浅色背景 `#F3F3F3`、卡片 `#FFFFFF`、强调色 `#005FB8`；深色背景 `#202020`、卡片 `#2B2B2B`、强调色 `#60CDFF`。启动时主题跟随系统（`ctx.system_theme()`）；右上角主题按钮在浅色/深色间切换，用户手动切换后本次运行不再跟随系统（不持久化主题选择）。
- **字体**从系统加载：Windows 优先 Segoe UI、微软雅黑/黑体/宋体（常规与粗体），找不到时回退到 egui 默认字体；Linux/macOS 尝试 Noto CJK、文泉驿、Droid、苹方、华文黑体等路径。找不到任何中文字体时仍可运行，但中文可能显示为方块。不下载网络字体。
- 自绘控件包括卡片、圆角按钮、图标按钮、ToggleSwitch（带平移动画）、亮度滑条、颜色色块、星期选择块、分段按钮、徽章、InfoBar、标签—值行、矢量图标等。

### 2.2 布局与五个页面

- 左侧为自绘 `NavigationView` 风格侧栏（非紧凑 208 px；屏幕宽度小于 880 px 时收窄为 64 px 图标栏）：顶部 Logo 与「Lumen / 机箱灯光管家」，五个导航项「概览 / 定时 / 设备 / 日志 / 设置」（设置使用齿轮图标，顺序与 `PAGES` 常量一致），底部显示“守护运行中/未运行”“已同步/同步中/后端未连接”徽章与版本、本地 API 端口。
- 顶部页头：当前页面标题与副标题、右上角后端状态胶囊（演示模式 / `<后端> 已连接` / 后端未连接；点击跳到设备页）与主题切换按钮。
- 页头下方按需显示全局 InfoBar：错误（可关闭）、后台操作进行中提示、成功通知（约 6 秒后自动消失）。

**概览（默认页）**：

- 左侧「实际灯光状态」卡：自绘灯光光晕预览（点亮时按亮度/颜色变化，熄灭时显示灰色电源图案）、状态标题「灯光已点亮/已熄灭」、亮度与颜色、模式徽章（自动模式/手动接管）与同步徽章（已同步/同步中…/后端未连接）。下方是 ToggleSwitch「点亮灯光」（操作 `set_power_at`，反映 `desired_on`），手动接管时出现「恢复自动」按钮（`clear_override_at`），右侧提示自动或手动状态。
- 左侧「亮度」卡：1–100 滑条，松开/点击结束时才提交 `set_brightness_at`；这是**全局亮度**，只影响方案为「跟随全局」的接管设备，不覆盖自定义设备。灯光熄灭时显示 InfoBar 提示修改将在下次点亮生效。
- 左侧「颜色」卡：9 个预设色块（蓝 `#005FB8`、青 `#00B7C3`、绿 `#00CC6A`、琥珀 `#FFB900`、橙 `#FF7A00`、红 `#E81123`、玫红 `#E3008C`、紫 `#8764B8`、暖白 `#FFE9C7`，提示文字带名称与色值），点击即 `set_color_at`；下方「自定义」输入框接受 `#RRGGBB`（`#` 可省）并可用「应用」或回车提交，格式错误在卡内显示错误 InfoBar。这里设置的是**全局颜色**，只影响「跟随全局」的接管设备。标题右侧有「调色盘/收起调色盘」按钮（图标 `Palette`）：展开时初始化 `color_wheel: WheelState`（合法输入框优先，否则当前全局色、再否则 `#4FC3F7`），显示自绘 HSV 色轮 + 明度 V 滑条 + 当前取色预览/HEX/HSV 读数；拖动只更新 `color_wheel`、`color_input` 与预览，不写 Core，需点「应用」或回车提交；收起时 `color_wheel_open=false`，`color_wheel_panel` 不执行、不产生绘制网格。
- 右侧「下次定时」卡：下一次触发的时间、点亮/熄灭徽章与规则名、中文日期、倒计时与「适用设备：<targets_label>」；无启用规则时显示「默认点亮」与「去添加规则」。
- 右侧「规则预览」卡：列出前 4 条规则（时间、动作色点、名称、下一条/已停用标签；悬停显示规则名、星期、动作与适用范围），点击行或「查看全部」进入定时页；超过 4 条有提示。
- 右侧「运行环境」卡：后端标签与演示/真实、端点、接管设备数/总设备数/受控 LED 数、运行时长、本地 API `127.0.0.1:<port>`。

**定时页（新增/编辑规则、适用设备多选）**：

- 左侧「定时规则」卡：规则列表（时间、名称、点亮/熄灭徽章、重复星期、下一条/编辑中标签；下一条与编辑中的规则高亮）。每条规则下方有「适用」+ `targets_label` 摘要（过长截断，悬停显示完整范围），右侧有 ToggleSwitch（启用/停用，`set_schedule_enabled_at`）、铅笔编辑按钮（悬停“编辑规则”，调用 `start_edit_schedule`）与垃圾桶（删除，`remove_schedule_at`）。仍不提供规则排序。
- 右侧表单在新增与编辑之间切换：新增标题「添加规则」、启用开关文案「添加后立即启用」、主按钮「添加规则」；编辑时回填该规则的 `name/action/at/days/enabled/targets`，标题「编辑规则」，显示“正在编辑「…」”与提示“修改后点击「保存修改」立即生效；编辑规则不会重置当前的手动接管状态。”，主按钮变为「保存修改」（带确认图标），并出现「取消编辑」。
- 表单字段：名称（最多 40 字符，占位“例如：晚安熄灯”）、动作分段（点亮/熄灭）、24 小时制时间文本框（`HH:MM` 校验）、七个星期选择块（一 至 日）与快捷「每天 / 工作日 / 周末」，以及「适用设备」选择区。
- **适用设备选择区**：顶部说明“‘全部设备’作用于所有受接管灯光（含之后新接管的设备）；也可以只指定一台或几台。”可滚动选项列表首项为“全部设备 · 所有受接管灯光”；随后按设备名称忽略大小写去重，列出快照中设备“名称 · 类别”，未接管设备标注“（未接管）”。点击行为由 `toggle_schedule_target` 实现：当前 targets 为空（全部）时点击某台设备 → 只选中该设备；已有选择时点击 → 加选/取消该设备；取消最后一个后自动清空 targets 回到“全部设备”。把“全部设备”勾回会清空 targets。已保存但当前快照中不存在的 target（离线设备、手工/CLI 写入的通配符或旧设备名）会以警示行“指定：…（当前未发现，点击移除）”保留在列表中，点击才移除；提交前不对其做设备名解析，原样写回。下方摘要显示“当前选择：全部设备”或“当前选择：N 台（<targets_label>）”。
- 提交 `submit_schedule`：名称去空白非空、`valid_hhmm` 时间校验、至少一个重复星期；`targets` 去空白、忽略大小写去重，超过 64 项显示错误；构造 `ScheduleDraft`。新增调用 `add_schedule_at`，编辑调用 `update_schedule_at(index, draft, now)`（重名校验排除自身）；成功则重置表单/退出编辑态并提示“已添加/已保存定时… · 适用：…”，失败保留输入并在表单错误 InfoBar 显示。编辑中的规则若列表索引因删除等变化，`reconcile_schedule_edit` 按规则名重新定位下标；规则已不存在时退出编辑态并提示。

**设备页（逐台接管与独立灯光方案）**：

- 页首 InfoBar 说明默认策略：“默认仅接管主板、机箱、机箱风扇、灯带、电源、散热器类灯光；显卡、内存、键盘、手柄等其他设备可在下方逐台打开「接管」，并为每台已接管设备选择「跟随全局 / 自定义 / 保持熄灭」方案。”
- 演示模式且当前 `backend.mock` 时，显示警告 InfoBar「当前为演示模式」，提供「选择 OpenRGB.exe…」按钮（`rfd` 文件对话框，标题“选择 OpenRGB.exe”，过滤 `.exe`）以及（若 `resolve_openrgb_executable("")` 找到）的「使用已检测到的 OpenRGB」快捷按钮，并显示检测到的路径或未找到提示。
- 真实后端连接失败时显示错误 InfoBar；尚未连接且无错误时显示「正在连接后端」提示。
- 「后端连接」卡：状态徽章（演示模式/已连接/未连接）、「刷新设备」按钮（后台调用 `refresh_now`）与（真实后端时）「切换到演示模式」按钮；字段包括后端类型、服务端点、进程托管（无需托管/由 Lumen 托管 OpenRGB PID N/等待启动/未托管连接外部 Server）、接管设备数 / 总设备数与受控 LED 数（由 `devices[]` 计算）、配置文件路径。切换到演示模式会先在此卡上方显示确认 InfoBar「切换到演示模式？」（确认切换/取消）。
- 统计与设备区：标题「灯光设备」、说明“已接管的设备按各自方案输出；未纳入接管的设备不会收到 Lumen 的灯光指令。”与统计胶囊“已接管 X/Y 台 · N 颗 LED”；设备以纵向可滚动的卡片列表展示，每台一张卡片：
  - **未纳入设备**：图标、名称、`厂商 · 类别 · N 颗 LED`、右侧「接管」ToggleSwitch 与「未纳入」徽章，下方提示“未纳入接管：Lumen 不会向这台设备写入灯光。打开右侧「接管」即可将它纳入，并能为它单独设置方案。”关闭接管只会停止写入，不会替设备写黑。
  - **已接管设备**：显示「已接管」徽章；分隔线下是「灯光方案」分段按钮「跟随全局 / 自定义 / 保持熄灭」与“当前生效：…”摘要（跟随全局显示全局色值与亮度；自定义显示该设备色值与亮度；保持熄灭显示说明）。
    - 点击「跟随全局」或「保持熄灭」会立即启动后台任务调用 `set_device_scheme_at(name, mode, None, None, now)`；成功后清除该设备草稿并按 Core 重建。
    - 点击「自定义」只切换本地草稿的 `selected_mode`，不会立即写 Core；下方展开自定义编辑器：9 个颜色预设色块、`#RRGGBB` 输入框与颜色预览方块、**「调色盘 / 收起调色盘」按钮**（`draft.wheel_open`；展开时 `color_wheel_panel` 用 `draft.wheel` 自绘 HSV 色轮 + 明度 V 滑条 + 预览/HEX/HSV 读数，拖动只更新草稿并置 `dirty=true`）、「应用方案」主按钮（当前生效方案不是自定义时还有「取消」）、1–100 亮度滑块（标明“只作用于这台设备”）与错误 InfoBar。未应用前显示警告“自定义方案尚未应用：选好颜色和亮度后点击「应用方案」，这台设备才会切换到自定义方案。”点击「应用方案」会校验 `#RRGGBB` 并启动后台任务调用 `set_device_scheme_at(name, Custom, Some(hex), Some(brightness), now)`；成功后提示“已应用自定义方案：#XXXXXX · N%”。
  - **草稿同步**：`DeviceDraft` 按设备名保存 `selected_mode`、颜色文本、亮度、`dirty`、最近同步 seed、错误以及调色盘展开状态 `wheel_open` 与本地 `WheelState`（HSV + 上次十六进制）；`sync_device_drafts` 只为当前已接管设备保留草稿，未编辑（`!dirty`）的草稿随 Core 最新状态更新，正在编辑或待应用的草稿不会被 220 ms 轮询覆盖；设备取消接管后其草稿被移除。拖动色轮或明度会更新 `color_input`、HSV 与预览并把 `dirty=true`，但不写 Core；应用成功时 `poll_task` 移除 `pending_device` 对应草稿并按 Core 重建（重新进入自定义编辑器时保留展开状态），失败时保留草稿、展开状态与错误信息以便修正重试。
  - **后台执行**：接管开关（`set_device_enabled_at`）、方案切换（`set_device_scheme_at`）、「应用方案」均通过 `spawn_task` 在后台线程执行；期间 `busy` 置位，全部设备卡片控件暂时禁用并显示进度 InfoBar。重复接管/方案操作在 Core 中只触发后端对象原地重建（见 2.5 与 4.4），OpenRGB 进程保持运行。
- 空设备列表时显示“暂未发现设备”及根据演示/真实后端给出的检查提示。

**日志页**：

- 「最近日志」卡：显示状态快照中最多 80 条日志，`时间 + 消息`，最新在上，可滚动；空时显示说明。

**设置页（v0.2.1 新增，v0.2.6 增加「托盘与后台」与「开始菜单」）**：

- 导航第 5 项「设置」（齿轮图标 `Icon::Settings`），副标题“开机自启、托盘与后台、运行环境与版本信息”。四张卡片（自上而下）：「开机自启」、「托盘与后台」、「开始菜单」、「运行环境」。
- **状态缓存与读取时机**：`autostart_status: Option<AutostartSnap{installed, mechanism, detail}>`、`autostart_loaded`、`pending_autostart`。`refresh_autostart()` 调用 `lumen::service::autostart_status()` 并缓存（Windows 下查询计划任务/注册表，耗时几十 ms）。点击导航切到设置页时读取一次；`ui_settings` 首次进入且 `!autostart_loaded && !pending_autostart` 时再读一次；点击右上「重新读取状态」时读取；自启操作任务结束后由 `poll_task` 读取。**不在每帧绘制或约 220 ms 的状态轮询中查询**。
- **「开机自启」卡片**：标题左侧齿轮圆形图标；标题旁徽标：`Some(installed=true)` 显示“已启用”（success）、`Some(_)` 显示“未启用”、`None` 显示“读取中…”；右上 `link_button` “重新读取状态”（`busy` 时禁用）。说明文字为“登录 Windows 后自动启动 Lumen 到系统托盘（不弹出窗口），让定时开关灯与后端守护持续生效。优先使用最高权限的登录计划任务，失败时回退到当前用户的启动项；更高权限可保证 OpenRGB 稳定访问主板、内存等灯光设备。”。分隔线后显示「当前机制」「详细信息」两行 `kv_row`（空值显示 `—`）。
- 已启用时：标准按钮「关闭开机自启」，右侧提示“关闭后，下次登录 Windows 时 Lumen 不会自动启动到托盘；当前正在运行的 Lumen 不受影响。”；未启用时：主按钮「启用开机自启」（`Icon::Check`），右侧提示“启用后会注册登录启动任务；若系统拒绝最高权限计划任务，会自动回退为当前用户启动项。”。`busy && pending_autostart` 时卡片内显示 Info Bar「正在更新开机自启设置，请稍候…」；`None` 时显示“正在读取开机自启状态…”。
- **后台操作**：`start_autostart_switch(enable)` 在 `busy` 时提示稍候；通过 `std::env::current_exe()` 取当前 exe、从只读快照取配置文件路径；置 `pending_autostart=true`，用 `spawn_task` 在 `lumen-gui-task` 后台线程调用 `lumen::service::install_autostart(&exe, &config)`（启用）或 `uninstall_autostart()`（关闭），**不持 Core 锁**。任务成功时 `poll_task` 把 service 返回的说明放入顶部成功通知；失败时放入 `global_error`（顶部 Error InfoBar）；无论成败只要 `pending_autostart` 为真就调用 `refresh_autostart()` 重新读取真实状态。
- **「运行环境」卡片**：版本（`Lumen v{version}`，取快照 `version`，空时用 `APP_VERSION`）、配置文件（快照 `paths.config` 或 `—`）、灯光后端（`<后端 label> · 演示模式（不控制真实硬件） / 已连接 / 未连接`）、运行状态（`pid != 0` 时 `运行中（PID N）· 自动模式 / 手动接管`，否则“守护未运行”）、本地 API（`127.0.0.1:<port>`）。
- **「托盘与后台」卡片（v0.2.6）**：标题旁状态徽标：`!tray_supported` →「托盘不可用」、`snap.hide_tray_icon` →「托盘图标已隐藏」（warning）、否则「托盘图标显示中」（success）；右侧 ToggleSwitch「隐藏系统托盘图标」（绑定 `snap.hide_tray_icon`，`busy` 时禁用）。两段说明：①开启后托盘图标从任务栏右下角通知区域（Windows 11 `^` 隐藏图标面板）移除，但程序继续后台运行，定时开关灯与灯光守护不受影响；②隐藏后点 × 仍把窗口收进后台不退出；用 `lumen open` 或再次打开 Lumen 唤出窗口；彻底退出用 `lumen stop`，或关闭开关恢复图标后从托盘菜单退出；开关保存到配置文件、重启保持。底部「当前状态」行按情况显示“托盘图标已隐藏 · 程序继续在后台运行，定时与灯光守护正常”/“托盘图标显示中 · 左键单击唤出窗口，右键打开菜单”/“托盘功能不可用（关闭窗口将直接退出 Lumen）”；`!tray_supported && hide_tray_icon` 时额外提示开关不会改变行为。点击开关通过 `core_try` 同步调用 `Core::set_hide_tray_icon_at(target, Local::now())`：成功顶部通知显示“已隐藏系统托盘图标，Lumen 继续在后台运行；需要时运行 lumen open 或再次打开 Lumen 可显示窗口。”或“已恢复显示系统托盘图标。”，失败放入 `global_error`（“切换托盘图标显示失败：…”）。
- **「开始菜单」卡片（v0.2.6，位于「托盘与后台」与「运行环境」之间）**：标题旁徽标 `snap.start_menu_shortcut=true` →「快捷方式已启用」（success），否则「未启用」（secondary）；右侧 ToggleSwitch「在开始菜单显示 Lumen」（绑定 `snap.start_menu_shortcut`，`busy` 时禁用）。说明为：开启后在 Windows 开始菜单程序目录创建带 Lumen 应用图标的快捷方式，可在开始菜单直接搜索「Lumen」打开桌面窗口；关闭会移除该快捷方式；只影响开始菜单入口，不影响托盘图标、后台运行、定时开关灯与灯光守护；设置保存到配置文件，热重载或重启后保持同步。底部「当前状态」行显示“已创建开始菜单快捷方式 · 可在开始菜单搜索 Lumen 打开窗口”或“未创建开始菜单快捷方式”。点击开关取 `std::env::current_exe()`，用 `spawn_task` 在后台线程调用 `Core::set_start_menu_shortcut_at(target, &exe, Local::now())`（创建/移除调用 PowerShell，约半秒到一秒，不卡 UI）；`busy` 期间显示“正在创建开始菜单快捷方式…”/“正在移除开始菜单快捷方式…”并禁用控件；成功顶部通知“已创建开始菜单快捷方式，可在开始菜单搜索 Lumen。”/“已从开始菜单移除 Lumen 快捷方式。”，失败放入 `global_error`（顶部 Error InfoBar；无法取当前 exe 时提示“无法获取当前 Lumen 程序路径，暂不能创建开始菜单快捷方式：…”）；任务完成后 `poll_task` 统一提示并 `refresh_snapshot()`，开关随快照更新。

- 自启操作不调用 Core、只写系统自启注册项；托盘开关调用 Core 但不触发灯光重写；开始菜单开关通过 Core 调用 `service.rs` 创建/移除快捷方式（成功后保存配置，失败不写配置），同样不触发灯光重写。权限状态由 `service.rs` 读取计划任务 XML 判断，详情见第 9 节。

### 2.3 数据流与耗时操作

- `read_snapshot` 在短时间持有 Core 锁并调用 `status_json`，再反序列化为只读 `Snapshot`；界面绘制期间不持锁。窗口可见时约每 220 ms 刷新一次（`request_repaint_after` 250 ms；后台任务进行中为 80 ms），托盘动作通过脏标志立即请求刷新。
- 快速 Core 操作（开关、恢复自动、亮度、颜色、规则增删/启停）用 `core_try` 同步执行，成功后立即刷新快照；失败把错误文本放到页面 InfoBar 或 `global_error`。
- 可能耗时数秒的操作（刷新设备、切换 OpenRGB/演示后端、逐台接管/取消接管、切换「跟随全局/保持熄灭」、应用自定义方案）用 `spawn_task` 放到名为 `lumen-gui-task` 的后台线程：线程内获取 Core 锁、`catch_unwind` 包裹执行，通过 mpsc 把结果传回界面线程并 `request_repaint`；期间 `busy` 置位，控件禁用、显示进度 InfoBar，界面不阻塞在 Core 锁上。设备类任务还会记录 `pending_device`，成功后清除对应草稿、失败时保留草稿。
- 后端切换成功后界面提示可能需稍等几秒再点「刷新设备」；每次后台任务完成后会重新探测本机 OpenRGB 路径并刷新快照。仅修改设备接管范围或独立方案时，`commit_config` 走轻量后端重建路径，不调用 `supervisor.terminate_child()`，因此托管的 OpenRGB 进程不会重启或中断（详见 4.4）。
- **HSV 调色盘的性能与写入边界**：调色盘只在展开时由 `color_wheel_panel` 绘制；色轮把 8 环×64 段的所有三角形合并成一个 `egui::Mesh`（单次网格绘制），明度 V 使用普通滑条；收起后不进入面板函数、不产生调色盘网格。拖动/点击色轮或 V 滑条只更新本地 `WheelState`（概览）或 `DeviceDraft.wheel` + `color_input` + 预览（设备页，置 `dirty` 防止轮询覆盖），不拿 Core 锁、不写配置；显式点「应用」/回车才 `core_try(set_color_at)`，设备页点「应用方案」才走后台 `apply_device_custom`。纯黑输入（V=0）作为色轮种子时把 V 提到 1 以免色轮不可选，其它暗色保持原 V。

### 2.4 系统托盘、关闭收托盘与 GuiSignals

- 托盘创建：`tray-icon` 图标（32×32 程序生成 RGBA）、提示文字 `Lumen · 机箱灯光管家`、菜单项依次为「显示 Lumen」、分隔线、「开灯」「关灯」「恢复自动」、分隔线、「退出」。左键单击/双击图标显示窗口，右键弹出菜单（`with_menu_on_left_click(false)`）。
- **托盘图标显隐与配置（v0.2.6）**：`Config` 新增 `ui: UiConfig { hide_tray_icon: bool }`（v0.2.6 起并列 `start_menu_shortcut: bool`；`[ui] hide_tray_icon`/`[ui] start_menu_shortcut` 均默认 `false`；serde 默认使旧配置缺少 `[ui]` 时兼容，热重载支持）。Core 提供 `hide_tray_icon(&self) -> bool` 与 `set_hide_tray_icon_at(hide, now) -> Result<(), String>`：若值未变直接返回；否则修改并 `commit_config(cfg, now, "托盘图标设置", false)` 保存 `config.toml`（不强制应用，不触发灯光重写/不重启 OpenRGB），日志写“已隐藏系统托盘图标（程序继续在后台运行；可用 `lumen open` 或重新启动 Lumen 显示窗口）”或“已恢复显示系统托盘图标”；`status_json` 顶层新增 `hide_tray_icon: bool`。GUI 的 `Snapshot` 新增 `hide_tray_icon`，`LumenApp` 新增 `tray_supported`（托盘创建成功即 true，即使配置隐藏图标也仍为 true）与 `hide_tray_applied`（当前显隐是否已应用），`tray: Option<TrayIcon>` 保持对象。启动时若配置隐藏则调用 `TrayIcon::set_visible(false)`；`refresh_snapshot()` 末尾 `sync_tray_visibility()` 在 `tray_supported` 时比较 `want_hide=snapshot.hide_tray_icon` 与 `hide_tray_applied`，变化时调用 `tray.set_visible(!want_hide)` 即时隐藏/恢复图标，**不销毁 TrayIcon、不停止 `lumen-tray-worker`、不退出进程**；失败仅记录/保持，不改变后台运行。之前版本用 Drop TrayIcon 隐藏会触发 tray-icon 内部 `NIM_DELETE` 失败提示；`set_visible(false/true)` 只从通知区域移除/恢复图标，更稳。图标恢复后左键唤出/右键菜单行为不变。
- **开始菜单快捷方式（v0.2.6）**：`assets/lumen.ico`（与窗口/托盘同一设计：蓝色渐变圆角方块 + 白色电源符号，多尺寸 16/24/32/48/64/128/256，`include_bytes!` 内置进 `service.rs`）。`service.rs` 提供 `install_start_menu_shortcut(exe, config)`：在 `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Lumen.lnk` 创建快捷方式，目标为当前 `lumen.exe`、参数 `--config "<config>" gui`、工作目录为 exe 所在目录；把内置图标写到配置目录 `lumen.ico` 并设置 `IconLocation`；描述“Lumen 机箱灯光管家”；通过临时 UTF-8 BOM PowerShell 脚本 + `WScript.Shell` COM 创建 `.lnk`（`CREATE_NO_WINDOW`）。另有 `remove_start_menu_shortcut()`、`set_start_menu_shortcut(enabled, exe, config)`、`start_menu_shortcut_installed()`；非 Windows 返回不支持错误/`false`。Core 提供 `start_menu_shortcut(&self) -> bool` 与 `set_start_menu_shortcut_at(enabled, exe, now) -> Result<(), String>`：先调用 `service::set_start_menu_shortcut(enabled, exe, &self.paths.config)`，**成功后**才保存 `[ui] start_menu_shortcut`（`commit_config`，不强制应用/不触发灯光重写），日志“已创建开始菜单快捷方式（可在开始菜单搜索 Lumen）”/“已从开始菜单移除 Lumen 快捷方式”；**失败不写配置**。`status_json` 顶层新增 `start_menu_shortcut: bool`。CLI 新增 `lumen start-menu`（`on` / `off` / `status`）：`on`/`off` 创建/移除快捷方式并同步配置 `[ui] start_menu_shortcut`（在线运行中通过热重载同步 GUI 开关），`status` 打印快捷方式是否创建与配置开关；非 Windows 返回不支持错误（`status` 为 false）。
- 托盘事件线程 `lumen-tray-worker` 每 60 ms 轮询：`MenuEvent`、`TrayIconEvent`、`GuiSignals`、`hide_request` 与启动计时。它独立于 egui 重绘，因此窗口收进托盘/最小化、界面不再定时重绘时，托盘操作、显示与退出仍然可靠生效。
  - 「开灯/关灯/恢复自动」直接短持 Core 锁调用 `set_power_at(true/false)` / `clear_override_at`，设置 `dirty` 并请求重绘；
  - 「显示 Lumen」、左键单击/双击、`signals.take_show()` 触发 `worker_show`；
  - `signals.quit_requested()` 或托盘「退出」触发 `need_quit` 退出流程；
  - 进程启动满 3 秒后执行一次 `win32::trim_working_set()`；
  - 发现 `hide_request.swap(false)` 为真时（关闭按钮 × 与 `--minimized` 首帧共用），从 `hwnd_cache` 取句柄（缓存为空才回退 `win32::find_window`），执行 `win32::enter_tray(hwnd)`：切 `WS_EX_TOOLWINDOW`（去掉 `WS_EX_APPWINDOW`）→ `ShowWindow(SW_MINIMIZE=6)` → 紧接着 `ShowWindow(SW_HIDE=0)`；随后等待 120 ms 再调用 `win32::trim_working_set()` 回收工作集。
- **窗口句柄缓存（v0.2.2 根因修复，v0.2.3/v0.2.4 保留）**：首帧在 UI 线程 `update` 开头通过 eframe `frame.window_handle()`（直接依赖 `raw-window-handle = "0.6"`）取出 `RawWindowHandle::Win32` 的 HWND，存入 `Arc<Mutex<Option<isize>>> hwnd_cache`，由 UI 线程与托盘工作线程共享。`enter_tray`、`worker_show`、`worker_close` 直接复用缓存句柄；`worker_show` 不再调用 `find_window`，`enter_tray`/`worker_close` 仅在缓存尚未建立的极端情况回退 `win32::find_window(APP_TITLE)`（`EnumWindows`，只匹配当前进程 PID + 完整标题）。
  - **旧实现根因**：旧版关闭按钮也切 `WS_EX_TOOLWINDOW` + 最小化收进托盘，但依赖托盘工作线程调用 `find_window`（`EnumWindows`/`GetWindowTextW`）。重启后由登录计划任务以 `gui --minimized` 启动、从托盘恢复后再点关闭时，工作线程可能卡在窗口枚举，导致关闭/恢复信号得不到处理、窗口停止重绘但留在屏幕上（用户看到“关闭按钮没反应”）。缓存句柄后工作线程不再枚举最小化窗口，该阻塞路径被消除。
- **为什么原生窗口操作必须由工作线程执行**：实测在 egui `update` 内直接调用 `ShowWindow` / `SetWindowLongPtr` 等 Win32 窗口 API 会重入 winit 的窗口过程并卡死 UI 线程（进程无响应）。因此 UI 线程只发送 egui 视口指令或置位原子标志，原生收托盘、恢复、置前、工作集回收与投递 `WM_CLOSE` 全部在 `lumen-tray-worker` 中完成。
- **关闭按钮 × → 收进系统托盘通知区（v0.2.4 最终行为）**：`handle_window_events` 捕获 `close_requested`。若 `quitting` 或 `!tray_supported`，不拦截关闭，允许真正退出；否则发送 `ViewportCommand::CancelClose`、置位 `hide_request`（非 Windows 同时发送 `ViewportCommand::Visible(false)`），置 `visible_flag=false`、`hidden_to_tray=true`，清空亮度草稿并取消未确认的切换演示。托盘工作线程执行 `enter_tray`：读取并设置 `(ex & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW`，再 `ShowWindow(hwnd, SW_MINIMIZE /* 6 */)`。但 Windows 对最小化工具窗口仍报告 `IsWindowVisible=True`、DWM `cloaked=0`，窗口矩形变为 237×39 的小标题栏停在桌面左下角（`showCmd=2`，normal placement 保留正常大小）——这是 v0.2.3 的残影根因。v0.2.4 在 `SW_MINIMIZE` 后紧接着 `SW_HIDE`：先最小化让 `wgpu` 收到 0×0 Resize/停止渲染，再隐藏窗口消除残影，又不会像早期直接 `Visible(false)` 那样 100% 空转。窗口处于最小化且隐藏，**不占任务栏、不进入 Alt+Tab、桌面无残影**，只在系统托盘通知区保留图标（Windows 11 默认在任务栏右下角 `^` 隐藏图标弹出面板）；进程继续后台运行。约 120 ms 后工作线程回收工作集（实测 WS≈3 MB、CPU 0 s/3 s、`visible=False`、`iconic=True`、`ex=0x190`、rect=237×39 但已隐藏）。
- **任务栏标题栏的“—”最小化按钮 → 普通最小化到任务栏**：这是 Windows 原生捕获按钮，不经过上述 `hide_request`/`enter_tray`；窗口以 `WS_EX_APPWINDOW` 普通最小化，**保留任务栏按钮与 Alt+Tab 可切换**，点击任务栏按钮由系统原生还原。只有右上角 × 是收进托盘。窗口收后台/托盘隐藏（`visible_flag=false`）时不请求约 250 ms 定时重绘，CPU 空闲；只要 `visible_flag=true`（含普通“—”最小化与从托盘恢复后）就保持约 250 ms 轻量刷新，不再依赖 egui 的 `minimized` 状态；工作集延迟回收只发生在关闭收托盘/`--minimized` 的 `enter_tray` 路径。
- **恢复显示（v0.2.6 稳定性修复）**：托盘图标左键单击/双击、托盘菜单「显示 Lumen」、`lumen open` 或 `/api/gui/show` 触发 `worker_show`：置 `visible_flag=true`；Windows 上只用缓存 HWND 执行 `win32::show_and_focus`：设置 `(ex & !WS_EX_TOOLWINDOW) | WS_EX_APPWINDOW`；若 `IsIconic` 则 `SW_RESTORE (9)`，再 `SW_SHOW (5)` 与 `SetForegroundWindow`；然后置位 `restore_request=true` 并 `ctx.request_repaint()`，**不再从工作线程调用 `ctx.send_viewport_cmd`**（隐藏/最小化状态下可能阻塞，导致后续关闭请求无人处理）。UI 线程在 `handle_window_events` 开头 `restore_request.swap(false)` 为真时调用 `show_window(ctx)`，发送 `ViewportCommand::Visible(true)`、`ViewportCommand::Focus` 并置 `visible_flag=true`，同步 winit/egui 状态；更新循环末尾只要 `visible_flag=true` 就保持约 250 ms 轻量刷新（不再依赖 egui `minimized` 状态）。恢复后 `visible=True`、`iconic=False`、`ex=0x40110`、rect≈1642×1136、标题正常，任务栏按钮与 Alt+Tab 正常。该修复解决了“后台启动后用 `lumen open` 唤出、再点 × 无法收后台/窗口停住”的问题。普通“—”最小化后的还原由系统任务栏处理。
- **真正退出**：仅托盘菜单「退出」、`lumen stop`、`/api/shutdown`（或托盘不可用时关闭）。`need_quit` 时置位 `quit_flag` 并 `signals.request_quit()`；从缓存取句柄（为空才回退 `find_window`），若 `!visible_flag` 或 `win32::is_iconic(hwnd)` 为真（托盘隐藏或最小化态），先执行 `worker_show` 短暂恢复显示并同步 winit 可见状态；然后 `worker_close` 复用句柄 `PostMessageW(hwnd, WM_CLOSE, 0, 0)`（找不到句柄退回 `ViewportCommand::Close` + `request_repaint`）。下一次 `update` 看到 `quitting=true` 的 `close_requested` 后发送 `ViewportCommand::Close` 结束事件循环。托盘隐藏状态下退出实测 `alive=False`，进程正常结束。
- `GuiSignals`（`guictl.rs`）：`show` 是一次性标志（`swap(false)` 读取并清除），`quit` 是粘性标志。`/api/gui/show` 调用 `request_show()`；`/api/shutdown`、程序退出路径或托盘「退出」调用 `request_quit()`。托盘线程与 egui 主循环都会处理显示/退出信号；`Drop for LumenApp` 停止 worker 并释放托盘图标。
- **隐藏托盘图标后的后台语义（v0.2.6）**：`tray_supported` 仍为 true，因此点 × 仍走 `CancelClose` + `hide_request` → `enter_tray` 收后台而不退出；`--minimized` 首帧判断使用 `tray_supported`（不是 `tray.is_some()`），hide_tray_icon=true 时仍安静后台启动、不弹窗；`lumen open`/再次打开 Lumen/`/api/gui/show` 通过 `worker_show` 唤出窗口，不依赖托盘图标存在；`lumen stop`/`/api/shutdown` 或恢复图标后的托盘「退出」仍可退出（托盘 worker 与 GuiSignals 未被销毁）。**`--minimized` 启动（登录自启/托盘驻留）**：`NativeOptions` 始终使用 `with_visible(true)` 正常创建窗口。首帧 `first_frame`（此前已在步骤 0 缓存 HWND）时若 `start_minimized && tray_supported && !visible_flag`，置 `hide_request`（非 Windows 同时发送 `Visible(false)`）、记录 `hidden_to_tray` / `visible_flag=false`，由托盘工作线程 `enter_tray` 切工具窗口 → 最小化 → 隐藏（`SW_MINIMIZE`→`SW_HIDE`），**只驻留托盘、不占任务栏、无桌面残影**（实测 `ex=0x190`、iconic、`visible=False`、WS≈3 MB；首帧前已有显示请求则不隐藏）。从托盘打开时 `worker_show` 恢复 `WS_EX_APPWINDOW`（`0x40110`、`visible=True`、`iconic=False`、rect≈1642×1136）；从托盘打开后再点 ×，又重新切回 `WS_EX_TOOLWINDOW`（`0x190`）并先最小化再隐藏，收进托盘。托盘不可用时发送 `Visible(true)` + `Focus`、保持 `visible_flag=true`，并在 `global_error` 中说明“系统托盘不可用…关闭窗口将直接退出”。
- 窗口/托盘不可用时不影响后台调度与本地 API；`lumen open` 对已有可见、托盘隐藏或任务栏最小化的桌面实例只是 POST `/api/gui/show`；若当前实例是 `lumen daemon`（`gui=None`），该接口返回 409，命令提示先 `lumen stop` 再用 `lumen` 启动桌面界面。

### 2.5 后端切换（Core 与界面）

- `Core::apply_openrgb_path_at(executable, now)`：先检查路径是文件；复制配置后设置 `backend.kind = OpenRgb`、`backend.host = "127.0.0.1"`、`backend.manage_server = true`、`backend.executable = <路径>`，记录日志并 `commit_config(..., force_apply=true)`。
- `Core::apply_mock_backend_at(now)`：把 `backend.kind` 设为 `Mock`，记录日志并 `commit_config(..., force_apply=true)`；保留其它 backend 字段，切回 OpenRGB 时仍使用已保存的路径/主机配置。
- 两者都通过 `commit_config` 持久化配置（规范 TOML、原子写入、更新已知哈希）并强制同步；`kind` 改变属于连接/进程字段变化，`adopt_backend_change` 会调用 `switch_backend`：先 `supervisor.terminate_child()` 结束并回收当前由 Lumen 拉起的旧 OpenRGB 子进程，再重建后端与 supervisor、清空设备快照并置 `backend_ok=false`，随后尝试连接/拉起。
- **轻量后端重建与完整切换的区分**：`backend_connection_changed(old, new)` 只比较 `kind`、`host`、`port`、`manage_server`、`executable`、`server_args`。`Core::set_device_enabled_at` 与 `Core::set_device_scheme_at` 只改 `device_settings`，`commit_config(..., force_apply=true)` 后发现连接字段未变，`adopt_backend_change` 只执行 `create_backend(&new_cfg)`、清空 `applied_spec`/`backend_error` 并记录“设备接管范围/独立灯光方案已更新（reason）”，不触碰 supervisor，也不会结束 OpenRGB 进程；随后 `reconcile_at(..., force=true)` 立即用新后端重写灯光并刷新设备快照。

### 2.6 性能与资源回收（收托盘 / 最小化 CPU 与工作集）

**旧问题与根因**：最初用 `ViewportCommand::Visible(false)` 直接隐藏窗口；在 Windows + `wgpu`/DX12 下隐藏窗口仍持续重绘，托盘状态实测 CPU 约 1 个核心满载（5 秒消耗 5.02 秒 CPU 时间），Working Set 仍约 367 MB。v0.2.2 一度把关闭按钮改为“最小化到任务栏”，但用户希望 × 收进系统托盘通知区；v0.2.3 改回收托盘（切工具窗口 + 最小化），但最小化工具窗口仍 `IsWindowVisible=True`、DWM `cloaked=0`，窗口矩形变 237×39 的小标题栏停在桌面左下角（`showCmd=2`、normal placement 保留正常大小），出现“小标题栏残影”。v0.2.4 在 `SW_MINIMIZE` 后紧接着 `SW_HIDE`：先最小化让 `wgpu` 收到 0×0 Resize/停止渲染，再隐藏窗口消除残影，同时避免回到早期直接隐藏的 100% 空转。另，旧版从托盘工作线程调用 `find_window` 枚举窗口导致重启后关闭可能卡住；v0.2.2 的句柄缓存根因修复继续保留（见 2.4）。

**v0.2.4 的资源回收与防卡住路径**（细节见 2.4）：

- **关闭按钮 × → 收进托盘通知区**：UI 捕获 `close_requested` 后发送 `CancelClose` 并置 `hide_request`；工作线程 `enter_tray` 切 `WS_EX_TOOLWINDOW`（去掉 `WS_EX_APPWINDOW`）→ `SW_MINIMIZE` → `SW_HIDE`，约 120 ms 后调用 `trim_working_set`（`SetProcessWorkingSetSize(GetCurrentProcess(), -1, -1)`）。窗口不占任务栏、不进 Alt+Tab、桌面无残影，只在托盘通知区隐藏图标面板保留图标；实测 WS≈1.6–3 MB（v0.2.4 隔离 Mock 约 3 MB）、CPU 0 s/3 s、`visible=False`、`iconic=True`、`ex=0x190`。
- **任务栏“—”普通最小化**：系统原生最小化到任务栏，保留任务栏按钮与 Alt+Tab；不经过 `enter_tray`，不切工具窗口、不执行托盘隐藏。窗口收后台/托盘隐藏（`visible_flag=false`）时 `update` 末尾不请求下一帧，暂停约 250 ms 定时重绘、CPU 空闲；只要 `visible_flag=true`（包括普通“—”最小化与从托盘恢复后）就请求下一帧（80/250 ms），不再以 egui 的 `minimized` 状态作为条件，避免恢复后误判最小化而停止处理关闭/设置信号。
- **`gui --minimized` 启动 / 托盘驻留**：首帧缓存 HWND 后置 `hide_request`，工作线程 `enter_tray`（工具窗口 → 最小化 → 隐藏）+ 120 ms 后 `trim_working_set`；只驻留托盘、不占任务栏、无残影（实测 `ex=0x190`、iconic、`visible=False`、WS≈1.6–3 MB）。
- **恢复**：`worker_show` 用缓存句柄执行 `WS_EX_APPWINDOW`、`SW_RESTORE`/`SW_SHOW`、`SetForegroundWindow`，置 `restore_request=true` + `ctx.request_repaint()`，由 UI 线程 `handle_window_events` 调用 `show_window(ctx)` 同步 egui `Visible(true)`/`Focus`；重新打开按需回载，实测 `visible=True`、`iconic=False`、`ex=0x40110`、rect≈1642×1136，WS 回升至可见水平（约 15–30 MB）。
- **启动后回收**：进程启动满 3 秒后工作线程额外 `trim_working_set` 一次。
- **退出**：托盘隐藏/最小化状态退出时先由工作线程 `worker_show` 短暂恢复并同步可见状态（`IsIconic` 时），再投递 `WM_CLOSE`，进程正常结束（`alive=False`）。
- 非 Windows 平台：Win32 收托盘/工作集回收函数为空操作；关闭/`--minimized` 走 `ViewportCommand::Visible(false)` 回退，未做等价测量。

**实测**（v0.2.4 隔离 Mock 窗口生命周期调试与既有 release 观察；Windows x64 + `wgpu` DX12；数据来自 Task Manager / Working Set）：

| 状态 | 实测 | 说明 |
| --- | --- | --- |
| 窗口可见（正常运行） | WS ≈ 15–30 MB；`visible=True`、`iconic=False`、`ex=0x40110`、rect≈1642×1136 | 依页面/使用情况波动；旧隐藏窗口方案 WS ≈ 367 MB、私有 ≈ 408 MB |
| 点右上角 × → 收进托盘通知区 | WS ≈ 1.6–3 MB（隔离 Mock 约 3 MB）；CPU ≈ 0 s / 3 s；`alive=True`、`iconic=True`、`visible=False`、`ex=0x190`、rect=237×39（已隐藏，无残影） | TOOLWINDOW、无 APPWINDOW；不在任务栏/Alt+Tab；先 `SW_MINIMIZE` 再 `SW_HIDE`；约 120 ms 后回收工作集 |
| `gui --minimized` 启动 / 托盘驻留 | WS ≈ 1.6–3 MB；`iconic=True`、`visible=False`、`ex=0x190` | 不占任务栏、无残影；从托盘打开恢复 `visible=True`、`ex=0x40110` |
| 任务栏“—”普通最小化 | 保持约 250 ms 轻量刷新（不切工具窗口） | 保留任务栏按钮，Alt+Tab 仍可切换；`visible_flag` 仍为 true |
| 从托盘重新打开 | 按需回载至可见水平（约 15–30 MB）；`iconic=False`、`visible=True`、`ex=0x40110`、rect≈1642×1136 | `lumen open` 后标题正常、任务栏/Alt+Tab 恢复 |
| OpenRGB 进程参考 | WS ≈ 33 MB、私有 ≈ 10.7 MB | 同环境参考 |

**v0.2.4 隔离 Mock 调试实测**：正常启动 `gui` → `iconic=False visible=True ex=0x40110 rect=1642×1136` → `WM_CLOSE` → `alive=True iconic=True visible=False ex=0x190 rect=237×39`（已隐藏，无桌面残影）、WS≈3 MB、CPU 0 s/3 s → `lumen open` → `iconic=False visible=True ex=0x40110 rect=1642×1136` 正常恢复 → 再关闭 → `iconic=True visible=False ex=0x190` → `lumen stop` → `alive=False`。

**v0.2.6 隔离 Mock 调试实测（托盘恢复稳定性修复）**：正常启动 `iconic=False visible=True ex=0x40110 rect=1642×1136` → `WM_CLOSE` → `iconic=True visible=False ex=0x190`、WS≈3 MB → `lumen open` → `iconic=False visible=True ex=0x40110 rect=1642×1136`（恢复正常，非最小化残影）→ 再 `WM_CLOSE` → `iconic=True visible=False ex=0x190`、存活；热重载 `hide_tray_icon=true` → status 为 true、`lumen open` 正常显示 → `WM_CLOSE` 仍收后台（`alive=True`、`visible=False`、`ex=0x190`）→ `lumen stop` 后 `alive=False`。

同环境 OpenRGB 进程 WS ≈ 33 MB、私有 ≈ 10.7 MB。最终 **v0.2.6** Windows x64 release 为 **12,590,592 字节**，SHA-256 `efc1864e9ebacbe1f294921b8032ef4c56e13a51e68938aa40e6a990a99ed90a`；已做路径与本地标识脱敏重建（扫描通过），与 `dist/lumen.exe` 同一哈希。

**口径**：隐藏/最小化（关闭收托盘、`--minimized` 托盘驻留）后 WS 约 **1.6–3 MB**（随系统状态/运行情况而异；v0.2.4 隔离 Mock 调试约 3 MB），隐藏/收后台（`visible_flag=false`）暂停重绘并回收工作集；普通任务栏“—”最小化与可见窗口保持约 250 ms 轻量刷新；窗口可见时 WS 约 **15–30 MB**、按需回载；私有提交量/Commit 仍约 **400 MB**（`wgpu`/DX12 与显卡驱动/渲染栈的虚拟提交与驱动保留），不随工作集回收消失；Task Manager 的“提交大小/Commit size”仍会显示约 400 MB。工作集不是私有内存，不能写成“总内存只有 1.6–3 MB”或“私有内存降到 3 MB”。CPU 为单核占比；不同 GPU/驱动、分辨率/刷新率、Windows 版本与实际状态会得到不同数值。

## 3. 定时引擎、事件键与手动接管状态机

### 3.1 求值规则与 `targets` 设备范围

`schedule::evaluate(schedules, now)` 是纯函数，输入本地无时区的 `NaiveDateTime`。对每条**启用**规则，在 `now` 所在日向前、向后各搜索 8 天，得到全量规则视图的 `latest`（不晚于 now）与 `next`（严格晚于 now）。此外，按设备求值使用同一套搜索/排序逻辑，只是先按 `targets` 过滤规则：

```text
schedule_applies_to(schedule, vendor, device_name):
    targets 为空 → true（全部受接管设备）
    否则任一 target 通配符匹配 device_name 或 "vendor device_name"（忽略大小写）→ true

evaluate_for_device(schedules, vendor, name, now):
    仅纳入 schedule.enabled && schedule_applies_to(...) 的规则，搜索前后 8 天
device_auto_on(...) = evaluate_for_device(...).auto_on()
```

对每台受接管设备，自动目标 = **不晚于当前时刻的最近一次适用于它的启用规则动作**；若没有适用规则（`latest=None`，包括没有规则、全部停用、或没有一条 targets 命中它），默认**点亮**。默认两条每日规则 `23:30` Off、`07:00` On 的 `targets` 为空，因此适用于所有设备，跨夜自然成立。同一设备同时命中同一分钟的 on/off 时仍熄灭优先。

全量 `evaluate` 的 `latest/next` 用于状态摘要（`current_event` / `next_event` 与 `targets_label`）以及“任一启用规则真实到点”的窗口判定；每台设备的 `auto_on` 则来自 `device_auto_on`。

比较/校验规则：

- `latest` 排序键为 `(触发本地时间, action == Off, 规则下标)`，越大越新；`next` 取 `(触发时间, 下标)` 最小者。
- 时间解析接受 `H:MM` 或 `HH:MM`，规范为两位小时；范围 00:00–23:59。星期/日期序列化与解析同前，重复星期被拒绝。
- `build_schedule` 校验规则：名称 trim/1–40 字符/无控制字符/忽略大小写唯一（由 Core 校验）；`targets` 最多 64 项，每项 trim 后非空、≤160 字符、无控制字符、忽略大小写不能重复，保存时按 `to_lowercase()` 排序。
- `targets` 同时尝试匹配设备名称与 `"<厂商> <名称>"`；同名设备（如两条 `ENE DRAM`）会同时命中同一个 target，Lumen 无法仅凭名称区分它们。空的 `[schedules]` 与旧配置缺省 `targets` 都按“全部受接管设备”处理。

### 3.2 事件键与“真实到点”窗口

每次触发的事件键仍为：

```text
事件键 = <规则数组下标>:<本地日期 YYYY-MM-DD>T<本地时间 HH:MM>:<动作 on|off>
示例   = 0:2026-12-25T23:30:off
```

事件键不包含规则名称与 `targets`。`last_tick_at` 记录上次判定的本地时间。`reconcile_at` 中的到点判定（全量规则视图）：

```text
previous_tick = 解析 last_tick_at（可能为空）
triggered = previous_tick 存在 && now > previous_tick
            && 全量 latest 存在 && latest.at > previous_tick
```

即只有触发时刻落在 `(上次判定时刻, 本次判定时刻]` 内的任一启用规则，才算**真实到点**。到点后清除手动接管并按每台设备当前的自动计划重新应用。`last_event_key` 仍保存全量最近已处理触发，用于日志/状态与识别规则是否变化，但不作为清除手动接管的开关。

| 变更或事件 | `last_event_key` | 手动接管 | `triggered` |
| --- | --- | --- | --- |
| 仅重命名最近规则 | 不变 | 保留 | 否 |
| 运行中通过 CLI/界面/API 新增、**编辑**（`update_schedule_at`，含名称/动作/时间/星期/启停/`targets`）、启停或删除规则，即使最近点身份/下标改变、甚至新增已过去的更晚规则 | 可能更新 | **保留** | 否（规则管理方法先写入 `last_tick_at = now`） |
| 同一时刻真正到达任一启用规则的触发时刻 | 更新为该点 | 结束，按每台设备的当前自动计划重新应用并回到自动 | 是 |
| 启动/唤醒时发现停机期间已有定时点过去 | 更新 | 结束（若有手动接管），按各设备最近点补齐 | 是（上次持久化的 `last_tick_at` 早于该点） |
| `lumen auto`、界面/托盘「恢复自动」 | 不变 | 显式清除 | 不适用 |

规则管理方法（`add_schedule_at`、`update_schedule_at`、`set_schedule_enabled_at`、`remove_schedule_at`）在 `commit_config` 之前先把 `last_tick_at` 设为当前时刻并保存状态，因此编辑后的下一次 reconcile 中 `previous_tick == now`，不会把编辑误判为真实到点。`update_schedule_at(index, draft, now)` 按列表下标替换规则，使用 `build_schedule` 验证/规范化，重名校验排除自身，保留当前下标；索引不存在或与其他规则同名（忽略大小写）报错且不改变配置。若没有手动接管且 `last_event_key` 变化，只记录“定时规则已变化…”并让自动计划随新配置更新；若有手动接管，则记录“保持手动接管，直到下一个定时点到达”。

### 3.3 状态变量与完整帧

- 持久化状态 `state.json`：`last_event_key`、`last_tick_at`、`override_state`（`null` 自动 / `true` 手动点亮 / `false` 手动熄灭）、`lights_on`（最近一次成功应用帧的汇总开关）、`http_port`、`updated_at`。
- 进程内变量：`desired_on`（当前目标帧的汇总开关）、`applied_spec`（最近成功应用的 `Spec`）、`bound_port`、`Config`、后端与 supervisor、`pending_config_hash` 等。
- `LightFrame { on, color, brightness, device_power: Vec<DevicePower{name,on}> }`：`device_on(name)` 查找 `device_power` 中同名项，未列出则沿用 `on`。`Spec = (on, color, brightness, device_power)`；比较时 `on` 与 `device_power` 必须相等，`on == false` 时忽略颜色/亮度（熄灯期间改色/亮度不重写硬件，但仍保存到配置）。

`Core::build_frame(now, ignore_override)` 的算法：

```text
manual = ignore_override ? None : override_state
if manual = Some(on):
    return LightFrame { on, color, brightness, device_power: [] }   # 手动接管统一覆盖全部
selected = devices 中 selected=true 的设备
if selected 为空:
    # 首次连接后端前尚未发现设备：先用全量最近规则 auto_on 作为临时汇总
    return LightFrame { on: evaluate_local(schedules, now).auto_on(), device_power: [] }
states = [ (d.name, device_auto_on(schedules, d.vendor, d.name, now)) for d in selected ]
any_on = states 中任一为 true
if any_on:
    device_power = 去重后列出 states 中 on=false 的设备名（DevicePower{name, on:false}）
    return LightFrame { on: true, color, brightness, device_power }
else:
    return LightFrame { on: false, color, brightness, device_power: [] }  # 全部写黑
```

`status_json` 的全局与单设备字段：

- `auto_frame = build_frame(now, true)`：纯自动计划；`target_frame = build_frame(now, false)`：当前有效目标（含手动接管）。
- 顶层 `on` = `persisted.lights_on`（最近成功帧的 `frame.on`，即至少一台受接管设备目标点亮）；`auto_on = auto_frame.on`（纯自动计划是否至少一台目标点亮）；`desired_on = target_frame.on`（手动接管时等于手动值，否则同自动聚合）；`mode = manual` 当且仅当 `override_state.is_some()`；`in_sync = backend_ok && applied_spec == Spec::from_frame(target_frame)`，比较完整帧（含每台设备的 `device_power`）。
- `devices[]` 中仅 `selected=true` 的条目附加 `auto_on = device_auto_on(...)` 与 `desired_on = override_state.unwrap_or(auto_on)`；它们描述**计划/手动开关目标**。方案 `off` 仍让最终 LED 写黑，自定义方案只改变颜色/亮度，不改变这两个布尔值。
- `schedules[]`、`current_event`、`next_event` 带 `targets` 与 `targets_label`：空显示“全部设备”；1–2 项用“、”连接；超过 2 项为“首项 等 N 台设备”。

### 3.4 状态机与手动覆盖判定

```text
                 ┌─────────────────────────────────────────────┐
                 │ 自动模式 Auto                                │
                 │ override_state = None                       │
                 │ 目标 = 每台设备按最近一次适用规则求值       │
                 └───────┬───────────────────────────▲─────────┘
   手动 on/off 与纯自动计划不完全一致 │                           │ 手动与纯自动计划完全一致
                         ▼                           │
         ┌─────────────────────────────────────────────┴─────────┐
         │ 手动接管 Manual(on 或 off)                             │
         │ override_state = Some(true/false)                      │
         │ 目标帧 on=手动值、device_power=[]：统一覆盖全部受接管设备 │
         │ 规则新增/编辑/启停/删除均不清除，规则编辑不伪装成到点   │
         └───────┬───────────────────────────────────────────────┘
                 │ ① 任一启用规则的真实到点（triggered） ② lumen auto / 界面或托盘“恢复自动”
                 ▼
         清除 override；① 按每台设备当前自动计划重新应用并记录“结束手动接管”，② 立即按自动计划同步
```

具体入口：

- `set_power_at(on, now)`（CLI、托盘、界面总开关、`/api/power`）：先求值全量最新事件写入 `last_event_key`，令 `last_tick_at = now`；再用 `auto_frame = build_frame(now, true)` 判断：`on` 与自动计划完全一致仅当 `auto_frame.on && auto_frame.device_power.is_empty()`（自动下所有受接管设备都亮）；`off` 完全一致仅当 `!auto_frame.on`（自动下全部熄灭）。一致则 `override_state=None`，否则 `Some(on)`；随后保存状态并应用。因为到点窗口下界已推进到 now，这次手动操作本身不会被当作到点。
- `toggle_at`：以最近一次成功状态 `lights_on` 取反后调用 `set_power_at`。
- `clear_override_at`（CLI `auto`、托盘/界面「恢复自动」、`/api/auto`）：清空 `override_state` 并立即按每台设备的自动计划应用。
- 规则管理方法见 3.2；`tick()` 每个调度周期先热重载配置再 reconcile。

边界语义：

- **无启用规则**时每台设备没有适用规则，自动计划为全部点亮；手动 `off` 仍进入手动接管（`override_state=Some(false)`），之后规则编辑不会清除它，直到 `auto` 或某条启用规则的时间真实到达。
- **部分亮、部分灭的自动计划**下（例如全局熄灯但某台风扇的定向规则已触发为点亮，或反之），无论手动 on 还是 off 都与自动计划不完全一致，都会进入手动接管并统一覆盖全部受接管设备。
- **重启后的手动接管**：`last_tick_at` 与 `override_state` 持久化。若停机期间没有启用规则的真实到点（即使规则/`targets` 被改过），重启后保留手动接管；若期间任一启用规则触发，启动时 `triggered=true`，清除手动接管并按各设备最近点补齐。首次运行（无 `last_tick_at`）不误判为到点，但 `Core::new` 仍执行启动同步。
- 亮度/颜色不属于 on/off 手动接管，不改变 `mode`；灯光熄灭时只更新配置并在下次点亮时生效。
- 手动接管不阻止每 2 秒失败重试，重试始终写入当前期望帧（手动接管时统一 on/off、`device_power=[]`）。每 60 秒周期任务不写灯，只做只读巡检（见 4.1）。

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
    auto_frame = build_frame(now, ignore_override=true)   # 纯自动计划
    frame      = build_frame(now, ignore_override=false)  # 当前有效目标（含手动覆盖）
    desired_on = frame.on                                 # 至少一台受接管设备目标点亮
    target = Spec::from_frame(frame)                      # on/color/brightness/device_power
    spec_changed = applied_spec != target
    retry_due    = !backend_ok && 距上次尝试 ≥ 2 秒
    periodic_check_due = backend_ok && 距上次成功 ≥ 60 秒
    if force || (spec_changed && backend_ok) || retry_due: apply_target(...)   # 只有这些路径写硬件
    else if periodic_check_due: health_check()                               # 只读，不调用 apply
```

- **`force=true` 的来源**：启动同步、手动 on/off、`auto`、`/api/refresh`、真实到点 triggered、backend 配置差异或热重载/界面切换 OpenRGB/Mock、界面逐台接管或应用方案（`commit_config(force_apply=true)`）。其中任何 backend 差异都会把 `force` 置为 true；只有连接/进程字段变化才走 `switch_backend`，设备筛选/独立方案变化仅走轻量后端重建后再强制应用。规则新增/编辑/启停/删除本身不直接 force，但若新的每设备计划使目标帧 `Spec` 改变且后端正常，会走 `spec_changed` 立即应用；若后端异常则等重试窗口。若 `was_override=false` 或刚结束手动接管且帧为部分熄灭，会记录“按设备定时目标：<设备名> 保持熄灭”。
- **失败重试**：应用失败后 `backend_ok=false`，此后每次达到 ≥2 秒间隔就重试，直到成功；期间目标变化会在下一次重试时带上最新目标。
- **每 60 秒只读巡检（v0.2.1 防闪烁修复）**：后端正常且距上次成功 ≥60 秒时只调用 `health_check()`，不调用 `apply_target()`、不发送 `UpdateMode`、不写 LED。`health_check()` 只执行 `backend.discover()`：
  - 成功：`devices = 新设备清单`、`last_success = now`、`backend_ok = true`、清除 `backend_error`。用签名 `[(name, leds, scheme)]` 仅统计 `selected=true` 的设备；若签名与旧设备列表不同（已接管集合/数量/LED 数/方案变化），置 `applied_spec = None`，下一轮 `reconcile_at` 走 `spec_changed` 按需重写；未变化则不写灯。
  - 失败：`backend_ok = false`、记录错误；仅在错误文本变化时记录一次“后端巡检失败：…”；清空 `last_apply_attempt`；若为 `BackendError::Unavailable` 同时调用 `supervisor.maintain(false)` 尝试拉起托管 OpenRGB。下一轮 `retry_due` 立即为真，进入正常自动重试/拉起；恢复后按当前目标写入。
  - 因此现在没有周期性硬件写入：颜色/亮度/开关、定时真实到点、手动指令、规则/设备方案/接管变化、`/api/refresh`（`refresh_now` 强制应用）与失败重试才会写硬件。外部程序改写灯光不会在 60 秒内被自动覆盖，需要时使用刷新或在界面点「刷新设备」。
  - **修复口径**：该改动修复“每隔几分钟整个机箱闪一下”的周期性整帧重写；是否完全消除实际灯效闪烁仍待用户实机观察确认，不写成已验证“不再闪”。
- 应用成功：`persisted.lights_on = frame.on`、`applied_spec = Spec::from_frame(frame)`、清空错误、刷新 `devices` 快照、`last_success = now`，调用 `supervisor.maintain(true)` 回收已退出子进程并保存状态。应用后会用新发现的设备清单重算 `build_frame(now, false)`；若与刚写入的帧不一致（例如首次启动时设备列表为空，先用全量最近规则生成临时帧），把 `applied_spec=None`，下一次 tick 立即补齐按设备计划。日志按 `frame.on`、是否存在 `device_power` 熄灭项显示“熄灭 / 点亮（部分设备按定时熄灭）/ 点亮”。失败：保留上次成功的 `applied_spec`/`lights_on`，记录 `backend_error`、`in_sync=false`；仅当错误为 `BackendError::Unavailable`（TCP 连接失败）时调用 `supervisor.maintain(false)` 尝试拉起 OpenRGB；协议错误或设备无 Direct 模式不会触发重启。
- 设备发现只在后端 `apply`、每 60 秒只读巡检 `health_check()` 内的 `discover()` 或独立命令 `lumen devices` 时进行；`discover()` 只读、不写硬件。预览校验失败不写入任何硬件，巡检成功也不会仅因设备清单未变而写灯。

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

**每台设备的最终颜色**（`backend::device_led_color(frame, effective, device_on)`）：

```text
device_on = frame.device_on(controller.name)   # device_power 中同名项优先，否则取 frame.on
if !device_on || effective.scheme == Off: 返回 [0, 0, 0]
else if effective.scheme == Custom:
    返回 effective.custom_color.scale(effective.custom_brightness)
else (Inherit): 返回 frame.led_color() = global_color.scale(global_brightness)
```

- `frame.on=true` 且该设备未被 `device_power` 标记为关：`inherit` 用全局颜色/亮度缩放；`custom` 用设备自己的颜色/亮度缩放；方案 `off` 写全黑。某设备被定向规则设为熄灭时，`frame.device_power` 中 `DevicePower{name,on:false}` 使 `device_on=false`，该设备写全黑（即使其方案为 inherit/custom）；其它设备仍可按 `frame.on=true` 正常着色。`frame.on=false`（自动全灭、手动关灯等）时所有被接管设备写 `[0,0,0]`。
- 因此最终是否发光由三层共同决定：**规则/手动开关目标**（`frame.on` + `device_power`）→ **设备方案**（`off` 写黑 / `custom` 独立色 / `inherit` 全局色）→ 后端 `backend_ok`。全局颜色/亮度只属于 `[lighting]` 与 `LightFrame`；自定义方案保存在各自 `DeviceSetting`，互不影响。全局调色/调亮度不会重写或清除单设备自定义值。
- OpenRGB 后端仍先对所有被接管设备（含方案 `off` 与被定向定时熄灭的设备）预校验可直控模式，再按各自最终颜色写整条 LED；`leds_updated`、`selected_device_count`、`led_count` 都按“已接管”设备统计（包含方案 `off` 与暂时被定向规则熄灭的接管设备，不含未接管设备）。取消接管后该设备不再收到任何模式/LED 写入，其原有灯光不会被 Lumen 复位。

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

- 固定三台设备：演示主板（演示厂商 A，主板，24 LED）、`演示机箱风扇 ×3`（演示厂商 B，机箱风扇，48 LED）、`演示内存条 · RGB`（演示厂商 C，内存，10 LED）。
- 复用同一套 `apply_device_settings`/`effective_device` 规则：默认 `include_kinds` 只命中主板与机箱风扇，因此默认接管 2/3 台、共 72 颗 LED；内存条默认不接管但显示在列表中，可单台 `enabled=true` 打开。
- 打开内存条并设 `mode=custom`、`color=#FF8800`、`brightness=42` 时，`discover()` 返回 3 台全部 `selected=true`，内存条 `scheme=custom`、`scheme_color=#FF8800`、`scheme_brightness=42`，`apply` 的 `leds_updated=24+48+10=82`。
- 没有接管设备时 `apply` 返回错误“没有设备被接管，请检查 include/include_kinds/exclude 或单设备接管设置。”；只把最近一帧保存在内存里用于演示/测试，不访问硬件或系统灯光接口。CLI 与界面都会明确标记演示模式。

**ARGB 灯区 LED 数量（OpenRGB 侧配置，真实部署修复）**

- OpenRGB 控制器解析把各区域报告的 `leds_count` 累加为该设备的总 LED 数；`leds_count=0` 的灯区不贡献 LED，Lumen 的 1050 更新只会写设备报告的总 LED 数。本机主板（USB ARGB 控制器）曾把 `Addressable RGB Header 1/2/3` 报告为 0 颗（`leds_max=500`），导致主板设备只报告 1 颗本体 LED（加显卡 4 颗），机箱 ARGB 风扇/灯带完全收不到 Lumen 的关灯写入。
- 修复通过 OpenRGB SDK 的 **ResizeZone** 请求（packet 1000，payload 为 `zone_idx u32`、`new_size u32`）把三个 ARGB 灯区各设为 100 颗；OpenRGB 持久化到 `%APPDATA%\OpenRGB\Configuration.json`，重启新的 OpenRGB 进程后仍为 100/100/100。之后主板设备为 301 颗 LED（1+100+100+100），Lumen `off` 写黑全部 301 颗，用户确认机箱灯熄灭。
- **Lumen 当前不发送 packet 1000，也不自动猜测 ARGB 接口长度或提供独立的灯带长度配置字段**；灯区长度需在 OpenRGB GUI 的 Resize Zones（或同等 OpenRGB 工具/SDK）中配置并持久化，再由 Lumen 重新发现/同步。100 只是本次配置值，实际上限由 OpenRGB 报告的 `leds_max`（本次 500）决定。若 OpenRGB 重置后灯区又为 0，需要重新调整。

### 5.6 内存灯、管理员权限与 PawnIO（真实部署）

- Windows 上 OpenRGB 通过 SMBus/I2C 访问 DDR5 内存灯（本机为 ENE 控制器）。若 OpenRGB 日志出现 `Could not open PawnIO` 或 SMBus 接口初始化失败，说明缺少 PawnIO 或 OpenRGB 权限不足。OpenRGB 必须以管理员身份运行；Lumen 的 `HIGHEST` 登录计划任务会以最高权限启动托管 OpenRGB，而普通权限终端手动启动可能检测不到内存灯。
- PawnIO 是**第三方驱动，不是 Lumen 自带或自动安装的组件**。本次从官方 https://pawnio.eu/ 下载 `PawnIO_setup.exe`（PawnIO 2.2.0，代码签名 Valid，签名者 `namazso.eu`），静默安装参数 `-install -silent`，安装到 `C:\Program Files\PawnIO`。卸载用 `PawnIO_setup.exe -uninstall -silent` 或系统卸载“PawnIO 2.2.0”。
- 安装并重启 OpenRGB 后，本机两条 RGB DDR5 内存条均被 OpenRGB 报告为 `ENE DRAM`（vendor ENE，类别“内存”，每条 8 颗 LED，Direct flags=0x20）。`内存` 不在默认六类内；`[[backend.device_settings]]` 写入 `key = "ENE DRAM"`、`enabled = true`、`mode = "inherit"` 会同时匹配并接管两条同名设备（Lumen 按名称无法区分同名设备）。当前选中主板 + 显卡 + 两条 ENE DRAM（4/6 台、321 颗 LED、`in_sync=true`）。其它品牌/型号/控制器是否受支持取决于 OpenRGB 与 PawnIO，不作保证。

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
- v0.2.6 起 `[ui] hide_tray_icon` 与 `[ui] start_menu_shortcut` 也随热重载更新：界面约 1 秒内通过 `sync_tray_visibility()` 仅隐藏/恢复托盘图标，设置页的开始菜单开关随快照同步；两者都不触发灯光重写、不重启 OpenRGB。
- 配置保存的校验与加载一致；`server.port` 变更不迁移监听器，`status.port` 始终是实际绑定端口。

## 8. 本地 API 与安全

服务只监听 `127.0.0.1`，端口来自配置（默认 47821）。它**只供本机 CLI、桌面界面后台线程与第二个 `lumen` 实例使用**；根路径也只返回 JSON 说明，不托管网页或静态资源。除根路径外，业务响应均为 JSON；“状态”指完整 `GET /api/status` 结构。

| 方法 | 路径 | 请求 | 成功响应 | 错误 |
| --- | --- | --- | --- | --- |
| GET | `/` | 无 | `200 {"service":"lumen","ok":true,"interface":"native-desktop","message":"…"}`；`message` 说明 Lumen 使用原生桌面窗口与系统托盘，此端口仅供本机命令行 API 使用 | —（根路径不在 API 守卫范围内） |
| GET | `/api/health` | 无 | `200 {"ok":true,"service":"lumen","version":"0.2.6","pid":<u32>}` | `403` Host 非本机/端口不符 |
| GET | `/api/status` | 无 | `200`，完整状态 JSON（见下） | `403` Host 守卫 |
| POST | `/api/power` | `{"on": true 或 false}` | `200`，状态；进入/保持自动或手动接管并立即尝试应用 | `400` 缺少布尔 `on`；`403` 跨站写/坏 Host |
| POST | `/api/toggle` | 无（忽略请求体） | `200`，状态；按最近成功状态取反并立即尝试应用 | `403` |
| POST | `/api/auto` | 无（忽略请求体） | `200`，状态；清除手动接管并尝试按自动目标同步 | `403` |
| POST | `/api/brightness` | `{"value": 1..100}` 整数 | `200`，状态；写配置并在点亮时尝试应用 | `400` 缺少/非整数/超范围；`403` |
| POST | `/api/color` | `{"value": "#RRGGBB"}`（`#` 可省） | `200`，状态；规范化为大写十六进制并在点亮时尝试应用 | `400` 缺少字段或颜色非法；`403` |
| POST | `/api/refresh` | 无（请求体忽略） | `200`，状态；记录日志并强制发现设备/重新同步 | 应用失败不返回 HTTP 错误，体现在 `backend.ok=false` 与 `backend.error`；`403` |
| POST | `/api/reload` | 无（请求体忽略） | `200`，状态；立即检查配置并同步 | 加载失败体现在日志，旧配置继续使用；`403` |
| POST | `/api/gui/show` | 无（请求体忽略） | GUI 进程：`200 {"ok":true,"message":"已请求显示 Lumen 桌面窗口"}`，置位 `GuiSignals.show` | 无界面 `daemon`：`409 {"error":"当前运行的是无界面后台进程，没有可显示的桌面窗口；请先执行 `lumen stop`，再用 `lumen` 启动桌面界面。"}`；`403` |
| POST | `/api/schedules` | `ScheduleDraft`：`{"name":str,"action":"on" 或 "off","at":"HH:MM","days":["mon",…],"enabled":bool?,"targets":[str,…]?}` | `200`，状态；校验/规范化（含 `targets` 排序去重）后追加规则并写回配置、立即按新计划同步 | `400` 字段/规则/targets 非法或重名（忽略大小写）；`403` |
| PUT | `/api/schedules/{index}` | 完整 `ScheduleDraft`（同上，可含 `targets`） | `200`，状态；经 `update_schedule_at` 按原下标替换规则，重名校验排除自身，保留手动接管，写回配置并立即按新计划同步 | `400` 字段/规则/targets 非法或与其他规则重名；`404` 下标不存在；`403` |
| PATCH | `/api/schedules/{index}` | `{"enabled": true 或 false}` | `200`，状态；仅切换启用状态，写回配置并同步 | `400` 缺少布尔 `enabled`；`404` 下标不存在；`403` |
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
| `on`, `auto_on`, `desired_on`, `in_sync`, `brightness`, `color` | `on`：最近成功应用帧的汇总（至少一台受接管设备目标点亮）；`auto_on`：纯自动计划下是否至少一台目标点亮；`desired_on`：当前有效目标（手动接管时取手动值，否则自动计划）下是否至少一台目标点亮；`in_sync`：`backend_ok` 且最近成功应用的完整帧（含每设备 `device_power`、点亮时的颜色/亮度）等于当前目标帧；全局亮度与规范色值 |
| `hide_tray_icon` | v0.2.6 新增顶层字段：当前 `[ui] hide_tray_icon` 配置值；`true` 仅表示托盘图标已隐藏，后台进程/调度/灯光守护仍在运行，可用 `lumen open`/再次打开 Lumen 唤出窗口 |
| `start_menu_shortcut` | v0.2.6 新增顶层字段：当前 `[ui] start_menu_shortcut` 配置值；`true` 表示开始菜单快捷方式开关已启用，可在 Windows 开始菜单搜索 Lumen 打开窗口；只影响开始菜单入口，不影响托盘图标、后台进程、调度与灯光守护 |
| `mode`, `override` | `auto`/`manual`；`override` 为 `null`/`"on"`/`"off"` |
| `current_event`, `next_event` | 最近/下一次定时点（`index`、`name`、`action`、`at`、`date`、`time`、`action_label`、`targets`、`targets_label`、`in_seconds`；`next_event` 另有 `in_human`） |
| `schedules[]` | `index`、`name`、`action`、`action_label`、`at`、`days`、`days_label`、`enabled`、`is_next`、`targets`、`targets_label` |
| `backend` | `kind`、`label`、`endpoint`、`ok`、`error`、`mock`、`device_count`、`selected_device_count`、`led_count`、`managed`、`managed_pid` |
| `devices[]` | 全部发现到的设备（含未接管）：`name`、`vendor`、`kind`、`leds`、`selected`（结合全局规则与单设备 `enabled` 后的最终接管状态）、`scheme`（`"inherit"`/`"custom"`/`"off"`）、`scheme_color`（仅 `custom` 时为 `#RRGGBB`，否则 `null`）、`scheme_brightness`（仅 `custom` 时为 1–100，否则 `null`）；未接管设备 `scheme` 固定为 `inherit`。仅 `selected=true` 的条目另带 `auto_on`（该设备纯自动计划目标）与 `desired_on`（手动接管时统一为手动开/关，否则等于该设备 `auto_on`）；二者是计划/手动开关目标，方案 `off` 仍会让最终 LED 写黑 |
| `logs[]` | 最新 80 条 `{time, message}`（新的在前） |
| `paths` | 当前 `config`、`state`、`log` 路径 |

CLI `lumen status --json` 会在 HTTP 状态基础上追加 `autostart: {installed, mechanism, detail}`。`backend.managed_pid` 仅在本次进程自己拉起 OpenRGB 并持有子进程句柄时非 `null`。

逐台接管/独立方案没有新增 HTTP 路由：原生界面在后台线程直接调用 `Core::set_device_enabled_at` 与 `Core::set_device_scheme_at`；其它程序如需同样效果可编辑 `[[backend.device_settings]]` 等待热重载，或重新加载配置。`devices[]` 来自最近一次成功应用/发现的快照，因此 `selected`、`scheme*` 与界面/`lumen devices` 的最终结果一致。定时规则编辑新增 `PUT /api/schedules/{index}`（调用 `Core::update_schedule_at`），`POST` 仍只追加、`PATCH` 仍只改启用、`DELETE` 删除；CLI 目前只有 `schedule add --targets`，没有 `schedule edit` 子命令。`targets_label` 摘要规则：空 targets → “全部设备”；1–2 项用顿号连接；超过 2 项 → “首项 等 N 台设备”。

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

1. **最高权限计划任务**：调用 `schtasks.exe /Create /TN "Lumen Lighting Daemon" /TR <命令> /SC ONLOGON /RL HIGHEST /F`（`CREATE_NO_WINDOW`）。**v0.2.5 起成功后还必须调用 `apply_task_limits()`**：`schtasks /Query /TN ... /XML` 导出任务 XML → `patch_task_xml` 改写 → 把 XML 声明的 `encoding="UTF-8"` 改为 `UTF-16` → 以 **UTF-16LE + BOM** 写入临时文件 `%TEMP%\lumen-task-<pid>.xml` → `schtasks /Create /TN "Lumen Lighting Daemon" /XML <temp> /F` 重新注册 → 删除临时文件。若改写/重新注册失败，`install` 返回明确错误并提示以管理员重跑 `lumen install`，不再静默留下 72 小时限制；成功消息更新为“无运行时长限制，失败自动重启”。仍保留 `HIGHEST` RunLevel、`ONLOGON` 触发与原 exe/config 命令行。成功登记后若检测到旧的 HKCU Run 值存在，则尝试 `run_remove` 删除并在结果中说明“已移除旧的当前用户启动项，避免重复启动”。
2. **已有任务但本次创建失败**：若 `task_query()` 查到同名任务（例如普通权限的旧任务），不写 Run 值；若存在重复 Run 值则删除；返回“保留现有任务…若需最高权限，请在管理员终端重新运行 lumen install”。
3. **普通权限回退**：直接调用 `advapi32` 的 `RegOpenKeyExW` / `RegSetValueExW` 写入 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，值名 `Lumen`、类型 `REG_SZ`、数据为上述命令行（UTF-16LE，含 NUL）；不调用 `reg.exe` 或 shell。成功返回“HKCU Run，普通权限”及“若 OpenRGB 无法识别 USB 灯光设备，请以管理员身份重新打开终端运行 `lumen install` 升级”的提示。
4. **全部失败**：返回包含 `schtasks` 失败详情（仅在输出是有效 UTF-8 时附带原文，避免中文 Windows OEM 输出乱码）、Run 写入错误与拟登记命令的错误，提示以管理员终端重试。

- **Windows 计划任务默认 72 小时运行上限（v0.2.5 修复）**：`schtasks /Create /SC ONLOGON /RL HIGHEST` 创建的任务默认包含 `<ExecutionTimeLimit>PT72H</ExecutionTimeLimit>`。连续运行满 72 小时后，任务计划程序**直接终止** Lumen（非正常退出）：不会有“收到退出指令”或 panic/崩溃/WER 记录；`last_tick`/`state.json` 停在最后一次定时动作，API 47821 不再监听；由 Lumen 拉起的 OpenRGB 可能成为孤儿进程继续运行，灯光定时停摆。任务计划程序诊断特征：`LastTaskResult=267014`（`0x41306`，任务被终止）、`ExecutionTimeLimit=PT72H`，且任务启动时间 + 72 小时正好落在最后一次成功日志与下一次应写日志之间。`patch_task_xml(xml)` 是幂等纯函数：把 `ExecutionTimeLimit`（无论 `PT72H` 是否存在）替换/插入为 `PT0S`（无限制），若缺少 `<RestartOnFailure>` 则在 `</Settings>` 前插入 `<RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure>`，并把 `StopIfGoingOnBatteries`/`DisallowStartIfOnBatteries` 的 `true` 改为 `false`；由新增单测覆盖。v0.2.5 新安装/重新注册的任务因此**无运行时长限制、失败后 1 分钟自动重启最多 3 次**。**旧任务不会因仅替换 exe 而自动更新**：需在管理员终端重跑 `lumen install`（保留既有配置）或在设置页「开机自启」关闭再启用（需管理员权限；普通权限会回退 HKCU Run）；可用 `schtasks /Query /TN "Lumen Lighting Daemon" /XML` 核对 `ExecutionTimeLimit=PT0S`、`RestartOnFailure`（`PT1M`/`Count=3`）与 `RunLevel=Highest`。**v0.2.5 现有任务的实机核对**：已用 v0.2.5 安装版执行 `lumen install --no-start`（UAC 提权重注册计划任务；现有 `config.toml` 前后哈希一致、未被改写）。重新注册后的任务 `Lumen Lighting Daemon` 实测：`ExecutionTimeLimit=PT0S`、`RestartCount=3`、`RestartInterval=PT1M`、`StopIfGoingOnBatteries=False`、`DisallowStartIfOnBatteries=False`、`MultipleInstances=IgnoreNew`、`RunLevel=Highest`、`State=Running`。清理旧 OpenRGB 孤儿进程后，通过 `Start-ScheduledTask` 正式启动：Lumen v0.2.5 与托管的 OpenRGB 子进程均运行，`LastTaskResult=267009`（`0x41301` 运行中）；启动时补齐了错过的 07:00 亮灯定时点；API status 为 `version=0.2.5`、`on=true`、`mode=auto`、`in_sync=true`、`selected=4/4`、`leds=321`、`color=#B2E6F7`、`brightness=100`。。
- **状态查询**：先 `task_query`；存在则 `installed=true`、`mechanism="Windows 计划任务（登录时触发）"`，权限由 `task_runs_highest()` 解析 `schtasks /Query /TN ... /XML` 输出的 `<RunLevel>HighestAvailable</RunLevel>`（兼容 `Highest`）判断，最高权限 `detail="已安装，使用最高权限运行"`、普通权限 `detail="已安装，使用普通权限运行"`；否则 `run_value_exists`（读取注册表值存在性）→ `installed=true`、`mechanism="Windows 当前用户启动项（HKCU Run）"`、`detail="已安装，普通权限（登录时启动到系统托盘）"`；否则未安装。设置页与 CLI 共用该判定；运行时长与失败重启策略不在 `status` 摘要中，可查任务 XML。
- **卸载**：`uninstall` 若 Run 值存在则删除；若任务存在则 `schtasks /Delete /TN ... /F`；收集错误，任何错误汇总后提示以管理员重试；两者都不存在返回“本来就不存在”；成功信息列出移除的项。`cmd_uninstall` 先按实际端口停止 Lumen，再调用卸载自启，最后打印保留的配置目录。
- 自启启动的是 `gui --minimized`，不是无界面 `daemon`：窗口正常创建后由首帧托盘工作线程 `enter_tray` 切工具窗口 → 最小化 → 隐藏，**只驻留托盘、不占任务栏、无桌面残影**（实测 `ex=0x190`、iconic、`visible=False`、WS≈1.6–3 MB），后台 API/调度随 GUI 进程启动；从托盘打开后 `worker_show` 恢复 `WS_EX_APPWINDOW`（`0x40110`），之后再点 × 仍收进托盘（切回工具窗口 `0x190`）；标题栏“—”才是普通最小化到任务栏。只在该用户登录后触发，不提供登录前服务。
- **开始菜单快捷方式（v0.2.6）**：由 `service.rs` 独立于自启路径实现；`install_start_menu_shortcut(exe, config)` 在 `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Lumen.lnk` 创建快捷方式（目标当前 `lumen.exe`、参数 `--config "<config>" gui`、工作目录为 exe 所在目录），把 `assets/lumen.ico` 写到配置目录 `lumen.ico` 并设置 `IconLocation`，描述“Lumen 机箱灯光管家”；通过临时 UTF-8 BOM PowerShell 脚本 + `WScript.Shell` COM 创建 `.lnk`（`CREATE_NO_WINDOW`）。另有 `remove_start_menu_shortcut()`、`set_start_menu_shortcut(enabled, exe, config)`、`start_menu_shortcut_installed()`；非 Windows 返回不支持错误/`false`。CLI 为 `lumen start-menu`（`on` / `off` / `status`）：`on`/`off` 创建/移除快捷方式并同步配置 `[ui] start_menu_shortcut`（在线运行中通过热重载同步 GUI 开关），`status` 打印快捷方式是否创建与配置开关。Core `set_start_menu_shortcut_at(enabled, exe, now)` 先调 `service::set_start_menu_shortcut(enabled, exe, &self.paths.config)`，成功后才保存配置并写日志“已创建开始菜单快捷方式（可在开始菜单搜索 Lumen）”/“已从开始菜单移除 Lumen 快捷方式”；失败不写配置。**未新增开始菜单单元测试**，由 CLI/实机与隔离验证覆盖。

### 9.2 Linux：systemd 用户服务

- unit 路径：`$XDG_CONFIG_HOME/systemd/user/lumen.service`，未设置则为 `~/.config/systemd/user/lumen.service`。
- unit 文本：`[Unit] Description=Lumen case lighting scheduler`、`After=graphical-session.target`；`[Service] Type=simple`、`ExecStart=<autostart_command_line>`（`gui --minimized`）、`Restart=on-failure`、`RestartSec=3`；`[Install] WantedBy=default.target`。
- 安装：写 unit → `systemctl --user daemon-reload` → `systemctl --user enable --now lumen.service`；失败提示确认 systemd 用户会话。卸载：`systemctl --user disable --now lumen.service` → 删除 unit → `daemon-reload`。
- 注意：Linux 下 `lumen install --no-start` 仍会调用 systemd 的 `enable --now`，服务仍会启动；`--no-start` 只跳过 Lumen 自身再次派生进程。

### 9.3 `lumen install` 与 `--no-start`

`cmd_install` 流程：互斥检查（`--demo` 与 `--openrgb-path`）→ 读取现有配置或默认配置 → 应用 `--openrgb-path`（校验文件存在、规范化绝对路径、设置 kind/manage_server/executable）或 `--demo`（kind=mock）→ 新配置需要 OpenRGB 且未托管时自动搜索可执行文件，找不到报错；已有配置且托管但 executable 为空时尝试补全 → 校验并在变化时原子保存 → 安装自启 → 除非 `--no-start` 否则 `ensure_background(..., minimized=true)`（已有实例复用；配置修改在约 1 秒内热重载）→ 打印后端类型与提示。没有打开浏览器的步骤，也没有 `--no-open` 参数。

## 10. 测试策略与验证边界

`cargo test` 运行各模块单元测试与 `tests/e2e.rs` 集成测试：

- **单元测试（当前 69 个，全部通过）**：
  - 定时引擎：默认跨夜、睡眠补齐、仅工作日规则周末保持熄灭与周一恢复、无规则默认点亮、同分钟熄灭优先、事件键名称不变/动作变化、解析与规范化、重复星期拒绝；`targets` 匹配设备名/`厂商 名称` 通配符、空 targets=全部；`build_schedule` 校验并规范化 targets（排序、重复/空/超长/超过 64 项拒绝）；`evaluate_for_device` 只取适用规则、无适用规则默认点亮。
  - 配置：默认配置 TOML 往返、内置 `EXAMPLE_TOML` 校验、非法颜色/亮度/时间/重名/空星期拒绝、通配符、颜色缩放、日期序列化；默认只接管主板/机箱等六类（显卡、内存、键盘、手柄不接管）；`device_settings` 的 `enabled` 强制纳入/排除、自定义方案与通配符匹配；重复 key、空 key/类别、非法颜色或亮度（含 `mode=inherit/off`）被拒绝；`device_settings` 序列化往返。
  - 核心状态机（Mock + 临时目录）：自动/手动切换与真实到点恢复、toggle、恢复自动、规则新增/编辑/启停/删除不误清手动接管且不伪装成到点、新增已过去的规则不会翻转手动熄灭且次日真实到点才结束、非法/重复规则无副作用、亮度/颜色持久化与熄灭时不重写、空文件忽略、连续两次相同哈希才热重载、坏配置保留旧值并修复恢复、状态往返与状态 JSON 结构；**定向定时与编辑**（全局 23:30 Off + 仅针对风扇的 22:30 Off：到 22:30 仅风扇 `auto_on/desired_on=false`、主板仍亮、汇总 `on=true`、25 颗总 LED 中仅写非熄设备；`update_schedule_at` 改名/改 targets 为仅主板后风扇恢复亮、主板目标灭、配置落盘、`schedules[].targets` 更新；随后手动关灯使全部受接管设备 `desired_on=false`、`mode=manual`；手动期间再编辑规则仍保持 override；恢复自动后按定向规则主板亮/风扇灭；重名（与其他规则同名）与越界下标被拒绝且原规则不变）；逐台接管内存条、设自定义 `#FF8800/55%`、切到保持熄灭、取消风扇接管，验证状态字段、配置落盘、全局颜色/亮度不变、日志走“设备接管范围/独立灯光方案已更新”而非“切换灯光后端”。
  - OpenRGB 后端：内置 `FakeServer`（真实 TCP 套接字的假 SDK 服务端；v0.2.1 起默认 `active_mode=0`，覆盖首次切换到 Direct 的路径）验证帧，覆盖控制器/模式解析（含 `active_mode`）、只读 discover 不写硬件、Direct 选择与逐灯缩放、设备亮度拉满、熄灭写全黑、无 Direct 时回退逐灯模式、无可控模式时报设备名且不写任何模式/LED、include/exclude 仅写选中设备、连接失败错误；v0.2.1 新增 `already_active_direct_without_brightness_skips_redundant_mode_write` 验证已处于无亮度字段的目标 Direct 时跳过 `UpdateMode`、只写 LED，带亮度字段时仍发送 `UpdateMode`。
  - OpenRGB 托管：本机地址判断、默认关闭、远程主机不拉起并报错去重、缺失可执行文件只报告一次且不启动、健康时不拉起、指数退避序列等。
  - 本地 API：`host_allowed` 仅允许回环 Host 与实际端口、`allowed_origins` 仅回环源等。
  - 其他：Mock 后端（默认只接管主板与机箱风扇 72 LED、内存条显式纳入并自定义、`include` 在白名单时清空 `include_kinds`、显式 `enabled=false` 排除默认设备、无接管时报错）、自启命令行引号与 `gui --minimized`、自启状态返回、HTTP 客户端响应解析（Content-Length/chunked/错误/不可用/溢出保护）、`GuiSignals` 一次性 show 与粘性 quit、Windows 标准句柄分离安全性；v0.2.5 新增任务 XML 测试 `task_xml_removes_72h_limit_and_adds_restart_on_failure`（PT72H→PT0S、加入 RestartOnFailure 1 分钟×3 次、电池策略 false、幂等）与 `task_xml_inserts_settings_when_execution_limit_is_missing`（缺少 ExecutionTimeLimit 时在 Settings 内插入）；v0.2.6 新增 `hide_tray_icon_setting_persists_and_does_not_change_lighting`（设置隐藏/恢复图标会持久化到 `config.toml`，`status_json` 顶层 `hide_tray_icon` 同步变化，且不改变灯光状态/不触发重写）；开始菜单快捷方式未新增单元测试（service 任务 XML 测试仍为 10 个），由 CLI/实机与隔离验证覆盖等。
- **集成测试（当前 7 个，`tests/e2e.rs`；v0.2.6 上全部通过）**：只使用 Mock 后端、`target/test-tmp` 下独立临时目录与随机端口。前 6 个以**无界面 `lumen daemon`** 运行，覆盖健康检查与状态、on/off/auto/brightness/color 与持久化、CLI schedule CRUD 及离线/在线路径、配置热重载（有效/坏配置/空文件/修复恢复）、HTTP 端点及校验（含无界面模式下 `/api/gui/show` 返回 409）、`stop` 停止并释放端口等，每个 daemon 由 Drop guard 兜底关闭。第 7 个测试用库 API 直接驱动 `spawn_gui_backend + GuiSignals + Mock Core`（**不创建窗口/托盘**），验证 GUI 模式的 `/api/gui/show` 一次性信号、Host/Origin/Sec-Fetch-Site 防护（含 CLI 与同源请求不被误伤），以及 `/api/shutdown` 后后台线程无需 GUI 循环也能自行退出并释放端口。**不调用 `install`/`uninstall`，不创建原生窗口，不触碰真实硬件。**

### 验证边界（诚实说明）

- OpenRGB 线协议既有内置 **Fake OpenRGB server** 自动测试，也已在当前真实部署环境完成真实 OpenRGB 托管、主板/显卡/内存写入与机箱 ARGB 灯区修复验证（见下）；**其它 OpenRGB 版本、其它主板/机箱/内存条与更多真实 RGB 硬件的完整兼容性未验证**。
  - **真实部署环境已验证的事实（v0.2.1 实机部署）**：当前为两条 RGB DDR5 内存条；OpenRGB 1.1 便携版位于 `%LOCALAPPDATA%\Programs\OpenRGB\OpenRGB.exe`，由 Lumen 以管理员权限托管 `OpenRGB.exe --server`（不带 `--no-gui`）。安装 PawnIO 2.2.0 并重启 OpenRGB 后共枚举 **6 台设备**：主板、独立显卡、两条 `ENE DRAM` 内存（每条 8 颗 LED）、键盘、手柄。默认六类策略仍只接管主板；用户通过设备页真实点击打开显卡接管并重启保留，配置 `[[backend.device_settings]]` 写入 `key = "ENE DRAM"`、`enabled = true`、`mode = "inherit"` 同时接管两条同名内存条。**v0.2.1 实际部署运行结果**：`version=0.2.1`、`on=true`、`mode=auto`、`in_sync=true`；启动约 12 秒时已发现并选中 **4/4 台**（主板 + 独立显卡 + 两条 ENE DRAM），共 **321 颗 LED**（主板 301 + 显卡 4 + 内存 16），均 `scheme=inherit`、当前全局颜色 `#B2E6F7`、亮度按用户设置为 **100%**；键盘与手柄随后热插拔发现、未接管（最终枚举 6 台、选中 4 台）。此前已用 `lumen off` / `lumen auto` 验证真实写入；主板三个 `Addressable RGB Header` 原被报告 0 颗 LED，经 OpenRGB ResizeZone 各设 100 后主板为 301 颗（1+100+100+100），`lumen off` 写黑后用户确认机箱灯正常熄灭，OpenRGB 重启后灯区长度仍为 100/100/100。隔离无界面测试实例连接真实 OpenRGB，对真实主板应用独立自定义方案 `#FF8800 · 60%` 并成功同步（`scheme=custom, scheme_color=#FF8800, scheme_brightness=60, in_sync=true`），随后恢复全局；当前正式实例为 `#B2E6F7`、亮度 100%。正式实例本地 API（v0.2.0 实测）已验证 POST 新增定向 `ENE DRAM` 规则（`targets`/`targets_label` 正确）、PUT 编辑已有规则（改名/时间/星期/启停/多 targets）成功、DELETE 删除后恢复原 2 条规则且 `in_sync=true`，测试规则已清理、无残留。**闪烁修复口径**：每 60 秒只读巡检、已处于无亮度目标 Direct 时跳过重复 `UpdateMode` 的修复已通过单测并部署到 v0.2.1；实际观感是否完全消除仍待用户实机观察确认，不写成已验证“不再闪”。**尚未验证**其它内存品牌/型号、键盘/手柄接管写入、显卡独立自定义方案、设置页按钮的真实鼠标点击、其它硬件/OpenRGB 版本。
  - **v0.2.6 隐藏托盘图标、开始菜单快捷方式与恢复修复（native-ui 隔离 Mock + 实机验证）**：隔离 Mock v0.2.6：`[ui] hide_tray_icon=true` + `gui --minimized` 启动 → 进程存活、`/api/health` ok、`/api/status` 的 `hide_tray_icon=true`、窗口 `visible=False`、`iconic=True`、不弹窗、WS≈3.4 MB（隔离 Mock 该次测量；隐藏/最小化常规口径约 1.6–3 MB）；隐藏状态下 `lumen open`/API show 显示窗口（`iconic=False`、`visible=True`、`ex=0x40110`），`WM_CLOSE` 后 `visible=False`、`iconic=True`、`ex=0x190`、进程存活、WS≈3 MB；改回 `false` 热重载恢复；设置页「托盘与后台」卡片两种状态截图确认（临时探针截图，最终源码已还原）。**最终 v0.2.6 安装版（哈希 `efc1864e…`）经计划任务启动**：任务 `Running`、`ExecutionTimeLimit=PT0S`、`LastTaskResult=267009`，Lumen 与托管的 OpenRGB 子进程均运行；`/api/status` 为 `version=0.2.6`、`on=true`、`mode=auto`、`in_sync=true`、`selected=4/4`、`leds=321`、`hide_tray_icon=false`、`start_menu_shortcut=true`。**开始菜单**：`lumen start-menu on` 成功创建 `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Lumen.lnk`（2,276 字节）；经 WScript.Shell 读取校验 `TargetPath` 为当前 `lumen.exe`、`Arguments` 为 `--config "...\Roaming\Lumen\config.toml" gui`、`WorkingDirectory` 为 Lumen 程序目录、`IconLocation` 指向 `...\Roaming\Lumen\lumen.ico,0`（图标文件 13,526 字节，内置多尺寸 ICO）、`Description` 为“Lumen 机箱灯光管家”；配置 `[ui] start_menu_shortcut` 自动保存并热重载，`status` 为 true，`lumen start-menu status` 输出“开始菜单快捷方式：已创建；配置开关：开启”。未实际打开开始菜单搜索界面截图；快捷方式位于用户开始菜单 Programs 根目录（Windows 搜索会索引该位置）。**托盘隐藏/恢复实机语义**：相同二进制代码经隔离 debug 验证，任务式 `gui --minimized` 启动隐藏 → `lumen open` 正常显示（`iconic=False`、`ex=0x40110`、rect=1642×1136）→ `WM_CLOSE` 收后台（`visible=False`、`iconic=True`、`ex=0x190`）→ 再 open 正常 → 再 close 正常；`hide_tray_icon=true` 热重载后同样能 open/close、进程存活、`lumen stop` 正常退出。**恢复稳定性修复**：`worker_show` 不再从工作线程调用 `ctx.send_viewport_cmd`，改为原生 `show_and_focus` + `restore_request` 握手由 UI 线程发送 `ViewportCommand`；实测任务式启动后反复 open/close 正常，无窗口停住/关闭无响应。设置页四张卡片（开机自启/托盘与后台/开始菜单/运行环境）经截图确认无溢出、两态徽标/开关/状态行正确；真实鼠标点击开关未由自动化执行，lead 已通过 CLI/配置热重载验证真实创建/开关同步。
  - **Windows 计划任务 / Linux systemd 的验证边界**：自动化测试不调用 `install`/`uninstall`。正式安装的计划任务为 `Lumen Lighting Daemon`（`State=Ready`、`Principal.RunLevel=Highest`，动作 `lumen.exe --config ... gui --minimized`），HKCU Run 中无 `Lumen` 值（旧值已自动移除）。**v0.2.1 实际部署后 `lumen status` 自启行实测显示** `Windows 计划任务（登录时触发） · 已安装，使用最高权限运行`，证明 `service.rs` 改为读取任务 XML `<RunLevel>HighestAvailable</RunLevel>`（兼容 `Highest`）判断最高权限的修复生效；设置页与 CLI 共用该判定。**v0.2.5 修复 Windows 计划任务默认 72 小时运行上限**：`patch_task_xml` 把 `ExecutionTimeLimit` 改为 `PT0S`、加入 `RestartOnFailure`（1 分钟×3 次）、关闭电池停止/禁止启动标志，`apply_task_limits` 用 `schtasks /Query /XML` 导出→改写→UTF-16LE+BOM 临时文件→`schtasks /Create /XML /F` 重新注册→删除临时文件；失败会明确报错。旧任务仅替换 exe 不会更新，须管理员运行 `lumen install` 或设置页关闭再启用开机自启重新注册。新增 2 个单元测试覆盖。**现有任务实机核对**：已用 v0.2.5 安装版执行 `lumen install --no-start`（UAC 提权重注册计划任务；现有 `config.toml` 前后哈希一致、未被改写）。重新注册后的任务 `Lumen Lighting Daemon` 实测：`ExecutionTimeLimit=PT0S`、`RestartCount=3`、`RestartInterval=PT1M`、`StopIfGoingOnBatteries=False`、`DisallowStartIfOnBatteries=False`、`MultipleInstances=IgnoreNew`、`RunLevel=Highest`、`State=Running`。清理旧 OpenRGB 孤儿进程后，通过 `Start-ScheduledTask` 正式启动：Lumen v0.2.5 与托管的 OpenRGB 子进程均运行，`LastTaskResult=267009`（`0x41301` 运行中）；启动时补齐了错过的 07:00 亮灯定时点；API status 为 `version=0.2.5`、`on=true`、`mode=auto`、`in_sync=true`、`selected=4/4`、`leds=321`、`color=#B2E6F7`、`brightness=100`。。**登录自动触发仍未通过注销/重登实测**；HKCU Run 普通权限回退此前在 `%LOCALAPPDATA%` 副本人工烟测通过；Linux systemd 用户服务未验证。
  - **原生 GUI / 托盘已在实机验证的事实**：窗口真实启动，`docs/screenshot-native.png` 保留为真实 OpenRGB 后端示意图（深色主题、OpenRGB SDK 已连接、真实设备、默认仅接管主板 1/2 台；截图为旧版四页面导航，不是临时 v0.1.0 文案构建的截图）；窗口、中文字体与五个页面的基础布局正常。**v0.2.4 收托盘消除残影与窗口句柄修复（隔离 Mock 实例调试实测）**：正常启动 `gui` → `iconic=False visible=True ex=0x40110 rect=1642×1136` → `WM_CLOSE`（点 ×）后 `alive=True iconic=True visible=False ex=0x190 rect=237×39`（已隐藏，无桌面残影）、WS≈3 MB、CPU≈0 s/3 s → `lumen open` 恢复 `iconic=False visible=True ex=0x40110 rect=1642×1136` 正常显示 → 再次 `WM_CLOSE` 又回到 `iconic=True visible=False ex=0x190` → `lumen stop` 后进程退出（`alive=False`）。`gui --minimized` 启动执行同样的 `enter_tray`（工具窗口 → 最小化 → 隐藏）：`iconic=True`、`visible=False`、`ex=0x190`、WS≈3 MB；`open` 后 `ex=0x40110` 正常显示；再关闭回到 `iconic=True visible=False ex=0x190`；`stop` 后退出。标题栏“—”按钮是系统普通最小化到任务栏（保留任务栏按钮/Alt+Tab），与 × 收进托盘通知区不同。工作线程通过首帧缓存 HWND（`raw-window-handle` 0.6）操作原生窗口，不再枚举最小化窗口；实际鼠标点击与重启后用户体验仍以实机为准。最小化/托盘时暂停约 250 ms 定时重绘，关闭收托盘后约 120 ms 回收工作集。`/api/gui/show`、`lumen open`、托盘隐藏状态下 `/api/shutdown` 干净退出并释放端口均已验证；GUI 运行期间用 CLI 改颜色/亮度、开关、恢复自动、新增定时均写入同一个 Core 并出现在日志。**新「设备」页验证边界**：设备卡片、接管 Toggle、三种方案分段按钮、自定义颜色/亮度编辑器与「应用方案/取消」布局已在隔离 Mock 测试实例中渲染检查（`docs/screenshot-devices.png` 为其中的设备卡片示意，状态为测试数据）；真实 OpenRGB 的逐台接管/独立方案底层链路由 69 个单元测试、上述真实主板自定义方案测试，以及用户通过界面真实点击打开独立显卡接管、重启后保留配置并与主板一起按全局颜色点亮验证。**v0.2.0 新增界面（沿用至 v0.2.4）**：规则编辑按钮/多选适用设备选择器、离线/未知 target 警示行，以及 HSV 调色盘（色轮/明度/实时 HEX 预览/收起不绘制）已集成到最终 `src/gui.rs`；其下层 targets 校验/匹配、`update_schedule_at`、每设备求值与手动覆盖逻辑由单元测试覆盖，native-ui 在隔离 Mock 实例验证了布局与交互（临时构建截图显示 v0.1.0 文案，不作为正式截图引用），真实 GUI 用户确认 ARGB 关灯正常。**v0.2.1 设置页**：第 5 个导航项「设置」（齿轮图标）含「开机自启」与「运行环境」两张卡片；布局及已启用/未启用两种样式由 native-ui 在隔离 Mock 实例验证（`target/gui-settings-nu-1.png` 等为临时验证截图，不作为正式发布截图引用）。**设置页「启用开机自启 / 关闭开机自启」按钮的真实鼠标点击尚未实测**；底层 service 安装/卸载与 CLI 先前已烟测，v0.2.1 实机 `lumen status` 已验证最高权限显示，设置页将显示最高权限。**我方自动化 CUA 授权超时，未完成真实鼠标逐项点击**新设备页的 Toggle、色块、输入框、滑块与「应用方案」按钮；托盘菜单/图标点击与 rfd 文件选择框同样未逐项通过真实鼠标验证（v0.2.4 关闭/恢复/退出流程通过隔离 Mock 的 `WM_CLOSE`/`lumen open`/`lumen stop` 调试实测）。GUI 没有自动化像素/截图回归测试，集成测试不创建窗口。
- 开发环境注意：在受限策略下，源码目录等受限位置构建的未签名原生程序写入 `%APPDATA%` 或注册表可能被拒绝；把 exe 复制到 `%LOCALAPPDATA%\Programs\Lumen` 运行是已验证可用的方式，也是内置测试把临时目录放在 `target/test-tmp` 的原因之一。

## 11. 已知限制

- 每台被接管设备只支持**单一静态颜色**（可跟随全局、独立自定义颜色/亮度，或在全局开灯时保持熄灭）+ 软件亮度 + 按设备定向的定时/手动 on/off；**不支持**硬件灯效、音乐律动、多区渐变、逐 LED 图案或同一设备内多色。应用时会把被接管设备切到 Direct（或逐灯）模式，可能覆盖厂商软件当前灯效。调色盘拖动只更新预览/HEX，需显式应用；规则 `targets` 按名称/通配符匹配，无法区分同名设备（两条 `ENE DRAM` 同时生效），也不支持按 OpenRGB 控制器下标指定规则目标。
- “关闭”是写全黑，不是切断主板 5V ARGB 供电或电源；待机供电、设备固件行为与厂商软件抢占不在 Lumen 控制范围。**ARGB 灯区 LED 数量的边界**：Lumen 只写 OpenRGB 实际报告的 LED；若 ARGB 接口报告 0 颗，需在 OpenRGB 中 Resize Zones（本次三个接口各 100、上限 500），Lumen 当前不自动猜测、不发送 ResizeZone，也不提供独立的灯带长度配置字段；OpenRGB 重置后需重新调整。
- **内存灯（ENE DRAM 等）** 依赖 OpenRGB 支持、管理员权限与第三方 PawnIO；本机两条 RGB DDR5 内存条已验证，其它品牌/型号不保证。PawnIO 不是 Lumen 自带或自动安装的组件，需从官方来源安装/卸载。
- 使用系统本地时间，没有时区/夏令时专用处理；系统时间错误会直接影响定时。
- 未接入系统睡眠/唤醒通知；调度以 300 ms 轮询，睡眠期间不执行，唤醒/启动后按最近一次已发生触发一次补齐。
- 仅内置 OpenRGB 与 Mock 两种后端；不直接驱动 USB/SMBus/EC 或厂商私有 SDK。OpenRGB 必须支持设备且设备需有 Direct 或带逐灯标志的模式；否则只能在 `exclude` 中排除。
- `manage_server` 仅支持本机 OpenRGB；远程 SDK Server 需自行保持运行；Lumen 不安装 OpenRGB 或其驱动。
- 退出/卸载 Lumen 不结束托管的 OpenRGB 进程，需要时手动退出；切换后端或热重载改后端时会结束当前 supervisor 自己拉起的旧 OpenRGB，但不会结束外部启动的进程。
- 原生窗口/托盘是 Windows 主要路径；Linux/macOS 下托盘与窗口显示/隐藏部分依赖 egui 视口指令（非 Windows 的 Win32 显示/关闭辅助为空操作），未做与 Windows 等价的完整验证；字体缺失时中文可能显示为方块。
- UI 已支持新增/编辑/启停/删除规则，并新增「设置」页管理开机自启（优先 HIGHEST 计划任务、失败回退 HKCU Run）、托盘与后台（v0.2.6 可隐藏/恢复系统托盘图标）、开始菜单（v0.2.6 可创建/移除快捷方式）及查看运行环境/版本；但仍不提供规则排序、按控制器下标指定目标、或独立的最小化/主题持久化设置页；主题手动切换只在本次运行内生效。
- 当前真实部署（v0.2.1 实机实测）已验证 OpenRGB 1.1 托管、6 台设备枚举（主板、独立显卡、两条 ENE DRAM、键盘、手柄）、默认仅接管主板、界面接管独立显卡并重启保留、同名 ENE DRAM 同时接管、启动约 12 秒时 4/4 台共 321 颗 LED 真实写入（`version=0.2.1`、`on=true`、`mode=auto`、`in_sync=true`、`#B2E6F7`、亮度 100%）、正式实例本地 API 的 POST/PUT/DELETE 定向规则编辑与清理（v0.2.0 实测）、主板真实自定义方案、ARGB 灯区 ResizeZone 后的 301 颗 LED 全黑与机箱灯熄灭、CLI status 最高权限显示，以及收托盘后的 CPU/工作集优化。**v0.2.4 收托盘行为与残影修复**：右上角 × 收进系统托盘通知区（`WS_EX_TOOLWINDOW` + `SW_MINIMIZE` → `SW_HIDE`），任务栏与 Alt+Tab 不显示、桌面左下角 237×39 标题栏残影也消除；标题栏“—”才是普通最小化到任务栏；保留 v0.2.2 的 HWND 缓存根因修复。关闭→托盘（`visible=False`、`iconic=True`、`ex=0x190`、WS≈1.6–3 MB、CPU 0 s/3 s）→`lumen open` 恢复（`visible=True`、`ex=0x40110`、rect=1642×1136）→再关闭→`lumen stop` 退出（`alive=False`）已在隔离 Mock 调试实测；实际鼠标点击与重启后用户体验仍以实机为准。**v0.2.5 修复 Windows 计划任务 72 小时运行上限**：新注册任务 `ExecutionTimeLimit=PT0S`、`RestartOnFailure` 1 分钟×3 次、电池策略关闭，避免连续运行三天被任务计划程序直接终止；旧任务须管理员重跑 `lumen install` 或设置页关闭再启用重新注册；现有任务实机核对见第 10 节。**v0.2.6 新增隐藏系统托盘图标、开始菜单快捷方式与恢复稳定性修复**：设置页「托盘与后台」开关可隐藏/恢复通知区图标（`[ui] hide_tray_icon`，默认 false，持久化并支持热重载），隐藏后程序继续后台运行、定时/灯光守护正常；点 × 仍收后台，`lumen open`/再次打开 Lumen 唤出窗口，`lumen stop`/`/api/shutdown` 退出；「开始菜单」开关可创建/移除带内置 Lumen 图标的快捷方式（`[ui] start_menu_shortcut`，默认 false），CLI `lumen start-menu`（`on` / `off` / `status`）也可管理。修复 `worker_show` 从工作线程调用 `ctx.send_viewport_cmd` 可能导致恢复后关闭/设置信号无人处理的问题（改用 `restore_request` 由 UI 线程同步状态，`visible_flag=true` 保持 250 ms 轻量刷新）。实机最终安装版经计划任务启动并核对开始菜单快捷方式（`lumen start-menu on` 创建 `Lumen.lnk`，字段校验正确）、API 状态与隔离/实机 open/close 反复流程；真实安装版开关鼠标点击未由自动化执行，lead 已通过 CLI/配置热重载验证真实创建/开关同步。**闪烁修复已部署，但实际机箱观感是否完全消除仍待用户确认**；**尚未逐项验证**：设置页按钮的真实鼠标点击、其它内存/设备兼容性、真实显卡的独立自定义方案、更广泛的真实鼠标逐项点击（调色盘/规则编辑/多选及设置页布局已由 native-ui 隔离 Mock 验证）、注销重登后计划任务自动触发、Linux systemd 安装。请先在演示模式确认定向规则、设备方案与调色盘，再在目标机器上逐步验证。当前版本 `0.2.6`，许可 MIT（见仓库 `LICENSE`）。
