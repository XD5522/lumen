//! Lumen 单一可执行文件入口：CLI、原生桌面托盘界面、后台守护进程、开机自启安装全部由一个文件提供。

mod gui;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand, ValueEnum};
use lumen::backend::openrgb_service::{resolve_openrgb_executable, validate_openrgb_path};
use lumen::backend::create_backend;
use lumen::client::{ApiClient, ClientError};
use lumen::config::{BackendKind, Config, Paths, Rgb};
use lumen::core::Core;
use lumen::guictl::GuiSignals;
use lumen::schedule::{self, Action, build_schedule, days_label, format_duration_cn};
use lumen::service;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Parser, Debug)]
#[command(
    name = "lumen",
    version,
    about = "Lumen 机箱灯光管家：原生 WinUI 风格桌面窗口 + 系统托盘 + 定时开关灯 + 开机自启",
    long_about = "Lumen 是一个单可执行文件的机箱灯光管家：通过 OpenRGB SDK 控制灯光，支持可靠的定时点亮/熄灭、手动接管、后台常驻、开机自启，以及原生 WinUI 风格的桌面窗口与系统托盘（不使用浏览器网页）。\n\n常用流程：\n  lumen                                                  打开原生桌面窗口（首次运行进入演示模式）\n  lumen install --openrgb-path \"C:\\OpenRGB\\OpenRGB.exe\"   一键安装自启并驻留托盘（真实硬件，推荐）\n  lumen install --demo                                    不接硬件，先体验桌面界面\n  lumen open                                              显示已驻留托盘的桌面窗口\n  lumen schedule add --name 晚安 --action off --at 23:30  添加定时\n  lumen uninstall                                         退出并取消开机自启"
)]
struct Cli {
    /// 配置文件路径（默认：%APPDATA%\Lumen\config.toml；也可用环境变量 LUMEN_HOME 指定目录）
    #[arg(long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// 启动原生桌面窗口（默认不带子命令时等价于此命令）
    Gui {
        /// 启动后隐藏窗口，只驻留系统托盘（开机自启使用）
        #[arg(long)]
        minimized: bool,
    },
    /// 初始化配置文件（不启动后台进程）
    Init {
        /// 使用内置模拟设备，不连接真实硬件
        #[arg(long)]
        demo: bool,
        /// 覆盖已存在的配置文件
        #[arg(long)]
        force: bool,
    },
    /// 一键安装：创建配置、安装开机自启、立即启动原生界面并驻留系统托盘（如未指定 --openrgb-path 会自动查找 OpenRGB）
    Install {
        /// 使用演示后端（模拟设备，不控制真实硬件）
        #[arg(long)]
        demo: bool,
        /// OpenRGB 可执行文件完整路径；提供后 Lumen 会自动启动并守护 OpenRGB Server，无需手动运行它
        #[arg(long, value_name = "PATH", alias = "openrgb")]
        openrgb_path: Option<PathBuf>,
        /// 安装后不立即启动托盘程序（仅安装自启）
        #[arg(long)]
        no_start: bool,
    },
    /// 退出 Lumen 并取消开机自启（保留配置与日志）
    Uninstall,
    /// 在当前终端前台运行无界面守护进程（仅用于服务器/调试；桌面使用请直接运行 lumen）
    Daemon,
    /// 在后台启动 Lumen 并驻留系统托盘（显示窗口请用 lumen open）
    Start,
    /// 退出后台 Lumen
    Stop,
    /// 重启后台 Lumen
    Restart,
    /// 显示运行状态、下次定时、后端与设备信息
    Status {
        /// 输出机器可读 JSON
        #[arg(long)]
        json: bool,
    },
    /// 显示 Lumen 原生桌面窗口（已在运行则唤出窗口；未运行则直接启动可见窗口并常驻托盘）
    Open,
    /// 手动点亮灯光
    On,
    /// 手动熄灭灯光
    Off,
    /// 切换灯光开关
    Toggle,
    /// 结束手动接管，恢复自动模式
    Auto,
    /// 设置亮度（1-100）
    Brightness { value: u8 },
    /// 设置颜色（#RRGGBB 或 RRGGBB）
    Color { value: String },
    /// 列出后端发现的设备及接管状态（直连后端，不依赖守护进程）
    Devices,
    /// 管理定时规则：list / add / remove / enable / disable
    Schedule {
        #[command(subcommand)]
        action: ScheduleActions,
    },
    /// 管理开始菜单快捷方式：on / off / status
    StartMenu {
        /// on（创建并启用）、off（移除并关闭）、status（查看状态）
        #[arg(value_parser = ["on", "off", "status"])]
        action: String,
    },
}

#[derive(Subcommand, Debug)]
enum ScheduleActions {
    /// 列出所有定时规则
    List,
    /// 添加一条循环定时规则
    Add {
        /// 规则名称，例如「晚安」
        #[arg(long)]
        name: String,
        /// 到点执行的动作
        #[arg(long, value_enum)]
        action: ActionArg,
        /// 本地时间，24 小时制 HH:MM，例如 23:30
        #[arg(long)]
        at: String,
        /// all / weekdays / weekend，或逗号分隔的 mon,tue,wed,thu,fri,sat,sun
        #[arg(long, default_value = "all")]
        days: String,
        /// 适用设备（设备名或通配符，逗号分隔）；省略表示全部受接管设备
        #[arg(long, value_delimiter = ',')]
        targets: Vec<String>,
    },
    /// 按名称删除定时规则
    Remove { name: String },
    /// 按名称启用定时规则
    Enable { name: String },
    /// 按名称停用定时规则
    Disable { name: String },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ActionArg {
    On,
    Off,
}

impl From<ActionArg> for Action {
    fn from(value: ActionArg) -> Self {
        match value {
            ActionArg::On => Action::On,
            ActionArg::Off => Action::Off,
        }
    }
}

fn main() {
    let cli = Cli::parse();
    if let Err(err) = run(cli) {
        eprintln!("错误：{err:#}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    let paths = Paths::resolve(cli.config.as_deref()).map_err(|e| anyhow!(e.to_string()))?;
    let Some(command) = cli.command else {
        return cmd_gui(&paths, false);
    };
    match command {
        Commands::Gui { minimized } => cmd_gui(&paths, minimized),
        Commands::Init { demo, force } => cmd_init(&paths, demo, force),
        Commands::Install { demo, openrgb_path, no_start } => cmd_install(&paths, demo, openrgb_path.as_deref(), no_start),
        Commands::Uninstall => cmd_uninstall(&paths),
        Commands::Daemon => cmd_daemon(&paths),
        Commands::Start => cmd_start(&paths),
        Commands::Stop => cmd_stop(&paths),
        Commands::Restart => { cmd_stop(&paths)?; cmd_start(&paths) }
        Commands::Status { json } => cmd_status(&paths, json),
        Commands::Open => cmd_open(&paths),
        Commands::On => cmd_power(&paths, true),
        Commands::Off => cmd_power(&paths, false),
        Commands::Toggle => cmd_toggle(&paths),
        Commands::Auto => cmd_auto(&paths),
        Commands::Brightness { value } => cmd_brightness(&paths, value),
        Commands::Color { value } => cmd_color(&paths, &value),
        Commands::Devices => cmd_devices(&paths),
        Commands::Schedule { action } => cmd_schedule(&paths, action),
        Commands::StartMenu { action } => cmd_start_menu(&paths, &action),
    }
}

// ---------- 配置与路径辅助 ----------

fn require_config(paths: &Paths) -> Result<Config> {
    if !paths.config.is_file() {
        bail!(
            "未找到配置文件 {}。\n请先运行 `lumen install --openrgb-path <OpenRGB.exe 路径>` 一键安装，或运行 `lumen init --demo` 先体验（模拟设备，不控制真实硬件）。",
            paths.config.display()
        );
    }
    Config::load(&paths.config).map_err(|e| anyhow!(e.to_string()))
}

fn clean_path(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        if let Some(unc) = rest.strip_prefix("UNC\\") {
            return PathBuf::from(format!("\\\\{unc}"));
        }
        return PathBuf::from(rest);
    }
    path
}

fn absolute_clean(path: &Path) -> PathBuf {
    clean_path(fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()))
}

fn log_tail(path: &Path, n: usize) -> String {
    let Ok(text) = fs::read_to_string(path) else {
        return String::new();
    };
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(n);
    lines[start..].join("\n")
}

fn rotate_log_if_needed(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() > 2 * 1024 * 1024 {
            let backup = path.with_extension("log.1");
            let _ = fs::remove_file(&backup);
            let _ = fs::rename(path, &backup);
        }
    }
}

fn cmd_init(paths: &Paths, demo: bool, force: bool) -> Result<()> {
    paths.ensure_dir().map_err(|e| anyhow!(e.to_string()))?;
    if paths.config.exists() && !force {
        println!("配置文件已存在：{}", paths.config.display());
        println!("保留现有配置；如需重新生成，请加 --force。");
        return Ok(());
    }
    let cfg = Config::initial(demo);
    cfg.save(&paths.config).map_err(|e| anyhow!(e.to_string()))?;
    println!("已创建配置：{}", paths.config.display());
    println!("灯光后端：{}", if demo { "Mock 演示设备（不会改变真实灯光）" } else { "OpenRGB SDK（127.0.0.1:6742）" });
    println!("默认定时：每天 23:30 熄灭，次日 07:00 点亮。");
    println!();
    if demo {
        println!("下一步：直接运行 `lumen` 打开原生桌面窗口（首次没有配置时也会自动进入演示模式）。");
    } else {
        println!("下一步：运行 `lumen install --openrgb-path <OpenRGB.exe 路径>` 一键配置开机自启并驻留系统托盘（由 Lumen 自动拉起 OpenRGB）；");
        println!("        或直接运行 `lumen` 打开原生桌面窗口。");
    }
    Ok(())
}

// ---------- 后台进程管理 ----------

fn health(port: u16) -> Option<Value> {
    let value = ApiClient::probe_client(port).probe().ok()?;
    if value.get("ok").and_then(Value::as_bool) == Some(true) && value.get("service").and_then(Value::as_str) == Some("lumen") {
        Some(value)
    } else {
        None
    }
}

/// 读取上次守护进程写入的实际监听端口（用于配置修改 server.port 后仍能停掉旧进程）。
fn state_http_port(paths: &Paths) -> Option<u16> {
    let text = fs::read_to_string(&paths.state).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let port = value.get("http_port")?.as_u64()?;
    u16::try_from(port).ok()
}

fn port_for_existing_daemon(paths: &Paths) -> u16 {
    resolve_running_port(paths).unwrap_or_else(|| {
        Config::load(&paths.config)
            .map(|c| c.server.port)
            .ok()
            .or_else(|| state_http_port(paths))
            .unwrap_or(lumen::config::DEFAULT_HTTP_PORT)
    })
}

/// 查找正在运行的守护进程实际监听端口：先试当前配置端口，再试 state.json 记录的实际绑定端口。
/// 这样即使配置里的 server.port 刚被热改（监听器未迁移）或配置文件暂时被改坏，CLI 仍能连上存活的旧进程。
fn resolve_running_port(paths: &Paths) -> Option<u16> {
    let mut candidates: Vec<u16> = Vec::new();
    if let Ok(cfg) = Config::load(&paths.config) {
        candidates.push(cfg.server.port);
    }
    if let Some(saved) = state_http_port(paths) {
        if !candidates.contains(&saved) {
            candidates.push(saved);
        }
    }
    candidates.into_iter().find(|port| health(*port).is_some())
}

/// 控制类命令只需要一个存活的守护进程客户端；配置暂时无效时仍允许操作旧进程，配置端口没有守护进程时才报错。
fn running_client(paths: &Paths) -> Result<ApiClient> {
    if let Some(port) = resolve_running_port(paths) {
        return Ok(ApiClient::new(port));
    }
    let port = match require_config(paths) {
        Ok(cfg) => cfg.server.port,
        Err(e) => return Err(e),
    };
    Err(anyhow!(ClientError::Unavailable {
        port,
        reason: "没有找到存活的 Lumen 守护进程".to_string(),
    }
    .to_string()))
}

fn cmd_daemon(paths: &Paths) -> Result<()> {
    let cfg = require_config(paths)?;
    paths.ensure_dir().map_err(|e| anyhow!(e.to_string()))?;
    rotate_log_if_needed(&paths.log);
    let port = cfg.server.port;
    let core = Core::new(paths.clone(), cfg).map_err(|e| anyhow!(e))?;
    let shared = Arc::new(Mutex::new(core));
    eprintln!("Lumen 无界面守护进程已启动（端口 {port}，仅用于服务器/调试；桌面使用请直接运行 lumen）。按 Ctrl+C 停止。");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("无法创建异步运行时")?;
    runtime.block_on(lumen::server::run(shared, port)).map_err(|e| anyhow!(e))?;
    Ok(())
}

/// 启动原生桌面界面：首次没有配置时创建演示配置，创建 Core 与本地 API 后台线程，然后进入桌面窗口/托盘事件循环。
fn cmd_gui(paths: &Paths, minimized: bool) -> Result<()> {
    paths.ensure_dir().map_err(|e| anyhow!(e.to_string()))?;
    // 单实例：先按“配置端口 + state.http_port”查找已运行的 Lumen（包含端口刚被热改、仍监听旧端口的实例）。
    // 找到就只请求显示已有窗口，避免在配置的新端口上再启动第二个 Core 同时控制灯光。
    if let Some(existing_port) = resolve_running_port(paths) {
        // 由登录启动项执行 `gui --minimized` 时，如果 Lumen 已在运行，只保持其现状，不把收在托盘里的窗口弹出来。
        if minimized {
            return Ok(());
        }
        return show_existing_gui(existing_port);
    }
    let cfg = if paths.config.is_file() {
        Config::load(&paths.config).map_err(|e| anyhow!(e.to_string()))?
    } else {
        let cfg = Config::initial(true);
        cfg.save(&paths.config).map_err(|e| anyhow!(e.to_string()))?;
        cfg
    };
    let port = cfg.server.port;
    // 配置读取/创建成功且确认没有既有实例后才隐藏独占控制台：双击启动若配置有错，错误仍能在控制台里看到。
    let console_hidden = lumen::winutil::hide_console_if_exclusive();
    rotate_log_if_needed(&paths.log);
    let core = match Core::new(paths.clone(), cfg) {
        Ok(core) => Arc::new(Mutex::new(core)),
        Err(e) => {
            if console_hidden {
                gui_error_dialog(&e);
            }
            return Err(anyhow!(e));
        }
    };
    let signals = GuiSignals::new();
    let handle = match lumen::server::spawn_gui_backend(core.clone(), port, signals.clone()) {
        Ok(handle) => handle,
        Err(e) => {
            if console_hidden {
                gui_error_dialog(&e);
            }
            return Err(anyhow!(e));
        }
    };
    let result = gui::run(core, signals.clone(), port, minimized);
    // 只通过进程内信号通知后台 API/调度线程退出并等待收尾；绝不再向端口发 /api/shutdown，
    // 否则旧实例收尾期间若有新实例复用了同一端口（例如 lumen restart），会把新实例误关掉。
    signals.request_quit();
    let _ = handle.join();
    if let Err(e) = &result {
        if console_hidden {
            gui_error_dialog(e);
        }
    }
    result.map_err(|e| anyhow!(e))
}

/// 请求已运行的桌面实例显示窗口；若运行的是无界面 daemon 则给出明确错误。
fn show_existing_gui(port: u16) -> Result<()> {
    let client = ApiClient::new(port);
    match client.post("/api/gui/show", json!({})) {
        Ok(_) => Ok(()),
        Err(ClientError::Api { message, .. }) if message.contains("无界面") => {
            bail!("已有一个无界面 Lumen 守护进程在运行，无法显示桌面窗口。请先执行 `lumen stop`，再重新运行 lumen。")
        }
        Err(e) => Err(anyhow!(e.to_string())),
    }
}

/// 双击启动时控制台已被隐藏，若窗口后端启动失败则用原生错误对话框告知用户，而不是静默失败。
fn gui_error_dialog(message: &str) {
    let _ = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Lumen 启动失败")
        .set_description(format!("Lumen 无法启动或显示桌面窗口：\n{message}\n\n可打开终端运行 `lumen` 查看详细信息。"))
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

fn spawn_background(paths: &Paths, port: u16, minimized: bool) -> Result<u32> {
    let exe = std::env::current_exe().context("无法获取当前可执行文件路径")?;
    // 防止后台守护进程继承调用方（脚本/CI）的 stdout/stderr 管道，导致 `lumen open` 等命令的输出捕获永远等不到 EOF。
    lumen::winutil::detach_stdio_inheritance();
    let mut cmd = Command::new(&exe);
    cmd.arg("--config").arg(&paths.config).arg("gui");
    if minimized {
        cmd.arg("--minimized");
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    let mut child = cmd.spawn().with_context(|| format!("无法启动 Lumen 桌面程序：{}", exe.display()))?;
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        if let Some(info) = health(port) {
            let reported_pid = info.get("pid").and_then(Value::as_u64).unwrap_or(0);
            if reported_pid == child.id() as u64 {
                return Ok(child.id());
            }
            // 端口上出现的是另一个实例（例如并发执行了两次 start）：继续等本进程退出并报告，而不是把它当成自己的子进程。
        }
        if let Ok(Some(status)) = child.try_wait() {
            let tail = log_tail(&paths.log, 10);
            if tail.is_empty() {
                bail!("Lumen 启动后立即退出（{status}）。请检查端口 {port} 是否被占用，或配置文件是否有效。");
            }
            bail!("Lumen 启动后立即退出（{status}）。日志末尾：\n{tail}");
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            let tail = log_tail(&paths.log, 10);
            bail!("等待 Lumen 启动超时（端口 {port}）。请检查日志：{}\n{tail}", paths.log.display());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// 确保 Lumen 在后台运行；若刚从无到有启动，`minimized=true` 表示只驻留托盘，false 表示显示桌面窗口。
fn ensure_background(paths: &Paths, cfg: &Config, minimized: bool) -> Result<(u32, bool)> {
    let port = cfg.server.port;
    if let Some(info) = health(port) {
        if !minimized {
            let client = ApiClient::new(port);
            match client.post("/api/gui/show", json!({})) {
                Ok(_) => {}
                Err(ClientError::Api { message, .. }) if message.contains("无界面") => {
                    bail!("当前后台运行的是无界面 daemon，无法显示桌面窗口。请先执行 `lumen stop`，再运行 `lumen open` 或直接运行 lumen。");
                }
                Err(e) => return Err(anyhow!(e.to_string())),
            }
        }
        return Ok((info.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32, false));
    }
    // 配置里的端口刚被改过时，旧守护进程可能仍运行在原端口；先优雅停掉它，避免两个实例同时控制灯光。
    if let Some(old_port) = state_http_port(paths) {
        if old_port != port && health(old_port).is_some() {
            stop_daemon(old_port, true)?;
        }
    }
    let pid = spawn_background(paths, port, minimized)?;
    Ok((pid, true))
}

fn stop_daemon(port: u16, quiet: bool) -> Result<bool> {
    if health(port).is_none() {
        if !quiet {
            println!("守护进程未运行。");
        }
        return Ok(false);
    }
    let client = ApiClient::new(port);
    if let Err(e) = client.post("/api/shutdown", json!({})) {
        // 服务可能刚好退出；后续通过探针确认。
        if health(port).is_some() {
            return Err(anyhow!("无法停止守护进程：{e}"));
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if health(port).is_none() {
            if !quiet {
                println!("已停止守护进程。");
            }
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    bail!("已发送停止指令，但守护进程在 5 秒内仍未退出。请查看日志。")
}

fn cmd_start(paths: &Paths) -> Result<()> {
    let cfg = require_config(paths)?;
    let (pid, started) = ensure_background(paths, &cfg, true)?;
    if started {
        println!("已启动 Lumen 后端并驻留系统托盘（PID {pid}）。");
    } else {
        println!("Lumen 已在后台运行（PID {pid}）。");
    }
    println!("运行 `lumen open` 或点击系统托盘图标可显示桌面窗口。");
    Ok(())
}

fn cmd_stop(paths: &Paths) -> Result<()> {
    let port = port_for_existing_daemon(paths);
    stop_daemon(port, false)?;
    Ok(())
}

// ---------- 一键安装 / 卸载 / 打开桌面窗口 ----------

fn cmd_install(paths: &Paths, demo: bool, openrgb_path: Option<&Path>, no_start: bool) -> Result<()> {
    if demo && openrgb_path.is_some() {
        bail!("--demo 与 --openrgb-path 不能同时使用：演示模式不会控制真实硬件。");
    }
    paths.ensure_dir().map_err(|e| anyhow!(e.to_string()))?;
    let existed = paths.config.is_file();
    let original = if existed {
        Some(Config::load(&paths.config).map_err(|e| anyhow!(e.to_string()))?)
    } else {
        None
    };
    let mut cfg = original.clone().unwrap_or_else(|| Config::initial(demo));

    if let Some(path) = openrgb_path {
        let checked = validate_openrgb_path(path).map_err(|e| anyhow!(e))?;
        let abs = absolute_clean(&checked);
        cfg.backend.kind = BackendKind::OpenRgb;
        cfg.backend.manage_server = true;
        cfg.backend.executable = abs.display().to_string();
    }
    if demo {
        cfg.backend.kind = BackendKind::Mock;
    }
    if !existed {
        let needs_openrgb = cfg.backend.kind == BackendKind::OpenRgb && !cfg.backend.manage_server;
        if needs_openrgb {
            match resolve_openrgb_executable("") {
                Some(found) => {
                    cfg.backend.manage_server = true;
                    cfg.backend.executable = clean_path(found).display().to_string();
                }
                None => {
                    bail!(
                        "未找到 OpenRGB，无法完成真实灯光配置。\n请安装 OpenRGB 后重试，或指定路径：lumen install --openrgb-path \"C:\\OpenRGB\\OpenRGB.exe\"；\n如果只想先体验桌面界面和定时功能，请运行：lumen install --demo（不会控制真实硬件）。"
                    );
                }
            }
        }
    } else if cfg.backend.kind == BackendKind::OpenRgb && cfg.backend.manage_server && cfg.backend.executable.trim().is_empty() {
        if let Some(found) = resolve_openrgb_executable("") {
            cfg.backend.executable = clean_path(found).display().to_string();
        }
    }

    cfg.validate().map_err(|e| anyhow!(e))?;
    let changed = original.as_ref() != Some(&cfg);
    if changed || !existed {
        cfg.save(&paths.config).map_err(|e| anyhow!(e.to_string()))?;
    }
    if existed && changed {
        println!("已更新配置：{}", paths.config.display());
    } else if !existed {
        println!("已创建配置：{}", paths.config.display());
    } else {
        println!("沿用现有配置：{}", paths.config.display());
    }

    let exe = std::env::current_exe().context("无法获取当前可执行文件路径")?;
    let autostart_msg = service::install_autostart(&exe, &paths.config).map_err(|e| anyhow!(e))?;
    println!("{autostart_msg}");

    if !no_start {
        let (pid, started) = ensure_background(paths, &cfg, true)?;
        if started {
            println!("已启动 Lumen 原生桌面程序并驻留系统托盘（PID {pid}）；单文件运行，不打开浏览器、不需要额外脚本。");
        } else {
            println!("Lumen 已在后台运行（PID {pid}）；配置修改会被自动热重载。");
        }
    }

    if cfg.backend.kind == BackendKind::Mock {
        println!("当前后端：Mock 演示设备（不会改变真实机箱灯光）。");
    } else if cfg.backend.manage_server {
        if cfg.backend.executable.trim().is_empty() {
            println!("提示：已开启 OpenRGB 托管，但未找到 OpenRGB 可执行文件。请重新运行 `lumen install --openrgb-path <OpenRGB.exe 的完整路径>`。");
        } else {
            println!("当前后端：OpenRGB SDK，由 Lumen 自动拉起并守护 OpenRGB Server；无需手动启动 OpenRGB。");
        }
    } else {
        println!("提示：当前 backend.manage_server=false，需要你自行保证 OpenRGB 以 SDK Server 模式运行；");
        println!("      重新运行 `lumen install --openrgb-path <OpenRGB.exe 路径>` 可交给 Lumen 全权托管。");
    }
    println!();
    if no_start {
        println!("已安装配置与开机自启。运行 `lumen` 或 `lumen open` 可立即显示原生桌面窗口。");
    } else {
        println!("Lumen 已在系统托盘常驻：点击托盘图标或运行 `lumen open` 显示窗口；`lumen uninstall` 退出并取消自启。");
    }
    println!("常用命令：lumen status · lumen open · lumen schedule list · lumen uninstall");
    Ok(())
}

fn cmd_uninstall(paths: &Paths) -> Result<()> {
    let port = port_for_existing_daemon(paths);
    stop_daemon(port, true)?;
    let msg = service::uninstall_autostart().map_err(|e| anyhow!(e))?;
    println!("{msg}");
    println!("已退出 Lumen 并取消开机自启。配置、状态和日志保留在：{}", paths.dir().display());
    Ok(())
}

fn cmd_open(paths: &Paths) -> Result<()> {
    let cfg = require_config(paths)?;
    let (pid, started) = ensure_background(paths, &cfg, false)?;
    if started {
        println!("已启动 Lumen 原生桌面窗口（PID {pid}），并常驻系统托盘。");
    } else {
        println!("已显示 Lumen 桌面窗口。");
    }
    let auto = service::autostart_status();
    if !auto.installed {
        println!("提示：尚未安装开机自启。运行 `lumen install` 可让 Lumen 常驻后台并在登录后自动启动。");
    }
    Ok(())
}

// ---------- 状态与日常控制 ----------

fn cmd_status(paths: &Paths, as_json: bool) -> Result<()> {
    let port = match resolve_running_port(paths) {
        Some(port) => port,
        None => match Config::load(&paths.config) {
            Ok(cfg) => cfg.server.port,
            Err(_) => {
                // 统一给出“未找到配置/请先 init”的友好提示。
                require_config(paths)?;
                lumen::config::DEFAULT_HTTP_PORT
            }
        },
    };
    let client = ApiClient::new(port);
    let mut status = client.get("/api/status").map_err(|e| anyhow!(e.to_string()))?;
    let auto = service::autostart_status();
    if as_json {
        if let Some(obj) = status.as_object_mut() {
            obj.insert("autostart".into(), json!({"installed": auto.installed, "mechanism": auto.mechanism, "detail": auto.detail}));
        }
        println!("{}", serde_json::to_string_pretty(&status)?);
        return Ok(());
    }
    print_status_human(&status, &auto);
    Ok(())
}

fn print_status_human(s: &Value, auto: &service::AutostartStatus) {
    let on = s["on"].as_bool().unwrap_or(false);
    let version = s["version"].as_str().unwrap_or("?");
    let pid = s["pid"].as_u64().unwrap_or(0);
    println!("Lumen 机箱灯光管家 v{version} · 运行中（PID {pid}）");
    let backend = &s["backend"];
    let label = backend["label"].as_str().unwrap_or("?");
    let endpoint = backend["endpoint"].as_str().unwrap_or("?");
    let ok = backend["ok"].as_bool().unwrap_or(false);
    if ok {
        let mut extras = format!(
            "已连接 · 接管 {}/{} 台设备 · {} 颗 LED",
            backend["selected_device_count"].as_u64().unwrap_or(0),
            backend["device_count"].as_u64().unwrap_or(0),
            backend["led_count"].as_u64().unwrap_or(0)
        );
        if backend["mock"].as_bool().unwrap_or(false) {
            extras.push_str(" · 演示模式（不控制真实硬件）");
        }
        if backend["managed"].as_bool().unwrap_or(false) {
            if let Some(cpid) = backend["managed_pid"].as_u64() {
                extras.push_str(&format!(" · 已托管 OpenRGB 进程 PID {cpid}"));
            }
        }
        println!("后端    {label} · {endpoint} · {extras}");
    } else {
        println!("后端    {label} · {endpoint} · 异常");
        if let Some(err) = backend["error"].as_str() {
            println!("        {err}");
        }
    }
    let color = s["color"].as_str().unwrap_or("?");
    let brightness = s["brightness"].as_u64().unwrap_or(0);
    let in_sync = s["in_sync"].as_bool().unwrap_or(false);
    let state = if on { "已点亮" } else { "已熄灭" };
    let sync = if in_sync { "已同步" } else { "尚未同步（后台会自动重试）" };
    if on {
        println!("灯光    {state} · 亮度 {brightness}% · {color} · {sync}");
    } else {
        println!("灯光    {state} · {sync}");
    }
    if s["mode"].as_str() == Some("manual") {
        let target = if s["override"].as_str() == Some("on") { "点亮" } else { "熄灭" };
        println!("模式    手动接管（{target}），到下一个定时点后自动结束");
    } else {
        let auto_target = if s["auto_on"].as_bool().unwrap_or(true) { "点亮" } else { "熄灭" };
        println!("模式    自动模式（当前自动目标：{auto_target}）");
    }
    if let Some(cur) = s.get("current_event").filter(|v| !v.is_null()) {
        println!(
            "最近    {} {} · {} → {}",
            cur["date"].as_str().unwrap_or(""),
            cur["time"].as_str().unwrap_or(""),
            cur["name"].as_str().unwrap_or(""),
            cur["action_label"].as_str().unwrap_or("")
        );
    }
    if let Some(next) = s.get("next_event").filter(|v| !v.is_null()) {
        println!(
            "下次    {} {} · {} → {}（还有 {}）",
            next["date"].as_str().unwrap_or(""),
            next["time"].as_str().unwrap_or(""),
            next["name"].as_str().unwrap_or(""),
            next["action_label"].as_str().unwrap_or(""),
            next["in_human"].as_str().unwrap_or("")
        );
    } else {
        println!("下次    没有启用的定时规则（按自动模式默认点亮）");
    }
    println!(
        "自启    {} · {}",
        auto.mechanism,
        if auto.installed { auto.detail.as_str() } else { "未安装（运行 lumen install 安装）" }
    );
    let config_path = s["paths"]["config"].as_str().unwrap_or("");
    println!("界面    原生桌面窗口与系统托盘（`lumen open` 或托盘图标显示窗口）");
    println!("配置    {config_path}");
    if let Some(log) = s["paths"]["log"].as_str() {
        println!("日志    {log}");
    }
    if let Some(logs) = s["logs"].as_array() {
        if !logs.is_empty() {
            println!("最近日志：");
            for entry in logs.iter().take(4) {
                println!("  [{}] {}", entry["time"].as_str().unwrap_or(""), entry["message"].as_str().unwrap_or(""));
            }
        }
    }
}

fn ensure_backend_ok_for_action(status: &Value, action_label: &str) -> bool {
    let actual_on = status["on"].as_bool().unwrap_or(false);
    let ok = status["backend"]["ok"].as_bool().unwrap_or(false);
    let in_sync = status["in_sync"].as_bool().unwrap_or(false);
    if ok && in_sync {
        return true;
    }
    let err = status["backend"]["error"].as_str().unwrap_or("未知错误");
    eprintln!("指令已被守护进程接受，但{action_label}尚未作用到硬件：{err}");
    eprintln!("后台会每 2 秒自动重试；后端恢复后会自动同步。当前实际状态：{}。", if actual_on { "点亮" } else { "熄灭" });
    false
}

fn cmd_power(paths: &Paths, on: bool) -> Result<()> {
    let client = running_client(paths)?;
    let status = client.post("/api/power", json!({"on": on})).map_err(|e| anyhow!(e.to_string()))?;
    if !ensure_backend_ok_for_action(&status, if on { "点亮" } else { "熄灭" }) {
        std::process::exit(1);
    }
    let color = status["color"].as_str().unwrap_or("");
    let brightness = status["brightness"].as_u64().unwrap_or(0);
    let mode = if status["mode"].as_str() == Some("manual") {
        "手动接管，到下一个定时点后自动结束"
    } else {
        "与自动目标一致，保持自动模式"
    };
    if on {
        println!("已点亮 · 亮度 {brightness}% · {color}（{mode}）");
    } else {
        println!("已熄灭（{mode}）");
    }
    Ok(())
}

fn cmd_toggle(paths: &Paths) -> Result<()> {
    let client = running_client(paths)?;
    let status = client.post("/api/toggle", json!({})).map_err(|e| anyhow!(e.to_string()))?;
    let now_on = status["on"].as_bool().unwrap_or(false);
    if !ensure_backend_ok_for_action(&status, if now_on { "点亮" } else { "熄灭" }) {
        std::process::exit(1);
    }
    println!("已{}（{}）", if now_on { "点亮" } else { "熄灭" }, if status["mode"].as_str() == Some("manual") { "手动接管" } else { "自动模式" });
    Ok(())
}

fn cmd_auto(paths: &Paths) -> Result<()> {
    let client = running_client(paths)?;
    let status = client.post("/api/auto", json!({})).map_err(|e| anyhow!(e.to_string()))?;
    if !ensure_backend_ok_for_action(&status, "自动模式") {
        std::process::exit(1);
    }
    let target = if status["on"].as_bool().unwrap_or(false) { "点亮" } else { "熄灭" };
    println!("已恢复自动模式，当前自动目标：{target}。");
    Ok(())
}

fn cmd_brightness(paths: &Paths, value: u8) -> Result<()> {
    if !(1..=100).contains(&value) {
        bail!("亮度必须在 1 到 100 之间。");
    }
    let client = running_client(paths)?;
    let status = client.post("/api/brightness", json!({"value": value})).map_err(|e| anyhow!(e.to_string()))?;
    let on = status["on"].as_bool().unwrap_or(false);
    if on {
        if !ensure_backend_ok_for_action(&status, "亮度调整") {
            std::process::exit(1);
        }
        println!("亮度已设为 {value}%，已应用到灯光（{}）。", status["color"].as_str().unwrap_or(""));
    } else {
        println!("亮度已设为 {value}%（灯光当前熄灭，下次点亮时生效）。");
    }
    Ok(())
}

fn cmd_color(paths: &Paths, value: &str) -> Result<()> {
    let hex = Rgb::parse(value).map_err(|e| anyhow!(e))?.hex();
    let client = running_client(paths)?;
    let status = client.post("/api/color", json!({"value": hex})).map_err(|e| anyhow!(e.to_string()))?;
    let on = status["on"].as_bool().unwrap_or(false);
    if on {
        if !ensure_backend_ok_for_action(&status, "颜色调整") {
            std::process::exit(1);
        }
        println!("颜色已设为 {hex}，已应用到灯光。");
    } else {
        println!("颜色已设为 {hex}（灯光当前熄灭，下次点亮时生效）。");
    }
    Ok(())
}

fn cmd_devices(paths: &Paths) -> Result<()> {
    let cfg = require_config(paths)?;
    let backend = create_backend(&cfg.backend);
    let devices = backend.discover().map_err(|e| anyhow!(e.to_string()))?;
    println!("后端：{} · {}", cfg.backend.kind.label(), backend.endpoint());
    if cfg.backend.kind == BackendKind::Mock {
        println!("提示：当前是 Mock 演示设备，不会控制真实硬件。");
    }
    if devices.is_empty() {
        println!("后端没有报告任何 RGB 设备。");
        return Ok(());
    }
    println!("{:<8} {:<6} {:<22} {:<14} {:<12} {}", "状态", "LED", "方案", "类别", "厂商", "设备名称");
    for d in &devices {
        let scheme = if !d.selected {
            "-".to_string()
        } else {
            match d.scheme.as_str() {
                "custom" => format!(
                    "自定义 {} {}%",
                    d.scheme_color.as_deref().unwrap_or("#4FC3F7"),
                    d.scheme_brightness.unwrap_or(80)
                ),
                "off" => "保持熄灭".to_string(),
                _ => "跟随全局".to_string(),
            }
        };
        println!(
            "{:<8} {:<6} {:<22} {:<14} {:<12} {}",
            if d.selected { "已接管" } else { "未选中" },
            d.leds,
            scheme,
            d.kind,
            d.vendor,
            d.name
        );
    }
    let selected: Vec<_> = devices.iter().filter(|d| d.selected).collect();
    let leds: usize = selected.iter().map(|d| d.leds).sum();
    println!();
    println!("共 {} 台设备，Lumen 接管 {} 台 / {} 颗 LED。", devices.len(), selected.len(), leds);
    if selected.is_empty() {
        println!("当前没有设备被接管，请检查配置 backend.include_kinds / include / exclude / device_settings。");
    } else {
        println!("提示：可在桌面界面「设备」页逐台打开/关闭接管，并为每台设备设置独立颜色、亮度或保持熄灭；其他设备默认不接管。");
    }
    Ok(())
}

// ---------- 定时规则 CLI ----------

fn cmd_start_menu(paths: &Paths, action: &str) -> Result<()> {
    if action == "status" {
        let installed = lumen::service::start_menu_shortcut_installed();
        let enabled = Config::load(&paths.config).map(|c| c.ui.start_menu_shortcut).unwrap_or(false);
        println!(
            "开始菜单快捷方式：{}；配置开关：{}",
            if installed { "已创建" } else { "未创建" },
            if enabled { "开启" } else { "关闭" }
        );
        return Ok(());
    }
    let enabled = action == "on";
    let exe = std::env::current_exe().context("无法获取当前可执行文件路径")?;
    let msg = service::set_start_menu_shortcut(enabled, &exe, &paths.config).map_err(|e| anyhow!(e))?;
    println!("{msg}");
    if paths.config.is_file() {
        let mut cfg = Config::load(&paths.config).map_err(|e| anyhow!(e.to_string()))?;
        if cfg.ui.start_menu_shortcut != enabled {
            cfg.ui.start_menu_shortcut = enabled;
            cfg.save(&paths.config).map_err(|e| anyhow!(e.to_string()))?;
        }
    }
    Ok(())
}

fn cmd_schedule(paths: &Paths, action: ScheduleActions) -> Result<()> {
    // 配置可能暂时被改坏，或 server.port 热改后尚未重启；只要旧守护进程还活着就用它的实际端口，
    // 离线编辑分支才要求配置可解析。
    let cfg_result: std::result::Result<Config, String> = Config::load(&paths.config).map_err(|e| e.to_string());
    let online_port = resolve_running_port(paths);
    let online = online_port.is_some();
    let port = online_port.unwrap_or(lumen::config::DEFAULT_HTTP_PORT);
    match action {
        ScheduleActions::List => {
            if online {
                let status = ApiClient::new(port).get("/api/status").map_err(|e| anyhow!(e.to_string()))?;
                print_schedules_online(&status);
            } else {
                let cfg = cfg_result.as_ref().map_err(|e| anyhow!(e.clone()))?;
                print_schedules_offline(cfg);
            }
            Ok(())
        }
        ScheduleActions::Add { name, action, at, days, targets } => {
            let action: Action = action.into();
            let parsed_days = schedule::parse_days(&days).map_err(|e| anyhow!(e))?;
            let normalized = build_schedule(&name, action, &at, &parsed_days, true, &targets).map_err(|e| anyhow!(e))?;
            if online {
                let client = ApiClient::new(port);
                let body = json!({"name": normalized.name, "action": normalized.action.as_str(), "at": normalized.at, "days": normalized.days, "enabled": true, "targets": normalized.targets});
                let status = client.post("/api/schedules", body).map_err(|e| anyhow!(e.to_string()))?;
                println!(
                    "已添加定时「{}」：{} {} → {}",
                    normalized.name,
                    days_label(&normalized.days),
                    normalized.at,
                    normalized.action.label_cn()
                );
                if let Some(next) = status.get("next_event").filter(|v| !v.is_null()) {
                    println!(
                        "下次定时：{} {} · {} → {}（还有 {}）",
                        next["date"].as_str().unwrap_or(""),
                        next["time"].as_str().unwrap_or(""),
                        next["name"].as_str().unwrap_or(""),
                        next["action_label"].as_str().unwrap_or(""),
                        next["in_human"].as_str().unwrap_or("")
                    );
                }
            } else {
                let cfg = cfg_result.as_ref().map_err(|e| anyhow!(e.clone()))?;
                let mut updated = cfg.clone();
                if updated.schedules.iter().any(|s| s.name.eq_ignore_ascii_case(&normalized.name)) {
                    bail!("已存在同名定时规则「{}」，请换一个名称。", normalized.name);
                }
                updated.schedules.push(normalized.clone());
                updated.save(&paths.config).map_err(|e| anyhow!(e.to_string()))?;
                println!("守护进程未运行；已直接写入配置。下次启动后生效。");
                println!(
                    "已添加定时「{}」：{} {} → {}",
                    normalized.name,
                    days_label(&normalized.days),
                    normalized.at,
                    normalized.action.label_cn()
                );
            }
            Ok(())
        }
        ScheduleActions::Remove { name } => modify_schedule(paths, &cfg_result, online, port, &name, ModifyOp::Remove),
        ScheduleActions::Enable { name } => modify_schedule(paths, &cfg_result, online, port, &name, ModifyOp::Enable),
        ScheduleActions::Disable { name } => modify_schedule(paths, &cfg_result, online, port, &name, ModifyOp::Disable),
    }
}

#[derive(Clone, Copy)]
enum ModifyOp {
    Remove,
    Enable,
    Disable,
}

fn modify_schedule(
    paths: &Paths,
    cfg_result: &std::result::Result<Config, String>,
    online: bool,
    port: u16,
    name: &str,
    op: ModifyOp,
) -> Result<()> {
    let remove = matches!(op, ModifyOp::Remove);
    let enable = matches!(op, ModifyOp::Enable);
    if online {
        let client = ApiClient::new(port);
        let status = client.get("/api/status").map_err(|e| anyhow!(e.to_string()))?;
        let index = find_schedule_index(&status, name)?;
        if remove {
            client.delete(&format!("/api/schedules/{index}")).map_err(|e| anyhow!(e.to_string()))?;
            println!("已删除定时「{name}」。");
        } else {
            client
                .patch(&format!("/api/schedules/{index}"), json!({"enabled": enable}))
                .map_err(|e| anyhow!(e.to_string()))?;
            println!("已{}定时「{name}」。", if enable { "启用" } else { "停用" });
        }
    } else {
        let cfg = cfg_result.as_ref().map_err(|e| anyhow!(e.clone()))?;
        let mut updated = cfg.clone();
        let Some(pos) = updated.schedules.iter().position(|s| s.name.eq_ignore_ascii_case(name)) else {
            bail!("找不到名为「{name}」的定时规则。可用 `lumen schedule list` 查看。");
        };
        if remove {
            updated.schedules.remove(pos);
        } else {
            updated.schedules[pos].enabled = enable;
        }
        updated.validate().map_err(|e| anyhow!(e))?;
        updated.save(&paths.config).map_err(|e| anyhow!(e.to_string()))?;
        println!("守护进程未运行；已直接修改配置。下次启动后生效。");
        if remove {
            println!("已删除定时「{name}」。");
        } else {
            println!("已{}定时「{name}」。", if enable { "启用" } else { "停用" });
        }
    }
    Ok(())
}

fn find_schedule_index(status: &Value, name: &str) -> Result<usize> {
    let schedules = status["schedules"].as_array().ok_or_else(|| anyhow!("状态中没有定时规则列表"))?;
    for s in schedules {
        if s["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            return s["index"].as_u64().map(|i| i as usize).ok_or_else(|| anyhow!("定时规则缺少下标"));
        }
    }
    bail!("找不到名为「{name}」的定时规则。可用 `lumen schedule list` 查看。");
}

fn print_schedules_online(status: &Value) {
    let Some(schedules) = status["schedules"].as_array() else {
        println!("没有定时规则。");
        return;
    };
    if schedules.is_empty() {
        println!("没有定时规则。自动模式默认点亮灯光。");
        return;
    }
    println!("{:<4} {:<6} {:<6} {:<18} {:<10} {:<6} {}", "序号", "时间", "动作", "名称", "重复", "状态", "备注");
    for s in schedules {
        let enabled = s["enabled"].as_bool().unwrap_or(false);
        let is_next = s["is_next"].as_bool().unwrap_or(false);
        let note = if is_next && enabled { "← 下一条" } else { "" };
        println!(
            "{:<4} {:<6} {:<6} {:<18} {:<10} {:<6} {}",
            s["index"].as_u64().unwrap_or(0) + 1,
            s["at"].as_str().unwrap_or(""),
            s["action_label"].as_str().unwrap_or(""),
            s["name"].as_str().unwrap_or(""),
            s["days_label"].as_str().unwrap_or(""),
            if enabled { "启用" } else { "停用" },
            note
        );
    }
    if let Some(next) = status.get("next_event").filter(|v| !v.is_null()) {
        println!(
            "\n下次定时：{} {} · {} → {}（还有 {}）",
            next["date"].as_str().unwrap_or(""),
            next["time"].as_str().unwrap_or(""),
            next["name"].as_str().unwrap_or(""),
            next["action_label"].as_str().unwrap_or(""),
            next["in_human"].as_str().unwrap_or("")
        );
    }
}

fn print_schedules_offline(cfg: &Config) {
    if cfg.schedules.is_empty() {
        println!("没有定时规则。自动模式默认点亮灯光。");
        return;
    }
    let now = chrono::Local::now();
    let outcome = schedule::evaluate_local(&cfg.schedules, now);
    let next_index = outcome.next.as_ref().map(|m| m.index);
    println!("（守护进程未运行，以下为配置文件内容；时间为本地时间）");
    println!("{:<4} {:<6} {:<6} {:<18} {:<10} {:<6} {}", "序号", "时间", "动作", "名称", "重复", "状态", "备注");
    for (i, s) in cfg.schedules.iter().enumerate() {
        let is_next = next_index == Some(i) && s.enabled;
        println!(
            "{:<4} {:<6} {:<6} {:<18} {:<10} {:<6} {}",
            i + 1,
            s.at,
            s.action.label_cn(),
            s.name,
            days_label(&s.days),
            if s.enabled { "启用" } else { "停用" },
            if is_next { "← 下一条" } else { "" }
        );
    }
    if let Some(next) = &outcome.next {
        let secs = (next.at - now.naive_local()).num_seconds();
        println!(
            "\n下次定时：{} · {} → {}（还有 {}）",
            next.at.format("%Y-%m-%d %H:%M"),
            next.name,
            next.action.label_cn(),
            format_duration_cn(secs)
        );
    }
}
