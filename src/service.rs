//! 开机自启 / 后台常驻的安装与卸载。全部通过系统原生机制完成，不生成需要用户逐个运行的脚本。
//! - Windows：优先注册登录计划任务（最高权限，便于托管需要管理员权限的 OpenRGB）；普通权限下自动回退到
//!   当前用户 `HKCU\...\Run` 启动项，登录后静默启动到系统托盘。
//! - Linux：systemd 用户服务（Restart=on-failure）。

use std::path::Path;

/// Windows 计划任务名称。
pub const TASK_NAME: &str = "Lumen Lighting Daemon";
/// Windows 当前用户启动项（注册表 Run）的值名。
pub const RUN_VALUE: &str = "Lumen";
/// 内置应用图标（开始菜单快捷方式使用）。
#[cfg(windows)]
const START_MENU_ICON: &[u8] = include_bytes!("../assets/lumen.ico");

/// 返回自启是否已安装及说明。
#[derive(Clone, Debug)]
pub struct AutostartStatus {
    pub installed: bool,
    pub mechanism: String,
    pub detail: String,
}

/// 生成计划任务 / 启动项 / systemd 使用的命令行（测试可见）。
/// 登录后启动的是原生桌面界面（默认隐藏到系统托盘），不是无界面 daemon。
pub fn autostart_command_line(exe: &Path, config: &Path) -> String {
    format!("\"{}\" --config \"{}\" gui --minimized", exe.display(), config.display())
}

/// 调整 Windows 计划任务 XML：取消默认 72 小时运行上限，失败时自动重启，并避免电池状态导致任务被停止。
/// 任务计划程序用 `schtasks /Create` 默认会写入 `<ExecutionTimeLimit>PT72H</ExecutionTimeLimit>`，
/// 连续运行三天后会把 Lumen 直接终止（且 OpenRGB 子进程可能残留），因此安装后必须改写任务 XML。
#[allow(dead_code)]
fn patch_task_xml(xml: &str) -> String {
    let mut out = xml.to_string();
    let limit_open = "<ExecutionTimeLimit>";
    let limit_close = "</ExecutionTimeLimit>";
    let limit_tag = "<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>";
    if let Some(start) = out.find(limit_open) {
        if let Some(rel_end) = out[start..].find(limit_close) {
            let end = start + rel_end + limit_close.len();
            out.replace_range(start..end, limit_tag);
        }
    } else if let Some(pos) = out.rfind("</Settings>") {
        out.insert_str(pos, limit_tag);
    }
    if !out.contains("<RestartOnFailure>") {
        if let Some(pos) = out.rfind("</Settings>") {
            out.insert_str(pos, "<RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure>");
        }
    }
    // 普通电池策略不应把常驻灯光守护停掉（台式机不受影响；笔记本/带 UPS 的设备也保持一致行为）。
    out = out.replace("<StopIfGoingOnBatteries>true</StopIfGoingOnBatteries>", "<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>");
    out = out.replace("<DisallowStartIfOnBatteries>true</DisallowStartIfOnBatteries>", "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>");
    out
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::c_void;
    use std::fs;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Output};
    use std::ptr::null_mut;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const HKEY_CURRENT_USER: usize = 0x8000_0001;
    const KEY_QUERY_VALUE: u32 = 0x0001;
    const KEY_SET_VALUE: u32 = 0x0002;
    const REG_SZ: u32 = 1;
    const ERROR_SUCCESS: i32 = 0;
    const ERROR_FILE_NOT_FOUND: i32 = 2;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(hkey: *mut c_void, subkey: *const u16, options: u32, desired: u32, result: *mut *mut c_void) -> i32;
        fn RegSetValueExW(hkey: *mut c_void, value_name: *const u16, reserved: u32, value_type: u32, data: *const u8, data_len: u32) -> i32;
        fn RegQueryValueExW(hkey: *mut c_void, value_name: *const u16, reserved: *mut u32, value_type: *mut u32, data: *mut u8, data_len: *mut u32) -> i32;
        fn RegDeleteValueW(hkey: *mut c_void, value_name: *const u16) -> i32;
        fn RegCloseKey(hkey: *mut c_void) -> i32;
    }

    fn schtasks(args: &[&str]) -> Result<Output, String> {
        let mut cmd = Command::new("schtasks.exe");
        cmd.args(args).creation_flags(CREATE_NO_WINDOW);
        cmd.output().map_err(|e| format!("无法调用 schtasks.exe：{e}"))
    }

    fn decode_output(bytes: &[u8]) -> String {
        // 中文 Windows 上 schtasks 的本地化输出通常是 OEM(GBK) 编码；只在输出为有效 UTF-8 时附带原文，
        // 否则宁可不显示乱码，由上层的退出码与提示说明问题。
        std::str::from_utf8(bytes).map(|s| s.trim().to_string()).unwrap_or_default()
    }

    fn task_query() -> Option<String> {
        let out = schtasks(&["/Query", "/TN", TASK_NAME, "/FO", "LIST", "/V"]).ok()?;
        if !out.status.success() {
            return None;
        }
        Some(decode_output(&out.stdout))
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 当前用户启动项是否存在（直接调用 Win32 注册表 API，不依赖 reg.exe / shell）。
    fn run_value_exists() -> bool {
        let subkey = wide(RUN_SUBKEY);
        let name = wide(RUN_VALUE);
        let mut key: *mut c_void = null_mut();
        // SAFETY: 字符串均为以 NUL 结尾的 UTF-16；key 成功打开后由 RegCloseKey 关闭。
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER as *mut c_void, subkey.as_ptr(), 0, KEY_QUERY_VALUE, &mut key) != ERROR_SUCCESS {
                return false;
            }
            let mut size: u32 = 0;
            let rc = RegQueryValueExW(key, name.as_ptr(), null_mut(), null_mut(), null_mut(), &mut size);
            let _ = RegCloseKey(key);
            rc == ERROR_SUCCESS
        }
    }

    fn run_add(command: &str) -> Result<(), String> {
        let subkey = wide(RUN_SUBKEY);
        let name = wide(RUN_VALUE);
        let data = wide(command);
        let mut key: *mut c_void = null_mut();
        // SAFETY: 字符串均以 NUL 结尾；data 长度按字节传入 REG_SZ 所需的 UTF-16LE 字节数。
        unsafe {
            let rc = RegOpenKeyExW(HKEY_CURRENT_USER as *mut c_void, subkey.as_ptr(), 0, KEY_SET_VALUE, &mut key);
            if rc != ERROR_SUCCESS {
                return Err(format!("无法打开当前用户 Run 注册表项（错误码 {rc}）"));
            }
            let rc = RegSetValueExW(key, name.as_ptr(), 0, REG_SZ, data.as_ptr() as *const u8, (data.len() * 2) as u32);
            let _ = RegCloseKey(key);
            if rc == ERROR_SUCCESS {
                Ok(())
            } else {
                Err(format!("无法写入当前用户启动项（错误码 {rc}）"))
            }
        }
    }

    fn run_remove() -> Result<bool, String> {
        let subkey = wide(RUN_SUBKEY);
        let name = wide(RUN_VALUE);
        let mut key: *mut c_void = null_mut();
        // SAFETY: 字符串以 NUL 结尾；key 成功打开后关闭。
        unsafe {
            let rc = RegOpenKeyExW(HKEY_CURRENT_USER as *mut c_void, subkey.as_ptr(), 0, KEY_SET_VALUE, &mut key);
            if rc != ERROR_SUCCESS {
                return Ok(false);
            }
            let rc = RegDeleteValueW(key, name.as_ptr());
            let _ = RegCloseKey(key);
            if rc == ERROR_SUCCESS {
                Ok(true)
            } else if rc == ERROR_FILE_NOT_FOUND {
                Ok(false)
            } else {
                Err(format!("无法删除当前用户启动项（错误码 {rc}）"))
            }
        }
    }

    /// 以任务 XML 判断是否最高权限运行（schtasks /Query 的本地化文本在中文系统上不可靠）。
    fn task_runs_highest() -> Option<bool> {
        let out = schtasks(&["/Query", "/TN", TASK_NAME, "/XML"]).ok()?;
        if !out.status.success() {
            return None;
        }
        let xml = decode_output(&out.stdout);
        if xml.trim().is_empty() {
            return None;
        }
        Some(xml.contains("<RunLevel>HighestAvailable</RunLevel>") || xml.contains("<RunLevel>Highest</RunLevel>"))
    }

    pub fn status() -> AutostartStatus {
        if let Some(text) = task_query() {
            let lower = text.to_lowercase();
            let elevated = task_runs_highest().unwrap_or_else(|| lower.contains("highest") || lower.contains("最高"));
            return AutostartStatus {
                installed: true,
                mechanism: "Windows 计划任务（登录时触发）".to_string(),
                detail: if elevated {
                    "已安装，使用最高权限运行".to_string()
                } else {
                    "已安装，使用普通权限运行".to_string()
                },
            };
        }
        if run_value_exists() {
            return AutostartStatus {
                installed: true,
                mechanism: "Windows 当前用户启动项（HKCU Run）".to_string(),
                detail: "已安装，普通权限（登录时启动到系统托盘）".to_string(),
            };
        }
        AutostartStatus {
            installed: false,
            mechanism: "Windows 登录自启（计划任务 / 当前用户启动项）".to_string(),
            detail: "未安装".to_string(),
        }
    }

    fn strip_verbatim(p: std::path::PathBuf) -> std::path::PathBuf {
        let s = p.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            let rest = rest
                .strip_prefix(r"UNC\")
                .map(|u| format!(r"\\{u}"))
                .unwrap_or_else(|| rest.to_string());
            return std::path::PathBuf::from(rest);
        }
        p
    }

    pub fn install(exe: &Path, config: &Path) -> Result<String, String> {
        let exe_abs = strip_verbatim(fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf()));
        let config_abs = strip_verbatim(fs::canonicalize(config).unwrap_or_else(|_| config.to_path_buf()));
        let tr = autostart_command_line(&exe_abs, &config_abs);

        let mut failures: Vec<String> = Vec::new();
        // 优先：最高权限登录计划任务（OpenRGB 访问 USB RGB 设备通常需要管理员权限）。
        let out = schtasks(&[
            "/Create", "/TN", TASK_NAME, "/TR", &tr, "/SC", "ONLOGON", "/RL", "HIGHEST", "/F",
        ])?;
        if out.status.success() {
            // 刚创建的 ONLOGON 任务默认带 72 小时 ExecutionTimeLimit；导出 XML 改写后重新注册，避免三天后被杀。
            if let Err(err) = apply_task_limits() {
                return Err(format!("已创建登录计划任务，但设置“无运行时长限制/失败自动重启”失败：{err}。请在管理员终端重新运行 lumen install。"));
            }
            // 升级为计划任务时移除旧的当前用户 Run 启动项，避免登录时任务与启动项各启动一次。
            let cleaned = if run_value_exists() { matches!(run_remove(), Ok(true)) } else { false };
            return Ok(format!(
                "已安装开机自启：Windows 计划任务（登录时自动启动到系统托盘，最高权限，可正常访问 USB 灯光设备；无运行时长限制，失败自动重启）。{}",
                if cleaned { "已移除旧的当前用户启动项，避免重复启动。" } else { "" }
            ));
        }
        let detail = format!("{}{}", decode_output(&out.stdout), decode_output(&out.stderr));
        failures.push(format!(
            "最高权限计划任务创建失败（退出码 {}）{}",
            out.status.code().unwrap_or(-1),
            if detail.is_empty() { String::new() } else { format!("：{detail}") }
        ));

        // 已经存在登录计划任务（例如旧版本安装的 LIMITED 任务）：不要再用 Run 启动项造成重复启动。
        if task_query().is_some() {
            let cleaned = if run_value_exists() { matches!(run_remove(), Ok(true)) } else { false };
            return Ok(format!(
                "已存在 Lumen 登录计划任务；保留现有任务，不再添加当前用户启动项。{}若需最高权限，请在管理员终端重新运行 lumen install。",
                if cleaned { "已移除重复的当前用户启动项。" } else { "" }
            ));
        }

        // 普通权限回退：当前用户 Run 启动项，无需管理员权限，登录后静默启动到托盘。
        match run_add(&tr) {
            Ok(()) => {
                return Ok("已安装开机自启：当前用户登录启动项（HKCU Run，普通权限）。登录后 Lumen 会自动驻留系统托盘。\n提示：若 OpenRGB 无法识别 USB 灯光设备，请以管理员身份打开终端重新运行 `lumen install` 升级为最高权限计划任务。".to_string());
            }
            Err(e) => failures.push(format!("当前用户启动项写入失败：{e}")),
        }
        Err(format!(
            "创建开机自启失败（{}）。尝试登记的命令：{}。请尝试以管理员身份打开终端后重新执行 lumen install。",
            failures.join("；"),
            tr
        ))
    }

    /// 导出当前 Lumen 计划任务 XML，取消 72 小时运行上限并加入失败重启后重新注册。
    fn apply_task_limits() -> Result<(), String> {
        let out = schtasks(&["/Query", "/TN", TASK_NAME, "/XML"])?;
        if !out.status.success() {
            return Err(format!("读取计划任务 XML 失败（退出码 {}）", out.status.code().unwrap_or(-1)));
        }
        let xml = decode_output(&out.stdout);
        if xml.trim().is_empty() {
            return Err("计划任务 XML 为空".to_string());
        }
        let patched = patch_task_xml(&xml)
            .replace("encoding=\"UTF-8\"", "encoding=\"UTF-16\"")
            .replace("encoding='UTF-8'", "encoding='UTF-16'");
        if !patched.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>") || !patched.contains("<RestartOnFailure>") {
            return Err("任务 XML 中未找到可修改的 Settings 节点".to_string());
        }
        // schtasks /Create /XML 需要 UTF-16LE（带 BOM）的任务定义。
        let path = std::env::temp_dir().join(format!("lumen-task-{}.xml", std::process::id()));
        let mut bytes = vec![0xFFu8, 0xFEu8];
        for unit in patched.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        fs::write(&path, &bytes).map_err(|e| format!("写入临时任务 XML 失败：{e}"))?;
        let path_text = path.to_string_lossy().to_string();
        let result = schtasks(&["/Create", "/TN", TASK_NAME, "/XML", &path_text, "/F"]);
        let _ = fs::remove_file(&path);
        let out = result?;
        if out.status.success() {
            Ok(())
        } else {
            let detail = format!("{}{}", decode_output(&out.stdout), decode_output(&out.stderr));
            Err(format!("重新注册计划任务失败（退出码 {}）{}", out.status.code().unwrap_or(-1), if detail.is_empty() { String::new() } else { format!("：{detail}") }))
        }
    }

    pub fn uninstall() -> Result<String, String> {
        let mut done: Vec<&str> = Vec::new();
        let mut errors: Vec<String> = Vec::new();

        if run_value_exists() {
            match run_remove() {
                Ok(true) => done.push("已移除当前用户启动项"),
                Ok(false) => {}
                Err(e) => errors.push(e),
            }
        }
        if task_query().is_some() {
            match schtasks(&["/Delete", "/TN", TASK_NAME, "/F"]) {
                Ok(out) if out.status.success() => done.push("已移除登录计划任务"),
                Ok(out) => errors.push(format!("移除登录计划任务失败（退出码 {}）", out.status.code().unwrap_or(-1))),
                Err(e) => errors.push(e),
            }
        }
        if !errors.is_empty() {
            return Err(format!("{}。请尝试以管理员身份运行 lumen uninstall。", errors.join("；")));
        }
        if done.is_empty() {
            Ok("开机自启本来就不存在，无需移除。".to_string())
        } else {
            Ok(format!("{}。", done.join("，")))
        }
    }

    /// 当前用户开始菜单程序目录中的 Lumen 快捷方式路径。
    fn start_menu_shortcut_path() -> Result<std::path::PathBuf, String> {
        let appdata = std::env::var_os("APPDATA").ok_or_else(|| "无法获取 APPDATA，不能定位开始菜单目录".to_string())?;
        Ok(std::path::PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Lumen.lnk"))
    }

    fn ps_quote(text: &str) -> String {
        text.replace('\'', "''")
    }

    /// 在内置的 Lumen 应用图标写到配置目录，供开始菜单快捷方式引用。
    fn write_shortcut_icon(config: &Path) -> Result<std::path::PathBuf, String> {
        let dir = config.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        let icon = dir.join("lumen.ico");
        if fs::read(&icon).ok().as_deref() != Some(START_MENU_ICON) {
            fs::write(&icon, START_MENU_ICON).map_err(|e| format!("写入开始菜单图标失败（{}）：{e}", icon.display()))?;
        }
        Ok(icon)
    }

    /// 在 `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Lumen.lnk` 创建快捷方式（可在开始菜单搜索到）。
    pub fn install_start_menu_shortcut(exe: &Path, config: &Path) -> Result<String, String> {
        let exe_abs = strip_verbatim(fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf()));
        let config_abs = strip_verbatim(fs::canonicalize(config).unwrap_or_else(|_| config.to_path_buf()));
        let work = exe_abs.parent().map(Path::to_path_buf).unwrap_or_default();
        let lnk = start_menu_shortcut_path()?;
        if let Some(parent) = lnk.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建开始菜单目录失败：{e}"))?;
        }
        let icon = write_shortcut_icon(&config_abs)?;
        let args = format!("--config \"{}\" gui", config_abs.display());
        let script = format!(
            "$ErrorActionPreference = 'Stop'\r\n$ws = New-Object -ComObject WScript.Shell\r\n$sc = $ws.CreateShortcut('{}')\r\n$sc.TargetPath = '{}'\r\n$sc.Arguments = '{}'\r\n$sc.WorkingDirectory = '{}'\r\n$sc.IconLocation = '{},0'\r\n$sc.Description = 'Lumen 机箱灯光管家'\r\n$sc.Save()\r\n",
            ps_quote(&lnk.to_string_lossy()),
            ps_quote(&exe_abs.to_string_lossy()),
            ps_quote(&args),
            ps_quote(&work.to_string_lossy()),
            ps_quote(&icon.to_string_lossy()),
        );
        let temp = std::env::temp_dir().join(format!("lumen-shortcut-{}.ps1", std::process::id()));
        let mut bytes = vec![0xEFu8, 0xBBu8, 0xBFu8];
        bytes.extend_from_slice(script.as_bytes());
        fs::write(&temp, &bytes).map_err(|e| format!("写入快捷方式创建脚本失败：{e}"))?;
        let out = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&temp)
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let _ = fs::remove_file(&temp);
        let out = out.map_err(|e| format!("无法调用 powershell.exe 创建开始菜单快捷方式：{e}"))?;
        if !out.status.success() || !lnk.is_file() {
            let detail = format!("{}{}", decode_output(&out.stdout), decode_output(&out.stderr));
            return Err(format!("创建开始菜单快捷方式失败（退出码 {}）{}", out.status.code().unwrap_or(-1), if detail.is_empty() { String::new() } else { format!("：{detail}") }));
        }
        Ok(format!("已创建开始菜单快捷方式：{}（可在开始菜单搜索 Lumen）。", lnk.display()))
    }

    /// 移除当前用户的 Lumen 开始菜单快捷方式。
    pub fn remove_start_menu_shortcut() -> Result<String, String> {
        let lnk = start_menu_shortcut_path()?;
        if lnk.is_file() {
            fs::remove_file(&lnk).map_err(|e| format!("删除开始菜单快捷方式失败（{}）：{e}", lnk.display()))?;
            Ok("已从开始菜单移除 Lumen 快捷方式。".to_string())
        } else {
            Ok("开始菜单中本来就没有 Lumen 快捷方式。".to_string())
        }
    }

    pub fn set_start_menu_shortcut(enabled: bool, exe: &Path, config: &Path) -> Result<String, String> {
        if enabled {
            install_start_menu_shortcut(exe, config)
        } else {
            remove_start_menu_shortcut()
        }
    }

    pub fn start_menu_shortcut_installed() -> bool {
        start_menu_shortcut_path().map(|p| p.is_file()).unwrap_or(false)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;

    fn unit_path() -> Result<PathBuf, String> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").filter(|v| !v.is_empty()).map(|h| PathBuf::from(h).join(".config")))
            .ok_or_else(|| "无法确定 systemd 用户目录（缺少 XDG_CONFIG_HOME 与 HOME）".to_string())?;
        Ok(base.join("systemd").join("user").join("lumen.service"))
    }

    fn unit_text(exe: &Path, config: &Path) -> String {
        format!(
            "[Unit]\nDescription=Lumen case lighting scheduler\nAfter=graphical-session.target\n\n[Service]\nType=simple\nExecStart={}\nRestart=on-failure\nRestartSec=3\n\n[Install]\nWantedBy=default.target\n",
            autostart_command_line(exe, config)
        )
    }

    fn systemctl(args: &[&str]) -> Result<std::process::Output, String> {
        Command::new("systemctl").args(args).output().map_err(|e| format!("无法调用 systemctl：{e}"))
    }

    pub fn status() -> AutostartStatus {
        let installed = unit_path().map(|p| p.is_file()).unwrap_or(false);
        AutostartStatus {
            installed,
            mechanism: "systemd 用户服务（lumen.service）".to_string(),
            detail: if installed { "unit 文件已存在".to_string() } else { "未安装".to_string() },
        }
    }

    pub fn install(exe: &Path, config: &Path) -> Result<String, String> {
        let unit = unit_path()?;
        if let Some(parent) = unit.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建 systemd 目录失败：{e}"))?;
        }
        fs::write(&unit, unit_text(exe, config)).map_err(|e| format!("写入 {} 失败：{e}", unit.display()))?;
        let _ = systemctl(&["--user", "daemon-reload"])?;
        let out = systemctl(&["--user", "enable", "--now", "lumen.service"])?;
        if !out.status.success() {
            return Err(format!(
                "已写入 {}，但 `systemctl --user enable --now lumen.service` 失败；请确认当前用户有 systemd 用户会话后手动执行该命令。",
                unit.display()
            ));
        }
        Ok(format!("已安装并启动 systemd 用户服务：{}", unit.display()))
    }

    pub fn uninstall() -> Result<String, String> {
        let unit = unit_path()?;
        let _ = Command::new("systemctl").args(["--user", "disable", "--now", "lumen.service"]).output();
        if unit.is_file() {
            fs::remove_file(&unit).map_err(|e| format!("删除 {} 失败：{e}", unit.display()))?;
        }
        let _ = systemctl(&["--user", "daemon-reload"]);
        Ok("已停止并移除 systemd 用户服务。".to_string())
    }

    pub fn install_start_menu_shortcut(_exe: &Path, _config: &Path) -> Result<String, String> {
        Err("当前系统不支持 Windows 开始菜单快捷方式".to_string())
    }

    pub fn remove_start_menu_shortcut() -> Result<String, String> {
        Err("当前系统不支持 Windows 开始菜单快捷方式".to_string())
    }

    pub fn set_start_menu_shortcut(_enabled: bool, _exe: &Path, _config: &Path) -> Result<String, String> {
        Err("当前系统不支持 Windows 开始菜单快捷方式".to_string())
    }

    pub fn start_menu_shortcut_installed() -> bool {
        false
    }
}

pub fn autostart_status() -> AutostartStatus {
    imp::status()
}

pub fn install_autostart(exe: &Path, config: &Path) -> Result<String, String> {
    imp::install(exe, config)
}

pub fn uninstall_autostart() -> Result<String, String> {
    imp::uninstall()
}

/// 在开始菜单创建 Lumen 快捷方式（使用内置图标，指向当前 exe 与配置文件）。
pub fn install_start_menu_shortcut(exe: &Path, config: &Path) -> Result<String, String> {
    imp::install_start_menu_shortcut(exe, config)
}

/// 移除 Lumen 的开始菜单快捷方式。
pub fn remove_start_menu_shortcut() -> Result<String, String> {
    imp::remove_start_menu_shortcut()
}

/// 按开关创建或移除开始菜单快捷方式。
pub fn set_start_menu_shortcut(enabled: bool, exe: &Path, config: &Path) -> Result<String, String> {
    imp::set_start_menu_shortcut(enabled, exe, config)
}

/// 开始菜单快捷方式当前是否存在。
pub fn start_menu_shortcut_installed() -> bool {
    imp::start_menu_shortcut_installed()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_command_quotes_paths_and_starts_gui_minimized() {
        let cmd = autostart_command_line(
            Path::new(r"C:\Program Files\Lumen\lumen.exe"),
            Path::new(r"C:\Users\Alice\App Data\config.toml"),
        );
        assert!(cmd.starts_with(r#""C:\Program Files\Lumen\lumen.exe" --config "#));
        assert!(cmd.ends_with(" gui --minimized"));
        assert!(cmd.contains(r#""C:\Users\Alice\App Data\config.toml""#));
    }

    #[test]
    fn autostart_status_returns_a_mechanism() {
        let s = autostart_status();
        assert!(!s.mechanism.is_empty());
        assert!(!s.detail.is_empty());
    }

    #[test]
    fn task_xml_removes_72h_limit_and_adds_restart_on_failure() {
        let xml = r#"<Task><Settings><ExecutionTimeLimit>PT72H</ExecutionTimeLimit><StopIfGoingOnBatteries>true</StopIfGoingOnBatteries><DisallowStartIfOnBatteries>true</DisallowStartIfOnBatteries></Settings></Task>"#;
        let patched = patch_task_xml(xml);
        assert!(patched.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"), "{patched}");
        assert!(!patched.contains("PT72H"));
        assert_eq!(patched.matches("<RestartOnFailure>").count(), 1, "{patched}");
        assert!(patched.contains("<RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure>"));
        assert!(patched.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"));
        assert!(patched.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        // 幂等：已改写过的 XML 再处理一次不会重复插入重启节点。
        assert_eq!(patch_task_xml(&patched), patched);
    }

    #[test]
    fn task_xml_inserts_settings_when_execution_limit_is_missing() {
        let xml = r#"<Task><Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy></Settings></Task>"#;
        let patched = patch_task_xml(xml);
        assert!(patched.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure></Settings>"));
    }
}
