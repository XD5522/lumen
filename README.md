# Lumen · 机箱灯光管家（原生桌面版）

简体中文 | [English](README.en.md)

Lumen 是一个用 **Rust** 编写的原生桌面机箱灯光小工具：通过 **OpenRGB SDK** 控制主板/机箱灯光，提供主板厂商软件通常没有的**可靠定时关闭/打开灯光**，以及手动的点亮、熄灭、亮度与颜色调节。默认只接管机箱/主板类灯光；显卡、内存、键盘、手柄等其他设备可在软件里逐台打开接管，并为每台接管设备设置独立的静态颜色、亮度或“保持熄灭”。

一个 `lumen.exe` 同时包含**原生桌面窗口、系统托盘、调度与状态机、本地 API、OpenRGB 托管和开机自启安装**。直接运行就会打开 WinUI 3 / Fluent 风格的原生窗口；关闭窗口后收进系统托盘继续工作，不需要浏览器、不需要命令行、也不需要任何 `.bat` / `.ps1` 脚本。

> 当前版本 `0.1.0`，许可 MIT（见 [LICENSE](LICENSE)）。实现细节见 [docs/DESIGN.md](docs/DESIGN.md)，带注释的配置示例见 [config.example.toml](config.example.toml)。

![原生窗口概览（真实 OpenRGB 后端，默认只接管主板）](docs/screenshot-native.png)

*原生窗口概览（真实 OpenRGB 后端）：OpenRGB SDK 已连接，默认只接管主板类设备（截图中已枚举 2 台设备，仅接管 1 台、1 颗 LED），其余设备不写入。左侧导航为概览 / 定时 / 设备 / 日志。*


## 核心特性

- **原生桌面窗口 + 系统托盘**：基于 `eframe/egui 0.31` 自绘 WinUI 3 / Fluent 风格界面，`tray-icon` 提供托盘图标与菜单，`rfd` 提供系统文件选择框。不打开浏览器，没有内置 WebView，也不用命令行才能操作。
- **单文件下载即用**：GitHub Release 页面提供 Windows x64 单文件 `Lumen-v0.1.0-windows-x64.exe`，保存后双击即可运行；源码构建得到的是同一个 `lumen.exe`，功能一致。
- **默认只接管机箱/主板类，其他设备逐台可选**：默认类别为 `主板 / 机箱 / 机箱风扇 / 灯带 / 电源 / 散热器`；显卡、内存、键盘、鼠标、手柄等仍显示在设备列表但默认不写入。可在界面「设备」页逐台打开接管，或写入 `[[backend.device_settings]]`。
- **每台设备可选灯光方案**：已接管设备可选「跟随全局」（使用全局颜色/亮度）、「自定义」（本设备独立颜色与 1–100 亮度）或「保持熄灭」（全局开灯时也保持全黑）；全局关灯或手动关灯时所有接管设备统一熄灭。单台设备的方案不影响全局或其他设备。
- **可靠定时**：按系统本地时间、按星期循环的点亮/熄灭规则；补齐睡眠/关机期间错过的定时点，同分钟冲突熄灭优先。
- **真正到点才结束手动接管**：手动开关与自动目标不同时进入手动接管；之后无论怎样新增、修改、启停或删除定时规则，都不会误清除手动接管，直到下一个定时点**真实到达**（或执行 `lumen auto` / 托盘「恢复自动」）。
- **单个可执行文件常驻**：原生界面、系统托盘、调度循环、OpenRGB 托管、本地 API 都在同一个 exe 与同一进程内（本地 API 使用后台线程），无需额外运行时或脚本。
- **开机自启双路径（Windows）**：优先注册**最高权限登录计划任务** `Lumen Lighting Daemon`；普通权限下自动回退到当前用户 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 的 `Lumen` 启动项（直接 Win32 注册表 API）。登录后静默启动到系统托盘；Linux 使用 systemd 用户服务。
- **OpenRGB 托管**：在管理员终端运行 `lumen install --openrgb-path <OpenRGB.exe 完整路径>`，或在界面中选择 `OpenRGB.exe` 后，Lumen 会在后台自动拉起 `OpenRGB.exe --server` 并守护，无需手动启动 OpenRGB。
- **Mock 演示模式**：首次直接运行 `lumen.exe` 且没有配置时，自动创建 Mock 演示配置并打开窗口，不控制真实硬件。演示后端有三台设备：主板（24 LED）与机箱风扇（48 LED）默认接管（共 72 LED），内存条（10 LED）默认不接管但可在「设备」页单独开启；可随时在界面中切到 OpenRGB 或切回演示。
- **高级命令行**：`lumen status`、`lumen on/off`、`lumen schedule ...` 等命令通过本机内部 API 操作同一个运行实例；日常使用不需要敲命令。

## 工作方式与前置条件

```text
┌──────────────────── lumen.exe（界面进程，单实例）────────────────────┐
│  主线程：eframe/egui 原生窗口 + tray-icon 托盘 + rfd 文件选择          │
│            │ 读写（短时间持锁，只取只读快照）                          │
│            ▼                                                          │
│      Arc<Mutex<Core>>  ◄──────►  lumen-api 后台线程（tokio）           │
│                                   ├─ 本地 HTTP API（仅 127.0.0.1）     │
│                                   └─ 300 ms 调度循环 + 状态机          │
│                                          │                            │
│                     ┌────────────────────┴──────────────┐             │
│                     ▼                                   ▼             │
│            OpenRGB SDK TCP 127.0.0.1:6742          Mock 演示设备       │
│                     │                                                 │
│               OpenRGB.exe --server（由 Lumen 拉起/守护）      │
│                     ▼                                                 │
│               主板 / 机箱 RGB 设备                                    │
└───────────────────────────────────────────────────────────────────────┘
        ▲ 本地 HTTP API（仅回环）                          ▲
   CLI（lumen status/on/schedule…）              托盘菜单 / /api/gui/show
  配置文件目录（默认 %APPDATA%\Lumen）：config.toml、state.json、daemon.log
```

运行前需要了解：

1. **OpenRGB 需要单独安装**（Lumen 不捆绑 OpenRGB、驱动或设备数据库）。默认连接 `127.0.0.1:6742`。请先在 OpenRGB 中确认它能识别你的主板/机箱灯光控制器（例如主板上的 ARGB 控制器及机箱灯光）；实际支持情况取决于 OpenRGB 版本与硬件/固件。当前真实部署环境使用 OpenRGB 1.1 便携版 `%LOCALAPPDATA%\Programs\OpenRGB\OpenRGB.exe`。
2. **两种方式接入真实硬件**：
   - 在**管理员终端**运行 `lumen install --openrgb-path "C:\OpenRGB\OpenRGB.exe"`：写入真实后端配置、安装最高权限登录自启，并立即驻留系统托盘；这是推荐方式。
   - 直接运行 `lumen.exe`，在原生窗口中选择 `OpenRGB.exe`：界面会把后端切换为 OpenRGB、写入可执行文件路径并托管 OpenRGB；但**不会自动安装开机自启**，需要登录自启仍要运行 `install`。
3. 托管后**不需要手动启动 OpenRGB**：Lumen 在连接失败时自动拉起 `OpenRGB.exe --server` 并守护。也可以设置 `backend.manage_server = false` 自行以 SDK Server 模式运行；远程 OpenRGB 不托管，需要自己保持运行。
4. 构建需要支持 Rust 2024 edition 的稳定工具链（`cargo` / `rustc`）；运行已编译的 `lumen.exe` 不需要 Rust。Windows 是主要路径；Linux 通过 systemd 用户服务随图形会话启动到托盘。

### 重要边界（请先读）

- **“关闭灯光”= 软件熄灯**：Lumen 把选中设备的所有 LED 写成 RGB `[0, 0, 0]`（全黑）。这**不是**切断主板 5V ARGB 供电、电源供电或整机电源；设备仍可能通电待机。
- **不能保证控光的场景**：OpenRGB 没有识别到设备；设备没有 `Direct` 或带逐灯（Per-LED）颜色的模式；BIOS、主板厂商灯控软件、其它 RGB 程序或固件重新抢占了控制器。遇到这些情况，Lumen 可能报错、灯光不变或被其它软件改回。
- **每台设备是单一静态颜色，不支持逐灯/分区/动态效果**：每台被接管设备的所有 LED 使用同一颜色（可跟随全局，或自定义为该设备自己的颜色与 1–100 软件亮度，或保持熄灭）；应用时会把设备切到 `Direct`（或可逐灯的模式）。不支持硬件灯效、音乐律动、多区渐变、逐 LED 图案或同一设备内多色。
- **已在实际部署环境验证的范围**：当前环境用 OpenRGB 1.1 便携版（`%LOCALAPPDATA%\Programs\OpenRGB\OpenRGB.exe`），由 Lumen 自动托管 `OpenRGB.exe --server` 稳定运行；OpenRGB 识别到主板、显卡、键盘、手柄四类设备（具体型号不公开）。默认类别策略只接管其中的主板；验证中通过设备页把一块显卡打开接管（重启后保留配置），当前选中主板 + 显卡，共 5 颗 LED，均跟随全局 `#4FC3F7 · 80%`、`in_sync=true`，键盘与手柄未接管。已用 `lumen off` / `lumen auto` 验证真实写入路径；隔离实例对真实主板应用独立自定义 `#FF8800 · 60%` 并成功同步，随后由正式实例恢复全局 `#4FC3F7 · 80%`。**真实键盘/手柄接管写入、显卡独立自定义方案、以及设备页全部控件的真实鼠标逐项点击尚未验证**；管理员 HIGHEST 计划任务已成功注册（Ready / Highest），但未注销重登实测触发；Linux systemd 未验证。详见[开发与测试](#开发与测试)。

## 快速开始

### 1. 直接下载运行（推荐给普通用户）

在 [GitHub Releases v0.1.0](https://github.com/XD5522/lumen/releases/tag/v0.1.0) 页面下载 `Lumen-v0.1.0-windows-x64.exe`（直链：[Lumen-v0.1.0-windows-x64.exe](https://github.com/XD5522/lumen/releases/download/v0.1.0/Lumen-v0.1.0-windows-x64.exe)，仓库源码：[XD5522/lumen](https://github.com/XD5522/lumen)）：

- **单文件、双击即运行**：保存后直接双击，不需要安装程序或任何运行时。首次运行且没有配置时，会自动创建 Mock 演示配置并打开原生窗口，不控制真实硬件。
- **需要真实控光请另装 OpenRGB**，然后在原生窗口的「设备」页选择 `OpenRGB.exe`，或以管理员终端运行 `install --openrgb-path "C:\OpenRGB\OpenRGB.exe"` 安装开机自启（见下文）。
- 本次 `v0.1.0` Windows x64 release 产物为 12,308,480 字节，SHA-256：`9022bbfcc3b447d6baef970f05e858b9281044b4937c2f4571ac654237f3d25e`。仓库内 [dist/lumen.exe](dist/lumen.exe) 与本次 release 构建哈希一致；Release 资产文件名带上版本与平台。
- **下载版与源码构建版的关系**：Release 文件就是执行 `cargo build --release` 得到的单个 `lumen.exe`，功能完全相同；下载版不需要 Rust 工具链。Release 资产与 `SHA256SUMS.txt` 一并发布在 [v0.1.0 Release](https://github.com/XD5522/lumen/releases/tag/v0.1.0)。

### 2. 从源码构建（可选）

建议把 `lumen.exe` 放到固定的长期位置再安装自启，例如 `%LOCALAPPDATA%\Programs\Lumen\lumen.exe`；自启任务/启动项记录的是运行 `install` 时使用的 exe 绝对路径，之后移动 exe 需要重新 `install`。

```powershell
cd <克隆下来的仓库目录>
cargo build --release
$dir = "$env:LOCALAPPDATA\Programs\Lumen"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
Copy-Item .\target\release\lumen.exe "$dir\lumen.exe" -Force
```

得到单个可执行文件 `target\release\lumen.exe`，并复制到 `%LOCALAPPDATA%\Programs\Lumen\lumen.exe`。下文用 `lumen.exe` / `<path>\lumen.exe` 代指这个长期位置的可执行文件；如果已把该目录加入 `PATH`，可直接写 `lumen`。

> **当前开发环境注意**：在源码目录或其它受策略限制的位置直接构建/运行的原生程序写入 `%APPDATA%` 或注册表可能被系统策略（如 EDR/企业策略）拒绝；把 `lumen.exe` 复制到 `%LOCALAPPDATA%\Programs\Lumen` 等 LocalAppData 位置运行正常。遇到“拒绝访问”时请先使用 LocalAppData 副本，而不是在源码目录反复重试。

### 3. 真实硬件：推荐的安装方式（管理员终端）

在**管理员终端**中执行：

```powershell
<path>\lumen.exe install --openrgb-path "C:\OpenRGB\OpenRGB.exe"
```

例如长期位置是默认建议路径时：

```powershell
& "$env:LOCALAPPDATA\Programs\Lumen\lumen.exe" install --openrgb-path "C:\OpenRGB\OpenRGB.exe"
```

这条命令会：

- 首次运行时创建 `%APPDATA%\Lumen\config.toml`（默认两条每日定时：`23:30` 熄灭、`07:00` 点亮；默认颜色 `#4FC3F7`、亮度 80；默认只接管 `主板 / 机箱 / 机箱风扇 / 灯带 / 电源 / 散热器` 六类设备）。已有配置则保留你的规则、接管策略与单设备方案，只更新 OpenRGB 后端相关字段。
- 写入 `backend.kind = "openrgb"`、`backend.manage_server = true`、`backend.executable = <OpenRGB.exe 完整路径>`（`backend.host` 保持本机地址；界面中选择时还会把 host 重置为 `127.0.0.1`）。
- 安装登录自启：管理员权限下优先创建**最高权限计划任务** `Lumen Lighting Daemon`；若任务创建失败则回退到**当前用户 HKCU Run 启动项**（不需要管理员，但 OpenRGB 可能无法访问 USB 灯光设备，输出会提示以管理员重跑）。成功登记计划任务时会清理旧的 HKCU Run 值，避免重复启动。
- 立即无窗口启动到系统托盘（`lumen.exe --config <配置> gui --minimized`），不弹出浏览器；后台由 Lumen 自动拉起并守护 OpenRGB。
- 不安装任何 `.bat` / `.ps1` 脚本；卸载时也不会删除 OpenRGB。

如果是**普通权限终端**运行同一条命令：通常无法创建最高权限任务，Lumen 会回退写入 `HKCU\...\Run` 并提示“若 OpenRGB 无法识别 USB 灯光设备，请以管理员身份重新运行 `lumen install` 升级为最高权限计划任务”。

### 4. 不接硬件：演示模式

最简单的方式是直接双击或运行 `lumen.exe`：

```powershell
& "$env:LOCALAPPDATA\Programs\Lumen\lumen.exe"
```

- 如果 `%APPDATA%\Lumen\config.toml` **不存在**：自动生成 Mock 演示配置（`backend.kind = "mock"`，不控制真实硬件）并立即打开原生窗口。演示设备中主板（24 LED）与机箱风扇（48 LED）默认接管，共 72 颗 LED；内存条（10 LED）默认不接管，可在「设备」页单独打开。
- 如果配置已存在：按现有配置启动；若已有 Lumen 实例在运行，只把已有窗口唤到前台。
- 也可以先用 `lumen.exe install --demo` 安装演示后端并注册开机自启（真实开机自启，但后端只影响演示状态）；`--demo` 与 `--openrgb-path` 不能同时使用。

首次直接运行创建演示配置后，可在窗口内选择 OpenRGB.exe 切换到真实后端，或切回演示；切换会写回 `config.toml`。接入真实设备后，默认仍只接管主板/机箱类六类；在「设备」页单台打开显卡、内存、键盘或手柄的接管开关后才会写入它们。

### 5. 日常使用

- **打开/显示窗口**：双击 `lumen.exe`，或运行 `lumen.exe open`（对已运行的托盘实例请求显示窗口；未运行时启动为可见窗口）。
- **关闭窗口**：默认收进系统托盘继续定时与调光（Windows 上是最小化 + 工具窗口：任务栏和 Alt-Tab 不显示 Lumen，只留托盘图标），不是退出；点击托盘图标、托盘菜单「显示 Lumen」或 `lumen.exe open` 会恢复窗口与任务栏图标。要从托盘菜单选择「退出」，或运行 `lumen.exe stop` / `lumen.exe uninstall`。
- **查看状态**：`lumen.exe status`（或 `--json`）。
- **退出并取消自启**：`lumen.exe uninstall`（保留配置、状态与日志；不会删除 OpenRGB 或 exe）。
- 托盘图标右键菜单提供「显示 Lumen」「开灯」「关灯」「恢复自动」「退出」；左键单击/双击托盘图标显示窗口（具体以界面章节为准）。

## 原生桌面窗口与系统托盘

Lumen 的主界面是 Windows 桌面上的原生小工具窗口（截图见页首“原生窗口概览（真实 OpenRGB 后端，默认只接管主板）”，以及设备页的隔离实例示意图）：默认标题 `Lumen · 机箱灯光管家`，初始约 1080×720（最小 900×600）。界面用 egui 自绘为 WinUI 3 / Fluent 风格——圆角卡片、胶囊 ToggleSwitch、滑块、分段按钮、徽章与 InfoBar；使用系统字体（Windows 优先 Segoe UI 与微软雅黑），不需要安装任何运行时，也不使用嵌入式浏览器或 WebView。

**窗口布局与主题**

- 左侧是自绘 `NavigationView` 风格侧栏：顶部 Logo 与「Lumen / 机箱灯光管家」，四个页面「概览 / 定时 / 设备 / 日志」，底部是“守护运行中/未运行”“已同步/同步中/后端未连接”状态徽章、版本号与本地 API 端口（`127.0.0.1:<port>`）。窗口很窄时侧栏收窄为图标栏。
- 右侧页头显示当前页面标题与副标题；右上角有后端状态胶囊（演示模式 / `<后端>` 已连接 / 后端未连接，点击跳到设备页）和浅色/深色主题按钮。
- 主题默认跟随系统（Windows 浅色/深色）；点击右上角按钮可手动在浅色/深色间切换，手动切换后本次运行不再跟随系统（不会保存到配置）。
- 顶部可能显示 InfoBar：错误提示（可关闭）、后台任务进行中的说明、约 6 秒后自动消失的成功通知。

**四个页面**

1. **概览**（默认页）
   - 左侧「实际灯光状态」卡：自绘光晕预览（点亮时随颜色与亮度变化，熄灭时变灰）、标题「灯光已点亮/已熄灭」、当前亮度与颜色、模式徽章（自动模式/手动接管）和同步徽章（已同步/同步中…/后端未连接）；下方 ToggleSwitch「点亮灯光」手动开/关，手动接管时旁边出现「恢复自动」按钮，右侧提示当前是自动还是手动接管。
   - 左侧「亮度」与「颜色」卡：这里是**全局**亮度和**全局**颜色，只对方案为「跟随全局」的接管设备生效，不会覆盖自定义设备。亮度滑块 1–100（松开/点击结束时提交），灯光熄灭时提示“修改将在下次点亮时生效”；9 个预设色块（蓝、青、绿、琥珀、橙、红、玫红、紫、暖白）点击即应用；「自定义」输入框输入 `#RRGGBB` 后点「应用」或回车，格式错误会显示错误提示。
   - 右侧「下次定时」：下一次触发时间、点亮/熄灭徽章、规则名、中文日期与倒计时；没有启用规则时显示「默认点亮」与「去添加规则」。
   - 右侧「规则预览」：前 4 条规则（时间、动作、名称、下一条/已停用标签），点击行或「查看全部」进入定时页。
   - 右侧「运行环境」：后端标签（演示/真实）、端点、接管设备数/发现总数与 LED 数、运行时长、本地 API 地址。
2. **定时**
   - 左侧「定时规则」：时间、名称、点亮/熄灭徽章、重复星期与「下一条」标记；每条规则右侧有启用/停用 ToggleSwitch 和删除按钮。当前界面只支持新增、启停、删除，不提供原地编辑已有规则或调整顺序。
   - 右侧「添加规则」：名称（最多 40 字符）、动作（点亮/熄灭）、时间（24 小时制 `HH:MM`）、重复星期（一 至 日七个选择块，以及「每天 / 工作日 / 周末」快捷按钮）、「添加后立即启用」开关；校验失败在表单内显示错误，成功后清空名称并刷新列表。
3. **设备**（逐台接管与独立灯光方案）
   - 设备页示意（隔离测试实例的演示状态：主板跟随全局、机箱风扇保持熄灭、内存条自定义 `#FF8800` 55%）：

     ![设备页：逐台接管与独立方案（隔离测试实例示意）](docs/screenshot-devices.png)

   - 页首 InfoBar 说明默认策略：默认只接管主板、机箱、机箱风扇、灯带、电源、散热器六类；显卡、内存、键盘、手柄等可在下方逐台打开接管并选择方案。
   - 演示模式下顶部显示「当前为演示模式」提示，提供「选择 OpenRGB.exe…」按钮（系统文件选择框，过滤 `.exe`）；若在常见位置检测到 OpenRGB，还会显示路径与「使用已检测到的 OpenRGB」快捷按钮。
   - 真实后端未连接或连接失败时显示对应 InfoBar。点「切换到演示模式」会先弹出确认提示「切换到演示模式？」，确认后才切换，避免误断真实灯光控制。
   - 「后端连接」卡：状态徽章、「刷新设备」按钮、后端类型、服务端点、进程托管状态（无需托管 / 由 Lumen 托管 OpenRGB PID N / 等待 OpenRGB 启动 / 未托管并连接外部 Server）、接管设备数与 LED 数（如“2 / 3 台已接管 · 72 颗 LED”）、配置文件路径。
   - 「灯光设备」区可滚动列出后端发现的每一台设备（卡片布局）：名称、`厂商 · 类别 · N 颗 LED`、右侧「接管」ToggleSwitch 与「已接管 / 未纳入」徽章。未纳入的设备会提示“Lumen 不会向这台设备写入灯光”，打开「接管」后才会出现在 Lumen 的写入范围；**取消接管不会替它写黑，只会停止写入**。
   - 已接管设备的卡片下方有「灯光方案」三选一：「跟随全局」「自定义」「保持熄灭」，并显示“当前生效：…”摘要：
     - **跟随全局**：使用概览页的全局颜色与亮度；点击后立即生效（后台写入 Core）。
     - **保持熄灭**：全局开灯时这台设备也保持全黑；全局关灯/手动关灯时所有接管设备本来就全黑。点击后立即生效。
     - **自定义**：先在卡片内编辑（颜色 9 个预设色块、`#RRGGBB` 输入框与预览、1–100 亮度滑块，均只作用于这台设备），再点「应用方案」才会写入 Core；未应用前会提示“自定义方案尚未应用”，若当前生效方案原本不是自定义，还可点「取消」放弃草稿。编辑中的草稿不会被定时刷新覆盖；应用成功后会清掉草稿并按 Core 结果重建，失败则保留草稿和错误提示。
   - 所有设备接管/方案修改都在后台线程执行，期间显示进度并暂时禁用控件；Core 只重建后端对象并重新应用灯光，**不会重启 OpenRGB 进程**。修改会写回 `[[backend.device_settings]]`，可在 `config.toml` 中继续手工调整。
4. **日志**：显示最近最多 80 条运行/操作/定时/同步记录（最新在上），可滚动查看。

**系统托盘**

- 右键托盘图标弹出菜单：「显示 Lumen」、分隔线、「开灯」「关灯」「恢复自动」、分隔线、「退出」。左键单击或双击托盘图标也会显示主窗口。
- 关闭窗口（右上角 ×）默认是**收进系统托盘**，不是退出：Windows 上 Lumen 将窗口改为**最小化 + 工具窗口**（`WS_EX_TOOLWINDOW`），任务栏和 Alt-Tab 不再显示 Lumen，只保留托盘图标；定时与托盘开关继续工作。窗口并未真正隐藏，因此 wgpu/DX12 能停止空转、CPU 保持空闲（见[性能与资源占用](#性能与资源占用)）。
- 点击托盘图标、托盘菜单「显示 Lumen」或运行 `lumen.exe open` 会恢复 `WS_EX_APPWINDOW`、还原并置前窗口，任务栏图标重新出现。要真正退出请用托盘菜单「退出」、`lumen.exe stop` 或 `lumen.exe uninstall`。
- 托盘事件在独立线程中轮询；最小化/工具窗口切换、工作集回收和显示/退出请求都由该工作线程处理，不在 egui UI 线程里直接调用原生窗口 API，避免重入 winit 窗口过程导致卡死。
- 如果系统托盘创建失败，Lumen 会回退为显示窗口并在窗口顶部提示“系统托盘不可用…关闭窗口将直接退出”，不会留下看不见的后台进程。

**后端切换与响应性**

- 在「设备」页选择 `OpenRGB.exe` 后，界面会在后台线程执行切换（不冻结窗口）：校验文件存在，把配置写为 `kind=openrgb`、`host=127.0.0.1`、`manage_server=true`、`executable=所选路径`，立即同步并由 Lumen 拉起/连接 OpenRGB；刚启动 OpenRGB 时设备列表可能需要几秒才更新，可稍后点「刷新设备」。
- 切回演示会确认后把 `kind` 设为 `mock`，并结束当前由 Lumen 自己拉起的 OpenRGB 子进程；之后随时可再次选择 OpenRGB.exe 切回。切换只改配置，**不会**自动安装开机自启。
- 刷新设备、切换后端、逐台接管/切换方案/应用自定义方案等耗时操作在后台线程执行，期间控件暂时禁用并显示进度提示；普通开关、全局亮度/颜色与规则修改在窗口线程内短暂持锁完成并立即刷新。窗口可见时约每 220 ms 刷新一次状态。
- 仅修改设备接管范围或单设备方案时，Lumen 不会结束或重启托管的 OpenRGB 进程；只有连接/进程字段变化或切换 OpenRGB/Mock 后端时才会结束重建。


## 性能与资源占用

Lumen 是常驻系统托盘的小工具，因此专门优化了托盘状态下的 CPU 占用与常驻物理内存（Working Set）。

### 托盘 CPU 空转修复与工作集回收

- **旧问题**：旧实现用 `ViewportCommand::Visible(false)` 真正隐藏窗口。在本机 `wgpu`/DX12 环境下，窗口隐藏后仍持续重绘，托盘状态实测约 1 个 CPU 核心满载（5 秒消耗 5.02 秒 CPU 时间），Working Set 仍约 367 MB。
- **新实现（Windows）**：关闭窗口不再真正隐藏，而是“最小化 + 工具窗口”。UI 线程在 `close_requested` 时只发送 `CancelClose` 并置位 `hide_request`；托盘工作线程（独立于 egui 更新循环）执行：
  1. 把窗口扩展样式改为 `WS_EX_TOOLWINDOW`（去掉 `WS_EX_APPWINDOW`），使窗口不出现在任务栏与 Alt-Tab；
  2. `ShowWindow(SW_MINIMIZE)` 最小化窗口，让 `wgpu`/DX12 停止持续重绘；
  3. 等待约 120 ms 后调用 `SetProcessWorkingSetSize(GetCurrentProcess(), -1, -1)` 回收工作集。
- **为什么必须由托盘工作线程执行**：在 egui `update` 内直接调用 `ShowWindow`/`SetWindowLongPtr` 等原生窗口 API 会重入 winit 窗口过程并卡死 UI 线程（实测进程无响应）。因此 UI 线程只置位原子标志，所有原生收托盘/恢复/回收操作都在 `lumen-tray-worker` 中完成。
- **恢复窗口**：点击托盘图标、托盘菜单「显示 Lumen」、`/api/gui/show` 或 `lumen open` 时，工作线程先恢复 `WS_EX_APPWINDOW`（去掉 `WS_EX_TOOLWINDOW`），再 `SW_RESTORE`/`SW_SHOW` 并置前，同时向 egui 发送 `ViewportCommand::Visible(true)` 与 `Focus`，让 winit 的可见缓存同步，任务栏图标重新出现。退出时若窗口处于托盘状态，先恢复显示并同步可见标志，再投递 `WM_CLOSE`，避免隐藏窗口收不到绘制消息而无法退出。
- **`--minimized` 启动**：不再使用 `with_visible(!minimized)` 隐藏创建窗口，而是始终先正常创建窗口；首帧请求托盘工作线程把它收进托盘。托盘创建失败时保持窗口可见，绝不留下看不见的进程。
- **启动后工作集回收**：进程启动约 3 秒、窗口与 `wgpu` 初始化稳定后，托盘工作线程额外执行一次工作集回收；即使直接显示窗口启动，常驻物理内存也保持在几十 MB 以内。

### 实测数据（Working Set）

环境：最终 release 构建（Windows x64、`wgpu` DX12）、4K 桌面、OpenRGB 1.1 环境；数据来自 Task Manager 与 Working Set。

| 状态 | 优化前 | 优化后 |
| --- | --- | --- |
| 新启动可见窗口（约 8 秒后） | WS ≈ 367 MB；私有 ≈ 408 MB | WS ≈ 14 MB |
| 关闭收进托盘 | CPU ≈ 1 个核心满载（5 秒消耗 5.02 秒 CPU 时间）；WS ≈ 367 MB | WS ≈ 2 MB；4 秒仅 0.02 秒 CPU 时间（约 0.5% 单核） |
| 从托盘重新打开 | — | WS ≈ 26 MB；CPU ≈ 0.02 秒 / 4 秒 |
| 稳定性 | — | 进程稳定、窗口渲染正常（已截图验证） |

同环境参考：OpenRGB 进程 WS ≈ 33 MB、私有 ≈ 10.7 MB。最终 Windows x64 release 文件为 12,308,480 字节，SHA-256 `9022bbfcc3b447d6baef970f05e858b9281044b4937c2f4571ac654237f3d25e`。

### 指标口径（请务必理解）

- 表中的 CPU 是**单核百分比**，不是整机 CPU 占用；不同 GPU/驱动、桌面分辨率/刷新率、Windows 版本、窗口内容与实际灯光状态会得到不同数值。
- **工作集（Working Set，常驻物理内存）显著下降，不等于私有提交量也下降**：收进托盘后，Lumen 进程的私有提交量（Commit size）仍约 **400 MB**，主要来自 `wgpu`/DX12 与 显卡驱动/渲染栈的预留。这是虚拟提交与驱动保留，不等同于常驻物理内存。Task Manager 若看“提交大小 / Commit size”，仍会看到约 400 MB，这是预期行为；**不要**把“WS ≈ 2 MB”理解为“总内存只有 2 MB”或“私有内存降到了 2 MB”。
- 工作集回收只是把暂时不用的页面换出/回收；重新打开窗口时 `wgpu` 会按需重新调入，因此重新打开后 WS 会回升（实测约 26 MB）。
- 上述优化与测量针对 Windows 的 `wgpu`/DX12 路径；Linux/macOS 使用视口隐藏回退（非 Windows 的 Win32 收托盘/工作集回收函数为空操作），未做等价性能测量。

## 命令行速查（高级用法）

日常使用不需要命令行；以下命令用于排障、脚本和精细控制。所有子命令都支持全局参数 `--config <FILE>`：

```powershell
lumen.exe --config D:\LumenData\config.toml status
```

- 默认配置路径（Windows）：`%APPDATA%\Lumen\config.toml`；状态 `state.json` 与日志 `daemon.log` 放在**配置文件所在目录**。
- `LUMEN_HOME` 环境变量可指定配置目录（其下为 `config.toml`、`state.json`、`daemon.log`）。优先级：显式 `--config` > `LUMEN_HOME` > 系统默认目录（Windows `%APPDATA%\Lumen`；Linux `$XDG_CONFIG_HOME/lumen` 或 `~/.config/lumen`）。
- 使用自定义配置时，后续每条 CLI 命令及托盘/自启进程都要使用同一个 `--config`（或始终设置同一个 `LUMEN_HOME`）。`lumen install` 写入自启的命令里已包含配置绝对路径。
- CLI 只连接 `127.0.0.1` 上的运行实例；如果配置暂时写坏或端口热改后尚未重启，控制类命令会先按配置端口、再按 `state.json` 记录的实际端口寻找存活实例，找到就继续工作。

| 命令 | 作用 | 说明 |
| --- | --- | --- |
| `lumen.exe`（无子命令） | 打开原生桌面窗口 | 等价于 `gui`；首次且无配置时自动创建 Mock 演示配置并启动。若已有实例在运行（包括端口刚热改后仍监听旧端口的实例），只请求显示窗口并退出。 |
| `lumen.exe gui [--minimized]` | 启动原生窗口 | 已有实例时请求显示已有窗口并退出；没有实例时 `--minimized` 先正常创建窗口，首帧再由托盘工作线程最小化为工具窗口、只驻留系统托盘（托盘创建失败会保持窗口可见）。 |
| `lumen.exe open` | 显示桌面窗口 | 无参数（没有 `--no-open`，也没有 `web` 别名）。已运行时通过 `POST /api/gui/show` 显示窗口；未运行时启动为可见窗口。若后台是 `daemon` 无界面模式会报错并提示先 `lumen stop`。 |
| `lumen.exe init [--demo] [--force]` | 只创建配置文件 | 不启动界面或后台服务、不装自启。已有配置时不加 `--force` 会保留原文件；`--demo` 写 Mock 后端。 |
| `lumen.exe install [--openrgb-path <PATH>] [--demo] [--no-start]` | 一键安装 | 创建/更新配置、安装开机自启；除非 `--no-start`，否则启动到系统托盘（`gui --minimized`）。没有 `--no-open`。`--openrgb` 是 `--openrgb-path` 的别名。 |
| `lumen.exe uninstall` | 退出并移除开机自启 | 停止运行中的界面/背景服务，移除 HKCU Run 值与计划任务（存在哪个清哪个）；保留配置、状态和日志；不保证关闭 OpenRGB。 |
| `lumen.exe start` | 后台启动到系统托盘 | 以 `gui --minimized` 启动并收进系统托盘（最小化 + 工具窗口），不打开浏览器；已在运行则复用。显示窗口用 `lumen open` 或点击托盘图标。 |
| `lumen.exe stop` | 退出 Lumen | 通过内部 `POST /api/shutdown` 让桌面窗口、托盘、后台 API 与调度一起退出；不结束托管的 OpenRGB。 |
| `lumen.exe restart` | 重启 Lumen | 先 `stop` 再 `start`（以托盘常驻，不自动显示窗口）；配置改了端口时用于迁移到新端口。 |
| `lumen.exe status [--json]` | 查看运行状态 | 需要实例已运行；`--json` 输出机器可读 JSON，并额外附带 `autostart` 字段。 |
| `lumen.exe daemon` | 在当前终端前台运行**无界面**守护进程 | 仅用于服务器/调试等高级场景；没有桌面窗口或托盘。此时 `POST /api/gui/show` 返回 `409`。桌面日常使用请直接运行 `lumen.exe`。 |
| `lumen.exe on` / `lumen.exe off` | 手动点亮 / 熄灭（全局） | 需要实例运行。与当前自动目标不同则进入手动接管，直到下一个定时点真实到达。全局开灯时各接管设备按自己的方案着色；全局关灯时所有接管设备的 LED 全黑（自定义与「保持熄灭」设备也不例外）。 |
| `lumen.exe toggle` | 手动切换开关 | 以最近一次成功应用的状态取反。 |
| `lumen.exe auto` | 结束手动接管，恢复自动模式 | 立即按当前定时求值结果同步；不重置全局或单设备的颜色/亮度/方案。 |
| `lumen.exe brightness <1-100>` | 设置**全局**亮度百分比 | 写入 `[lighting]`；只影响「跟随全局」的接管设备，不覆盖自定义方案。点亮时立即尝试应用，熄灭时下次点亮生效。 |
| `lumen.exe color <#RRGGBB>` | 设置**全局**静态单色 | `#` 可省略，例如 `lumen.exe color "#FF8800"`；保存为大写十六进制；只影响「跟随全局」的接管设备，不覆盖自定义方案。熄灭时下次点亮生效。 |
| `lumen.exe devices` | 列出后端发现的设备、接管状态与灯光方案 | 列为 状态 / LED / 方案 / 类别 / 厂商 / 设备名称。已接管设备的方案显示「跟随全局」「自定义 #XXXXXX N%」或「保持熄灭」；未接管设备显示 `-`。**直连后端，不经过运行中的实例**；OpenRGB 后端需要 OpenRGB 正在运行（托管模式下先运行 `lumen.exe` / `lumen.exe start`，或手动启动 OpenRGB）。 |
| `lumen.exe schedule list` | 列出定时规则 | 实例运行时向它获取；未运行时读取配置文件并打印。 |
| `lumen.exe schedule add --name <NAME> --action <on 或 off> --at <HH:MM> [--days <...>]` | 添加一条启用的规则 | `--days` 默认 `all`；可用 `all`/`weekdays`/`weekend`，或逗号分隔的 `mon,tue,wed,thu,fri,sat,sun`。星期重复会被拒绝。 |
| `lumen.exe schedule remove <NAME>` | 按名称删除规则 | 名称匹配忽略大小写。 |
| `lumen.exe schedule enable <NAME>` | 启用规则 | 同上。 |
| `lumen.exe schedule disable <NAME>` | 停用规则 | 同上；停用后不参与求值。 |

补充：`schedule add/remove/enable/disable` 在没有存活实例时会直接修改 `config.toml` 并提示“下次启动后生效”；实例运行时通过 API 立即写回并同步。`on/off/toggle/auto/brightness/color/status` 在没有存活实例时返回“守护进程未运行或无法连接”，请先运行 `lumen.exe`、`lumen.exe open` 或 `lumen.exe start`。

逐台接管/取消接管和单设备方案目前通过桌面界面「设备」页或手工编辑 `[[backend.device_settings]]` 配置；CLI 的 `devices` 用于查看最终接管状态与方案，`status --json` 的 `devices[]` 提供机器可读的 `selected` / `scheme` / `scheme_color` / `scheme_brightness`。

示例：

```powershell
lumen.exe schedule add --name "晚安" --action off --at 23:30 --days weekdays
lumen.exe schedule add --name "周末早安" --action on --at 09:00 --days weekend
lumen.exe schedule list
lumen.exe schedule disable "晚安"
lumen.exe schedule enable "晚安"
lumen.exe schedule remove "晚安"
lumen.exe status --json
```

## 定时语义与手动接管

### 最近一次定时点决定当前状态

- 每条启用的规则在所选星期几的本地时间 `HH:MM` 触发一次；系统使用**本地时间**（无独立时区配置）。
- 任意时刻的自动目标 = **不晚于当前时刻的最近一次启用规则触发的动作**；没有任何已发生触发（没有规则或全部停用）时默认**点亮**。
- 默认规则是每天 `23:30` 熄灭、`07:00` 点亮，因此跨夜自然成立：`23:30` 起保持熄灭，次日 `07:00` 起保持点亮，不需要填写“结束时间”。
- 时间边界是闭区间：到 `23:30:00` 就已经算熄灭，到 `07:00:00` 就已经算点亮。
- **同一分钟冲突熄灭优先**：若 `23:30` 同时有 on 和 off 两条启用规则，实际取 off。

示例（默认两条每日规则）：

| 本地时间 | 自动目标 | 原因 |
| --- | --- | --- |
| `23:29` | 点亮 | 最近触发是当天或前一天 `07:00` 的点亮 |
| `23:30` | 熄灭 | 最近触发是当天 `23:30` 的熄灭 |
| 次日 `02:00` | 熄灭 | 最近触发仍是前一天 `23:30` 的熄灭 |
| 次日 `07:00` | 点亮 | 最近触发是当天 `07:00` 的点亮 |

### 工作日 / 周末示例

下面三条规则表示“每天 23:30 熄灯；工作日起床 07:00 亮灯；周末 09:00 亮灯”：

```toml
[[schedules]]
name = "夜间熄灯"
action = "off"
at = "23:30"
days = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
enabled = true

[[schedules]]
name = "工作日亮灯"
action = "on"
at = "07:00"
days = ["mon", "tue", "wed", "thu", "fri"]
enabled = true

[[schedules]]
name = "周末亮灯"
action = "on"
at = "09:00"
days = ["sat", "sun"]
enabled = true
```

按“最近一次已发生触发”推演：周五 `23:30` 熄灭 → 周六 `09:00` 点亮 → 周六 `23:30` 熄灭 → 周日 `09:00` 点亮 → 周日 `23:30` 熄灭 → 周一 `07:00` 点亮。

> **常见陷阱**：如果只配置两条**仅工作日**的规则（工作日 `23:30` 熄灭、工作日 `07:00` 点亮），周五 `23:30` 熄灭后，周末没有任何启用触发，最近一次触发仍是周五的熄灭，所以周六、周日会**一直保持熄灭到周一 `07:00`**，并不是周末自动亮灯。若想周末不熄灯或晚点熄灯，需要为周末安排对应的点亮/熄灯规则。

### 睡眠、关机与定时补齐

- 调度循环每 **300 ms** 检查一次时间；没有单独的定时器线程，也**没有接入系统睡眠/唤醒通知**。睡眠、休眠或关机期间 Lumen 不会执行。
- 唤醒或启动后，只按当时“最近一次已经发生的触发”一步补齐，不重放中间事件。例如默认规则下 `23:00` 睡眠：
  - `02:00` 唤醒 → 最近触发是 `23:30` 熄灭，立即熄灭；
  - `09:00` 才唤醒 → 最近触发是 `07:00` 点亮，直接保持点亮。
- 启动时会立即做一次“启动同步”，把硬件置于当前应处状态；如果停机期间有定时点已经过去，会按最近点补齐，并在日志中标记（晚于触发时刻超过 15 秒记为“已补齐错过的定时点”）。

### 手动接管：真实到点才结束，规则编辑不会清除

- `lumen.exe off` / `lumen.exe on` / `lumen.exe toggle`、窗口总开关或托盘「开灯/关灯」都是手动指令。若请求的开关状态与**当前自动目标**不同，进入**手动接管**（状态中 `mode = "manual"`，`override = "on"` 或 `"off"`）；若相同，则保持/回到自动模式。
- 手动接管会立即尝试写入硬件，并持续保持，直到下一个定时点**真实到达**：到点后清除接管，按该定时点的动作执行并回到自动模式（即使新动作与手动值相同，接管也结束）。`lumen.exe auto`、窗口「恢复自动」或托盘「恢复自动」可立即清除接管并按自动目标同步。
- **规则编辑不会清除手动接管**：Lumen 在 `state.json` 中记录上次判定时刻 `last_tick_at`。只有触发时刻落在“上次判定时刻之后、本次判定时刻之前或等于本次”的启用规则，才算真正到点。新增、删除、启用/停用、修改时间/动作/星期/名称、调整顺序等编辑即使改变了“最近定时点”的身份，也不会结束手动接管。
  - 例子：`22:05` 手动熄灭后，新增一条每天 `12:00` 点亮的规则（今天 12:00 已经过去）。规则编辑不是到点，灯继续保持手动熄灭；到**次日 12:00** 真正到点，才结束手动接管并点亮。
  - 如果当前不是手动接管，规则编辑会立即按新的定时求值结果更新自动目标（同样不会把编辑误记成“定时任务触发”）。
- 手动接管会持久化在 `state.json`。Lumen 退出期间：若停机期间有启用定时点已经过去，下次启动会视为真实到点并结束手动接管、按最近点补齐；若没有定时点过去，重启后手动接管仍保留。
- 亮度/颜色调整不属于开关手动接管：它们直接更新配置，不会改变 `mode`；熄灭时调整只保存，等下次点亮才应用到灯光。
- 手动熄灭在“没有任何启用规则”时也可生效（自动目标是点亮，因此进入手动接管），直到 `lumen auto` 或某条启用规则的时间真正到达。

## 配置文件

默认位置：`%APPDATA%\Lumen\config.toml`（Windows）。可用 `lumen.exe init --demo` 生成默认配置，或参考 [config.example.toml](config.example.toml) 手工编写。以下字段与 `src/config.rs` 一一对应，顶层只有四个部分：

### `[server]`

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `port` | 整数 | `47821` | 本地内部 API 端口。不能为 `0`；只绑定 `127.0.0.1`，供原生界面后台线程与 CLI 使用。 |

### `[backend]`

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `kind` | 字符串 | `"openrgb"` | `"openrgb"` 通过 OpenRGB SDK 控制真实设备；`"mock"` 使用内置演示设备。 |
| `host` | 字符串 | `"127.0.0.1"` | OpenRGB SDK Server 主机，不能为空。仅 `127.0.0.1`、`localhost`、`::1` 可启用托管；远程地址需自行运行 OpenRGB。在界面选择 OpenRGB.exe 会把 `host` 重置为 `127.0.0.1`。 |
| `port` | 整数 | `6742` | OpenRGB SDK Server 端口，不能为 `0`。 |
| `include` | 字符串数组 | `[]` | 设备名称 / `厂商 名称` 通配符白名单。与 `include_kinds` 为“或”关系；只有 `include` 与 `include_kinds` 都为空时才表示所有设备。 |
| `include_kinds` | 字符串数组 | `["主板", "机箱", "机箱风扇", "灯带", "电源", "散热器"]` | 默认接管的设备类别（OpenRGB 设备类型映射后的中文类别名，比较时忽略大小写；每项不能为空字符串）。旧配置缺少该字段时按默认六类填充。 |
| `exclude` | 字符串数组 | `[]` | 设备名称 / `厂商 名称` 通配符黑名单，**优先级高于 `include` 与 `include_kinds`**；命中后仍可被单设备 `enabled` 最终覆盖。 |
| `manage_server` | 布尔 | `false` | 是否由 Lumen 拉起并守护本机 OpenRGB。`install --openrgb-path` 或界面选择 OpenRGB.exe 会设为 `true`。仅本机地址生效。 |
| `executable` | 字符串 | `""` | `OpenRGB.exe` 完整路径。留空时在 `PATH`、Lumen 同目录、`OpenRGB/` 子目录及常见安装位置查找；填了但文件不存在时**不会**回退查找。 |
| `server_args` | 字符串数组 | `["--server"]` | 由 Lumen 拉起 OpenRGB 时传入的参数；若设为空数组，也会回退到默认的 `--server`。注意：实测 OpenRGB 1.1 在 Windows 上再传 `--no-gui` 会在约 9 秒后异常退出（退出码 -1），只传 `--server` 即可无界面稳定运行，请不要自行加回 `--no-gui`。 |
| `device_settings` | 表数组 | `[]` | 单设备接管覆盖与独立灯光方案；TOML 写为 `[[backend.device_settings]]`，字段与匹配规则见下文。 |

设备过滤与接管顺序：

- 通配符 `*` 匹配任意多个字符，`?` 匹配单个字符，**大小写不敏感**；`include`、`exclude` 与 `device_settings` 的 key 都同时尝试匹配设备**名称**和 `"<厂商> <名称>"`（中间一个空格），所以既可写 `"*aura*"` 命中 `ASUS Aura Addressable`，也可写完整「厂商 名称」限定厂商。
- 类别名来自 OpenRGB 设备类型映射后的中文名：`0→主板`、`1→内存`、`2→显卡`、`3→散热器`、`4→灯带`、`5→键盘`、`6→鼠标`、`7→耳机`、`8→内存条`、`9→游戏手柄`、`12→机箱`、`13→电源`、`14→显示器`、`15→笔记本`、`16→机箱风扇`，其余为 `其他 RGB 设备`。以界面或 `lumen devices` 显示的类别为准。
- 全局筛选：`included = (include 与 include_kinds 都为空) 或 命中 include 或 类别命中 include_kinds`；`excluded = 命中 exclude`；`base = included 且 !excluded`。随后 `[[backend.device_settings]]` 的 `enabled` 最终覆盖：`true` 强制接管（即使被 `exclude` 排除或类别未命中），`false` 强制不接管（即使命中默认类别或 `include`），省略则沿用 `base`。因此 `exclude` 优先于 `include`/`include_kinds`，但低于显式的单设备 `enabled`。
- 默认 `include = []`、`include_kinds = ["主板","机箱","机箱风扇","灯带","电源","散热器"]`，所以默认只接管主板/机箱类；显卡、内存、键盘、鼠标、手柄仍显示在设备列表里，但默认不写入。要接管所有设备，可把 `include_kinds = []` 且保持 `include = []`；只按名称白名单接管时，把 `include_kinds = []` 并设置 `include`。
- **没有 `Direct` 或逐灯（Per-LED）模式的设备必须排除或取消接管**（`exclude`、`enabled=false` 或界面关闭该设备「接管」）。Lumen 在写入前校验所有被接管设备——包括方案为「保持熄灭」的设备——只要其中一台没有可直控模式，整次写入就失败并且不写任何设备（日志/状态会给出设备名）。OpenRGB 后端优先找名称（忽略大小写）为 `Direct` 的模式，其次回退到第一个带逐灯颜色标志的模式。
- 取消接管只是让 Lumen **不再写入**该设备，不会替它写黑；若希望设备由 Lumen 管理且保持熄灭，请保持接管并把方案设为 `off`。示例：`include = ["*ASUS*"]` 会额外纳入名称含 ASUS 的设备（默认类别仍生效，除非 `include_kinds = []`）；`exclude = ["*键盘*"]` 排除键盘；`exclude = ["*Trident*"]` 排除特定内存条。

### `[[backend.device_settings]]`（单设备接管与独立灯光方案，可重复）

每个表条目对应一台设备（或一组通配符设备）的覆盖设置，TOML 中写在 `[backend]` 下（示例放在 `[lighting]` 之前）：

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `key` | 字符串 | 必填 | 匹配键：设备名称或「厂商 名称」，大小写不敏感，支持 `*`/`?` 通配符。去掉首尾空白后不能为空、最长 160 字符，忽略大小写后不能重复。**精确匹配优先于通配符**；同类匹配按配置顺序取第一条。桌面界面写入的是设备名称精确键。 |
| `enabled` | 布尔 | 省略 | `true` 强制接管（覆盖 `include`/`include_kinds`/`exclude`）；`false` 强制不接管；省略则沿用全局筛选结果。 |
| `mode` | 字符串 | `"inherit"` | `"inherit"` 跟随全局颜色/亮度；`"custom"` 使用本设备 `color` 与 `brightness`；`"off"` 保持熄灭（仅影响全局开灯时；全局关灯时所有接管设备仍全部熄灭）。 |
| `color` | 字符串 | `"#4FC3F7"` | 本设备自定义颜色，`#RRGGBB` 或 `RRGGBB`；仅 `mode="custom"` 时生效，但任何模式下都必须合法。 |
| `brightness` | 整数 | `80` | 本设备自定义亮度，1–100（含）；仅 `mode="custom"` 时生效，但任何模式下都必须合法。 |

语义与操作：

- 方案只在设备被接管（`selected=true`）时生效；未接管设备的方案固定报告为 `inherit`，没有自定义颜色/亮度。即使 `enabled=false` 或 `mode="off"`，`color`/`brightness` 仍参与配置校验。
- **全局开灯时**：`inherit` 设备使用全局颜色/亮度；`custom` 设备使用自己的颜色/亮度；`off` 设备写全黑。**全局关灯或手动关灯时**：所有接管设备（包括 `custom` 与 `off`）都写全黑。“保持熄灭”只影响开灯状态，不阻止定时/手动全局关灯。
- 自定义方案不会改写全局 `[lighting]`，也不影响其他设备；全局颜色/亮度变化只影响 `inherit` 设备，不会覆盖各设备保存的 `color`/`brightness`。
- 在原生界面「设备」页切换某台设备的「接管」或应用方案时，Core 按设备名称写入一条精确的 `device_settings`：新建条目自动 `enabled=true`，未指定的 `mode` 默认为 `inherit`，颜色/亮度若未指定则复制当前全局值；已有条目保留未修改的字段。之后可在界面或手工编辑本表修改；保存后约 1 秒热重载生效。
- 仅修改 `include`、`include_kinds`、`exclude` 或 `device_settings` 时，Lumen 只重建后端对象并立即重新应用，**不会结束或重启 OpenRGB 进程**；只有连接/进程字段（`kind`/`host`/`port`/`manage_server`/`executable`/`server_args`）变化，或 Mock/OpenRGB 切换时，才结束并重建 Lumen 自己的 OpenRGB 子进程。

示例：

```toml
# 单独接管一根内存条，使用独立颜色与亮度
[[backend.device_settings]]
key = "演示内存条 · RGB"
enabled = true
mode = "custom"
color = "#FF8800"
brightness = 55

# 强制不接管键盘；即使 include 命中或类别默认包含也不写
[[backend.device_settings]]
key = "ExampleKeyboard*"
enabled = false
```

### `[lighting]`

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `color` | 字符串 | `"#4FC3F7"` | **全局**静态单色，`#RRGGBB` 或 `RRGGBB`，6 位十六进制。供方案为「跟随全局」的接管设备使用；每台设备所有 LED 同色。 |
| `brightness` | 整数 | `80` | **全局**软件亮度百分比，范围 **1–100**（含），供「跟随全局」的接管设备使用。Lumen 按 `(channel × brightness + 50) / 100` 缩放 RGB；0 不合法，关灯请用定时、`lumen off`、窗口总开关或托盘「关灯」。 |

### `[[schedules]]`（可重复，每个表是一条规则）

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 | 必填 | 规则名称。去掉首尾空白后必须非空、不超过 40 个字符、不含控制字符；**忽略大小写后不能重名**（CLI/界面添加会拒绝同名）。 |
| `action` | 字符串 | 必填 | `"on"` 或 `"off"`。 |
| `at` | 字符串 | 必填 | 24 小时制 `HH:MM`（如 `23:30`）。`7:00` 这类写法也会被接受，CLI/界面新增时会规范为 `07:00`；建议统一写两位小时。 |
| `days` | 字符串数组 | 必填 | 触发星期，至少一天且不能重复。取值：`mon`、`tue`、`wed`、`thu`、`fri`、`sat`、`sun`。通过 CLI/界面/API 新增规则时会按周一至周日排序后保存；手工编辑时请不要写重复项。 |
| `enabled` | 布尔 | `true` | 是否启用；可省略，省略时按 `true`。停用的规则保留在配置中但不参与求值。 |

说明：

- `[[schedules]]` 可以重复写多段；没有任何规则或全部停用时，自动模式默认点亮。
- 手工编辑的配置里，`action`、`kind`、`days` 必须使用上述小写值；无效枚举、非 UTF-8、越界数值、重名、空星期等会被校验/解析拒绝。
- 未列出的键不会进入配置模型；当前实现中 serde 默认忽略未知字段，因此不要把字段名拼错并期待报错，改完请查看 `daemon.log`、`lumen.exe status` 或界面确认。
- `[[backend.device_settings]]` 的 `key` 忽略大小写不能重复，`mode` 只接受 `inherit`/`custom`/`off`；`color` 与 `brightness` 在任何模式下都必须合法。
- 通过 CLI、原生桌面界面或 API 修改定时/灯光/后端/设备方案时，Lumen 会以规范 TOML 重写配置文件，**手工添加的注释会被移除**。
- 配置示例 [config.example.toml](config.example.toml) 中包含默认 `include_kinds = [六类]`、`server_args = ["--server"]`，并在注释里给出 `[[backend.device_settings]]` 写法；`lumen install --openrgb-path "C:\OpenRGB\OpenRGB.exe"` 或界面选择会自动写入真实 OpenRGB 路径。若你手工复制示例并自行运行 OpenRGB，可把 `manage_server` 改为 `false`。

### 热重载与端口变更

- 调度循环每 300 ms 检查配置文件；为避免普通文本编辑器非原子保存时读到“已清空/写了一半”的内容：**空文件或仅含空白的文件会被忽略**并记录一次日志；新内容必须**连续两次读取到相同哈希**才会被采纳。因此手工保存后通常约 1 秒内生效（两次 300 ms 轮询加处理时间）。
- 如果新内容是坏 TOML、无效 UTF-8 或校验失败：**保留上一份有效配置继续运行**，并在日志中记录一次错误；相同坏内容不会重复刷屏，修正文件后自动重新加载。
- 若 `backend` 配置发生变化：**只有连接/进程相关字段**（`kind`、`host`、`port`、`manage_server`、`executable`、`server_args`）变化或 Mock/OpenRGB 切换时，热重载才结束并回收当前由 Lumen 自己拉起的旧 OpenRGB 子进程、重建后端与托管器、清空设备快照并强制同步（外部手动启动的 OpenRGB 不受影响）。**仅修改设备筛选/独立方案**（`include`、`include_kinds`、`exclude`、`device_settings`）时，只原地重建后端对象并立即重新应用，OpenRGB 进程保持运行、不重启、不中断；界面里逐台打开接管或应用方案也走这条轻量路径。
- **`server.port` 特殊**：热重载只更新内存配置并记录提示，不会迁移正在监听的本地 API socket；`status.port` 始终显示当前实际绑定的端口。推荐流程是先 `lumen.exe stop`，再编辑 `server.port`，再运行 `lumen.exe`（或 `lumen.exe start`）；也可以改完后运行 `lumen.exe restart` 让新端口生效。
- 运行中热改端口后，只要旧进程还活着，`lumen.exe status` / `open` / `stop` / `restart` / `schedule` 等会通过 `resolve_running_port`（配置端口或 `state.json.http_port`）找到实际监听端口；再次双击 exe 或运行 `lumen.exe gui` 会唤出旧端口实例的已有窗口，不会再启动第二个界面/Core。`lumen.exe open` 若发现实例只在旧端口运行，会先停掉它、再按新配置端口启动一个可见窗口；`lumen.exe start` / `restart` 同样先停旧实例再以新端口启动（托盘常驻）。要让新的 `server.port` 生效，请运行 `lumen.exe restart`（或 stop 后重新启动）；这些路径都不会留下两个同时控制灯光的实例。

## 后台常驻与开机自启

### Windows：计划任务优先，HKCU Run 回退

1. **首选**：`lumen install` 尝试用 `schtasks.exe` 创建计划任务 `Lumen Lighting Daemon`（`/SC ONLOGON /RL HIGHEST /F`）。任务命令为：

   ```text
   "<lumen.exe 绝对路径>" --config "<config.toml 绝对路径>" gui --minimized
   ```

   需要管理员权限才能成功登记 `HIGHEST`；成功后会在管理员终端输出“最高权限，可正常访问 USB 灯光设备”。如果之前通过普通权限写入过 HKCU Run，成功登记任务后会移除旧的 Run 值，避免重复启动。
2. **回退**：若最高权限任务创建失败且系统中没有同名任务，`lumen install` 直接用 Win32 注册表 API 写入当前用户启动项 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，值名 `Lumen`，数据同样是上面的 `"..." gui --minimized` 命令（不带 shell）。普通权限即可完成；输出会提示 OpenRGB 可能无法识别 USB 设备，需在**管理员终端**重新运行 `lumen install` 升级为最高权限计划任务。
3. **已有普通权限任务**：若同名任务已存在但本次最高权限创建失败，会保留现有任务并清理重复的 Run 值，不重复安装；提示可在管理员终端重跑 `lumen install` 升级。
4. **状态查询**：`lumen status` / `lumen status --json` 的 `autostart` 先检查计划任务（报告机制为“Windows 计划任务（登录时触发）”，并按输出判断“最高权限/普通权限”）；没有任务时再检查 HKCU Run 值（机制为“Windows 当前用户启动项（HKCU Run）”，普通权限）。两者都不存在才显示未安装。
5. **卸载**：`lumen uninstall` 会同时清理 HKCU Run 值（若存在）和同名计划任务（若存在），任何一步失败会汇总错误并提示以管理员身份重试；正常卸载保留配置、状态和日志。

- 登录后启动的是**原生桌面界面进程**（`gui --minimized`），不是无界面 `daemon`：窗口默认隐藏、只显示托盘图标，定时与托盘操作照常工作。
- 自启命令使用 `install` 时的 exe 与配置绝对路径；移动 exe 或配置后请重新 `install`。
- 没有 `.bat` / `.ps1` 脚本，也没有登录前的 Windows 服务；任务/启动项都只在用户登录后触发。
- 如果 OpenRGB 识别不到 USB 灯光设备：请确认 `lumen status --json` 中 `autostart.mechanism` 是否为 HKCU Run；若是，在**管理员终端**重新运行 `lumen install`（同一用户；已有配置可直接重跑 `install`，或再次带上 `--openrgb-path`）升级为最高权限任务。以管理员身份运行时请确认终端仍是同一登录用户。

### Linux：systemd 用户服务

- 非 Windows 构建下，`lumen install` 写入 `$XDG_CONFIG_HOME/systemd/user/lumen.service`（默认 `~/.config/systemd/user/lumen.service`），核心内容为 `After=graphical-session.target`、`ExecStart="<exe>" --config "<config>" gui --minimized`、`Restart=on-failure`、`RestartSec=3`、`WantedBy=default.target`，随后执行 `systemctl --user daemon-reload` 与 `systemctl --user enable --now lumen.service`。
- 需要可用的 **systemd 用户会话**和图形会话；若 enable 失败，会提示你确认用户会话后手动执行 `systemctl --user enable --now lumen.service`。卸载会 disable/停止服务、删除 unit 并 `daemon-reload`。
- 与 Windows 的 `--no-start` 类似，Linux 的 `lumen install --no-start` 仍会执行 systemd 的 `enable --now` 而启动服务；`--no-start` 只跳过 Lumen 自身再次派生进程。

### `lumen install` 的配置行为

- 同时指定 `--demo` 与 `--openrgb-path` 会报错。
- 读取现有配置（若存在）；不存在则用 `Config::initial(demo)`（默认两条每日规则、`#4FC3F7`、亮度 80、端口 47821、Mock 或 OpenRGB 默认值）。
- `--openrgb-path`：检查文件存在，规范化为绝对路径，设置 `kind=openrgb`、`manage_server=true`、`executable=<绝对路径>`；`--demo` 只把 `kind` 设为 `mock`。
- 新配置且需要 OpenRGB 但未指定路径时，会尝试在 PATH/常见位置自动查找；找不到则报错并提示 `--openrgb-path` 或 `--demo`。已有 OpenRGB 且开启托管但 `executable` 为空时会尝试自动补全。
- 校验并仅在内容变化时原子写入配置；安装开机自启（失败则报错返回）。
- 除非 `--no-start`，否则确保后台运行：已有实例则复用（配置修改在约 1 秒内热重载）；没有则以 `gui --minimized` 无窗口启动并等待健康检查与 PID 匹配。`install` 不打开浏览器，也不要求你先运行 `lumen open`。

### OpenRGB 的生命周期与退避

- 托管开启时，守护逻辑在 OpenRGB 连接失败后自动拉起 `OpenRGB.exe --server`（或 `backend.server_args`）。启动/查找失败、子进程快速退出等情况按连续失败次数**指数退避**：`5s → 10s → 20s → 40s → 60s` 封顶；成功拉起或后端恢复健康会清零失败计数；子进程稳定运行 ≥30 秒后退出也视为新故障重新从 5 秒开始。
- 只有 `manage_server = true` 且 `host` 是本机地址（`127.0.0.1` / `localhost` / `::1`）时才托管；远程主机不拉起，只报错提示。
- **退出/卸载 Lumen 不结束由 Lumen 拉起的 OpenRGB**，以保留当前灯光状态、避免 OpenRGB 退出后固件/厂商软件接管导致突然亮灯。因此退出桌面程序或 `lumen uninstall` 后，任务管理器里可能仍有 `OpenRGB.exe`；需要彻底退出时请手动结束它。
- 在界面切到演示模式、切到另一个 OpenRGB 路径、热重载修改 `backend` 的连接/进程字段（`kind`/`host`/`port`/`manage_server`/`executable`/`server_args`）或 `lumen install --demo` 更新配置时，Lumen 会结束并回收**当前由自己拉起**的旧 OpenRGB 子进程（外部手动启动的不会被动）。仅切换设备接管或独立方案不会重启 OpenRGB。

## 排障

### 窗口没有出现 / 只看到托盘图标 / 无法显示窗口

- 正常关闭窗口（点右上角关闭）会**收进托盘**：Windows 上窗口被改为工具窗口并最小化，任务栏与 Alt-Tab 看不到 Lumen，只留托盘图标，这是正常设计；点击托盘图标左键单击/双击、托盘菜单「显示 Lumen」，或运行 `lumen.exe open` 可恢复窗口与任务栏图标。
- `lumen install`、`lumen.exe start` 和登录自启按设计只驻留托盘（`gui --minimized`），不会自动弹窗；窗口仍会先正常创建，再在首帧由托盘工作线程收进托盘；需要窗口请点击托盘或 `lumen open`。
- 若命令报“已有一个无界面 Lumen 守护进程在运行，无法显示桌面窗口”或 `POST /api/gui/show` 返回 `409`：说明后台是用 `lumen daemon` 启动的无界面进程。先 `lumen.exe stop`，再直接运行 `lumen.exe` 或 `lumen.exe open`。
- 若当前源码目录下的程序写入 `%APPDATA%`/注册表被拒绝或窗口启动失败：把 `lumen.exe` 复制到 `%LOCALAPPDATA%\Programs\Lumen\lumen.exe` 等 LocalAppData 位置，并从那里运行与安装。
- 托盘创建失败时 `gui --minimized` 会回退为显示窗口，避免程序完全不可见；可查看 `daemon.log` 是否有启动错误。

### 找不到 OpenRGB / 后端一直异常

- 用 `lumen.exe status` 或 `lumen.exe status --json` 查看 `backend.ok`、`backend.error`；日志在 `%APPDATA%\Lumen\daemon.log`（自定义配置时跟随配置目录）。界面「设备」相关页面/概览也会显示后端状态与错误信息。
- 确认 `OpenRGB.exe` 路径真实存在且是完整路径。重新运行 `lumen.exe install --openrgb-path "<OpenRGB.exe 完整路径>"`，或在原生窗口中选择正确的 `OpenRGB.exe`。
- 若 `manage_server = true` 且 `executable` 留空，Lumen 会在 `PATH`、exe 同目录及常见安装位置查找；指定了错误路径时不会自动回退。若想完全手动管理 OpenRGB，把 `manage_server` 设为 `false` 并自行以 SDK Server 模式运行。
- 远程 OpenRGB：`manage_server = true` 不适用，会记录“仅支持本机 OpenRGB”；请改为手动运行远程服务，或把 `host` 设为本机。

### 设备不出现 / 只接管了一部分 / 想单独接管显卡、内存、键盘

- 先确认 OpenRGB 自己能看到设备，并且 SDK Server 在 `backend.host:backend.port`（默认 `127.0.0.1:6742`）监听。
- 运行 `lumen.exe devices` 查看后端发现的设备、最终“已接管/未选中”状态及「方案」列（跟随全局 / 自定义 #XXXXXX N% / 保持熄灭 / `-`）。它是直连后端的调试命令：如果是托管模式且 Lumen 尚未启动，OpenRGB 可能也还没被拉起，请先运行 `lumen.exe` / `lumen.exe start`，或手动启动 OpenRGB 再运行。
- **默认只接管六类**（主板、机箱、机箱风扇、灯带、电源、散热器），所以显卡、内存、键盘、鼠标、手柄等显示“未选中”是正常的。要纳入某台设备：在原生界面「设备」页打开它的「接管」开关，或在 `[[backend.device_settings]]` 中为该设备写 `enabled = true`（可同时设置 `mode`/`color`/`brightness`）；也可把更多类别加入 `backend.include_kinds`、或用 `backend.include` 按设备名/「厂商 名称」额外纳入。
- 检查 `backend.include_kinds` / `backend.include` / `backend.exclude`：`include_kinds` 与 `include` 为“或”，`exclude` 优先；单设备 `device_settings.enabled` 最终覆盖所有全局规则。当前生效配置可在界面「设备」页或用 `lumen.exe status --json` 的 `devices[]`（`selected`、`scheme`、`scheme_color`、`scheme_brightness`）确认。修改配置保存后等待约 1 秒热重载（或在界面点「刷新设备」）；仅改设备接管/方案不会重启 OpenRGB。
- 若 OpenRGB 能识别但 Lumen 报“没有发现任何 RGB 设备”、权限错误或“没有设备被接管”：检查 OpenRGB 的设备识别/驱动与权限，确认至少有一台设备被接管（`lumen devices` 会提示检查 `include_kinds` / `include` / `exclude` / `device_settings`），必要时以管理员身份运行 Lumen 或升级为最高权限计划任务。

### 单设备方案不生效 / 设备一直不亮 / “保持熄灭”与“取消接管”的区别

- 只有 **已接管** 的设备才应用方案。在界面「设备」页打开该设备的「接管」开关，再选择「跟随全局 / 自定义 / 保持熄灭」；自定义时设置颜色与亮度后需要点击「应用方案」（或保存配置后等待热重载）。
- 「保持熄灭」是接管状态下的一种方案：全局开灯时该设备写全黑，全局关灯/手动关灯时仍然全黑；它**不会**让设备脱离接管，也不影响其他设备或定时开关。若你只是不想让 Lumen 再碰这台设备，请关闭「接管」（此时 Lumen 不再写入它，但它的灯光保持此前状态，不会自动熄灭）。
- 「自定义」只使用该设备自己的 `color`/`brightness`，不受全局颜色/亮度影响；调整全局亮度/颜色也不会改掉它保存的独立方案。若自定义颜色不生效，先用 `lumen devices` 确认该设备为“已接管”且方案列为“自定义 #XXXXXX N%”，再检查全局是否处于关灯/手动接管关灯状态、以及后端是否有错误。
- `[[backend.device_settings]]` 的 `mode` 只接受 `inherit`/`custom`/`off`；`key` 需匹配设备名称或「厂商 名称」（精确优先，其次通配符），`color`/`brightness` 必须合法。配置校验失败时旧配置继续运行，错误见 `daemon.log`。

### 设备没有 Direct 模式 / 部分设备无法控制

- 错误/日志形如：设备「XXX」没有 Direct 或逐灯（Per-LED）模式，无法软件控光。
- 处理方式任选其一：在界面「设备」页关闭该设备的「接管」；在 `[[backend.device_settings]]` 里为该设备写 `enabled = false`；或把该设备加入 `backend.exclude`（匹配设备名称或「厂商 名称」的通配符，例如 `exclude = ["*XXX*"]`）。保存后等待约 1 秒热重载，或在界面点「刷新设备」。**仅把方案设为「保持熄灭」不算排除**：仍属接管，需要可直控模式才能写黑。
- Lumen 对所有被接管设备做写入前校验：只要其中有一台没有可直控模式，整帧都不会写入。先把不可控设备排除/取消接管，其余设备才能受控。设备是否提供逐灯模式取决于 OpenRGB 驱动/硬件模式，Lumen 不能凭空补出该模式。

### 端口 47821 被占用 / 修改端口

- 启动失败时日志会包含“无法监听 127.0.0.1:<端口> ... 端口可能已被占用...”。该端口是本地内部 API（供界面后台线程与 CLI 使用），只监听 `127.0.0.1`。
- 推荐：先 `lumen.exe stop`；编辑 `config.toml` 的 `[server] port = <新端口>`；再重新运行 `lumen.exe`（或 `lumen.exe start`）。也可以改完后运行 `lumen.exe restart` 让新端口生效。
- 如果 Lumen 正在运行而你在配置里**热改**了 `server.port`：旧监听器不会迁移；Lumen 会在日志提示“本地 API 端口已改为 …，需重启”，并把实际绑定端口记录在 `status.port` 与 `state.json.http_port`。`lumen open` / `stop` / `restart` 等支持 `resolve_running_port` 找到旧进程；**请重启让新端口生效**。
- 启动新端口前，`lumen open` / `start` / `restart` 会先停掉 `state.json` 记录的旧端口实例，避免两个实例同时控制灯光。

### 权限 / 开机自启

- 普通权限的 HKCU Run 回退不需要管理员，但 OpenRGB 可能看不到 USB RGB 设备；`lumen install` 输出与 `lumen status --json` 的 `autostart.detail` 会显示当前是计划任务（最高/普通权限）还是 HKCU Run。
- 在**管理员终端**重跑 `lumen.exe install`（同一用户）可升级为最高权限计划任务，并自动清理旧的 HKCU Run 值；`lumen uninstall` 会同时清理两者。
- 如果 `lumen install` 报错“创建开机自启失败”，按提示查看 `schtasks`/注册表错误原因后再以管理员重试；`lumen uninstall` 删除任务失败时也提示以管理员运行。
- 修改/移动了 `lumen.exe` 或配置文件位置后，需要重新运行 `lumen install` 更新自启命令（并清理旧任务/Run 值后再登记）。

### 后端失败、重试与同步

- 后端写入失败后（`backend.ok = false`），调度循环**每 2 秒**自动重试一次，直到成功；成功恢复后日志会记录“与后端的连接已恢复，灯光状态已同步”。
- 后端正常期间，每 **60 秒**做一次幂等的整帧重同步（重新发现设备并重写当前目标），用于应对外部灯光变化或 OpenRGB 重启。
- 托管 OpenRGB 的启动失败/异常退出按 `5s → 10s → 20s → 40s → 60s` 退避重试；具体日志会写“将在 N 秒后重试（连续失败 M 次）”。
- 手动 on/off 等命令若已被后台接受但尚未作用到后端，CLI 会以非零状态退出并提示当前实际状态；指令仍会保留并在后台重试。用 `lumen.exe status` 查看 `in_sync`、`backend.ok` 与 `backend.error`。
- 由 Lumen 拉起的 OpenRGB 进程 PID 显示在 `lumen.exe status --json` 的 `backend.managed_pid`（人类可读的 `status` 在已托管成功时也会打印 “已托管 OpenRGB 进程 PID ...”）。只有本次进程自己拉起 OpenRGB 才会有该值；若 OpenRGB 是你手动启动的或上次遗留的进程，该字段可能为 `null`。`backend.managed` 只表示配置开启了托管。

### 日志、状态文件与重置

| 文件 | 默认路径（Windows） | 说明 |
| --- | --- | --- |
| 配置 | `%APPDATA%\Lumen\config.toml` | 可用 `--config` / `LUMEN_HOME` 改变；CLI/界面保存时会重写并丢注释。 |
| 日志 | `%APPDATA%\Lumen\daemon.log` | 追加写入；运行期间日志超过 2 MiB 时会滚动为 `daemon.log.1`（启动时也会检查）。界面日志页/状态 API 只展示最近一部分。 |
| 状态 | `%APPDATA%\Lumen\state.json` | 最近事件键、上次判定时刻 `last_tick_at`、手动接管、最近成功开关、实际 HTTP 端口、更新时间；损坏时备份为 `state.json.corrupt` 并回退默认。不要用它替代 `lumen uninstall`。 |

- 查看状态：`lumen.exe status` 或 `lumen.exe status --json`；界面日志视图显示最近日志（最新在上）。
- 若状态/配置异常，可先 `lumen.exe uninstall`，确认没有旧进程后按需备份并移除配置目录再重装；正常卸载不会自动清理这些文件。
- 若系统时间或时区不正确，定时会在错误时刻触发；先校准 Windows 时间/时区。

## 开发与测试

项目用 Cargo 管理（Rust 2024 edition）。主要依赖：`tokio`、`axum`、`clap`、`serde`/`serde_json`/`toml`、`chrono`、`anyhow`/`thiserror`；原生界面依赖 `eframe 0.31.1`（`egui`，Windows 使用 `wgpu`（DX12）与默认字体，`Cargo.toml` 注释说明本机实测 `glow`/OpenGL 只能得到空白窗口；非 Windows 使用 eframe 默认特性）、`tray-icon 0.21.0`、`rfd 0.15.4`。

```powershell
cd <克隆下来的仓库目录>
cargo test
cargo build --release
```

源码模块：

- `src/main.rs`：CLI 入口、无子命令默认启动原生窗口、安装/卸载/进程管理、状态打印；
- `src/gui.rs`：eframe/egui 原生窗口与自绘 WinUI 风格控件（含「设备」页逐台接管与独立方案）、系统托盘事件线程、rfd 文件选择、后台耗时操作；
- `src/guictl.rs`：`GuiSignals`（`show` 一次性请求与 `quit` 粘性退出标志）；
- `src/schedule.rs`：纯函数定时引擎（可按任意时间测试）；
- `src/core.rs`：共享状态机（真实到点判定 `last_tick_at`、手动接管、热重载、单设备接管/独立方案与后端轻量重建、连接字段变化才重启托管进程、同步重试、状态/日志）；
- `src/config.rs`：配置结构、校验（含 `include_kinds` 与 `device_settings`）、路径、原子写入、通配符、`effective_device` 接管/方案解析；
- `src/backend/`：`openrgb.rs`（OpenRGB SDK 协议 v5 最小实现：协商 `min(服务端, 5)`，读取控制器/模式、切换模式、按设备方案逐灯写颜色）、`openrgb_service.rs`（OpenRGB 托管与指数退避）、`mock.rs`（演示后端：主板 24 + 机箱风扇 48 默认接管、内存条 10 可选）、`mod.rs`（trait、公共类型、`apply_device_settings` 与 `device_led_color` 单设备着色）；
- `src/server.rs`：仅回环的本地 API、Host/Origin/Sec-Fetch-Site 防护、`spawn_gui_backend` 与调度循环；
- `src/client.rs`：CLI 的最小本地 HTTP 客户端；
- `src/service.rs`：Windows 计划任务 / HKCU Run 启动项 / Linux systemd 用户服务；
- `src/winutil.rs`：Windows 子进程标准句柄继承处理与独占终端黑窗口隐藏；`tests/e2e.rs`：CLI/HTTP 集成测试（使用 Mock 后端和临时目录/随机端口）。

测试覆盖与边界：

- **单元测试（当前 62 个）**：定时引擎、配置（含默认只接管机箱六类、`include`/`include_kinds`/`exclude` 与单设备 `enabled` 覆盖、`device_settings` 校验与 TOML 往返）、核心状态机（真实到点与规则编辑不清除手动接管、逐台接管/自定义/保持熄灭与持久化、只重建后端对象不重启 OpenRGB、空文件忽略、两次相同哈希才热重载等）、OpenRGB 线协议、OpenRGB 托管退避、Mock 后端（默认 2/3 台、72 LED 与内存条自定义方案）、本地 API 请求守卫、自启命令行/状态、HTTP 客户端解析、GuiSignals 等。
- **OpenRGB 线协议**：用内置的 **Fake OpenRGB server**（监听真实 TCP 端口的测试替身）自动测试帧格式、协议协商、控制器/模式解析、Direct 选择、亮度处理、逐灯写入、全黑熄灭、无 Direct 时的报错与不产生半套写入等。
- **集成测试（当前 7 个，`tests/e2e.rs`）**：前 6 个以 **无界面 `lumen daemon`** 在随机端口 + 临时 `--config` 下运行，覆盖健康检查与状态、on/off/auto/brightness/color 与持久化、schedule CRUD 及在线/离线路径、配置热重载与坏配置/空文件/恢复、HTTP 端点与校验（含无界面模式下 `/api/gui/show` 返回 409）、stop 清理等；第 7 个用库 API 直接驱动 `spawn_gui_backend + GuiSignals + Mock Core`（**不创建窗口/托盘**），验证 GUI 模式下 `/api/gui/show` 一次性显示信号、Host/Origin 跨站防护、以及 `/api/shutdown` 后后台线程自行退出并释放端口。为避免修改真实系统，集成测试**不调用 `install`/`uninstall`，不创建窗口，也不进行真实硬件操作**。
- **验证边界**：
  - OpenRGB 线协议既有内置 Fake OpenRGB server 自动测试，也在当前真实部署环境完成了真实 OpenRGB 托管、主板与显卡写入验证（见下）；**其它 OpenRGB 版本、其它主板/机箱与更多真实 RGB 硬件的完整兼容性未验证**。
  - **真实部署环境已验证的事实**：OpenRGB 1.1 便携版位于 `%LOCALAPPDATA%\Programs\OpenRGB\OpenRGB.exe`，由 Lumen 自动托管 `OpenRGB.exe --server`（不带 `--no-gui`）稳定运行；OpenRGB 识别到主板、显卡、键盘、手柄（具体型号不公开）；默认类别策略下只接管主板（4 台中 1/4）；已用 `lumen off` / `lumen auto` 验证真实写入路径；已用隔离无界面测试实例连接真实 OpenRGB，对真实主板应用独立自定义方案 `#FF8800 · 60%` 并成功同步（`scheme=custom, scheme_color=#FF8800, scheme_brightness=60, in_sync=true`），随后恢复全局 `#4FC3F7 · 80%`。验证中还通过界面把显卡打开接管并重启保留配置：主板 + 显卡共 5 颗 LED，均 `scheme=inherit`、全局 `#4FC3F7 · 80%`、`in_sync=true`；键盘与手柄未接管。**尚未对键盘/手柄执行接管写入，也未在真实显卡上测试独立自定义方案，其它硬件/OpenRGB 版本未验证。**
  - **Windows 计划任务 / Linux systemd 的验证边界**：自动化测试不调用 `install`/`uninstall`。本机正式安装时 `install` 已成功注册登录计划任务 `Lumen Lighting Daemon`（`State=Ready`、`RunLevel=Highest`、动作 `lumen.exe --config ... gui --minimized`），并自动移除了旧的 HKCU Run 值；但**本次没有注销/重启来实测登录自动触发**。Linux systemd 用户服务未在本机验证。
  - **HKCU Run 回退路径已在 LocalAppData 副本上人工烟测通过**（普通权限写入启动项、登录后静默驻留托盘）；这不等于所有机器/策略下均可用。
  - **原生 GUI / 托盘已实机验证的事实**：窗口正常启动，`docs/screenshot-native.png` 已更新为新版真实 OpenRGB 后端截图（深色主题、OpenRGB SDK 已连接、真实设备、默认仅接管主板 1/2 台）；窗口、中文字体与四个视图的基础布局正常。**收托盘新实现**：对窗口执行 `CloseMainWindow`（`WM_CLOSE`）后，进程仍存活且 `Responding=true`，窗口被最小化并带 `WS_EX_TOOLWINDOW` 工具窗口样式，任务栏不显示 Lumen 图标，CPU 空闲、WS 约 2 MB；运行 `lumen open` 后恢复 `WS_EX_APPWINDOW`、执行 `SW_RESTORE` 并置前，任务栏图标与标题恢复、`Responding=true`。**`--minimized` 启动**实测窗口处于最小化/工具窗口状态（iconic、扩展样式 `0x190`）、CPU 约 0.02 秒 / 4 秒、本机 API 正常，`lumen open` 可恢复。`/api/gui/show`、连续收托盘→显示多次、托盘状态下 `/api/shutdown` 干净退出并释放端口均已验证；GUI 运行期间用 CLI 改颜色/亮度、开关、恢复自动、新增定时均写入同一个 Core 并出现在日志。**新「设备」页的验证边界**：设备卡片、接管 Toggle、三种方案分段按钮、自定义颜色/亮度编辑器与“应用方案/取消”布局已在隔离 Mock 测试实例中渲染检查（`docs/screenshot-devices.png` 为其中的设备卡片示意，状态为演示/测试数据）；真实 OpenRGB 下逐台接管与独立方案的底层 Core/配置/应用链路由 62 个单元测试、上述真实 主板自定义方案测试，以及本次通过界面真实点击打开 独立显卡 接管并在重启后保留配置、与主板一起按全局颜色点亮（5 LED、`in_sync=true`）验证。**我方自动化 CUA 授权超时，未完成真实鼠标逐项点击**新设备页的 Toggle、色块、输入框、滑块与「应用方案」按钮；托盘菜单/图标点击与 rfd 文件选择框同样未逐项通过真实鼠标验证（收托盘流程通过 `CloseMainWindow`/`WM_CLOSE` 实测）。GUI 没有自动化像素/截图回归测试，集成测试不创建窗口。

## 当前限制与许可

- 每台设备只支持**单一静态颜色**（可跟随全局、独立自定义或保持熄灭）+ 软件调光 + 定时/手动 on/off；不包含硬件灯效、音乐律动、多区渐变、逐 LED 图案或同一设备内多色。
- “关闭”是软件写黑，不是切断主板 5V ARGB 或电源；OpenRGB 未识别设备、设备无 Direct/逐灯模式、BIOS/厂商软件抢占时无法保证控光。
- 未接入系统睡眠/唤醒通知；依赖 300 ms 轮询和启动/唤醒后的最近定时点补齐。
- 仅内置 OpenRGB 后端（真实硬件）和 Mock 后端（演示）；远程 OpenRGB 不托管；Lumen 不安装 OpenRGB/驱动。
- 退出或卸载 Lumen 后由 Lumen 拉起的 OpenRGB 可能仍在后台运行，需要时请手动退出；卸载不会删除配置、日志、状态或 exe。
- 原生界面仅提供桌面窗口 + 系统托盘，不提供远程访问或移动端控制；`lumen daemon` 只是无界面高级/测试模式。
- 版本 `0.1.0`，采用 **MIT License**（见 [LICENSE](LICENSE)）。当前真实部署环境已验证 OpenRGB 1.1 托管、设备识别、默认仅接管主板、主板真实写入与独立自定义方案、界面接管独立显卡并在重启后保留配置（与主板一起按全局颜色点亮，5 LED、`in_sync=true`），以及收托盘后的 CPU/工作集优化；**尚未验证**其它主板/设备兼容性、真实显卡的独立自定义方案、键盘/手柄接管写入、新设备页全部控件的真实鼠标逐项点击、注销重登后计划任务自动触发与 Linux systemd 安装。请先在演示模式确认定时与设备方案，再在目标机器上逐步验证。
