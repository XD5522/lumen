//! 配置模型、默认路径和原子文件写入。

use crate::schedule::{Schedule, build_schedule, default_schedules};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const DEFAULT_HTTP_PORT: u16 = 47821;
pub const DEFAULT_OPENRGB_PORT: u16 = 6742;
pub const DEFAULT_COLOR: &str = "#4FC3F7";
pub const DEFAULT_BRIGHTNESS: u8 = 80;

/// 后端类型。
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum BackendKind {
    /// 真实硬件：通过 OpenRGB SDK TCP 协议控制设备。
    #[default]
    OpenRgb,
    /// 模拟设备：用于演示、测试和开发，不触碰真实硬件。
    Mock,
}

impl BackendKind {
    pub fn label(self) -> &'static str {
        match self {
            BackendKind::OpenRgb => "OpenRGB SDK",
            BackendKind::Mock => "Mock 演示设备",
        }
    }
}

/// 单台设备的灯光方案。
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum DeviceSchemeMode {
    /// 使用全局颜色/亮度。
    #[default]
    Inherit,
    /// 使用该设备自己的颜色/亮度。
    Custom,
    /// 全局开灯时也让这台设备保持熄灭（定时熄灯仍会全部熄灭）。
    Off,
}

impl DeviceSchemeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            DeviceSchemeMode::Inherit => "inherit",
            DeviceSchemeMode::Custom => "custom",
            DeviceSchemeMode::Off => "off",
        }
    }

    pub fn label_cn(self) -> &'static str {
        match self {
            DeviceSchemeMode::Inherit => "跟随全局",
            DeviceSchemeMode::Custom => "自定义",
            DeviceSchemeMode::Off => "保持熄灭",
        }
    }
}

pub fn default_device_color() -> String {
    DEFAULT_COLOR.to_string()
}

pub fn default_device_brightness() -> u8 {
    DEFAULT_BRIGHTNESS
}

/// 默认只接管“机箱/主板”类设备；显卡、内存、键盘、鼠标、手柄等需在软件里显式开启或加入 include。
pub fn default_chassis_kinds() -> Vec<String> {
    ["主板", "机箱", "机箱风扇", "灯带", "电源", "散热器"]
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

/// 单台设备的接管与独立灯光方案配置。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceSetting {
    /// 设备名（大小写不敏感，支持 * / ? 通配符；也可写「厂商 名称」）。界面按设备名精确写入。
    pub key: String,
    /// None=沿用全局筛选；Some(true)=强制接管；Some(false)=强制不接管。
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub mode: DeviceSchemeMode,
    #[serde(default = "default_device_color")]
    pub color: String,
    #[serde(default = "default_device_brightness")]
    pub brightness: u8,
}

impl DeviceSetting {
    pub fn new(key: &str, color: &str, brightness: u8) -> Self {
        Self { key: key.trim().to_string(), enabled: None, mode: DeviceSchemeMode::Inherit, color: color.to_string(), brightness }
    }
}

/// 一台设备解析后的接管与方案结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectiveDevice {
    pub selected: bool,
    pub scheme: DeviceSchemeMode,
    pub custom_color: Option<Rgb>,
    pub custom_brightness: Option<u8>,
}

/// RGB 颜色（0-255）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    /// 解析 `#RRGGBB` 或 `RRGGBB`（大小写均可）。
    pub fn parse(value: &str) -> Result<Rgb, String> {
        let s = value.trim();
        let hex = s.strip_prefix('#').unwrap_or(s);
        if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("颜色「{value}」无效，请使用 #RRGGBB，例如 #4FC3F7"));
        }
        let r = u8::from_str_radix(&hex[0..2], 16).map_err(|_| "无效颜色".to_string())?;
        let g = u8::from_str_radix(&hex[2..4], 16).map_err(|_| "无效颜色".to_string())?;
        let b = u8::from_str_radix(&hex[4..6], 16).map_err(|_| "无效颜色".to_string())?;
        Ok(Rgb { r, g, b })
    }

    /// 规范化为大写 `#RRGGBB`。
    pub fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// 按亮度百分比缩放颜色分量（软件调光）。
    pub fn scale(self, brightness: u8) -> [u8; 3] {
        let scale = |c: u8| -> u8 {
            ((c as u16 * brightness as u16 + 50) / 100).min(255) as u8
        };
        [scale(self.r), scale(self.g), scale(self.b)]
    }
}

impl Default for Rgb {
    fn default() -> Self {
        Self::parse(DEFAULT_COLOR).expect("默认颜色必须有效")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ServerConfig {
    /// 本地 API 端口（仅 127.0.0.1，供 CLI 与桌面界面后台线程通信；不提供网页控制台）。
    pub port: u16,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self { port: DEFAULT_HTTP_PORT }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct BackendConfig {
    pub kind: BackendKind,
    /// OpenRGB SDK Server 地址（仅 openrgb 后端使用）。
    pub host: String,
    pub port: u16,
    /// 设备白名单通配符。为空表示接管所有设备。匹配「厂商 名称」，大小写不敏感。
    pub include: Vec<String>,
    /// 默认接管的设备类别（中文类别名，例如「主板」「机箱风扇」）。与 include 为“或”关系；include 与 include_kinds 都为空才表示全部。
    pub include_kinds: Vec<String>,
    /// 设备黑名单通配符，优先级高于 include。
    pub exclude: Vec<String>,
    /// 是否由 Lumen 守护 OpenRGB 服务进程：连接失败或进程退出时自动拉起，无需手动启动 OpenRGB。
    pub manage_server: bool,
    /// OpenRGB 可执行文件路径。留空时在 PATH 和常见安装位置查找。
    pub executable: String,
    /// 由 Lumen 拉起 OpenRGB 时使用的参数（默认以无界面 Server 模式启动）。
    pub server_args: Vec<String>,
    /// 单台设备的接管覆盖与独立灯光方案（按设备名精确匹配或通配符匹配）。
    pub device_settings: Vec<DeviceSetting>,
}

impl Default for BackendConfig {
    fn default() -> Self {
        Self {
            kind: BackendKind::OpenRgb,
            host: "127.0.0.1".to_string(),
            port: DEFAULT_OPENRGB_PORT,
            include: Vec::new(),
            include_kinds: default_chassis_kinds(),
            exclude: Vec::new(),
            manage_server: false,
            executable: String::new(),
            server_args: default_server_args(),
            device_settings: Vec::new(),
        }
    }
}

pub fn default_server_args() -> Vec<String> {
    // 注意：OpenRGB 1.1 在 Windows 上额外传 `--no-gui` 会于数秒后异常退出（-1）；只传 `--server` 即可无界面稳定运行。
    vec!["--server".to_string()]
}

impl BackendConfig {
    pub fn endpoint(&self) -> String {
        match self.kind {
            BackendKind::OpenRgb => format!("{}:{}", self.host, self.port),
            BackendKind::Mock => "内置模拟设备".to_string(),
        }
    }

    /// 找到适用于该设备的独立配置：先精确匹配设备名/「厂商 名称」，再尝试通配符。
    pub fn device_setting_for(&self, vendor: &str, name: &str) -> Option<&DeviceSetting> {
        let full = format!("{vendor} {name}");
        if let Some(s) = self
            .device_settings
            .iter()
            .find(|s| s.key.eq_ignore_ascii_case(name) || s.key.eq_ignore_ascii_case(&full))
        {
            return Some(s);
        }
        self.device_settings
            .iter()
            .find(|s| wildcard_match(&s.key, name) || wildcard_match(&s.key, &full))
    }

    /// 结合全局 include/include_kinds/exclude 与单设备覆盖，算出设备是否被接管以及有效方案。
    pub fn effective_device(&self, vendor: &str, name: &str, kind: &str) -> EffectiveDevice {
        let full = format!("{vendor} {name}");
        let setting = self.device_setting_for(vendor, name);
        let any_filter = !self.include.is_empty() || !self.include_kinds.is_empty();
        let included = !any_filter
            || self.include.iter().any(|p| wildcard_match(p, name) || wildcard_match(p, &full))
            || self.include_kinds.iter().any(|k| k.eq_ignore_ascii_case(kind));
        let excluded = self.exclude.iter().any(|p| wildcard_match(p, name) || wildcard_match(p, &full));
        let base_selected = included && !excluded;
        let selected = setting.and_then(|s| s.enabled).unwrap_or(base_selected);
        if !selected {
            return EffectiveDevice { selected: false, scheme: DeviceSchemeMode::Inherit, custom_color: None, custom_brightness: None };
        }
        let mode = setting.map(|s| s.mode).unwrap_or(DeviceSchemeMode::Inherit);
        let (custom_color, custom_brightness) = match mode {
            DeviceSchemeMode::Custom => {
                let s = setting.expect("custom mode requires a device setting");
                (Some(Rgb::parse(&s.color).unwrap_or_default()), Some(s.brightness.clamp(1, 100)))
            }
            _ => (None, None),
        };
        EffectiveDevice { selected: true, scheme: mode, custom_color, custom_brightness }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct LightingConfig {
    pub color: String,
    /// 1-100 的软件亮度。
    pub brightness: u8,
}

impl Default for LightingConfig {
    fn default() -> Self {
        Self { color: DEFAULT_COLOR.to_string(), brightness: DEFAULT_BRIGHTNESS }
    }
}

impl LightingConfig {
    pub fn rgb(&self) -> Rgb {
        Rgb::parse(&self.color).unwrap_or_default()
    }
}

/// 界面/托盘偏好设置（不影响灯光调度）。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct UiConfig {
    /// 隐藏系统托盘图标（任务栏通知区/^ 隐藏图标面板）。隐藏后程序仍在后台运行，可通过 `lumen open` 或重新启动显示窗口。
    pub hide_tray_icon: bool,
    /// 是否在 Windows 开始菜单的程序目录中保留 Lumen 快捷方式（可被开始菜单搜索到）。
    pub start_menu_shortcut: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self { hide_tray_icon: false, start_menu_shortcut: false }
    }
}

/// 顶层配置。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Config {
    pub server: ServerConfig,
    pub backend: BackendConfig,
    pub lighting: LightingConfig,
    pub schedules: Vec<Schedule>,
    pub ui: UiConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            server: ServerConfig::default(),
            backend: BackendConfig::default(),
            lighting: LightingConfig::default(),
            schedules: default_schedules(),
            ui: UiConfig::default(),
        }
    }
}

impl Config {
    /// 首次初始化用的配置。`demo = true` 时使用模拟后端。
    pub fn initial(demo: bool) -> Self {
        let mut cfg = Config::default();
        if demo {
            cfg.backend.kind = BackendKind::Mock;
        }
        cfg
    }

    /// 校验配置。错误信息直接面向用户。
    pub fn validate(&self) -> Result<(), String> {
        if self.server.port == 0 {
            return Err("server.port 不能为 0".to_string());
        }
        if self.backend.host.trim().is_empty() {
            return Err("backend.host 不能为空".to_string());
        }
        if self.backend.port == 0 {
            return Err("backend.port 不能为 0".to_string());
        }
        Rgb::parse(&self.lighting.color)?;
        if !(1..=100).contains(&self.lighting.brightness) {
            return Err("亮度（lighting.brightness）必须在 1 到 100 之间".to_string());
        }
        for kind in &self.backend.include_kinds {
            if kind.trim().is_empty() {
                return Err("backend.include_kinds 中不能包含空类别名".to_string());
            }
        }
        let mut seen_keys: Vec<String> = Vec::new();
        for setting in &self.backend.device_settings {
            let key = setting.key.trim();
            if key.is_empty() {
                return Err("backend.device_settings 的设备 key 不能为空".to_string());
            }
            if key.chars().count() > 160 {
                return Err(format!("设备配置 key 过长：{key}"));
            }
            let folded = key.to_lowercase();
            if seen_keys.contains(&folded) {
                return Err(format!("设备配置 key 重复：「{key}」"));
            }
            seen_keys.push(folded);
            Rgb::parse(&setting.color).map_err(|e| format!("设备「{key}」的配色无效：{e}"))?;
            if !(1..=100).contains(&setting.brightness) {
                return Err(format!("设备「{key}」的亮度必须在 1 到 100 之间"));
            }
        }
        let mut seen: Vec<String> = Vec::new();
        for (i, s) in self.schedules.iter().enumerate() {
            let normalized = build_schedule(&s.name, s.action, &s.at, &s.days, s.enabled, &s.targets)
                .map_err(|e| format!("第 {} 条定时规则无效：{e}", i + 1))?;
            if normalized.name.chars().count() > 40 {
                return Err(format!("第 {} 条定时规则名称过长", i + 1));
            }
            let folded = normalized.name.to_lowercase();
            if seen.contains(&folded) {
                return Err(format!("定时规则名称重复：「{}」", normalized.name));
            }
            seen.push(folded);
        }
        Ok(())
    }

    pub fn from_toml_str(text: &str) -> Result<Self, ConfigError> {
        let cfg: Config = toml::from_str(text).map_err(|e| ConfigError::Parse(e.to_string()))?;
        cfg.validate().map_err(ConfigError::Validation)?;
        Ok(cfg)
    }

    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = fs::read_to_string(path).map_err(|source| ConfigError::Io { path: path.to_path_buf(), source })?;
        Self::from_toml_str(&text)
    }

    /// 渲染为带说明头的 TOML 文本。
    pub fn render(&self) -> Result<String, ConfigError> {
        let body = toml::to_string_pretty(self).map_err(|e| ConfigError::Parse(e.to_string()))?;
        let mut out = String::new();
        out.push_str("# Lumen 机箱灯光管家配置文件\n");
        out.push_str("# 可直接编辑；守护进程运行时会自动热重载（server.port 变更需重启）。\n");
        out.push_str("# 颜色使用 #RRGGBB；亮度 1-100；at 使用 24 小时制 HH:MM。\n");
        out.push_str("# 修改定时规则会写入本文件，手工添加的注释将被移除。\n\n");
        out.push_str(&body);
        Ok(out)
    }

    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        self.validate().map_err(ConfigError::Validation)?;
        let text = self.render()?;
        write_atomic(path, text.as_bytes()).map_err(|source| ConfigError::Io { path: path.to_path_buf(), source })
    }
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("配置文件操作失败（{path}）：{source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("配置文件格式错误：{0}")]
    Parse(String),
    #[error("配置无效：{0}")]
    Validation(String),
    #[error("找不到配置目录：{0}")]
    Home(String),
}

/// 运行所需的文件路径。状态文件和日志与配置文件放在同一目录，便于便携使用。
#[derive(Clone, Debug)]
pub struct Paths {
    pub config: PathBuf,
    pub state: PathBuf,
    pub log: PathBuf,
}

impl Paths {
    /// 解析路径：优先使用显式 --config，否则使用 LUMEN_HOME，再否则使用系统配置目录下的 Lumen。
    pub fn resolve(explicit: Option<&Path>) -> Result<Self, ConfigError> {
        let config = match explicit {
            Some(p) => absolutize(p),
            None => default_home()?.join("config.toml"),
        };
        let dir = config.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        Ok(Self {
            state: dir.join("state.json"),
            log: dir.join("daemon.log"),
            config,
        })
    }

    pub fn dir(&self) -> &Path {
        self.config.parent().unwrap_or_else(|| Path::new("."))
    }

    pub fn ensure_dir(&self) -> Result<(), ConfigError> {
        fs::create_dir_all(self.dir()).map_err(|source| ConfigError::Io { path: self.dir().to_path_buf(), source })
    }
}

fn absolutize(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map(|cwd| cwd.join(path)).unwrap_or_else(|_| path.to_path_buf())
    }
}

/// 默认配置目录。Windows 使用 %APPDATA%\Lumen，类 Unix 使用 $XDG_CONFIG_HOME/lumen 或 ~/.config/lumen。
pub fn default_home() -> Result<PathBuf, ConfigError> {
    if let Some(home) = std::env::var_os("LUMEN_HOME") {
        if !home.is_empty() {
            return Ok(PathBuf::from(home));
        }
    }
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            if !appdata.is_empty() {
                return Ok(PathBuf::from(appdata).join("Lumen"));
            }
        }
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            if !profile.is_empty() {
                return Ok(PathBuf::from(profile).join(".config").join("Lumen"));
            }
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return Ok(PathBuf::from(xdg).join("lumen"));
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            if !home.is_empty() {
                return Ok(PathBuf::from(home).join(".config").join("lumen"));
            }
        }
    }
    Err(ConfigError::Home("无法确定用户配置目录，请设置 LUMEN_HOME 或使用 --config".to_string()))
}

/// 稳定、快速的 64 位哈希（FNV-1a），用于判断配置文件是否发生变化。
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// 先写同目录临时文件再原子重命名，避免进程中断造成半个文件。
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut tmp = path.as_os_str().to_os_string();
    let _ = write!(tmp, ".tmp.{}", std::process::id());
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, bytes)?;
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(first_err) => {
            // Windows 上极少数情况下目标文件被短暂占用：再尝试一次，失败则清理临时文件。
            std::thread::sleep(std::time::Duration::from_millis(30));
            match fs::rename(&tmp, path) {
                Ok(()) => Ok(()),
                Err(_) => {
                    let _ = fs::remove_file(&tmp);
                    Err(first_err)
                }
            }
        }
    }
}

/// 简单通配符匹配：`*` 匹配任意多个字符，`?` 匹配单个字符；大小写不敏感。
/// 用于 include/exclude 设备过滤，不引入额外依赖。
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = ti;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// 判断设备（厂商 + 名称）是否被 include/exclude 规则选中。
pub fn device_selected(vendor: &str, name: &str, include: &[String], exclude: &[String]) -> bool {
    let full = format!("{vendor} {name}");
    let matched_include = include.is_empty() || include.iter().any(|p| wildcard_match(p, &full));
    let matched_exclude = exclude.iter().any(|p| wildcard_match(p, &full));
    matched_include && !matched_exclude
}

/// 内置的定时场景模板，供文档与测试引用。
pub const EXAMPLE_TOML: &str = r##"# 例：仅工作日 23:30 熄灯、次日 07:00 亮灯（周五熄灭后会保持到周一 07:00）
[server]
port = 47821

[backend]
kind = "openrgb"
host = "127.0.0.1"
port = 6742
include = []
include_kinds = ["主板", "机箱", "机箱风扇", "灯带", "电源", "散热器"]
exclude = []
# 让 Lumen 负责启动/守护 OpenRGB 服务（无需手动运行 OpenRGB）
manage_server = false
# OpenRGB.exe 路径；留空则在 PATH 与常见安装位置查找
executable = ""
server_args = ["--server"]

[lighting]
color = "#4FC3F7"
brightness = 80

[[schedules]]
name = "夜间熄灯"
action = "off"
at = "23:30"
days = ["mon", "tue", "wed", "thu", "fri"]
enabled = true

[[schedules]]
name = "清晨亮灯"
action = "on"
at = "07:00"
days = ["mon", "tue", "wed", "thu", "fri"]
enabled = true
"##;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::{Action, Day};

    #[test]
    fn default_config_roundtrips_through_toml() {
        let cfg = Config::default();
        cfg.validate().unwrap();
        let text = cfg.render().unwrap();
        let back = Config::from_toml_str(&text).unwrap();
        assert_eq!(cfg, back);
        assert_eq!(back.schedules.len(), 2);
        assert_eq!(back.backend.kind, BackendKind::OpenRgb);
    }

    #[test]
    fn example_toml_is_valid() {
        let cfg = Config::from_toml_str(EXAMPLE_TOML).unwrap();
        assert_eq!(cfg.schedules[0].days, Day::WEEKDAYS.to_vec());
    }

    #[test]
    fn rejects_bad_values_with_clear_errors() {
        let mut cfg = Config::default();
        cfg.lighting.color = "blue".into();
        assert!(cfg.validate().unwrap_err().contains("颜色"));
        let mut cfg = Config::default();
        cfg.lighting.brightness = 0;
        assert!(cfg.validate().unwrap_err().contains("亮度"));
        let mut cfg = Config::default();
        cfg.schedules[0].at = "25:00".into();
        assert!(cfg.validate().is_err());
        let mut cfg = Config::default();
        cfg.schedules[1].name = cfg.schedules[0].name.clone();
        assert!(cfg.validate().unwrap_err().contains("重复"));
        let mut cfg = Config::default();
        cfg.schedules[0].days.clear();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn rgb_parse_scale_and_hex() {
        let c = Rgb::parse("#4fc3f7").unwrap();
        assert_eq!(c, Rgb { r: 0x4f, g: 0xc3, b: 0xf7 });
        assert_eq!(c.hex(), "#4FC3F7");
        assert_eq!(c.scale(50), [40, 98, 124]);
        assert_eq!(c.scale(100), [0x4f, 0xc3, 0xf7]);
        assert!(Rgb::parse("#fff").is_err());
        assert!(Rgb::parse("zzzzzz").is_err());
    }

    #[test]
    fn wildcard_matching_is_case_insensitive() {
        assert!(wildcard_match("*aura*", "ASUS Aura Addressable"));
        assert!(wildcard_match("asus*", "ASUS ROG"));
        assert!(wildcard_match("????", "ASUS"));
        assert!(!wildcard_match("asus?", "ASUS"));
        assert!(wildcard_match("*", "anything"));
        assert!(device_selected("ASUS", "Aura", &["*aura*".into()], &[]));
        assert!(device_selected("AcmeRAM", "Demo RAM", &[], &[]));
        assert!(!device_selected("AcmeRAM", "Demo RAM", &[], &["*demo ram*".into()]));
        assert!(!device_selected("ASUS", "Aura", &["*corsair*".into()], &[]));
    }

    #[test]
    fn schedule_serialization_uses_short_day_names() {
        let s = build_schedule("晚安", Action::Off, "23:30", &[Day::Mon, Day::Sun], true, &[]).unwrap();
        let text = toml::to_string(&s).unwrap();
        assert!(text.contains("action = \"off\""));
        assert!(text.contains("days = [\"mon\", \"sun\"]"));
    }

    #[test]
    fn default_only_takes_chassis_and_motherboard_kinds() {
        let cfg = Config::default();
        assert!(cfg.backend.effective_device("Acme", "Demo Board X1", "主板").selected);
        assert!(cfg.backend.effective_device("Demo", "机箱风扇 ×3", "机箱风扇").selected);
        assert!(!cfg.backend.effective_device("DemoVendor", "Demo GPU 1", "显卡").selected);
        assert!(!cfg.backend.effective_device("DemoVendor", "Demo Keyboard", "键盘").selected);
        assert!(!cfg.backend.effective_device("Demo", "RGB 内存", "内存").selected);
        assert!(!cfg.backend.effective_device("DemoVendor", "Demo Gamepad", "其他 RGB 设备").selected);
    }

    #[test]
    fn explicit_device_setting_overrides_default_selection_and_scheme() {
        let mut cfg = Config::default();
        cfg.backend.device_settings.push(DeviceSetting {
            key: "Demo GPU 1".into(),
            enabled: Some(true),
            mode: DeviceSchemeMode::Custom,
            color: "#FF8800".into(),
            brightness: 55,
        });
        cfg.validate().unwrap();
        let gpu = cfg.backend.effective_device("DemoVendor", "Demo GPU 1", "显卡");
        assert!(gpu.selected);
        assert_eq!(gpu.scheme, DeviceSchemeMode::Custom);
        assert_eq!(gpu.custom_color.unwrap().hex(), "#FF8800");
        assert_eq!(gpu.custom_brightness, Some(55));
        // 其他显卡仍按默认规则不接管。
        assert!(!cfg.backend.effective_device("DemoVendor", "Other GPU", "显卡").selected);
        // 单独取消一台默认接管的机箱风扇。
        cfg.backend.device_settings.push(DeviceSetting {
            key: "DemoCase*".into(),
            enabled: Some(false),
            mode: DeviceSchemeMode::Inherit,
            color: "#4FC3F7".into(),
            brightness: 80,
        });
        assert!(!cfg.backend.effective_device("DemoCase", "Demo Fan", "机箱风扇").selected);
        assert!(cfg.backend.effective_device("Demo", "机箱风扇 ×3", "机箱风扇").selected);
    }

    #[test]
    fn device_settings_roundtrip_and_reject_bad_values() {
        let mut cfg = Config::default();
        cfg.backend.device_settings.push(DeviceSetting {
            key: "Demo Gamepad".into(),
            enabled: Some(true),
            mode: DeviceSchemeMode::Custom,
            color: "#00ff88".into(),
            brightness: 35,
        });
        let text = cfg.render().unwrap();
        assert!(text.contains("[[backend.device_settings]]"), "{text}");
        let back = Config::from_toml_str(&text).unwrap();
        assert_eq!(back.backend.device_settings[0].key, "Demo Gamepad");
        assert_eq!(back.backend.device_settings[0].mode, DeviceSchemeMode::Custom);
        let mut bad = cfg.clone();
        bad.backend.device_settings.push(bad.backend.device_settings[0].clone());
        assert!(bad.validate().unwrap_err().contains("重复"));
        let mut bad = cfg.clone();
        bad.backend.device_settings[0].color = "not-a-color".into();
        assert!(bad.validate().unwrap_err().contains("配色"));
        let mut bad = cfg.clone();
        bad.backend.device_settings[0].brightness = 0;
        assert!(bad.validate().unwrap_err().contains("亮度"));
        let mut bad = cfg.clone();
        bad.backend.include_kinds.push("".into());
        assert!(bad.validate().is_err());
    }
}
