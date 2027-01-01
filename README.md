# Lumen · 机箱灯光管家（原生桌面版）

简体中文 | [English](README.en.md)

Lumen 是一个用 **Rust** 编写的原生桌面机箱灯光小工具：通过 **OpenRGB SDK** 控制主板/机箱灯光，提供主板厂商软件通常没有的**可靠定时关闭/打开灯光**，以及手动的点亮、熄灭、亮度与颜色调节。默认只接管机箱/主板类灯光；显卡、内存、键盘、手柄等其他设备可在软件里逐台打开接管，并为每台接管设备设置独立的静态颜色、亮度或“保持熄灭”。定时规则可按设备范围生效（例如只关某台风扇），并可在界面中编辑已有规则。

一个 `lumen.exe` 同时包含**原生桌面窗口、系统托盘、调度与状态机、本地 API、OpenRGB 托管和开机自启安装**。直接运行就会打开 WinUI 3 / Fluent 风格的原生窗口；点右上角 × 关闭按钮会**收进系统托盘通知区**（Windows 11 默认在任务栏右下角 `^` 隐藏图标面板中）继续在后台工作：窗口先最小化再隐藏（`SW_MINIMIZE`→`SW_HIDE`），任务栏和 Alt+Tab 都不再显示 Lumen，桌面左下角也不会留下细小标题栏残影；标题栏的“—”按钮才是普通最小化到任务栏（保留任务栏按钮与 Alt+Tab）。登录自启的 `gui --minimized` 同样只驻留托盘。不需要浏览器、不需要命令行、也不需要任何 `.bat` / `.ps1` 脚本。

> 当前版本 `0.2.6`，许可 MIT（见 [LICENSE](LICENSE)）。实现细节见 [docs/DESIGN.md](docs/DESIGN.md)，带注释的配置示例见 [config.example.toml](config.example.toml)。

![原生窗口概览（真实 OpenRGB 后端，默认只接管主板）](docs/screenshot-native.png)

*原生窗口概览（真实 OpenRGB 后端）：OpenRGB SDK 已连接，默认只接管主板类设备（截图中已枚举 2 台设备，仅接管 1 台、1 颗 LED），其余设备不写入。左侧导航为概览 / 定时 / 设备 / 日志（截图为上一版四页面导航；当前版本新增「设置」页，共五个页面）。*


## 核心特性

- **原生桌面窗口 + 系统托盘**：基于 `eframe/egui 0.31` 自绘 WinUI 3 / Fluent 风格界面，`tray-icon` 提供托盘图标与菜单，`rfd` 提供系统文件选择框。不打开浏览器，没有内置 WebView，也不用命令行才能操作。
- **关闭按钮 × 收进系统托盘通知区（v0.2.4）**：点右上角 × 后，窗口先切为工具窗口并最小化、紧接着隐藏（`SW_MINIMIZE`→`SW_HIDE`），**任务栏按钮消失、Alt+Tab 切不到、桌面左下角的细小标题栏残影也被消除**，只在托盘通知区保留图标（Windows 11 默认收在任务栏右下角 `^` 隐藏图标面板），进程继续定时/调光。标题栏的**“—”按钮**才是普通最小化到任务栏（保留任务栏按钮、Alt+Tab 可切换）。真正退出仅托盘「退出」、`lumen stop`、`/api/shutdown`（或托盘不可用时关闭）。修复重启后关闭无响应的首帧 HWND 缓存（`raw-window-handle` 0.6）继续保留。
- **单文件下载即用**：GitHub Release 页面提供 Windows x64 单文件 `Lumen-v0.2.6-windows-x64.exe`，保存后双击即可运行；源码构建得到的是同一个 `lumen.exe`，功能一致。
- **默认只接管机箱/主板类，其他设备逐台可选**：默认类别为 `主板 / 机箱 / 机箱风扇 / 灯带 / 电源 / 散热器`；显卡、内存、键盘、鼠标、手柄等仍显示在设备列表但默认不写入。可在界面「设备」页逐台打开接管，或写入 `[[backend.device_settings]]`。
- **每台设备可选灯光方案**：已接管设备可选「跟随全局」（使用全局颜色/亮度）、「自定义」（本设备独立颜色与 1–100 亮度）或「保持熄灭」（全局开灯时也保持全黑）；全局关灯或手动关灯时所有接管设备统一熄灭。单台设备的方案不影响全局或其他设备。
- **可靠定时，可按设备定向**：每条规则可设 `targets`（空 = 全部受接管设备），按系统本地时间、按星期循环触发；每台受接管设备取“最近一次适用于它的启用规则”的动作，没有适用规则默认点亮；补齐睡眠/关机期间错过的定时点，同分钟冲突熄灭优先。
- **规则可编辑、手动接管安全**：界面可编辑已有规则的名称/动作/时间/星期/启停/适用设备（HTTP `PUT /api/schedules/{index}` 等价）。手动全局开/关与自动计划不完全一致时进入手动接管并统一覆盖全部受接管设备；新增、编辑、启停或删除规则都不会误清除手动接管，直到任一启用规则的下一个定时点**真实到达**（或 `lumen auto` / 托盘「恢复自动」）。
- **HSV 调色盘**：概览页全局颜色区与设备自定义方案编辑器支持拖动 HSV 色轮（色相/饱和度）和明度滑条，取色时实时预览并同步 HEX；只有点「应用」/「应用方案」才写入 Core。保留原有 9 个预设色块和 HEX 输入框；调色盘收起时不绘制，不影响托盘性能。
- **修复“每隔几分钟整个机箱闪一下”（v0.2.1）**：每 60 秒的周期任务改为只读后端巡检（只读取设备清单/确认连接，不清模式、不写 LED）；仅在状态变化时写硬件。OpenRGB 已处于目标 Direct 且该模式无亮度字段时（本机 USB ARGB 主板与两条内存控制器，Direct `flags=0x20`）跳过冗余 `UpdateMode`，只写 LED；带亮度字段的独立显卡 Direct（`flags=0x130`）仍切换以拉满设备亮度。已修复并部署导致闪烁的周期性重写/重复模式切换；实际观感是否完全消除仍待用户实机确认。
- **设置页管理开机自启与托盘**：侧栏第 5 项「设置」（齿轮图标）含「开机自启」「托盘与后台」「开始菜单」「运行环境」四张卡片；可查看当前自启机制与详细信息，并直接「启用开机自启」/「关闭开机自启」；优先 HIGHEST 登录计划任务，失败回退 HKCU Run。另显示版本、配置文件、灯光后端、运行状态（PID 与自动/手动）和本地 API 地址。权限判断读取计划任务的 XML `RunLevel`，不受系统显示语言影响。
- **可隐藏系统托盘图标（v0.2.6）**：设置页新增「托盘与后台」卡片，可一键隐藏/恢复系统托盘通知区（任务栏右下角 / Windows 11 `^` 隐藏图标面板）的 Lumen 图标，设置写入 `[ui] hide_tray_icon` 并立即持久化。隐藏图标后程序仍继续在后台运行，定时与灯光守护不受影响；点窗口 × 仍收后台不退出，`lumen open`/再次打开 Lumen/`/api/gui/show` 可唤出窗口，`lumen stop`/`/api/shutdown` 可退出；重启/登录保持设置。
- **开始菜单快捷方式与界面开关（v0.2.6）**：设置页新增「开始菜单」卡片，可创建/移除带 Lumen 应用图标的开始菜单快捷方式；开启后可在 Windows 开始菜单搜索「Lumen」打开桌面窗口。也可用新 CLI `lumen start-menu on|off|status` 管理。开关持久化到 `[ui] start_menu_shortcut`（默认 false）；只影响开始菜单入口，不影响托盘图标、后台运行、定时开关灯与灯光守护；热重载/重启保持同步。
- **单个可执行文件常驻**：原生界面、系统托盘、调度循环、OpenRGB 托管、本地 API 都在同一个 exe 与同一进程内（本地 API 使用后台线程），无需额外运行时或脚本。
- **开机自启双路径（Windows）**：优先注册**最高权限登录计划任务** `Lumen Lighting Daemon`；v0.2.5 起任务被改写为**无运行时长限制**（`ExecutionTimeLimit=PT0S`）、**失败后自动重启**（`RestartOnFailure`：1 分钟后重试，最多 3 次）并关闭电池相关的停止/禁止启动策略；普通权限下自动回退到当前用户 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 的 `Lumen` 启动项（直接 Win32 注册表 API）。登录后静默驻留系统托盘；Linux 使用 systemd 用户服务。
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
5. **内存灯（RAM）需要 OpenRGB 以管理员权限运行，并安装第三方 PawnIO 驱动**（Windows 上 OpenRGB 通过 SMBus/I2C 访问如 ENE 控制器的 DDR5 内存灯）。Lumen 的最高权限登录计划任务会在登录时以最高权限启动托管 OpenRGB，因此可访问；若从普通权限终端手动启动，OpenRGB 可能检测不到内存。PawnIO **不是 Lumen 自带**：官方来源 [pawnio.eu](https://pawnio.eu/)，本次从官网下载 `PawnIO_setup.exe` 安装 2.2.0 版，代码签名 Valid（签名者 `namazso.eu`），静默安装参数 `-install -silent`，默认安装到 `C:\Program Files\PawnIO`；卸载可用安装器 `-uninstall -silent` 或在系统“已安装的应用”中卸载“PawnIO 2.2.0”。是否识别你的内存条取决于 OpenRGB 支持与内存控制器，不能保证所有品牌/型号。
6. **主板 ARGB 接口的 LED 数量由 OpenRGB 灯区配置决定**：如果 OpenRGB 把某个 `Addressable RGB Header` 报告为 0 颗 LED，Lumen 就不会向它写灯（表现为机箱风扇/灯带不亮或关不掉）。此时需在 OpenRGB 中把对应灯区 Resize Zones 到实际 LED 数（本次三个灯区各设为 100 颗，主板合计 301 颗 LED），再让 Lumen 重新同步。Lumen 当前不自动猜测每个 ARGB 接口的 LED 数；详见[排障](#机箱-argb-风扇灯带不亮或关不掉灯区-led-数为-0)。

### 重要边界（请先读）

- **“关闭灯光”= 软件熄灯**：Lumen 把选中设备的所有 LED 写成 RGB `[0, 0, 0]`（全黑）。这**不是**切断主板 5V ARGB 供电、电源供电或整机电源；设备仍可能通电待机。
- **不能保证控光的场景**：OpenRGB 没有识别到设备；设备没有 `Direct` 或带逐灯（Per-LED）颜色的模式；BIOS、主板厂商灯控软件、其它 RGB 程序或固件重新抢占了控制器。遇到这些情况，Lumen 可能报错、灯光不变或被其它软件改回。
- **每台设备是单一静态颜色，不支持逐灯/分区/动态效果**：每台被接管设备的所有 LED 使用同一颜色（可跟随全局，或自定义为该设备自己的颜色与 1–100 软件亮度，或保持熄灭）；应用时会把设备切到 `Direct`（或可逐灯的模式）。不支持硬件灯效、音乐律动、多区渐变、逐 LED 图案或同一设备内多色。
- **已在实际部署环境验证的范围**：当前环境为两条 RGB DDR5 内存条，使用 OpenRGB 1.1 便携版（`%LOCALAPPDATA%\Programs\OpenRGB\OpenRGB.exe`），由 Lumen 以管理员权限自动托管 `OpenRGB.exe --server` 稳定运行。安装 PawnIO 2.2.0 并重启 OpenRGB 后，共枚举到 6 台设备：主板、独立显卡、两条 `ENE DRAM` 内存（每条 8 颗 LED）、键盘、手柄。默认六类策略仍只接管主板；验证中通过设备页打开显卡接管（重启后保留配置），并用 `key = "ENE DRAM"`、`enabled = true`、`mode = "inherit"` 同时接管两条同名内存条。v0.2.1 实际部署后启动约 12 秒已发现并接管 4 台（主板 + 独立显卡 + 两条 ENE DRAM），共 321 颗 LED（主板 301 + 显卡 4 + 内存 16），`on=true`、`mode=auto`、`in_sync=true`，当前全局颜色 `#B2E6F7`、亮度按用户设置为 100%；键盘与手柄随后热插拔发现、未接管。此前已用 `lumen off` / `lumen auto` 验证真实写入；主板三个 ARGB 灯区经 OpenRGB ResizeZone 各设为 100 颗 LED 后，主板为 301 颗（1+100+100+100），`lumen off` 写入全黑后用户确认机箱灯正常熄灭；隔离实例对真实主板应用独立自定义 `#FF8800 · 60%` 并成功同步，随后恢复全局。正式实例本地 API（v0.2.0 实测）已验证 POST 新增定向 `ENE DRAM` 规则（targets/label 正确）、PUT 编辑已有规则（改名/时间/星期/启停/多 targets）、DELETE 删除后恢复原 2 条规则且 `in_sync=true`（测试规则已清理）。GUI 调色盘/定时编辑/多选布局与 v0.2.1 设置页布局由 native-ui 在隔离 Mock 实例验证（临时截图不作正式截图引用）；真实 GUI 用户确认 ARGB 关灯正常。**闪烁修复**：每 60 秒周期改写已改为只读巡检，且设备已处于无亮度字段的目标 Direct 时跳过重复 `UpdateMode`；已修复并部署，实际观感是否完全消除仍待用户实机确认。**尚未验证**其它内存品牌/型号、键盘/手柄接管写入、显卡独立自定义方案、设置页按钮的真实鼠标点击、注销重登自动触发与 Linux systemd。详见[开发与测试](#开发与测试)。

## 快速开始

### 1. 直接下载运行（推荐给普通用户）

在 [GitHub Releases v0.2.6](https://github.com/XD5522/lumen/releases/tag/v0.2.6) 页面下载 `Lumen-v0.2.6-windows-x64.exe`（直链：[Lumen-v0.2.6-windows-x64.exe](https://github.com/XD5522/lumen/releases/download/v0.2.6/Lumen-v0.2.6-windows-x64.exe)，仓库源码：[XD5522/lumen](https://github.com/XD5522/lumen)）：

- **单文件、双击即运行**：保存后直接双击，不需要安装程序或任何运行时。首次运行且没有配置时，会自动创建 Mock 演示配置并打开原生窗口，不控制真实硬件。
- **需要真实控光请另装 OpenRGB**，然后在原生窗口的「设备」页选择 `OpenRGB.exe`，或以管理员终端运行 `install --openrgb-path "C:\OpenRGB\OpenRGB.exe"` 安装开机自启（见下文）。
- 本次 `v0.2.6` Windows x64 release 产物为 12,590,592 字节，SHA-256：`efc1864e9ebacbe1f294921b8032ef4c56e13a51e68938aa40e6a990a99ed90a`。仓库内 [dist/lumen.exe](dist/lumen.exe) 与本次 release 构建哈希一致；Release 资产文件名带上版本与平台。
- **下载版与源码构建版的关系**：Release 文件就是执行 `cargo build --release` 得到的单个 `lumen.exe`，功能完全相同；下载版不需要 Rust 工具链。Release 资产与 `SHA256SUMS.txt` 一并发布在 [v0.2.6 Release](https://github.com/XD5522/lumen/releases/tag/v0.2.6)。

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
- 安装登录自启：管理员权限下优先创建**最高权限计划任务** `Lumen Lighting Daemon`；v0.2.5 起在创建任务后会导出任务 XML、取消默认的 72 小时运行上限并加入 1 分钟×3 次失败重启策略，再重新注册任务（仍保留最高权限、登录触发与原 exe/配置命令行）。若任务创建或改写失败则回退到**当前用户 HKCU Run 启动项**（不需要管理员，但 OpenRGB 可能无法访问 USB 灯光设备，输出会提示以管理员重跑）。成功登记计划任务时会清理旧的 HKCU Run 值，避免重复启动。
- 立即无窗口启动到系统托盘（`lumen.exe --config <配置> gui --minimized`），不弹出浏览器；后台由 Lumen 自动拉起并守护 OpenRGB。
- 不安装任何 `.bat` / `.ps1` 脚本；卸载时也不会删除 OpenRGB。

如果是**普通权限终端**运行同一条命令：通常无法创建最高权限任务，Lumen 会回退写入 `HKCU\...\Run` 并提示“若 OpenRGB 无法识别 USB 灯光设备，请以管理员身份重新运行 `lumen install` 升级为最高权限计划任务”。

**内存灯与机箱 ARGB 的前置条件：**

- **内存灯（如 ENE DRAM）**：先安装 PawnIO 并让 OpenRGB 以管理员权限运行（本机的最高权限计划任务或管理员终端启动即可）；普通权限启动的 OpenRGB 可能看不到内存灯。OpenRGB 识别到内存后，还需在 Lumen 设备页逐台/按名称打开接管（`内存` 类别不在默认六类中）。安装、验证与卸载见[重要边界](#重要边界请先读)与[排障](#内存灯ram不显示--ene-dram-识别不到)。
- **机箱 ARGB 风扇/灯带**：确认 OpenRGB 中对应 `Addressable RGB Header` 灯区的 LED 数不是 0；若是 0，先在 OpenRGB 里 Resize Zones 到实际长度（本次设为每个 100 颗），再让 Lumen 重新同步。Lumen 不自动猜测灯带长度，详见[排障](#机箱-argb-风扇灯带不亮或关不掉灯区-led-数为-0)。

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
- **关闭窗口**：点右上角 × 会把 Lumen **收进系统托盘通知区**（v0.2.4）：窗口切换为工具窗口后先最小化再隐藏（`SW_MINIMIZE`→`SW_HIDE`），任务栏按钮消失、Alt+Tab 切不到、桌面左下角不再残留细小标题栏；只在托盘通知区的隐藏图标面板保留图标（Windows 11 默认在任务栏右下角 `^` 里），进程继续后台运行、继续定时与调光。点托盘图标左键/双击、托盘菜单「显示 Lumen」或运行 `lumen.exe open` 恢复窗口、任务栏按钮与 Alt+Tab。标题栏的**“—”最小化按钮**仍是普通最小化到任务栏（保留任务栏按钮/Alt+Tab），与关闭按钮 × 不同。要真正退出请用托盘菜单「退出」、`lumen.exe stop` 或 `lumen.exe uninstall`。
- **查看状态**：`lumen.exe status`（或 `--json`）。
- **退出并取消自启**：`lumen.exe uninstall`（保留配置、状态与日志；不会删除 OpenRGB 或 exe）。
- 托盘图标右键菜单提供「显示 Lumen」「开灯」「关灯」「恢复自动」「退出」；左键单击/双击托盘图标显示窗口（具体以界面章节为准）。

## 原生桌面窗口与系统托盘

Lumen 的主界面是 Windows 桌面上的原生小工具窗口（截图见页首“原生窗口概览（真实 OpenRGB 后端，默认只接管主板）”，以及设备页的隔离实例示意图）：默认标题 `Lumen · 机箱灯光管家`，初始约 1080×720（最小 900×600）。界面用 egui 自绘为 WinUI 3 / Fluent 风格——圆角卡片、胶囊 ToggleSwitch、滑块、分段按钮、徽章与 InfoBar；使用系统字体（Windows 优先 Segoe UI 与微软雅黑），不需要安装任何运行时，也不使用嵌入式浏览器或 WebView。

**窗口布局与主题**

- 左侧是自绘 `NavigationView` 风格侧栏：顶部 Logo 与「Lumen / 机箱灯光管家」，五个页面「概览 / 定时 / 设备 / 日志 / 设置」（「设置」使用齿轮图标），底部是“守护运行中/未运行”“已同步/同步中/后端未连接”状态徽章、版本号与本地 API 端口（`127.0.0.1:<port>`）。窗口很窄时侧栏收窄为图标栏。
- 右侧页头显示当前页面标题与副标题；右上角有后端状态胶囊（演示模式 / `<后端>` 已连接 / 后端未连接，点击跳到设备页）和浅色/深色主题按钮。
- 主题默认跟随系统（Windows 浅色/深色）；点击右上角按钮可手动在浅色/深色间切换，手动切换后本次运行不再跟随系统（不会保存到配置）。
- 顶部可能显示 InfoBar：错误提示（可关闭）、后台任务进行中的说明、约 6 秒后自动消失的成功通知。

**五个页面**

1. **概览**（默认页）
   - 左侧「实际灯光状态」卡：自绘光晕预览（点亮时随颜色与亮度变化，熄灭时变灰）、标题「灯光已点亮/已熄灭」、当前亮度与颜色、模式徽章（自动模式/手动接管）和同步徽章（已同步/同步中…/后端未连接）；下方 ToggleSwitch「点亮灯光」手动开/关，手动接管时旁边出现「恢复自动」按钮，右侧提示当前是自动还是手动接管。
   - 左侧「亮度」与「颜色」卡：这里是**全局**亮度和**全局**颜色，只对方案为「跟随全局」的接管设备生效，不会覆盖自定义设备。亮度滑块 1–100（松开/点击结束时提交），灯光熄灭时提示“修改将在下次点亮时生效”；9 个预设色块（蓝、青、绿、琥珀、橙、红、玫红、紫、暖白）点击即应用；「自定义」输入框输入 `#RRGGBB` 后点「应用」或回车，格式错误会显示错误提示。颜色标题右侧新增**「调色盘」按钮**：展开后显示自绘 HSV 色轮（角度=色相、半径=饱和度）、明度 V 滑条（0–100%）、当前取色预览与 HEX/HSV 读数；点击或拖动色轮/明度只更新输入框与预览，**不会直接写 Core**，需再点「应用」或按回车才写入灯光；点「收起调色盘」后面板不绘制，不增加托盘空闲开销。
   - 右侧「下次定时」：下一次触发时间、点亮/熄灭徽章、规则名、中文日期与倒计时；没有启用规则时显示「默认点亮」与「去添加规则」。
   - 右侧「规则预览」：前 4 条规则（时间、动作、名称、下一条/已停用标签），点击行或「查看全部」进入定时页。
   - 右侧「运行环境」：后端标签（演示/真实）、端点、接管设备数/发现总数与 LED 数、运行时长、本地 API 地址。
2. **定时**（可编辑规则、按设备多选适用范围）
   - 左侧「定时规则」：时间、名称、点亮/熄灭徽章、重复星期与「下一条」标记；每条规则第三行显示「适用」范围（`targets_label`，悬停可看完整列表）。每条规则右侧有启用/停用 ToggleSwitch、**编辑按钮**（铅笔图标，悬停“编辑规则”）和删除按钮。正在编辑的规则高亮并标记「编辑中」。界面支持新增、编辑、启停、删除；仍不提供调整规则顺序。
   - 右侧表单在新增时标题为「添加规则」，点编辑按钮后变为「编辑规则」并回填该规则的全部字段（名称/动作/时间/星期/启用/适用设备），显示“正在编辑「…」”与提示“修改后点击「保存修改」立即生效；编辑规则不会重置当前的手动接管状态。”底部主按钮变为「保存修改」，并有「取消编辑」。
   - 「适用设备」选择区：默认选中「全部设备 · 所有受接管灯光」（`targets=[]`，对之后新接管的设备也生效）；也可点击列表中的一台或多台设备，当前为“全部”时点击某台变为只选它，再点击可加选/取消，最后一台取消后自动回到“全部设备”。设备行显示“名称 · 类别”，未接管设备带“（未接管）”；同名设备只显示一行并同时生效。已保存但当前未发现的设备名或通配符（例如离线设备、手工/CLI 写入的 `targets`）会以警示条目“指定：…（当前未发现，点击移除）”**原样保留**，不会被编辑表单误删。下方显示“当前选择：全部设备”或“N 台（摘要）”。
   - 其余表单字段：名称（最多 40 字符）、动作（点亮/熄灭）、时间（24 小时制 `HH:MM`）、重复星期（一 至 日七个选择块，以及「每天 / 工作日 / 周末」快捷按钮）、启用/停用开关（新增时为「添加后立即启用」，编辑时为「启用这条规则」）。提交时 `targets` 去空白、按名称忽略大小写去重并限制最多 64 项；编辑保存调用 `update_schedule_at`，重名校验排除自身；校验失败在表单内显示错误并保留输入，成功后退出编辑态、清空表单并刷新列表。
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
     - **自定义**：先在卡片内编辑（颜色 9 个预设色块、`#RRGGBB` 输入框与预览、可展开的**「调色盘」**——HSV 色轮 + 明度 V 滑条 + 实时预览/HEX/HSV 读数、1–100 亮度滑块，均只作用于这台设备），再点「应用方案」才会写入 Core；未应用前会提示“自定义方案尚未应用”，若当前生效方案原本不是自定义，还可点「取消」放弃草稿。拖动色轮/明度只更新本地草稿并标记待应用，不写 Core，也不会被定时刷新覆盖；「收起调色盘」后不绘制面板。应用成功后会清掉草稿并按 Core 结果重建（调色盘展开状态保留），失败则保留草稿、展开状态和错误提示。
   - 所有设备接管/方案修改都在后台线程执行，期间显示进度并暂时禁用控件；Core 只重建后端对象并重新应用灯光，**不会重启 OpenRGB 进程**。修改会写回 `[[backend.device_settings]]`，可在 `config.toml` 中继续手工调整。
4. **日志**：显示最近最多 80 条运行/操作/定时/同步记录（最新在上），可滚动查看。
5. **设置**（齿轮图标，开机自启、托盘与后台、开始菜单、运行环境与版本信息）
   - 侧栏第 5 项，页头副标题“开机自启、托盘与后台、运行环境与版本信息”。首次进入设置页时读取一次开机自启状态并缓存，不在每帧或状态轮询中查询；点击右上「重新读取状态」、或安装/卸载任务结束后（无论成功失败）才重新读取。
   - 「开机自启」卡片：标题旁状态徽标「已启用」/「未启用」/「读取中…」，右上「重新读取状态」链接（busy 时禁用）；说明文字为“登录 Windows 后自动启动 Lumen 到系统托盘（不弹出窗口），让定时开关灯与后端守护持续生效。优先使用最高权限的登录计划任务，失败时回退到当前用户的启动项；更高权限可保证 OpenRGB 稳定访问主板、内存等灯光设备。”；下方「当前机制」「详细信息」两行显示实际自启状态（如 `Windows 计划任务（登录时触发）` / `已安装，使用最高权限运行`）。尚未读取到时显示“正在读取开机自启状态…”。
   - 已启用时显示标准按钮「关闭开机自启」，旁边提示“关闭后，下次登录 Windows 时 Lumen 不会自动启动到托盘；当前正在运行的 Lumen 不受影响。”；未启用时显示主按钮「启用开机自启」（带勾选图标），旁边提示“启用后会注册登录启动任务；若系统拒绝最高权限计划任务，会自动回退为当前用户启动项。”
   - 点击后按钮禁用并显示 InfoBar「正在更新开机自启设置，请稍候…」；后台线程使用当前正在运行的 exe 与快照中的配置文件路径调用 `lumen::service::install_autostart` / `uninstall_autostart`。成功后顶部成功通知显示 service 返回的说明，失败显示顶部错误 InfoBar；任务结束（成功或失败）后都会重新读取真实状态。
   - 「托盘与后台」卡片（v0.2.6，位于「开机自启」与「开始菜单」之间）：标题旁状态徽标按实际情况显示「托盘图标显示中」（success）/「托盘图标已隐藏」（warning）/「托盘不可用」；右上开关「隐藏系统托盘图标」（绑定快照 `hide_tray_icon`，`busy` 时禁用）。说明文字为：开启后 Lumen 托盘图标会从任务栏右下角通知区域（Windows 11 的 `^` 隐藏图标面板）移除，但程序仍继续后台运行，定时开关灯与灯光守护不受影响；隐藏图标后点窗口右上角 X 仍会把窗口收进后台而不退出；想重新显示界面可运行 `lumen open` 或再次打开 Lumen；要彻底退出请运行 `lumen stop`，或先关闭本开关恢复托盘图标再从托盘菜单选择「退出」；该开关会保存到配置文件，重启后保持。底部「当前状态」行对应显示“托盘图标已隐藏 · 程序继续在后台运行，定时与灯光守护正常”/“托盘图标显示中 · 左键单击唤出窗口，右键打开菜单”/“托盘功能不可用（关闭窗口将直接退出 Lumen）”；托盘不可用且配置为隐藏时额外提示此开关不会改变行为。
   - 点击开关立即通过 `core_try` 调用 `Core::set_hide_tray_icon_at(target, Local::now())`，修改并保存 `config.toml` 的 `[ui] hide_tray_icon`，不触发灯光重写；成功顶部通知显示“已隐藏系统托盘图标，Lumen 继续在后台运行；需要时运行 lumen open 或再次打开 Lumen 可显示窗口。”或“已恢复显示系统托盘图标。”，失败显示“切换托盘图标显示失败：…”。`refresh_snapshot()` 末尾 `sync_tray_visibility()` 通过 tray-icon 的 `TrayIcon::set_visible(!want_hide)` 即时隐藏/恢复图标，**不销毁 TrayIcon、不停止托盘工作线程、不退出进程**；图标恢复后左键唤出/右键菜单行为不变。根因背景：v0.2.4 以前用 Drop TrayIcon 隐藏会触发 tray-icon 内部 `NIM_DELETE` 失败提示，v0.2.6 改用 `set_visible(false/true)` 只从通知区域移除/恢复图标，更稳。
   - 「开始菜单」卡片（v0.2.6，位于「托盘与后台」与「运行环境」之间）：标题旁徽标「快捷方式已启用」（success）/「未启用」（secondary）；右上开关「在开始菜单显示 Lumen」（绑定快照 `start_menu_shortcut`，`busy` 时禁用）。说明文字：开启后会在 Windows 开始菜单的程序目录创建带 Lumen 应用图标的快捷方式，之后可在开始菜单直接搜索「Lumen」并打开桌面窗口；关闭会移除该快捷方式；该开关只影响开始菜单入口，不影响托盘图标、后台运行、定时开关灯与灯光守护；设置保存到配置文件，热重载或重启后保持同步。底部「当前状态」行显示“已创建开始菜单快捷方式 · 可在开始菜单搜索 Lumen 打开窗口”或“未创建开始菜单快捷方式”。
   - 点击开始菜单开关会取 `std::env::current_exe()`，用 `spawn_task` 在后台线程调用 `Core::set_start_menu_shortcut_at(target, &exe, Local::now())`（创建/移除快捷方式要调用 PowerShell，约半秒到一秒，不卡 UI）；`busy` 期间显示“正在创建开始菜单快捷方式…”或“正在移除开始菜单快捷方式…”并禁用控件；成功顶部通知“已创建开始菜单快捷方式，可在开始菜单搜索 Lumen。”或“已从开始菜单移除 Lumen 快捷方式。”，失败显示顶部错误 InfoBar（如无法取当前 exe 也提示“无法获取当前 Lumen 程序路径，暂不能创建开始菜单快捷方式：…”）；任务完成后 `poll_task` 统一提示并 `refresh_snapshot()`，开关随快照更新。
   - 「运行环境」卡片：版本（`Lumen v{version}`）、配置文件、灯光后端（`<后端> · 已连接 / 演示模式（不控制真实硬件） / 未连接`）、运行状态（`运行中（PID N）· 自动模式 / 手动接管`，或“守护未运行”）、本地 API（`127.0.0.1:<port>`）。

**系统托盘**

- 右键托盘图标弹出菜单：「显示 Lumen」、分隔线、「开灯」「关灯」「恢复自动」、分隔线、「退出」。左键单击或双击托盘图标也会显示主窗口。
- 关闭窗口（右上角 ×）在 v0.2.4 是**收进系统托盘通知区**：UI 捕获 `CloseRequested` 后发送 `ViewportCommand::CancelClose` 并置位 `hide_request`（非 Windows 回退 `Visible(false)`）；托盘工作线程调用 `enter_tray` 把窗口改为 `WS_EX_TOOLWINDOW`（去掉 `WS_EX_APPWINDOW`），先 `ShowWindow(SW_MINIMIZE=6)` 让 `wgpu` 收到 0×0 Resize/停止渲染，紧接着 `ShowWindow(SW_HIDE=0)` 隐藏窗口——这样既消除桌面左下角“最小化工具窗口”留下的 237×39 细小标题栏残影，又不会像早期直接 `Visible(false)` 那样 100% 空转。窗口最小化并隐藏后**不再占任务栏、不出现在 Alt+Tab**，只在托盘通知区隐藏图标面板保留图标，进程继续后台运行；约 120 ms 后工作线程回收工作集（实测 WS≈3 MB、CPU 0 s/3 s、`visible=False`、`iconic=True`、`ex=0x190`）。标题栏的**“—”按钮**由系统普通最小化到任务栏，保留任务栏按钮、Alt+Tab 仍可切换。最小化/托盘期间暂停约 250 ms 定时重绘，CPU 空闲（见[性能与资源占用](#性能与资源占用)）。
- 从任务栏点击图标由系统还原；点击托盘左键/双击、托盘菜单「显示 Lumen」、`/api/gui/show` 或运行 `lumen.exe open` 时，托盘工作线程 `worker_show` 只做原生 `SW_RESTORE`/`SW_SHOW`/置前并置位 `restore_request=true`、`ctx.request_repaint()`，**不再从工作线程调用 `ctx.send_viewport_cmd`**（v0.2.6 稳定性修复：最小化/后台时该调用可能阻塞，导致之后的关闭信号无人处理）；UI 线程在 `handle_window_events` 开头消费 `restore_request` 并调用 `show_window(ctx)` 同步 winit/egui 的可见与焦点状态，恢复窗口与标题。该修复解决了“后台启动后用 `lumen open` 唤出、再点 × 无法收后台/窗口停住”的问题。更新循环末尾只要 `visible_flag=true` 就保持约 250 ms 轻量刷新（不再依赖 egui 的 minimized 状态），收后台/托盘隐藏（`visible_flag=false`）时停止定时重绘。要真正退出请用托盘菜单「退出」、`lumen.exe stop` 或 `/api/shutdown`（或托盘创建失败时点关闭）；最小化状态下退出时工作线程若检测到 `IsIconic` 会先恢复再投递 `WM_CLOSE`，可正常结束进程。
- 如果在设置页开启「隐藏系统托盘图标」（`[ui] hide_tray_icon = true`），托盘通知区不再显示 Lumen 图标（Windows 11 默认在任务栏右下角 `^` 面板），但进程、托盘工作线程与定时/灯光守护继续运行；此时点 × 仍收后台不退出，`lumen open`/再次打开 Lumen/`/api/gui/show` 可唤出窗口，`lumen stop`/`/api/shutdown` 可退出；恢复开关后图标与原有托盘菜单/左键行为回来。
- 托盘事件在独立线程中轮询。**`gui --minimized` 登录自启**同样由首帧托盘工作线程执行 `enter_tray`：切工具窗口（`WS_EX_TOOLWINDOW`，去掉 `WS_EX_APPWINDOW`）→ `SW_MINIMIZE` → `SW_HIDE`，只驻留托盘、不占任务栏、桌面无残影（实测 `ex=0x190`、iconic、`visible=False`、WS≈1.6–3 MB）。从托盘打开时 `worker_show` 恢复 `WS_EX_APPWINDOW`（实测 `0x40110`）并 `SW_SHOW`，`visible=True`、任务栏按钮与 Alt+Tab 恢复；从托盘打开后再点 × 又重新切回 `ex=0x190`，先最小化再隐藏，收进托盘。工作线程通过 UI 首帧缓存的 HWND（`raw-window-handle` 0.6）直接操作原生窗口，不再从工作线程枚举窗口，避免重启后关闭/恢复卡住。
- 如果系统托盘创建失败，Lumen 会回退为显示窗口并在窗口顶部提示“系统托盘不可用…关闭窗口将直接退出”，不会留下看不见的后台进程。

**后端切换与响应性**

- 在「设备」页选择 `OpenRGB.exe` 后，界面会在后台线程执行切换（不冻结窗口）：校验文件存在，把配置写为 `kind=openrgb`、`host=127.0.0.1`、`manage_server=true`、`executable=所选路径`，立即同步并由 Lumen 拉起/连接 OpenRGB；刚启动 OpenRGB 时设备列表可能需要几秒才更新，可稍后点「刷新设备」。
- 切回演示会确认后把 `kind` 设为 `mock`，并结束当前由 Lumen 自己拉起的 OpenRGB 子进程；之后随时可再次选择 OpenRGB.exe 切回。切换只改配置，**不会**自动安装开机自启。
- 刷新设备、切换后端、逐台接管/切换方案/应用自定义方案等耗时操作在后台线程执行，期间控件暂时禁用并显示进度提示；普通开关、全局亮度/颜色与规则修改在窗口线程内短暂持锁完成并立即刷新。窗口可见时约每 220 ms 刷新一次状态。
- 仅修改设备接管范围或单设备方案时，Lumen 不会结束或重启托管的 OpenRGB 进程；只有连接/进程字段变化或切换 OpenRGB/Mock 后端时才会结束重建。


## 性能与资源占用

Lumen 是常驻系统托盘通知区的小工具（Windows 11 默认收在任务栏右下角 `^` 隐藏图标面板中）；标题栏的“—”按钮可做普通最小化到任务栏。v0.2.3 纠正了关闭按钮语义（右上角 × 收进托盘通知区，任务栏与 Alt+Tab 都不显示）；**v0.2.4 修复收进托盘后桌面左下角残留细小标题栏（“Lumen · 机箱灯光管…”+ `X`）的问题**：`enter_tray` 在 `SW_MINIMIZE` 后紧接着 `SW_HIDE`，既消除残影，又不会像早期直接隐藏那样让 `wgpu` 空转。

### 收托盘 / 最小化时的 CPU 与工作集回收

- **旧问题**：最初用 `ViewportCommand::Visible(false)` 直接隐藏窗口；在 Windows `wgpu`/DX12 下隐藏窗口仍持续重绘，实测约 1 个 CPU 核心满载（5 秒消耗 5.02 秒 CPU 时间），Working Set 仍约 367 MB。v0.2.3 改为关闭时切 `WS_EX_TOOLWINDOW` 并 `ShowWindow(SW_MINIMIZE)`，但实测这个最小化工具窗口仍 `IsWindowVisible=True`、DWM `cloaked=0`，窗口矩形变成 **237×39** 的小标题栏停在桌面左下角（`showCmd=2`，normal placement 仍保留正常大小）——这是 Windows 对最小化工具窗口的显示行为，形成用户看到的残影；v0.2.4 修复。另：旧版依赖托盘工作线程用 `EnumWindows/GetWindowTextW` 找窗口，重启后从托盘恢复再点关闭可能卡在窗口枚举、表现为关闭无响应/窗口停住但留在屏幕上；v0.2.2 起的 HWND 缓存修复继续保留。
- **关闭按钮 × → 收进系统托盘通知区（v0.2.4）**：`handle_window_events` 收到 `CloseRequested` 后发送 `ViewportCommand::CancelClose`、置位 `hide_request`；托盘工作线程 `enter_tray` 将窗口改为 `WS_EX_TOOLWINDOW`（清除 `WS_EX_APPWINDOW`），先 `ShowWindow(SW_MINIMIZE=6)`，**紧接着 `ShowWindow(SW_HIDE=0)`**：先最小化让 `wgpu` 收到 0×0 Resize/停止渲染，再隐藏窗口，从而消除桌面左下角的细小标题栏残影，同时避免早期直接 `Visible(false)` 的 100% CPU 空转。托盘图标仍保留在系统托盘通知区隐藏图标面板（Windows 11 默认在任务栏右下角 `^` 里），任务栏按钮消失、Alt+Tab 切不到，进程继续后台运行；约 120 ms 后调用 `SetProcessWorkingSetSize(GetCurrentProcess(), -1, -1)` 回收工作集（实测 WS≈3 MB、CPU 0 s/3 s、`visible=False`、`iconic=True`、`ex=0x190`，窗口矩形 237×39 但已隐藏、无残影）。非 Windows 回退为 `ViewportCommand::Visible(false)`。
- **任务栏标题栏的“—”最小化按钮 → 普通最小化（不是收托盘）**：由系统原生最小化到任务栏，**保留任务栏按钮、Alt+Tab 仍可切换**；点击任务栏按钮由系统还原。只有右上角 × 才是收进托盘通知区。窗口收后台/托盘隐藏（`visible_flag=false`）时停止定时重绘，CPU 空闲；只要 `visible_flag=true`（包括从托盘恢复后）就保持约 250 ms 轻量刷新，不再依赖 egui 的 `minimized` 状态，避免恢复后误判最小化而停止处理关闭/设置信号；普通任务栏“—”最小化仍保持 `visible_flag=true`，因此保持轻量刷新。关闭收托盘/`--minimized` 路径由工作线程执行工作集回收。
- **登录自启 `gui --minimized`（保持托盘驻留）**：首帧由托盘工作线程执行同样的 `enter_tray`（工具窗口 + 先最小化再隐藏），不占任务栏（实测 `ex=0x190`、iconic、`visible=False`、WS≈1.6–3 MB）。从托盘打开时 `worker_show` 恢复 `WS_EX_APPWINDOW`（实测 `0x40110`、`visible=True`、`iconic=False`、rect≈1642×1136）正常显示，任务栏按钮与 Alt+Tab 正常；从托盘打开后再点 ×，又重新切回 `WS_EX_TOOLWINDOW`（`0x190`）并先最小化再隐藏，收进托盘。
- **窗口句柄缓存（v0.2.2 根因修复，v0.2.3/v0.2.4 保留）**：首帧在 UI 线程通过 eframe `raw_window_handle`（`raw-window-handle = "0.6"` 直接依赖）取 Win32 HWND，存入 UI 与托盘工作线程共享的 `Arc<Mutex<Option<isize>>> hwnd_cache`；`enter_tray`、`worker_show`、`worker_close` 直接复用缓存句柄，`worker_show` 不再调用 `find_window` 枚举窗口，也不再从工作线程调用 `ctx.send_viewport_cmd`（`enter_tray`/`worker_close` 仅在缓存为空时保留 fallback）。这修复了重启后从托盘恢复再点关闭时工作线程卡在 `EnumWindows/GetWindowTextW` 导致关闭无响应的问题。
- **恢复显示（v0.2.6 稳定性修复）**：托盘图标左键单击/双击、托盘菜单「显示 Lumen」、`lumen open` 或 `/api/gui/show` 触发 `worker_show`：Windows 上只用缓存 HWND 执行 `win32::show_and_focus` → `WS_EX_APPWINDOW`（`(ex & !WS_EX_TOOLWINDOW) | WS_EX_APPWINDOW`）、若 `IsIconic` 则 `SW_RESTORE`、`SW_SHOW`、`SetForegroundWindow`，然后置位 `restore_request=true` 并 `ctx.request_repaint()`；**不由工作线程调用 `ctx.send_viewport_cmd`**（最小化/后台时可能阻塞，导致后续关闭信号无人处理）。UI 线程在 `handle_window_events` 开头 `restore_request.swap(false)` 为真时调用 `show_window(ctx)`，同步 `ViewportCommand::Visible(true)` + `Focus` 并置 `visible_flag=true`。更新循环末尾只要 `visible_flag=true` 就保持约 250 ms 轻量刷新（不再依赖 egui `minimized` 状态）。恢复后 `visible=True`、`iconic=False`、`ex=0x40110`、rect≈1642×1136、标题正常，任务栏按钮与 Alt+Tab 正常（隔离 Mock v0.2.6 验证：后台启动→`lumen open` 唤出正常，再点 × 仍能收后台）。任务栏“—”最小化后的还原由系统任务栏完成。
- **真正退出**：仅托盘菜单「退出」、`lumen stop`、`/api/shutdown`（或托盘创建失败时点关闭）。托盘隐藏状态下退出时，工作线程先短暂 `worker_show` 恢复显示并同步可见标志，再投递 `WM_CLOSE`，进程正常结束（实测 `alive=False`）。
- **为什么原生窗口操作必须由工作线程执行**：在 egui `update` 内直接调用 `ShowWindow`/`SetWindowLongPtr` 等 Win32 API 会重入 winit 窗口过程并卡死 UI 线程（实测进程无响应）；因此 UI 线程只发送 egui 视口指令或置位原子标志，原生收托盘/恢复/回收/退出在 `lumen-tray-worker` 中完成。
- **启动后工作集回收**：进程启动约 3 秒、窗口与 `wgpu` 初始化稳定后，托盘工作线程额外回收一次工作集；即使直接显示窗口启动，常驻物理内存也保持在几十 MB 以内。
- 托盘创建失败时 `gui --minimized` 保持窗口可见并在顶部提示；关闭会直接退出，绝不留下看不见的进程。

### 实测数据（Working Set）

环境：v0.2.4 隔离 Mock 窗口生命周期调试与既有 release 观察；Windows x64、`wgpu` DX12；数据来自 Task Manager / Working Set。不同 GPU/驱动、桌面分辨率/刷新率、Windows 版本与运行状态会得到不同数值。

| 状态 | 实测 | 说明 |
| --- | --- | --- |
| 窗口可见（正常运行） | WS ≈ 15–30 MB；`visible=True`、`iconic=False`、`ex=0x40110`、rect≈1642×1136 | 依页面/使用情况波动；旧隐藏窗口方案 WS ≈ 367 MB、私有 ≈ 408 MB |
| 点右上角 × → 收进托盘通知区 | WS ≈ 1.6–3 MB；CPU ≈ 0 s / 3 s；`alive=True`、`iconic=True`、`visible=False`、`ex=0x190`、rect=237×39（已隐藏，无残影） | `WS_EX_TOOLWINDOW`、无 `WS_EX_APPWINDOW`；不在任务栏/Alt+Tab；先 `SW_MINIMIZE` 再 `SW_HIDE`；约 120 ms 后回收工作集 |
| `gui --minimized` 启动 / 托盘驻留 | WS ≈ 1.6–3 MB；`iconic=True`、`visible=False`、`ex=0x190` | 工具窗口、不占任务栏；从托盘打开恢复 `visible=True`、`ex=0x40110` |
| 任务栏“—”普通最小化 | 保持约 250 ms 轻量刷新（不切工具窗口） | 保留任务栏按钮，Alt+Tab 仍可切换；`visible_flag` 仍为 true |
| 重新打开（托盘恢复） | 按需回载至可见水平（约 15–30 MB）；`iconic=False`、`visible=True`、`ex=0x40110`、rect≈1642×1136 | `lumen open` 后标题正常、任务栏/Alt+Tab 恢复 |
| OpenRGB 进程参考 | WS ≈ 33 MB、私有 ≈ 10.7 MB | 同环境参考 |
| v0.2.6 release 文件 | 12,590,592 字节，SHA-256 `efc1864e9ebacbe1f294921b8032ef4c56e13a51e68938aa40e6a990a99ed90a` | 最终构建产物 |

**v0.2.4 隔离 Mock 调试实测**：正常启动 `gui` → `iconic=False visible=True ex=0x40110 rect=1642×1136` → `WM_CLOSE` → `alive=True iconic=True visible=False ex=0x190 rect=237×39`（已隐藏，无桌面残影）、WS≈3 MB、CPU 0 s/3 s → `lumen open` → `iconic=False visible=True ex=0x40110 rect=1642×1136` 正常恢复 → 再关闭 → `iconic=True visible=False ex=0x190` → `lumen stop` → `alive=False`。

**v0.2.6 隔离 Mock 调试实测（托盘恢复稳定性修复）**：正常启动 `iconic=False visible=True ex=0x40110 rect=1642×1136` → `WM_CLOSE` → `iconic=True visible=False ex=0x190`、WS≈3 MB → `lumen open` → `iconic=False visible=True ex=0x40110 rect=1642×1136`（恢复正常，非最小化残影）→ 再 `WM_CLOSE` → `iconic=True visible=False ex=0x190`、存活；热重载 `hide_tray_icon=true` → status 为 true、`lumen open` 正常显示 → `WM_CLOSE` 仍收后台（`alive=True`、`visible=False`、`ex=0x190`）→ `lumen stop` 后 `alive=False`。

### 指标口径（请务必理解）

- 表中的 CPU 是**单核百分比**；不同 GPU/驱动、桌面分辨率/刷新率、Windows 版本、页面内容与实际灯光状态会得到不同数值。
- **工作集（Working Set，常驻物理内存）显著下降，不等于私有提交量也下降**：关闭收托盘/最小化后，Lumen 的私有提交量（Commit size）仍约 **400 MB**，主要来自 `wgpu`/DX12 与显卡驱动/渲染栈的预留。这是虚拟提交与驱动保留，不等同于常驻物理内存；Task Manager 的“提交大小 / Commit size”仍会显示约 400 MB，这是预期行为。**不要**把“WS ≈ 1.6–3 MB”理解为“总内存只有 3 MB”或“私有内存降到了 3 MB”。
- 工作集回收只是把暂时不用的页面换出/回收；重新打开窗口时 `wgpu` 会按需重新调入，WS 回升（可见窗口约 15–30 MB）。
- 上述优化与测量针对 Windows `wgpu`/DX12 路径；Linux/macOS 使用视口隐藏回退（非 Windows 的 Win32 收托盘/工作集回收函数为空操作），未做等价性能测量。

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
| `lumen.exe gui [--minimized]` | 启动原生窗口 | 已有实例时请求显示已有窗口并退出；没有实例时 `--minimized` 先正常创建窗口，首帧再由托盘工作线程最小化为工具窗口、只驻留系统托盘、不占任务栏（与手动点关闭“最小化到任务栏”不同；托盘创建失败会保持窗口可见）。 |
| `lumen.exe open` | 显示桌面窗口 | 无参数（没有 `--no-open`，也没有 `web` 别名）。已运行时通过 `POST /api/gui/show` 显示窗口；未运行时启动为可见窗口。即使托盘图标已通过设置隐藏也可显示窗口；若后台是 `daemon` 无界面模式会报错并提示先 `lumen stop`。 |
| `lumen.exe init [--demo] [--force]` | 只创建配置文件 | 不启动界面或后台服务、不装自启。已有配置时不加 `--force` 会保留原文件；`--demo` 写 Mock 后端。 |
| `lumen.exe install [--openrgb-path <PATH>] [--demo] [--no-start]` | 一键安装 | 创建/更新配置、安装开机自启；除非 `--no-start`，否则启动到系统托盘（`gui --minimized`）。没有 `--no-open`。`--openrgb` 是 `--openrgb-path` 的别名。 |
| `lumen.exe uninstall` | 退出并移除开机自启 | 停止运行中的界面/背景服务，移除 HKCU Run 值与计划任务（存在哪个清哪个）；保留配置、状态和日志；不保证关闭 OpenRGB。 |
| `lumen.exe start` | 后台启动到系统托盘 | 以 `gui --minimized` 启动并驻留系统托盘（最小化 + 工具窗口，不占任务栏），不打开浏览器；已在运行则复用。显示窗口用 `lumen open` 或点击托盘图标。 |
| `lumen.exe start-menu`（`on` / `off` / `status`） | 管理开始菜单快捷方式（v0.2.6） | `on` 创建 `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Lumen.lnk` 并把配置 `[ui] start_menu_shortcut` 写为 true；`off` 移除快捷方式并把开关写为 false；`status` 打印快捷方式是否已创建与配置开关。在线运行中通过配置热重载同步 GUI 开关；非 Windows 返回不支持错误（status 为 false）。 |
| `lumen.exe stop` | 退出 Lumen | 通过内部 `POST /api/shutdown` 让桌面窗口、托盘、后台 API 与调度一起退出；不结束托管的 OpenRGB。 |
| `lumen.exe restart` | 重启 Lumen | 先 `stop` 再 `start`（以托盘常驻，不自动显示窗口）；配置改了端口时用于迁移到新端口。 |
| `lumen.exe status [--json]` | 查看运行状态 | 需要实例已运行；`--json` 输出机器可读 JSON，并额外附带 `autostart` 字段。 |
| `lumen.exe daemon` | 在当前终端前台运行**无界面**守护进程 | 仅用于服务器/调试等高级场景；没有桌面窗口或托盘。此时 `POST /api/gui/show` 返回 `409`。桌面日常使用请直接运行 `lumen.exe`。 |
| `lumen.exe on` / `lumen.exe off` | 手动点亮 / 熄灭（全局） | 需要实例运行。自动计划为“部分设备亮、部分设备灭”，或手动方向与纯自动计划不完全一致时，进入手动接管并统一覆盖**全部受接管设备**，直到任一启用规则的下一个真实到点；只有自动全亮时点开灯、或自动全灭时点关灯才保持自动。手动开灯时各设备按自己的颜色/亮度方案着色，手动关灯时全部写黑（含自定义与「保持熄灭」设备）。 |
| `lumen.exe toggle` | 手动切换开关 | 以最近一次成功应用的状态取反。 |
| `lumen.exe auto` | 结束手动接管，恢复自动模式 | 立即按每台受接管设备的定向自动计划同步；不重置全局或单设备的颜色/亮度/方案。 |
| `lumen.exe brightness <1-100>` | 设置**全局**亮度百分比 | 写入 `[lighting]`；只影响「跟随全局」的接管设备，不覆盖自定义方案。点亮时立即尝试应用，熄灭时下次点亮生效。 |
| `lumen.exe color <#RRGGBB>` | 设置**全局**静态单色 | `#` 可省略，例如 `lumen.exe color "#FF8800"`；保存为大写十六进制；只影响「跟随全局」的接管设备，不覆盖自定义方案。熄灭时下次点亮生效。 |
| `lumen.exe devices` | 列出后端发现的设备、接管状态与灯光方案 | 列为 状态 / LED / 方案 / 类别 / 厂商 / 设备名称。已接管设备的方案显示「跟随全局」「自定义 #XXXXXX N%」或「保持熄灭」；未接管设备显示 `-`。**直连后端，不经过运行中的实例**；OpenRGB 后端需要 OpenRGB 正在运行（托管模式下先运行 `lumen.exe` / `lumen.exe start`，或手动启动 OpenRGB）。 |
| `lumen.exe schedule list` | 列出定时规则 | 实例运行时向它获取；未运行时读取配置文件并打印。当前 CLI 表格不展示适用设备列；请用界面规则卡片、`status --json` 的 `schedules[].targets` / `targets_label` 查看范围。 |
| `lumen.exe schedule add --name <NAME> --action <on 或 off> --at <HH:MM> [--days <...>] [--targets "设备A,设备B"]` | 添加一条启用的规则 | `--days` 默认 `all`；可用 `all`/`weekdays`/`weekend`，或逗号分隔的 `mon,tue,wed,thu,fri,sat,sun`。星期重复会被拒绝。`--targets` 为逗号分隔的适用设备名或「厂商 名称」，支持 `*`/`?` 通配符、忽略大小写，省略表示全部受接管设备；最多 64 项，每项非空、≤160 字符、无控制字符、不能重复。 |
| `lumen.exe schedule remove <NAME>` | 按名称删除规则 | 名称匹配忽略大小写。 |
| `lumen.exe schedule enable <NAME>` | 启用规则 | 同上。 |
| `lumen.exe schedule disable <NAME>` | 停用规则 | 同上；停用后不参与求值。 |

补充：`schedule add/remove/enable/disable` 在没有存活实例时会直接修改 `config.toml` 并提示“下次启动后生效”；实例运行时通过 API 立即写回并同步。`on/off/toggle/auto/brightness/color/status` 在没有存活实例时返回“守护进程未运行或无法连接”，请先运行 `lumen.exe`、`lumen.exe open` 或 `lumen.exe start`。

**编辑已有规则**：在界面「定时」页点编辑按钮，或调用 `PUT /api/schedules/{index}`（提交完整规则 JSON，可含 `targets`）；CLI 目前没有 `schedule edit` 子命令（可删除后重新 `schedule add`）。`PATCH /api/schedules/{index}` 仍只修改 `enabled`。

逐台接管/取消接管和单设备方案通过桌面界面「设备」页或手工编辑 `[[backend.device_settings]]` 配置；CLI 的 `devices` 用于查看最终接管状态与方案，`status --json` 的 `devices[]` 提供机器可读的 `selected` / `scheme` / `scheme_color` / `scheme_brightness`，以及已接管设备的 `auto_on` / `desired_on`。

示例：

```powershell
lumen.exe schedule add --name "晚安" --action off --at 23:30 --days weekdays
lumen.exe schedule add --name "周末早安" --action on --at 09:00 --days weekend
lumen.exe schedule add --name "关风扇" --action off --at 22:30 --targets "演示机箱风扇 ×3"
lumen.exe schedule list
lumen.exe schedule disable "晚安"
lumen.exe schedule enable "晚安"
lumen.exe schedule remove "晚安"
lumen.exe status --json
```

## 定时语义与手动接管

### 每台受接管设备取“最近一次适用于它的规则”

- 每条启用规则在所选星期几的本地时间 `HH:MM` 触发一次；系统使用**本地时间**（无独立时区配置）。
- 每条规则可带 `targets`：设备名称或「厂商 名称」的字符串数组，支持 `*`/`?` 通配符、忽略大小写；省略或空数组表示**全部受接管设备**。只有 `targets` 匹配该设备的启用规则才参与这台设备的求值。
- 对每台受接管设备：自动目标 = **不晚于当前时刻的最近一次适用于它的启用规则动作**。没有任何适用规则（没有规则、全部停用、或没有一条命中它）时，这台设备默认**点亮**。
- 默认两条每日规则 `23:30` 熄灭、`07:00` 点亮都没有 `targets`，适用于全部受接管设备，因此跨夜自然成立：`23:30` 起熄灭，次日 `07:00` 起点亮，不需要填写“结束时间”。
- 时间边界是闭区间：到 `23:30:00` 就已经算熄灭，到 `07:00:00` 就已经算点亮。
- **同一分钟冲突熄灭优先**：对同一台设备，若 `23:30` 同时有适用的 on 和 off 两条启用规则，实际取 off。
- 两条同名设备（例如两条 `ENE DRAM`）用同一个 target 或 `device_settings.key` 会**同时匹配、同时生效**；需要区分时请使用 OpenRGB 报告的实际设备名称（同名设备无法靠名称区分）。

示例（默认两条每日规则，targets 均为空）：

| 本地时间 | 自动目标 | 原因 |
| --- | --- | --- |
| `23:29` | 点亮 | 适用于该设备的最近触发是当天或前一天 `07:00` 的点亮 |
| `23:30` | 熄灭 | 适用于该设备的最近触发是当天 `23:30` 的熄灭 |
| 次日 `02:00` | 熄灭 | 最近触发仍是前一天 `23:30` 的熄灭 |
| 次日 `07:00` | 点亮 | 最近触发是当天 `07:00` 的点亮 |

### 定向规则示例

保留全局的每天 `23:30` Off、`07:00` On，再新增一条只针对某台风扇的 `22:30` Off（`targets = ["*风扇*"]` 或完整设备名）：

| 本地时间 | 匹配的风扇 | 其它受接管设备 | 说明 |
| --- | --- | --- | --- |
| `22:29` | 点亮 | 点亮 | 最近适用规则都是 `07:00` On |
| `22:30` | 熄灭 | 点亮 | 定向 Off 只对匹配设备生效；其它设备仍按各自的 `07:00` On |
| `23:30` | 熄灭 | 熄灭 | 全局 Off 的 targets 为空，适用于所有设备 |
| 次日 `07:00` | 点亮 | 点亮 | 全局 On 适用于所有设备 |

规则范围不是互斥分组：一台设备可以同时命中多条规则，仍按“最近一次适用 + 同分钟熄灭优先”求值。全局规则不会覆盖一台设备更近的定向规则，定向规则也不会改变未命中设备。

### 工作日 / 周末示例

下面三条规则（targets 为空，均适用于全部受接管设备）表示“每天 23:30 熄灯；工作日起床 07:00 亮灯；周末 09:00 亮灯”：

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

> **常见陷阱**：如果只配置两条**仅工作日**的规则（工作日 `23:30` 熄灭、工作日 `07:00` 点亮，targets 均为空），周五 `23:30` 熄灭后，周末没有任何启用触发，最近一次适用触发仍是周五的熄灭，所以周六、周日会**一直保持熄灭到周一 `07:00`**，并不是周末自动亮灯。若想周末不熄灯或晚点熄灯，需要为周末安排对应的点亮/熄灯规则。

### 睡眠、关机与定时补齐

- 调度循环每 **300 ms** 检查一次时间；没有单独的定时器线程，也**没有接入系统睡眠/唤醒通知**。睡眠、休眠或关机期间 Lumen 不会执行。
- 唤醒或启动后，只按当时每台设备“最近一次适用于它的已发生触发”一步补齐，不重放中间事件。例如默认规则下 `23:00` 睡眠：
  - `02:00` 唤醒 → 最近适用触发是 `23:30` 熄灭，立即熄灭；
  - `09:00` 才唤醒 → 最近适用触发是 `07:00` 点亮，直接保持点亮。
- 启动时会立即做一次“启动同步”，把硬件置于当前应处状态；如果停机期间有定时点已经过去，会按最近点补齐，并在日志中标记（晚于触发时刻超过 15 秒记为“已补齐错过的定时点”）。

### 手动接管：与纯自动计划不一致才进入，真实到点才结束

- `lumen.exe off` / `lumen.exe on` / `lumen.exe toggle`、窗口总开关或托盘「开灯/关灯」都是手动指令。Lumen 先计算**纯自动计划**（每台受接管设备按各自的最近适用规则）：
  - 手动**开灯**与纯自动计划完全一致，仅当自动计划下**所有**受接管设备都点亮；
  - 手动**关灯**与纯自动计划完全一致，仅当自动计划下**所有**受接管设备都熄灭；
  - 若自动计划是“部分设备亮、部分设备灭”，无论手动开还是手动关都不完全一致。
- 完全一致时保持/回到自动模式（`override = null`）；不完全一致时进入**手动接管**（`mode = "manual"`、`override = "on"` 或 `"off"`），**统一覆盖全部受接管设备**：手动开 = 全部受接管设备按各自方案点亮；手动关 = 全部受接管设备写黑。
- 手动接管会立即尝试写入硬件，并持续保持，直到**任一启用规则的下一个定时点真实到达**（以全部启用规则的最近点判定，不是只看某台设备）：到点后清除接管，按每台设备当时的自动计划重新应用并回到自动模式（即使新动作与手动值相同，接管也结束）。`lumen.exe auto`、窗口「恢复自动」或托盘「恢复自动」可立即清除接管并按自动计划同步。
- **规则编辑不会清除手动接管**：Lumen 在 `state.json` 中记录上次判定时刻 `last_tick_at`。只有触发时刻落在“上次判定时刻之后、本次判定时刻之前或等于本次”的启用规则，才算真正到点。新增、编辑（含改名称/动作/时间/星期/启停/`targets`）、删除等规则操作即使改变了“最近定时点”的身份，也不会结束手动接管，不伪装成到点。
  - 例子：`22:05` 手动熄灭后，新增一条每天 `12:00` 点亮的规则（今天 12:00 已经过去）。规则编辑不是到点，灯继续保持手动熄灭；到**次日 12:00** 真正到点，才结束手动接管并回到自动计划。
  - 编辑或新增一条定向规则也同样不清除手动接管；若当前不是手动接管，规则编辑会立即按新的每设备自动计划更新目标（不会误记为“定时任务触发”）。
- 手动接管会持久化在 `state.json`。Lumen 退出期间：若停机期间有启用定时点已经过去，下次启动会视为真实到点并结束手动接管、按各设备最近点补齐；若没有定时点过去，重启后手动接管仍保留。
- 亮度/颜色调整不属于开关手动接管：它们直接更新配置，不会改变 `mode`；熄灭时调整只保存，等下次点亮才应用到灯光。
- 手动熄灭在“没有任何启用规则”时也可生效（自动目标是点亮，因此进入手动接管），直到 `lumen auto` 或某条启用规则的时间真正到达。

### 全局与单设备状态字段（`status --json`）

- 顶层 `on`：最近一次成功应用帧的汇总开关——**至少一台受接管设备的计划目标为点亮**即为 `true`（部分设备按定时熄灭时仍为 `true`）；没有任何受接管设备目标点亮时为 `false`。它不是“所有设备都亮”。
- 顶层 `auto_on`：纯自动计划（忽略手动接管）下是否至少一台受接管设备目标点亮；`desired_on`：当前有效目标（有手动接管时取手动开/关，否则取自动计划）下是否至少一台目标点亮。实际是否发光还受各设备方案 `off` 与后端状态影响。
- 顶层 `in_sync`：`backend_ok` 且最近成功应用的完整帧与当前目标帧一致；完整帧包含全局开关、颜色、亮度以及每台设备的开关目标（`device_power`），因此“部分亮部分灭”的计划也参与比较。
- 顶层 `hide_tray_icon`（v0.2.6）：当前 `[ui] hide_tray_icon` 配置值；`true` 表示托盘图标已隐藏，仅影响图标显示，后台进程、定时与灯光守护仍在运行。可用 `lumen open`/再次打开 Lumen 唤出窗口；是否在运行与同步仍看 `pid`、`backend.ok`、`on`、`in_sync` 等字段。
- 顶层 `start_menu_shortcut`（v0.2.6）：当前 `[ui] start_menu_shortcut` 配置值；`true` 表示开始菜单快捷方式开关已启用，可在 Windows 开始菜单搜索 Lumen 打开窗口；它只影响开始菜单入口，不影响托盘图标、后台进程、定时与灯光守护。
- `devices[]` 中对 `selected=true` 的设备新增两个字段：`auto_on`（该设备纯自动计划目标）与 `desired_on`（该设备当前有效目标：手动接管时统一为手动开/关，否则为自动目标）。这两个字段描述**定时/手动开关目标**；方案 `off` 仍会让最终 LED 写黑，自定义方案只改变颜色/亮度。未接管设备不带这两个字段。
- `schedules[]`、`current_event`、`next_event` 新增 `targets`（原始字符串数组）与 `targets_label`（摘要）：空 `targets` 显示“全部设备”；1–2 项用顿号连接（如“主板 A、风扇 B”）；超过 2 项显示“首个名称 等 N 台设备”。摘要由后端生成，CLI `schedule list` 目前不单独显示适用范围列，建议用界面规则卡片或 `status --json` 查看。

## 配置文件

默认位置：`%APPDATA%\Lumen\config.toml`（Windows）。可用 `lumen.exe init --demo` 生成默认配置，或参考 [config.example.toml](config.example.toml) 手工编写。以下字段与 `src/config.rs` 一一对应，顶层有五个部分（v0.2.6 新增 `[ui]`）：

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

- 通配符 `*` 匹配任意多个字符，`?` 匹配单个字符，**大小写不敏感**；`include`、`exclude` 与 `device_settings` 的 key 都同时尝试匹配设备**名称**和 `"<厂商> <名称>"`（中间一个空格），所以既可写 `"*argb*"` 命中名称含 ARGB 的设备，也可写完整「厂商 名称」限定厂商。
- 类别名来自 OpenRGB 设备类型映射后的中文名：`0→主板`、`1→内存`、`2→显卡`、`3→散热器`、`4→灯带`、`5→键盘`、`6→鼠标`、`7→耳机`、`8→内存条`、`9→游戏手柄`、`12→机箱`、`13→电源`、`14→显示器`、`15→笔记本`、`16→机箱风扇`，其余为 `其他 RGB 设备`。以界面或 `lumen devices` 显示的类别为准。
- 全局筛选：`included = (include 与 include_kinds 都为空) 或 命中 include 或 类别命中 include_kinds`；`excluded = 命中 exclude`；`base = included 且 !excluded`。随后 `[[backend.device_settings]]` 的 `enabled` 最终覆盖：`true` 强制接管（即使被 `exclude` 排除或类别未命中），`false` 强制不接管（即使命中默认类别或 `include`），省略则沿用 `base`。因此 `exclude` 优先于 `include`/`include_kinds`，但低于显式的单设备 `enabled`。
- 默认 `include = []`、`include_kinds = ["主板","机箱","机箱风扇","灯带","电源","散热器"]`，所以默认只接管主板/机箱类；显卡、内存、键盘、鼠标、手柄仍显示在设备列表里，但默认不写入。要接管所有设备，可把 `include_kinds = []` 且保持 `include = []`；只按名称白名单接管时，把 `include_kinds = []` 并设置 `include`。
- **没有 `Direct` 或逐灯（Per-LED）模式的设备必须排除或取消接管**（`exclude`、`enabled=false` 或界面关闭该设备「接管」）。Lumen 在写入前校验所有被接管设备——包括方案为「保持熄灭」的设备——只要其中一台没有可直控模式，整次写入就失败并且不写任何设备（日志/状态会给出设备名）。OpenRGB 后端优先找名称（忽略大小写）为 `Direct` 的模式，其次回退到第一个带逐灯颜色标志的模式。
- 取消接管只是让 Lumen **不再写入**该设备，不会替它写黑；若希望设备由 Lumen 管理且保持熄灭，请保持接管并把方案设为 `off`。示例：`include = ["*RGB*"]` 会额外纳入名称含 RGB 的设备（默认类别仍生效，除非 `include_kinds = []`）；`exclude = ["*键盘*"]` 排除键盘；`exclude = ["*Memory*"]` 排除特定内存条。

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
| `targets` | 字符串数组 | `[]` | 适用设备：设备名称或「厂商 名称」，支持 `*`/`?` 通配符、忽略大小写。省略或空数组 = **全部受接管设备**；最多 64 项，每项去空白后非空、≤160 字符、无控制字符，忽略大小写不能重复；保存时按小写字母排序。 |

说明：

- `[[schedules]]` 可以重复写多段。对每台受接管设备，以 `targets` 命中它的启用规则中“最近一次已发生触发”的动作作为自动目标；没有任何适用规则（没有规则、全部停用或都不命中）时默认点亮。同一分钟冲突仍熄灭优先。
- `targets` 同时尝试匹配设备名称与 `"<厂商> <名称>"`。两条同名设备（如两条 `ENE DRAM`）会同时命中同一个 `targets` 项；通配符可用于一组设备。新增/编辑规则时输入 `targets` 也会校验长度、空项、控制字符、重复项与数量上限。
- 编辑已有规则可用界面「定时」页的编辑按钮或 `PUT /api/schedules/{index}`；编辑不会清除手动接管，也不会被当作到点触发。
- 手工编辑的配置里，`action`、`kind`、`days` 必须使用上述小写值；无效枚举、非 UTF-8、越界数值、重名、空星期等会被校验/解析拒绝。
- 未列出的键不会进入配置模型；当前实现中 serde 默认忽略未知字段，因此不要把字段名拼错并期待报错，改完请查看 `daemon.log`、`lumen.exe status` 或界面确认。
- `[[backend.device_settings]]` 的 `key` 忽略大小写不能重复，`mode` 只接受 `inherit`/`custom`/`off`；`color` 与 `brightness` 在任何模式下都必须合法。
- 通过 CLI、原生桌面界面或 API 修改定时/灯光/后端/设备方案时，Lumen 会以规范 TOML 重写配置文件，**手工添加的注释会被移除**。
- 配置示例 [config.example.toml](config.example.toml) 中包含默认 `include_kinds = [六类]`、`server_args = ["--server"]`，并在注释里给出 `[[backend.device_settings]]` 与带 `targets` 的定向定时规则示例；`lumen install --openrgb-path "C:\OpenRGB\OpenRGB.exe"` 或界面选择会自动写入真实 OpenRGB 路径。若你手工复制示例并自行运行 OpenRGB，可把 `manage_server` 改为 `false`。

### `[ui]`（界面与托盘，v0.2.6）

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `hide_tray_icon` | 布尔 | `false` | 是否隐藏系统托盘通知区图标（任务栏右下角通知区域 / Windows 11 `^` 隐藏图标面板）。`false` 显示图标；`true` 隐藏图标，但程序继续后台运行，定时开关灯与灯光守护正常。隐藏图标后点窗口 × 仍收后台不退出；用 `lumen open`/再次打开 Lumen/`/api/gui/show` 显示窗口；用 `lumen stop`/`/api/shutdown` 退出，或关闭本开关恢复图标后从托盘菜单退出。可在设置页「托盘与后台」即时切换或修改本项热重载；会持久化到 `config.toml`，重启/登录保持。旧配置缺少 `[ui]` 时按默认 `false` 兼容。 |
| `start_menu_shortcut` | 布尔 | `false` | 是否在 Windows 开始菜单创建 Lumen 快捷方式（`%APPDATA%\Microsoft\Windows\Start Menu\Programs\Lumen.lnk`，目标为当前 `lumen.exe`，参数 `--config "<config>" gui`，使用内置 Lumen 图标）。`false` 默认不创建；可在设置页「开始菜单」即时切换，或用 `lumen start-menu`（`on` / `off` / `status`）管理。保存到 `config.toml`，重启/登录保持；热重载时设置页开关随快照同步。旧配置缺少该字段按 false 兼容。只影响开始菜单入口，不影响托盘图标、后台运行、定时与灯光守护。 |

说明：`hide_tray_icon` 只控制图标是否显示，不影响后台进程、调度与灯光输出；切换它不触发灯光重写、不重启 OpenRGB。v0.2.6 通过 tray-icon 的 `TrayIcon::set_visible(false/true)` 移除/恢复通知区图标，不销毁托盘对象，也不停止托盘工作线程。`lumen status --json` 顶层字段 `hide_tray_icon`、`start_menu_shortcut` 反映当前值。

### 热重载与端口变更

- 调度循环每 300 ms 检查配置文件；v0.2.6 起 `[ui] hide_tray_icon` 与 `[ui] start_menu_shortcut` 也参与热重载：界面约 1 秒内通过 `sync_tray_visibility()` 仅隐藏/恢复托盘图标，设置页的开始菜单开关随快照同步；两者都不触发灯光重写、不重启 OpenRGB；其余热重载规则如下。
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

   需要管理员权限才能成功登记 `HIGHEST`；成功后会在管理员终端输出“最高权限，可正常访问 USB 灯光设备”。v0.2.5 起 `schtasks /Create` 成功后还会调用 `apply_task_limits()`：`schtasks /Query /TN "Lumen Lighting Daemon" /XML` 导出任务 XML → `patch_task_xml` 把 `<ExecutionTimeLimit>PT72H</ExecutionTimeLimit>` 改为 `PT0S`（无限制）、补充 `<RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure>`、把电池相关的 `StopIfGoingOnBatteries`/`DisallowStartIfOnBatteries` 从 true 改为 false → UTF-16LE+BOM 临时 XML 用 `schtasks /Create /TN ... /XML <temp> /F` 重新注册后删除临时文件。改写失败会返回错误并提示以管理员重跑 `lumen install`，不再静默留下 72 小时限制；成功输出更新为“无运行时长限制，失败自动重启”。如果之前通过普通权限写入过 HKCU Run，成功登记任务后会移除旧的 Run 值，避免重复启动。
2. **回退**：若最高权限任务创建失败且系统中没有同名任务，`lumen install` 直接用 Win32 注册表 API 写入当前用户启动项 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，值名 `Lumen`，数据同样是上面的 `"..." gui --minimized` 命令（不带 shell）。普通权限即可完成；输出会提示 OpenRGB 可能无法识别 USB 设备，需在**管理员终端**重新运行 `lumen install` 升级为最高权限计划任务。
3. **已有普通权限任务**：若同名任务已存在但本次最高权限创建失败，会保留现有任务并清理重复的 Run 值，不重复安装；提示可在管理员终端重跑 `lumen install` 升级。
4. **状态查询（v0.2.1 修复中文系统权限误报）**：`lumen status` / `lumen status --json` 的 `autostart` 先检查计划任务（机制报告为“Windows 计划任务（登录时触发）”）。是否最高权限改为读取 `schtasks /Query /TN "Lumen Lighting Daemon" /XML` 输出中的 `<RunLevel>HighestAvailable</RunLevel>`（兼容 `<RunLevel>Highest</RunLevel>`），不再依赖本地化的 “Highest/最高” 文本，避免中文系统把最高权限任务误报为“普通权限”；最高权限的 `detail` 为“已安装，使用最高权限运行”，普通权限为“已安装，使用普通权限运行”。没有任务时再检查 HKCU Run（“Windows 当前用户启动项（HKCU Run）”，`detail` 为“已安装，普通权限（登录时启动到系统托盘）”）。设置页「开机自启」卡片与 CLI 共用同一判定；两者都不存在才显示未安装。任务运行时长与失败重启策略不显示在 `status` 摘要中，可用 `schtasks /Query /TN "Lumen Lighting Daemon" /XML` 核对 `ExecutionTimeLimit` 与 `RestartOnFailure`。
5. **卸载**：`lumen uninstall` 会同时清理 HKCU Run 值（若存在）和同名计划任务（若存在），任何一步失败会汇总错误并提示以管理员身份重试；正常卸载保留配置、状态和日志。

- 登录后启动的是**原生桌面界面进程**（`gui --minimized`），不是无界面 `daemon`：窗口正常创建后由首帧托盘工作线程执行 `enter_tray`（切工具窗口 → 最小化 → 隐藏），**只驻留托盘、不占任务栏、无桌面残影**（实测 `ex=0x190`、iconic、`visible=False`、WS≈1.6–3 MB），定时与托盘操作照常工作；从托盘打开后恢复 `WS_EX_APPWINDOW`（`0x40110`、`visible=True`），之后再点 × 仍收进托盘（先最小化再隐藏，回到工具窗口 `0x190`）。
- 自启命令使用 `install` 时的 exe 与配置绝对路径；移动 exe 或配置后请重新 `install`。
- 没有 `.bat` / `.ps1` 脚本，也没有登录前的 Windows 服务；任务/启动项都只在用户登录后触发。
- 如果 OpenRGB 识别不到 USB 灯光设备：请确认 `lumen status --json` 中 `autostart.mechanism` 是否为 HKCU Run；若是，在**管理员终端**重新运行 `lumen install`（同一用户；已有配置可直接重跑 `install`，或再次带上 `--openrgb-path`）升级为最高权限任务。以管理员身份运行时请确认终端仍是同一登录用户。
- 当前正式安装与 v0.2.1 实机结果：计划任务 `Lumen Lighting Daemon` 为 `State=Ready`、`Principal.RunLevel=Highest`，HKCU Run 中无 `Lumen` 值；v0.2.1 实际运行后 `lumen status` 的自启行显示 `Windows 计划任务（登录时触发） · 已安装，使用最高权限运行`，设置页将显示最高权限。登录自动触发本身仍未通过注销/重登实测。
  - **Windows 计划任务默认 72 小时运行上限（v0.2.5 修复）**：`schtasks /Create /SC ONLOGON /RL HIGHEST` 默认写入 `<ExecutionTimeLimit>PT72H</ExecutionTimeLimit>`。连续运行满 72 小时后，任务计划程序会直接终止 Lumen：这是非正常退出，`daemon.log` 中既没有“收到退出指令”也没有 panic/崩溃记录，`state.json` 停在最后一次定时动作；由 Lumen 拉起的 OpenRGB 可能成为孤儿进程继续存活；灯光定时随之停摆（下一次应写日志的时刻没有记录）。典型证据是任务计划程序的 `LastTaskResult=267014`（`0x41306`，任务被终止）、`ExecutionTimeLimit=PT72H`，且任务启动时间加 72 小时正好落在两次应写日志之间。v0.2.5 的新安装/重新注册不再有该限制，并带失败自动重启（见上）。
  - **旧版本升级/已有任务需要重新注册**：仅替换 `lumen.exe` 不会改写已存在的计划任务，旧任务仍会按 PT72H 被终止。请在管理员权限下重新运行 `lumen install`（已有配置会保留，只更新 OpenRGB 相关字段并重新登记自启），或在设置页「开机自启」中先关闭再启用（要得到最高权限任务，Lumen 需以管理员身份运行；也可直接用管理员终端 `lumen install`）。重新注册后可核对 `ExecutionTimeLimit=PT0S`、`RestartOnFailure`（`Interval=PT1M`、`Count=3`）、`RunLevel=Highest`。
  - **v0.2.5 现有任务的实机核对**：已用 v0.2.5 安装版执行 `lumen install --no-start`（UAC 提权重注册计划任务；现有 `config.toml` 前后哈希一致、未被改写）。重新注册后的任务 `Lumen Lighting Daemon` 实测：`ExecutionTimeLimit=PT0S`、`RestartCount=3`、`RestartInterval=PT1M`、`StopIfGoingOnBatteries=False`、`DisallowStartIfOnBatteries=False`、`MultipleInstances=IgnoreNew`、`RunLevel=Highest`、`State=Running`。清理旧 OpenRGB 孤儿进程后，通过 `Start-ScheduledTask` 正式启动：Lumen v0.2.5 与托管的 OpenRGB 子进程均运行，`LastTaskResult=267009`（`0x41301` 运行中）；启动时补齐了错过的 07:00 亮灯定时点；API status 为 `version=0.2.5`、`on=true`、`mode=auto`、`in_sync=true`、`selected=4/4`、`leds=321`、`color=#B2E6F7`、`brightness=100`。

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

- 正常关闭窗口（点右上角 ×）会**收进系统托盘通知区**（v0.2.4）：窗口切为工具窗口后执行 `SW_MINIMIZE` → `SW_HIDE`，任务栏与 Alt+Tab 都不显示 Lumen、桌面左下角也不留细小标题栏残影，只在托盘通知区隐藏图标面板保留图标（Windows 11 默认在任务栏右下角 `^` 面板），进程继续后台运行、不退出。托盘左键/双击、托盘菜单「显示 Lumen」/`lumen.exe open` 会恢复窗口、任务栏按钮与 Alt+Tab。标题栏的“—”按钮才是普通最小化到任务栏（保留任务栏按钮/Alt+Tab）。
- **收进托盘后桌面左下角残留一条很小的标题栏（“Lumen · 机箱灯光管…”+ X）（v0.2.4 修复）**：Windows 对最小化工具窗口仍报告 `IsWindowVisible=True`、DWM `cloaked=0`，窗口矩形变成 237×39 的小标题栏停在桌面左下角（`showCmd=2`，normal placement 保留正常大小）。v0.2.4 让 `enter_tray` 在 `SW_MINIMIZE` 后紧接着 `SW_HIDE`：先最小化使 wgpu 收到 0×0 Resize/停止渲染，再隐藏窗口消除残影，又不会回到早期直接隐藏的 100% 空转；托盘通知区图标仍在，约 120 ms 后回收工作集（实测 `visible=False`、`iconic=True`、`ex=0x190`、WS≈3 MB、CPU 0 s/3 s）。**重启后点关闭按钮无反应/窗口停住不消失（根因修复自 v0.2.2 保留至 v0.2.4）**：旧版依赖托盘工作线程用 `EnumWindows/GetWindowTextW` 查找本进程窗口，重启后从托盘恢复再点关闭时可能卡在窗口枚举，导致关闭/恢复信号得不到处理、窗口停止重绘但留在屏幕上；修复为首帧 UI 线程经 `raw_window_handle` 缓存 Win32 HWND 供 `enter_tray`/`worker_show`/`worker_close` 直接复用，不再从工作线程枚举窗口。隔离 Mock 调试结果见[性能与资源占用](#性能与资源占用)与[开发与测试](#开发与测试)。
- `lumen install`、`lumen.exe start` 和登录自启按设计只驻留托盘（`gui --minimized`），不会自动弹窗；窗口仍会先正常创建，再在首帧由托盘工作线程切换工具窗口 → 最小化 → 隐藏（不占任务栏、无桌面残影）；需要窗口请点击托盘或 `lumen open`。从托盘打开后再点 ×，窗口又收进托盘通知区（先最小化再隐藏，不是普通最小化到任务栏；普通最小化请点标题栏“—”）。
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
- **内存条（如 `ENE DRAM`）**：先确认已安装 PawnIO 且 OpenRGB 以管理员权限运行，再在设备页打开接管或写 `key = "ENE DRAM"`。本机两条同名 `ENE DRAM` 会同时匹配同一 key；详见[内存灯（RAM）不显示](#内存灯ram不显示--ene-dram-识别不到)。
- 检查 `backend.include_kinds` / `backend.include` / `backend.exclude`：`include_kinds` 与 `include` 为“或”，`exclude` 优先；单设备 `device_settings.enabled` 最终覆盖所有全局规则。当前生效配置可在界面「设备」页或用 `lumen.exe status --json` 的 `devices[]`（`selected`、`scheme`、`scheme_color`、`scheme_brightness`）确认。修改配置保存后等待约 1 秒热重载（或在界面点「刷新设备」）；仅改设备接管/方案不会重启 OpenRGB。
- 若 OpenRGB 能识别但 Lumen 报“没有发现任何 RGB 设备”、权限错误或“没有设备被接管”：检查 OpenRGB 的设备识别/驱动与权限，确认至少有一台设备被接管（`lumen devices` 会提示检查 `include_kinds` / `include` / `exclude` / `device_settings`），必要时以管理员身份运行 Lumen 或升级为最高权限计划任务。

### 单设备方案不生效 / 设备一直不亮 / “保持熄灭”与“取消接管”的区别

- 只有 **已接管** 的设备才应用方案。在界面「设备」页打开该设备的「接管」开关，再选择「跟随全局 / 自定义 / 保持熄灭」；自定义时设置颜色与亮度后需要点击「应用方案」（或保存配置后等待热重载）。
- 「保持熄灭」是接管状态下的一种方案：全局开灯时该设备写全黑，全局关灯/手动关灯时仍然全黑；它**不会**让设备脱离接管，也不影响其他设备或定时开关。若你只是不想让 Lumen 再碰这台设备，请关闭「接管」（此时 Lumen 不再写入它，但它的灯光保持此前状态，不会自动熄灭）。
- 「自定义」只使用该设备自己的 `color`/`brightness`，不受全局颜色/亮度影响；调整全局亮度/颜色也不会改掉它保存的独立方案。若自定义颜色不生效或设备在全局开灯时仍黑：先用 `lumen devices` 确认该设备为“已接管”且方案列为“自定义 #XXXXXX N%”，再检查全局是否处于关灯/手动接管关灯状态、是否有**定向定时规则**把该设备设为熄灭（`status --json` 中 `devices[].desired_on=false` 或界面规则「适用」范围包含它），以及后端是否有错误。若使用了调色盘，请确认已点「应用方案」（拖动只更新预览与 HEX 输入框）。
- `[[backend.device_settings]]` 的 `mode` 只接受 `inherit`/`custom`/`off`；`key` 需匹配设备名称或「厂商 名称」（精确优先，其次通配符），`color`/`brightness` 必须合法。配置校验失败时旧配置继续运行，错误见 `daemon.log`。

### 设备没有 Direct 模式 / 部分设备无法控制

- 错误/日志形如：设备「XXX」没有 Direct 或逐灯（Per-LED）模式，无法软件控光。
- 处理方式任选其一：在界面「设备」页关闭该设备的「接管」；在 `[[backend.device_settings]]` 里为该设备写 `enabled = false`；或把该设备加入 `backend.exclude`（匹配设备名称或「厂商 名称」的通配符，例如 `exclude = ["*XXX*"]`）。保存后等待约 1 秒热重载，或在界面点「刷新设备」。**仅把方案设为「保持熄灭」不算排除**：仍属接管，需要可直控模式才能写黑。
- Lumen 对所有被接管设备做写入前校验：只要其中有一台没有可直控模式，整帧都不会写入。先把不可控设备排除/取消接管，其余设备才能受控。设备是否提供逐灯模式取决于 OpenRGB 驱动/硬件模式，Lumen 不能凭空补出该模式。

### 内存灯（RAM）不显示 / ENE DRAM 识别不到

- **权限与驱动**：Windows 上 OpenRGB 需要通过 SMBus/I2C 访问 DDR5 内存灯（例如 ENE 控制器）。如果 OpenRGB 日志出现 `Could not open PawnIO` 或 SMBus 接口初始化失败，通常是未安装 PawnIO 或 OpenRGB 权限不足。OpenRGB 必须以管理员身份运行：Lumen 的 HIGHEST 登录计划任务会在登录时以最高权限启动托管 OpenRGB；若从**普通权限终端**手动启动 Lumen/OpenRGB，可能检测不到内存灯。
- **PawnIO 是第三方驱动，不是 Lumen 自带**：只从官方 [pawnio.eu](https://pawnio.eu/) 下载。本机安装的是 **PawnIO 2.2.0**：安装器文件名 `PawnIO_setup.exe`，代码签名 Valid（签名者 `namazso.eu`），静默安装实际参数为 `-install -silent`，默认安装到 `C:\Program Files\PawnIO`。安装/更新后重启 OpenRGB（由 Lumen 托管时，可在托盘退出 Lumen 后重新启动，或让 Lumen 重启旧 OpenRGB），再在 Lumen 点「刷新设备」。
- **卸载 PawnIO**：运行 `PawnIO_setup.exe -uninstall -silent`，或在系统“已安装的应用 / 程序和功能”中卸载“PawnIO 2.2.0”。卸载前请确认没有其它软件依赖它。
- **在 Lumen 中接管内存**：识别后的类别是 `内存`，不在默认六类中，需要在设备页逐台打开「接管」，或在 `[[backend.device_settings]]` 中写 `key = "ENE DRAM"`、`enabled = true`、`mode = "inherit"`（可再加 `color`/`brightness` 自定义）。本机是 两条 RGB DDR5 内存条，两条 RGB DDR5 内存条 都被 OpenRGB 报告为同名 `ENE DRAM`（每条 8 颗 LED），所以同一个 `key` 会同时接管两条；同名设备无法只靠名称区分。
- **兼容性边界**：仅确认本机两条 RGB DDR5 内存条 被识别为 ENE DRAM 并经 Lumen 真实写入（选中 4/6 台、321 颗 LED、`in_sync=true`）。其它品牌、容量、DDR4/DDR5 内存条或控制器是否被 OpenRGB/PawnIO 支持不作保证。

### 机箱 ARGB 风扇/灯带不亮或关不掉（灯区 LED 数为 0）

- **典型现象**：主板本体的灯能控制，但机箱 ARGB 风扇/灯带对 Lumen 的开关、调色没有反应，`lumen off` 后它们仍亮。
- **根因**：OpenRGB 可能把主板的 `Addressable RGB Header 1/2/3` 等 ARGB 灯区报告为 **0 颗 LED**（区域上限 `leds_max=500`，但当前 `leds_count=0`）；Lumen 只向 OpenRGB 实际报告的 LED 写入，因此这些灯区完全没有收到指令。本机修复前主板只报告 1 颗本体 LED（加显卡 4 颗），所以出现“关闭灯光没反应”。
- **修复方式**：在 OpenRGB 中把对应 ARGB 灯区 **Resize Zones** 到实际灯珠数量。本机通过 OpenRGB SDK 的 `ResizeZone`（packet 1000，payload 为 `zone_idx`、`new_size` 两个 u32）把三个 `Addressable RGB Header` 各设为 **100** 颗；OpenRGB 将结果持久化到 `%APPDATA%\OpenRGB\Configuration.json`，重启新的 OpenRGB 进程后仍为 100/100/100。随后在 Lumen 点「刷新设备」或等待重同步：主板设备现在报告 **301 颗 LED（1+100+100+100）**，`lumen off` 写入全黑后用户确认机箱灯正常熄灭。
- **如果重装/重置 OpenRGB 后某个 ARGB 接口又变成 0 颗 LED**：需要重新在 OpenRGB 中调整灯区长度并让 Lumen 刷新/重同步。**Lumen 当前不会自动猜测每个 ARGB 接口的实际 LED 数量，也没有内置的灯区 ResizeZone 命令或独立的灯带长度配置字段**；100 是本次在 OpenRGB 中配置的值，如果实际灯带/风扇超过 100 颗，请在 OpenRGB 中调大（最多 500），再刷新 Lumen。
- Lumen 会按 OpenRGB 新报告的 LED 总数写入（无需改代码）；若调整后设备列表里的 LED 数没变，请确认 OpenRGB 已保存区域配置并重启/重新连接。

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

### 软件运行约三天后自动退出 / 定时失效（Windows 计划任务 72 小时上限，v0.2.5 修复）

- **现象与证据**：Lumen 连续运行约 72 小时后“莫名其妙关了”，之后定时不再触发；`daemon.log` 最后一条通常是某次正常定时点亮（例如清晨 07:00 点亮 321 颗 LED），之后既没有当晚熄灯日志，也没有“收到退出指令”、panic 或崩溃/WER 记录；`state.json` 停在最后一次成功动作；API 端口不通、进程不存在，但由 Lumen 拉起的 OpenRGB 可能仍在后台存活（孤儿进程）。
- **根因**：Windows 计划任务由 `schtasks /Create /SC ONLOGON /RL HIGHEST` 创建时默认带 `ExecutionTimeLimit=PT72H`（72 小时）。连续运行满 3 天后任务计划程序直接终止 Lumen，这不是 Lumen 主动退出，因此没有正常退出日志；托管 OpenRGB 不会随父进程被自动清理，所以可能残留。可用 `schtasks /Query /TN "Lumen Lighting Daemon" /XML` 查看 `<ExecutionTimeLimit>`，任务计划程序的 `LastTaskResult=267014`（`0x41306`）表示任务被终止；任务启动时间 + 72 小时应正好落在最后一条日志与下一条应写日志之间。
- **修复（v0.2.5 起）**：安装/重新注册任务时改写任务 XML：`ExecutionTimeLimit` 设为 `PT0S`（无运行时长限制），加入 `<RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure>`（失败后 1 分钟重启、最多 3 次），并把 `StopIfGoingOnBatteries` / `DisallowStartIfOnBatteries` 设为 false；仍保留 `HIGHEST`、登录触发、原命令行以及清理旧 HKCU Run。`patch_task_xml` 是幂等的纯函数并由两个单元测试覆盖。
- **旧版本用户如何处理**：在设置页「开机自启」先「关闭开机自启」再「启用开机自启」（管理员身份下才会登记最高权限任务；若以普通权限操作会回退 HKCU Run），或直接在管理员终端运行 `lumen.exe install` 重新注册任务；随后可核对任务 XML 的 `ExecutionTimeLimit=PT0S` 与 `RestartOnFailure`。如果残留了 OpenRGB 进程，可在任务管理器手动结束它（Lumen 正常退出或卸载也不会自动结束托管的 OpenRGB）。
- 说明：`RestartOnFailure` 是由任务计划程序在任务失败时按 1 分钟间隔最多重启 3 次；v0.2.5 的目标是取消 72 小时硬上限，从根因上避免“三天后必掉线”。若任务被手动结束或整体策略禁用，仍可能停摆，需要看任务计划程序历史与 `daemon.log`。

### 后端失败、重试与同步

- 后端写入失败后（`backend.ok = false`），调度循环**每 2 秒**自动重试一次，直到成功；成功恢复后日志会记录“与后端的连接已恢复，灯光状态已同步”。
- **每 60 秒只读巡检，不再周期性写灯（v0.2.1 修复“每隔几分钟整个机箱闪一下”）**：到期只调用后端 `discover()` 读取设备清单、确认连接，**不调用 `apply`、不发送 `UpdateMode`、不写任何 LED**。成功时更新 `devices` 与 `last_success`；仅当“已接管设备集合/数量/LED 数/方案”签名变化时清空 `applied_spec`，让下一轮按需重写。失败时置 `backend.ok=false`、记录一次“后端巡检失败”、清空 `last_apply_attempt`，下一轮立即走正常自动重试；若为连接类 `Unavailable` 会同时触发 OpenRGB 托管拉起。
- 现在只有真实状态变化才写硬件：颜色/亮度/开关、定时到点、手动指令、规则或设备方案编辑、接管范围变化、点「刷新设备」（`/api/refresh`）以及失败重试。因为不再周期重写，外部程序改写灯光后不会在 60 秒内被自动覆盖；需要时请点刷新或触发一次状态变化。
- **OpenRGB 已处于目标模式时不再重复切换**：`apply` 时若控制器 `active_mode` 已等于选中的可控模式，且该模式 `flags` 不含亮度位（`MODE_FLAG_HAS_BRIGHTNESS = 0x10`；本机 USB ARGB 主板与两条内存控制器的 Direct 均为 `0x20`），跳过 `UpdateMode`，只写 LED 颜色；带亮度位的 Direct（如独立显卡 `flags=0x130`）仍发送 `UpdateMode`，先把设备自身亮度拉满，再由 Lumen 统一缩放。
- **修复口径**：代码与单元测试层面已修复导致闪烁的周期性重写与重复模式切换（新增单测 `already_active_direct_without_brightness_skips_redundant_mode_write`；Fake OpenRGB 默认 `active_mode=0` 以覆盖首次切换路径）。是否完全消除实际机箱观感上的闪烁仍需用户在实机观察确认，本文档不把“已不再闪”当作已验证事实。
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
- `src/gui.rs`：eframe/egui 原生窗口与自绘 WinUI 风格控件（五个页面：「概览」「定时」规则编辑与设备多选目标、「设备」逐台接管与独立方案、「日志」、「设置」开机自启开关与运行环境；自绘 HSV 调色盘）、系统托盘事件线程、rfd 文件选择、后台耗时操作；
- `src/guictl.rs`：`GuiSignals`（`show` 一次性请求与 `quit` 粘性退出标志）；
- `src/schedule.rs`：纯函数定时引擎（可按任意时间测试；支持每条规则 `targets` 校验/匹配、按设备过滤求值与 `days` 规范化）；
- `src/core.rs`：共享状态机（真实到点判定 `last_tick_at`、按设备聚合定向规则生成完整帧、全局手动覆盖判定、规则新增/编辑/启停/删除、热重载、单设备接管/独立方案与后端轻量重建、连接字段变化才重启托管进程、失败重试、每 60 秒只读 `health_check` 巡检（不写灯）、状态/日志）；
- `src/config.rs`：配置结构、校验（含 `include_kinds` 与 `device_settings`）、路径、原子写入、通配符、`effective_device` 接管/方案解析；
- `src/backend/`：`openrgb.rs`（OpenRGB SDK 协议 v5 最小实现：协商 `min(服务端, 5)`，读取控制器/模式与 `active_mode`、仅在需要时切换模式——已在目标无亮度字段 Direct 时跳过 `UpdateMode`、按设备方案逐灯写颜色）、`openrgb_service.rs`（OpenRGB 托管与指数退避）、`mock.rs`（演示后端：主板 24 + 机箱风扇 48 默认接管、内存条 10 可选）、`mod.rs`（trait、公共类型、`apply_device_settings` 与 `device_led_color` 单设备着色）；
- `src/server.rs`：仅回环的本地 API、Host/Origin/Sec-Fetch-Site 防护、`spawn_gui_backend` 与调度循环；
- `src/client.rs`：CLI 的最小本地 HTTP 客户端；
- `src/service.rs`：Windows 计划任务 / HKCU Run 启动项 / Linux systemd 用户服务；v0.2.1 起读取计划任务 XML 的 `RunLevel` 判断最高权限，供 GUI 设置页与 CLI `status` 共用；
- `src/winutil.rs`：Windows 子进程标准句柄继承处理与独占终端黑窗口隐藏；`tests/e2e.rs`：CLI/HTTP 集成测试（使用 Mock 后端和临时目录/随机端口）。

测试覆盖与边界：

- **单元测试（当前 69 个，全部通过）**：定时引擎（含 `targets` 匹配/校验、按设备取最近适用规则）、配置（默认只接管机箱六类、`include`/`include_kinds`/`exclude` 与单设备 `enabled` 覆盖、`device_settings` 校验与 TOML 往返）、核心状态机（真实到点与规则编辑不清除手动接管、定向规则只影响匹配设备、部分亮部分灭时手动指令统一覆盖全部受接管设备、`update_schedule_at` 编辑规则/重名排除自身/改 targets 后立即同步、逐台接管/自定义/保持熄灭与持久化、只重建后端对象不重启 OpenRGB、空文件忽略、两次相同哈希才热重载等）、OpenRGB 线协议（含 v0.2.1 新增 `already_active_direct_without_brightness_skips_redundant_mode_write`：控制器 `active_mode` 已在无亮度字段的 Direct 时跳过 `UpdateMode`，带亮度字段仍发送；Fake OpenRGB 默认 `active_mode=0` 以覆盖首次切换路径）、OpenRGB 托管退避、Mock 后端（默认 2/3 台、72 LED 与内存条自定义方案）、本地 API 请求守卫、自启命令行/状态（含从任务 XML 判断最高权限）、HTTP 客户端解析、GuiSignals、v0.2.5 的 `patch_task_xml` 任务 XML 测试（`task_xml_removes_72h_limit_and_adds_restart_on_failure`、`task_xml_inserts_settings_when_execution_limit_is_missing`：PT72H→PT0S、加入/保留 RestartOnFailure 1 分钟×3 次、电池策略 false，缺少 ExecutionTimeLimit 时在 Settings 内插入，且幂等）；v0.2.6 新增 `hide_tray_icon_setting_persists_and_does_not_change_lighting`（设置隐藏/恢复图标会持久化到 `config.toml`，`status_json` 顶层 `hide_tray_icon` 同步变化，且不改变灯光状态/不触发重写）等。
- **OpenRGB 线协议**：用内置的 **Fake OpenRGB server**（监听真实 TCP 端口的测试替身；v0.2.1 起默认 `active_mode=0`，以覆盖首次切换到 Direct 的路径）自动测试帧格式、协议协商、控制器/模式解析（含 `active_mode`）、Direct 选择、亮度处理、逐灯写入、全黑熄灭、无 Direct 时的报错与不产生半套写入等。v0.2.1 新增测试验证：控制器已处于目标 Direct 且该模式无亮度字段时，`apply` 跳过 `UpdateMode`、只写 LED；存在亮度字段时仍发送 `UpdateMode`。
- **集成测试（当前 7 个，`tests/e2e.rs`；v0.2.6 上全部通过）**：前 6 个以 **无界面 `lumen daemon`** 在随机端口 + 临时 `--config` 下运行，覆盖健康检查与状态、on/off/auto/brightness/color 与持久化、schedule CRUD 及在线/离线路径、配置热重载与坏配置/空文件/恢复、HTTP 端点与校验（含无界面模式下 `/api/gui/show` 返回 409）、stop 清理等；第 7 个用库 API 直接驱动 `spawn_gui_backend + GuiSignals + Mock Core`（**不创建窗口/托盘**），验证 GUI 模式下 `/api/gui/show` 一次性显示信号、Host/Origin 跨站防护、以及 `/api/shutdown` 后后台线程自行退出并释放端口。为避免修改真实系统，集成测试**不调用 `install`/`uninstall`，不创建窗口，也不进行真实硬件操作**。
- **验证边界**：
  - OpenRGB 线协议既有内置 Fake OpenRGB server 自动测试，也在当前真实部署环境完成了真实 OpenRGB 托管、主板/显卡/内存写入与机箱 ARGB 灯区修复验证（见下）；**其它 OpenRGB 版本、其它主板/机箱/内存条与更多真实 RGB 硬件的完整兼容性未验证**。
  - **真实部署环境已验证的事实（v0.2.1 实机部署）**：当前为两条 RGB DDR5 内存条，OpenRGB 1.1 便携版位于 `%LOCALAPPDATA%\Programs\OpenRGB\OpenRGB.exe`，由 Lumen 以管理员权限自动托管 `OpenRGB.exe --server`（不带 `--no-gui`）稳定运行。安装 PawnIO 2.2.0 并重启 OpenRGB 后共枚举 **6 台设备**：主板、独立显卡、两条 `ENE DRAM` 内存（每条 8 颗 LED）、键盘、手柄。默认六类策略仍只接管主板；用户已通过设备页真实点击打开显卡接管并在重启后保留配置，同时 `[[backend.device_settings]]` 写入 `key = "ENE DRAM"`、`enabled = true`、`mode = "inherit"`，同一 key 同时接管两条同名内存条。**v0.2.1 实际部署运行结果**：`version=0.2.1`、`on=true`、`mode=auto`、`in_sync=true`；启动约 12 秒时已发现并选中 **4/4 台**（主板 + 独立显卡 + 两条 ENE DRAM），共 **321 颗 LED**（主板 301 + 显卡 4 + 内存 16），均 `scheme=inherit`，当前全局颜色 `#B2E6F7`、亮度按用户设置为 **100%**；键盘和手柄随后热插拔发现，仍未接管（最终枚举 6 台、选中 4 台）。此前已用 `lumen off` / `lumen auto` 验证真实写入路径；主板三个 `Addressable RGB Header` 灯区原被 OpenRGB 报告为 0 颗 LED，经 OpenRGB ResizeZone 各设为 100 后主板为 301 颗（1+100+100+100），`lumen off` 写入全黑后用户确认机箱灯正常熄灭，且 OpenRGB 重启后灯区长度保持 100/100/100。已用隔离无界面测试实例连接真实 OpenRGB，对真实主板应用独立自定义方案 `#FF8800 · 60%` 并成功同步（`scheme=custom, scheme_color=#FF8800, scheme_brightness=60, in_sync=true`），随后恢复全局；当前正式实例为 `#B2E6F7`、亮度 100%。正式实例本地 API（v0.2.0 实测）已验证 POST 新增定向 `ENE DRAM` 规则（`targets`/`targets_label` 正确）、PUT 编辑已有规则（改名/时间/星期/启停/多 targets）成功、DELETE 删除后恢复原 2 条规则且 `in_sync=true`（测试规则已清理、无残留）。**闪烁修复口径**：周期性重写/重复模式切换的修复代码与单测已通过并部署到 v0.2.1，实际观感是否完全消除仍待用户实机确认，不写成已验证“不再闪”。**尚未验证**其它内存品牌/型号、键盘/手柄接管写入、显卡独立自定义方案、设置页按钮的真实鼠标点击、其它 OpenRGB 版本/硬件；更广泛的真实鼠标逐项点击尚未由我方自动化完成（调色盘/规则编辑/多选/设置页布局已由 native-ui 在隔离 Mock 验证）。
  - **v0.2.6 隐藏托盘图标、开始菜单快捷方式与恢复修复（native-ui 隔离 Mock + 实机验证）**：`[ui] hide_tray_icon=true` + `gui --minimized` 启动 → 进程存活、`/api/health` ok、`/api/status` 的 `hide_tray_icon=true`、窗口 `visible=False`、`iconic=True`、不弹窗、WS≈3.4 MB（隔离 Mock 该次测量；隐藏/最小化常规口径约 1.6–3 MB）。隐藏状态下 `POST /api/gui/show`（等价 `lumen open`）→ 窗口 `visible=True`、`iconic=False`；隐藏状态下 `WM_CLOSE`（模拟点 ×）→ `visible=False`、`iconic=True`，进程存活、API ok、WS 回收约 3.4 MB。运行中把临时配置从 `true` 改为 `false` → 约 3 s 内热重载、进程存活；设置页“显示中/已隐藏”两种状态的徽标、开关与状态文字截图确认正确（临时探针已还原，最终初始页为概览、1080×720）。**设置页「隐藏系统托盘图标」与「在开始菜单显示 Lumen」开关的真实鼠标点击尚未由 native-ui 执行**。v0.2.6 还修复了托盘恢复稳定性：`worker_show` 不再从工作线程调用 `ctx.send_viewport_cmd`，改为原生 `show_and_focus` + `restore_request` + `ctx.request_repaint()`，UI 线程 `handle_window_events` 同步 winit/egui 状态，且 `visible_flag=true` 时保持约 250 ms 轻量刷新；隔离 Mock 已验证后台启动→`lumen open` 恢复正常→再点 × 仍能收后台（`visible=False`、`iconic=True`、`ex=0x190`、存活）→`lumen stop` 后退出。native-ui 另验证设置页四张卡片（含开始菜单未启用/已启用两态截图）与配置热重载同步；**最终 v0.2.6 安装版（哈希 `efc1864e…`）经计划任务启动**：任务 `Running`、`ExecutionTimeLimit=PT0S`、`LastTaskResult=267009`，Lumen 与托管的 OpenRGB 子进程均运行；`/api/status` 为 `version=0.2.6`、`on=true`、`mode=auto`、`in_sync=true`、`selected=4/4`、`leds=321`、`hide_tray_icon=false`、`start_menu_shortcut=true`。**开始菜单**：`lumen start-menu on` 成功创建 `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Lumen.lnk`（2,276 字节）；经 WScript.Shell 读取校验 `TargetPath` 为当前 `lumen.exe`、`Arguments` 为 `--config "...\Roaming\Lumen\config.toml" gui`、`WorkingDirectory` 为 Lumen 程序目录、`IconLocation` 指向 `...\Roaming\Lumen\lumen.ico,0`（图标文件 13,526 字节，内置多尺寸 ICO）、`Description` 为“Lumen 机箱灯光管家”；配置 `[ui] start_menu_shortcut` 自动保存并热重载，`status` 为 true，`lumen start-menu status` 输出“开始菜单快捷方式：已创建；配置开关：开启”。未实际打开开始菜单搜索界面截图；快捷方式位于用户开始菜单 Programs 根目录（Windows 搜索会索引该位置）。**托盘隐藏/恢复实机语义**：相同二进制代码经隔离 debug 验证，任务式 `gui --minimized` 启动隐藏 → `lumen open` 正常显示（`iconic=False`、`ex=0x40110`、rect=1642×1136）→ `WM_CLOSE` 收后台（`visible=False`、`iconic=True`、`ex=0x190`）→ 再 open 正常 → 再 close 正常；`hide_tray_icon=true` 热重载后同样能 open/close、进程存活、`lumen stop` 正常退出。**恢复稳定性修复**：`worker_show` 不再从工作线程调用 `ctx.send_viewport_cmd`，改为原生 `show_and_focus` + `restore_request` 握手由 UI 线程发送 `ViewportCommand`；实测任务式启动后反复 open/close 正常，无窗口停住/关闭无响应。设置页四张卡片（开机自启/托盘与后台/开始菜单/运行环境）经截图确认无溢出、两态徽标/开关/状态行正确；真实鼠标点击开关未由自动化执行，lead 已通过 CLI/配置热重载验证真实创建/开关同步。
  - **Windows 计划任务 / Linux systemd 的验证边界**：自动化测试不调用 `install`/`uninstall`。正式安装的计划任务为 `Lumen Lighting Daemon`（`State=Ready`、`Principal.RunLevel=Highest`，动作 `lumen.exe --config ... gui --minimized`），HKCU Run 中无 `Lumen` 值（旧值已自动移除）。此前 v0.2.1 实际部署后 `lumen status` 自启行实测显示 `Windows 计划任务（登录时触发） · 已安装，使用最高权限运行`，证明读取任务 XML `<RunLevel>HighestAvailable</RunLevel>` 的权限判定修复生效；设置页与 CLI 共用该判定。v0.2.5 新增 `patch_task_xml` 两个单元测试与 `apply_task_limits` 的「导出 XML → 改写 → UTF-16LE+BOM 临时文件 → `schtasks /Create /XML` 重新注册 → 删除临时文件」流程；**现有任务的实机核对**：已用 v0.2.5 安装版执行 `lumen install --no-start`（UAC 提权重注册计划任务；现有 `config.toml` 前后哈希一致、未被改写）。重新注册后的任务 `Lumen Lighting Daemon` 实测：`ExecutionTimeLimit=PT0S`、`RestartCount=3`、`RestartInterval=PT1M`、`StopIfGoingOnBatteries=False`、`DisallowStartIfOnBatteries=False`、`MultipleInstances=IgnoreNew`、`RunLevel=Highest`、`State=Running`。清理旧 OpenRGB 孤儿进程后，通过 `Start-ScheduledTask` 正式启动：Lumen v0.2.5 与托管的 OpenRGB 子进程均运行，`LastTaskResult=267009`（`0x41301` 运行中）；启动时补齐了错过的 07:00 亮灯定时点；API status 为 `version=0.2.5`、`on=true`、`mode=auto`、`in_sync=true`、`selected=4/4`、`leds=321`、`color=#B2E6F7`、`brightness=100`。。**登录后的实际自动触发仍未通过注销/重登实测**；HKCU Run 回退路径此前已在 `%LOCALAPPDATA%` 副本人工烟测通过；Linux systemd 用户服务未验证。
  - **HKCU Run 回退路径已在 LocalAppData 副本上人工烟测通过**（普通权限写入启动项、登录后静默驻留托盘）；这不等于所有机器/策略下均可用。
  - **原生 GUI / 托盘已实机验证的事实**：窗口正常启动，`docs/screenshot-native.png` 保留为真实 OpenRGB 后端示意图（深色主题、OpenRGB SDK 已连接、真实设备、默认仅接管主板 1/2 台；截图为旧版四页面导航，不是临时 v0.1.0 文案构建的截图）；窗口、中文字体与五个页面的基础布局正常。**v0.2.4 收托盘消除残影与窗口句柄修复（隔离 Mock 调试实测）**：正常启动 `gui` → `iconic=False visible=True ex=0x40110 rect=1642×1136` → `WM_CLOSE`（点 ×）后 `alive=True iconic=True visible=False ex=0x190 rect=237×39`（已隐藏，无桌面残影）、WS≈3 MB、CPU≈0 s/3 s → `lumen open` 恢复 `iconic=False visible=True ex=0x40110 rect=1642×1136` 正常显示 → 再次 `WM_CLOSE` 又回到 `iconic=True visible=False ex=0x190` → `lumen stop` 后进程退出（`alive=False`）。`gui --minimized` 启动执行同样的 `enter_tray`（工具窗口 → 最小化 → 隐藏），`ex=0x190`、iconic、`visible=False`、WS≈3 MB；`open` 后 `ex=0x40110` 正常显示；再关闭回到 `iconic=True visible=False ex=0x190`；`stop` 后退出。标题栏“—”按钮是系统普通最小化到任务栏（保留任务栏按钮/Alt+Tab），与 × 收进托盘通知区不同。工作线程通过首帧缓存 HWND（`raw-window-handle` 0.6）操作原生窗口，不再枚举最小化窗口；实际鼠标点击与重启后用户体验仍以实机为准。最小化/托盘时暂停约 250 ms 定时重绘，关闭收托盘后约 120 ms 回收工作集。`/api/gui/show`、`lumen open`、托盘隐藏状态下 `/api/shutdown` 干净退出并释放端口均已验证；GUI 运行期间用 CLI 改颜色/亮度、开关、恢复自动、新增定时均写入同一个 Core 并出现在日志。**新「设备」页验证边界**：设备卡片、接管 Toggle、三种方案分段按钮、自定义颜色/亮度编辑器与“应用方案/取消”布局已在隔离 Mock 测试实例中渲染检查（`docs/screenshot-devices.png` 为其中的设备卡片示意，状态为演示/测试数据）；真实 OpenRGB 下逐台接管与独立方案的底层 Core/配置/应用链路由 69 个单元测试、上述真实主板自定义方案测试，以及通过界面真实点击打开独立显卡接管并在重启后保留配置、与主板一起按全局颜色点亮验证。**v0.2.0 新增界面（沿用至 v0.2.4）**：HSV 调色盘（色轮/明度/实时 HEX 预览/收起不绘制）、规则编辑按钮、多选适用设备选择器与离线/未知 target 保留已集成到最终 `src/gui.rs`；native-ui 在隔离 Mock 实例验证了这些新界面的布局与交互（临时构建截图显示 v0.1.0 文案，不作为正式截图引用），真实 GUI 用户确认 ARGB 关灯正常。**v0.2.1 设置页**：第 5 个导航项「设置」（齿轮图标）含「开机自启」与「运行环境」两张卡片；布局及“已启用/未启用”两种样式由 native-ui 在隔离 Mock 实例截图验证（`target/gui-settings-nu-1.png` 等为临时验证截图，不作为正式发布截图引用）。**设置页「启用开机自启 / 关闭开机自启」按钮的真实鼠标点击尚未实测**；底层 service 安装/卸载与 CLI 先前已烟测，v0.2.1 实机 `lumen status` 已验证最高权限显示，设置页将显示最高权限。**我方自动化 CUA 超时，未完成真实鼠标逐项点击**新设备页的 Toggle、色块、输入框、滑块与「应用方案」按钮；托盘菜单/图标点击与 rfd 文件选择框同样未逐项通过真实鼠标验证（v0.2.4 关闭/恢复/退出流程通过隔离 Mock 的 `WM_CLOSE`/`lumen open`/`lumen stop` 调试实测）。GUI 没有自动化像素/截图回归测试，集成测试不创建窗口。

## 当前限制与许可

- 每台设备只支持**单一静态颜色**（可跟随全局、独立自定义或保持熄灭）+ 软件调光 + 按设备定向的定时/手动 on/off；不包含硬件灯效、音乐律动、多区渐变、逐 LED 图案或同一设备内多色。调色盘拖动只更新预览与 HEX 输入框，必须点「应用」或「应用方案」才写入。
- “关闭”是软件写黑，不是切断主板 5V ARGB 或电源；OpenRGB 未识别设备、设备无 Direct/逐灯模式、BIOS/厂商软件抢占时无法保证控光。**主板 ARGB 灯区的 LED 数必须由 OpenRGB 正确报告**：若某接口报告 0 颗，Lumen 不会自动猜测或写入；需在 OpenRGB 中 Resize Zones（本次设为每个 100 颗，最大 500），Lumen 当前不内置灯带长度设置或 ResizeZone 命令。
- **内存灯（如 ENE DRAM）** 依赖 OpenRGB 支持、管理员权限与第三方 PawnIO 驱动；本机两条 RGB DDR5 内存条 已验证，其它品牌/型号不保证。PawnIO 不是 Lumen 附带组件，需从官方来源自行安装。
- 未接入系统睡眠/唤醒通知；依赖 300 ms 轮询和启动/唤醒后的最近定时点补齐。
- 仅内置 OpenRGB 后端（真实硬件）和 Mock 后端（演示）；远程 OpenRGB 不托管；Lumen 不安装 OpenRGB/驱动。
- 退出或卸载 Lumen 后由 Lumen 拉起的 OpenRGB 可能仍在后台运行，需要时请手动退出；卸载不会删除配置、日志、状态或 exe。
- 原生界面仅提供桌面窗口 + 系统托盘，不提供远程访问或移动端控制；`lumen daemon` 只是无界面高级/测试模式。
- 版本 `0.2.6`，采用 **MIT License**（见 [LICENSE](LICENSE)）。当前真实部署（v0.2.1 实机实测）已验证 OpenRGB 1.1 托管、6 台设备枚举（主板、独立显卡、两条 ENE DRAM、键盘、手柄）、默认仅接管主板、界面接管独立显卡并重启保留、同名 ENE DRAM 同时接管、启动约 12 秒时 4/4 台共 321 颗 LED 真实写入（`on=true`、`mode=auto`、`in_sync=true`、`#B2E6F7`、亮度 100%）、正式实例本地 API 的 POST/PUT/DELETE 定向规则编辑与清理（v0.2.0 实测）、主板真实自定义方案、ARGB 灯区 ResizeZone 后的 301 颗 LED 全黑与机箱灯熄灭、CLI status 最高权限显示，以及收托盘后的 CPU/工作集优化；调色盘/规则编辑/多选及设置页布局已由 native-ui 隔离 Mock 验证。**v0.2.4 收托盘行为与残影修复**：右上角 × 收进系统托盘通知区（`WS_EX_TOOLWINDOW` + `SW_MINIMIZE` → `SW_HIDE`），任务栏与 Alt+Tab 不显示、桌面左下角 237×39 标题栏残影也消除；标题栏“—”才是普通最小化到任务栏；保留 v0.2.2 的 HWND 缓存根因修复。关闭→托盘（`visible=False`、`iconic=True`、`ex=0x190`、WS≈3 MB、CPU 0 s/3 s）→`lumen open` 恢复（`visible=True`、`ex=0x40110`、rect=1642×1136）→再关闭→`lumen stop` 退出（`alive=False`）已在隔离 Mock 调试实测；实际鼠标点击与重启后用户体验仍以实机为准。**v0.2.5 修复 Windows 计划任务 72 小时运行上限**：新注册任务 `ExecutionTimeLimit=PT0S`、`RestartOnFailure` 1 分钟×3 次、电池策略关闭，避免连续运行三天被任务计划程序直接终止（旧任务须重新注册，方法见[开机自启与计划任务](#软件运行约三天后自动退出--定时失效windows-计划任务-72-小时上限v025-修复)）；现有任务实机核对见[开发与测试](#开发与测试)。**v0.2.6 新增隐藏系统托盘图标、开始菜单快捷方式与恢复稳定性修复**：设置页「托盘与后台」开关可隐藏/恢复通知区图标（`[ui] hide_tray_icon`，默认 false，持久化并支持热重载），隐藏后程序继续后台运行、定时/灯光守护正常；点 × 仍收后台，`lumen open`/再次打开 Lumen 唤出窗口，`lumen stop`/`/api/shutdown` 退出；还修复了 `worker_show` 从工作线程调用 `ctx.send_viewport_cmd` 可能导致恢复后关闭/设置信号无人处理的问题（改用 `restore_request` 由 UI 线程同步状态，`visible_flag=true` 保持 250 ms 轻量刷新）；隔离 Mock 已验证后台启动→`lumen open`→再点 × 仍收后台。真实安装版开关鼠标点击待实机核对。**闪烁修复已部署，但实际机箱观感是否完全消除仍待用户确认**；**尚未验证**设置页按钮的真实鼠标点击、其它硬件/内存兼容性、键盘/手柄接管写入、显卡独立自定义方案、我们的自动化逐项鼠标交互、注销重登后计划任务自动触发与 Linux systemd 安装。请先在演示模式确认定向规则、设备方案与调色盘，再在目标机器上逐步验证。
