//! 守护进程核心：单一状态机负责定时判定、手动接管、配置热重载、后端同步与状态持久化。
//!
//! 手动接管语义：
//! - 用户手动设置的开关状态与当前自动目标不同时，进入「手动接管」，直到下一个定时点到达。
//! - 到下一个定时点后，以该定时点的动作覆盖手动状态，并自动回到自动模式。
//! - 仅新增/重命名不会改变「最近一次定时点」身份的规则时，手动接管不会被意外清除。

use crate::backend::openrgb_service::OpenRgbSupervisor;
use crate::backend::{ApplyReport, BackendError, DeviceInfo, DevicePower, LightFrame, LightingBackend, create_backend};
use crate::config::{BackendConfig, BackendKind, Config, DeviceSchemeMode, DeviceSetting, Paths, Rgb, fnv1a64, write_atomic};
use crate::schedule::{
    Action, Day, Schedule, ScheduleOutcome, ScheduledMoment, build_schedule, days_label, default_true,
    device_auto_on, evaluate_local, format_duration_cn,
};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

const RETRY_INTERVAL: Duration = Duration::from_secs(2);
/// 周期巡检：只读取后端设备列表/连接状态，不重写任何灯光，避免每分钟重复下发 Direct 模式/LED 造成闪烁。
const PERIODIC_CHECK: Duration = Duration::from_secs(60);
const LOG_MEMORY_CAPACITY: usize = 300;

/// 持久化状态（state.json）。只保存跨进程需要恢复的最小信息。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PersistedState {
    /// 最近一次已处理定时事件的稳定标识（下标 + 本地日期时间 + 动作）。
    pub last_event_key: Option<String>,
    /// 上次定时判定的本地时刻（YYYY-MM-DDTHH:MM:SS）。只有落在两次判定之间的定时点才算真正“到点”，
    /// 用于区分「时间流逝触发定时」与「用户编辑规则导致最近定时点身份变化」。
    pub last_tick_at: Option<String>,
    /// 最近一次成功写入硬件的开关状态。
    pub lights_on: bool,
    /// 手动接管状态：Some(true/false) 表示手动点亮/熄灭；None 表示自动模式。
    pub override_state: Option<bool>,
    /// 守护进程本次实际绑定的 HTTP 端口（用于配置端口变更后仍能停止旧进程）。
    pub http_port: Option<u16>,
    pub updated_at: Option<String>,
}

impl Default for PersistedState {
    fn default() -> Self {
        Self {
            last_event_key: None,
            last_tick_at: None,
            lights_on: true,
            override_state: None,
            http_port: None,
            updated_at: None,
        }
    }
}

/// 日志条目（内存中保留最近若干条供桌面界面和 CLI 展示）。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LogEntry {
    pub time: String,
    pub message: String,
}

/// 新增定时规则的请求体（HTTP API 与 CLI 共用）。
#[derive(Clone, Debug, Deserialize)]
pub struct ScheduleDraft {
    pub name: String,
    pub action: Action,
    pub at: String,
    pub days: Vec<Day>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 生效设备（空 = 全部受接管设备；设备名或通配符；界面按设备名多选）。
    #[serde(default)]
    pub targets: Vec<String>,
}

/// 当前已应用效果的身份快照。熄灭时忽略颜色与亮度，避免熄灯状态下改颜色触发无意义的硬件写入。
#[derive(Clone, Debug)]
struct Spec {
    on: bool,
    color: Rgb,
    brightness: u8,
    device_power: Vec<DevicePower>,
}

impl PartialEq for Spec {
    fn eq(&self, other: &Self) -> bool {
        self.on == other.on
            && self.device_power == other.device_power
            && (!self.on || (self.color == other.color && self.brightness == other.brightness))
    }
}

impl Spec {
    fn from_frame(frame: &LightFrame) -> Self {
        Self { on: frame.on, color: frame.color, brightness: frame.brightness, device_power: frame.device_power.clone() }
    }
}

/// 守护进程运行时核心。所有方法都在单个互斥锁内执行，保证状态一致。
pub struct Core {
    paths: Paths,
    config: Config,
    persisted: PersistedState,
    backend: Box<dyn LightingBackend>,
    supervisor: OpenRgbSupervisor,
    backend_ok: bool,
    backend_error: Option<String>,
    devices: Vec<DeviceInfo>,
    logs: VecDeque<LogEntry>,
    applied_spec: Option<Spec>,
    desired_on: bool,
    known_config_hash: Option<u64>,
    bad_config_hash: Option<u64>,
    /// 手动改配置时的“候选新哈希”：连续两次读到相同内容才采纳，避免读到非原子写入的空/半成品文件。
    pending_config_hash: Option<u64>,
    last_apply_attempt: Option<Instant>,
    last_success: Option<Instant>,
    started_at: DateTime<Local>,
    pid: u32,
    /// 本次进程实际监听并绑定的端口；配置里的 server.port 热改后也不会改变它。
    bound_port: u16,
}

impl Core {
    /// 创建运行时核心并立即执行一次启动同步（把硬件置于当前应有的状态）。
    pub fn new(paths: Paths, config: Config) -> Result<Self, String> {
        config.validate()?;
        paths.ensure_dir().map_err(|e: crate::config::ConfigError| e.to_string())?;
        let known_hash = fs::read(&paths.config).ok().map(|b| fnv1a64(&b));
        let backend = create_backend(&config.backend);
        let supervisor = OpenRgbSupervisor::new(config.backend.clone());
        let mut warnings = Vec::new();
        let mut persisted = load_persisted(&paths.state, &mut warnings);
        let now = Local::now();
        let bound_port = config.server.port;
        persisted.http_port = Some(bound_port);
        let mut core = Self {
            paths,
            config,
            persisted,
            backend,
            supervisor,
            backend_ok: false,
            backend_error: None,
            devices: Vec::new(),
            logs: VecDeque::new(),
            applied_spec: None,
            desired_on: true,
            known_config_hash: known_hash,
            bad_config_hash: None,
            pending_config_hash: None,
            last_apply_attempt: None,
            last_success: None,
            started_at: now,
            pid: std::process::id(),
            bound_port,
        };
        for warning in warnings {
            core.log(warning);
        }
        core.log(format!(
            "Lumen v{} 守护进程启动（PID {}），配置文件：{}",
            env!("CARGO_PKG_VERSION"),
            core.pid,
            core.paths.config.display()
        ));
        let label = core.config.backend.kind.label();
        let endpoint = core.backend.endpoint();
        core.log(format!("灯光后端：{label} · {endpoint}"));
        // 先落盘一次，确保状态文件里记录当前实际绑定的端口（即使还没有定时事件）。
        core.save_state(now);
        core.reconcile_at(now, true, true);
        Ok(core)
    }

    // ---------- 只读视图 ----------

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn persisted(&self) -> &PersistedState {
        &self.persisted
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn logs(&self) -> &VecDeque<LogEntry> {
        &self.logs
    }

    /// 当前后端是否正常（最近一次应用是否成功）。
    pub fn backend_ok(&self) -> bool {
        self.backend_ok
    }

    // ---------- 调度循环入口 ----------

    /// 每次轮询调用：先尝试热重载配置，再做定时求值与必要同步。
    pub fn tick(&mut self) {
        let now = Local::now();
        self.maybe_reload_at(now, false);
        self.reconcile_at(now, false, false);
    }

    /// 主动检查配置文件并同步（HTTP /api/reload 使用）。
    pub fn reload_now(&mut self) {
        let now = Local::now();
        self.maybe_reload_at(now, true);
        self.reconcile_at(now, false, false);
    }

    /// 记录来自 API 的停止指令。
    pub fn log_shutdown_requested(&mut self) {
        self.log("收到停止指令，守护进程即将退出");
    }

    /// 记录来自终端的 Ctrl+C 停止。
    pub fn log_console_stop(&mut self) {
        self.log("收到 Ctrl+C，守护进程即将退出");
    }

    /// API 请求“立即刷新设备并重新同步”。
    pub fn refresh_now(&mut self) -> Result<(), String> {
        let now = Local::now();
        self.log("刷新设备并重新同步灯光状态");
        self.apply_target(now, true, "刷新设备");
        Ok(())
    }

    // ---------- 手动控制 ----------

    /// 按当前规则与手动接管状态计算完整灯光帧：每条规则只作用于它的 targets（空=全部）；
    /// 对每台已接管设备取“最近一次适用于它的规则”，手动接管则全局覆盖全部设备。
    /// `ignore_override=true` 返回纯自动模式下的目标（用于判断手动指令是否与自动目标一致）。
    fn build_frame(&self, now: DateTime<Local>, ignore_override: bool) -> LightFrame {
        let color = self.config.lighting.rgb();
        let brightness = self.config.lighting.brightness;
        let manual = if ignore_override { None } else { self.persisted.override_state };
        if let Some(on) = manual {
            return LightFrame { on, color, brightness, device_power: Vec::new() };
        }
        let selected: Vec<&DeviceInfo> = self.devices.iter().filter(|d| d.selected).collect();
        if selected.is_empty() {
            // 首次连接后端前设备列表为空：先用全局最近规则决定默认，设备发现后下一轮再按设备重算。
            let auto = evaluate_local(&self.config.schedules, now).auto_on();
            return LightFrame { on: auto, color, brightness, device_power: Vec::new() };
        }
        let states: Vec<(String, bool)> = selected
            .iter()
            .map(|d| (d.name.clone(), device_auto_on(&self.config.schedules, &d.vendor, &d.name, now)))
            .collect();
        let any_on = states.iter().any(|(_, on)| *on);
        if any_on {
            let mut device_power: Vec<DevicePower> = Vec::new();
            for (name, on) in states {
                if !on && !device_power.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
                    device_power.push(DevicePower { name, on: false });
                }
            }
            LightFrame { on: true, color, brightness, device_power }
        } else {
            LightFrame { on: false, color, brightness, device_power: Vec::new() }
        }
    }

    /// 手动点亮/熄灭。若目标与当前自动目标一致，则退出（或保持）自动模式；否则进入手动接管。
    pub fn set_power_at(&mut self, on: bool, now: DateTime<Local>) {
        let outcome = evaluate_local(&self.config.schedules, now);
        self.persisted.last_event_key = outcome.latest.as_ref().map(|m| m.key.clone());
        self.persisted.last_tick_at = Some(tick_text(now));
        // 自动计划可能是“部分设备亮、部分定时熄灭”。只有手动指令与自动计划完全一致时才保持自动；
        // 否则进入手动接管，把全部受接管设备统一设为手动目标。
        let auto_frame = self.build_frame(now, true);
        let matches_auto = if on { auto_frame.on && auto_frame.device_power.is_empty() } else { !auto_frame.on };
        self.persisted.override_state = if matches_auto { None } else { Some(on) };
        self.desired_on = on;
        let mode = if self.persisted.override_state.is_some() {
            "手动接管，直到下一个定时点"
        } else {
            "与自动目标一致，保持自动模式"
        };
        self.log(format!("手动指令：{}（{mode}）", if on { "点亮" } else { "熄灭" }));
        self.save_state(now);
        self.apply_target(now, true, "手动");
    }

    /// 手动切换开关。
    pub fn toggle_at(&mut self, now: DateTime<Local>) {
        let target = !self.persisted.lights_on;
        self.set_power_at(target, now);
    }

    /// 清除手动接管，立即回到自动模式并按当前自动目标应用。
    pub fn clear_override_at(&mut self, now: DateTime<Local>) {
        self.persisted.override_state = None;
        self.log("手动指令：恢复自动模式");
        self.reconcile_at(now, true, false);
    }

    /// 调整亮度（1-100）。
    pub fn set_brightness_at(&mut self, value: u8, now: DateTime<Local>) -> Result<(), String> {
        if !(1..=100).contains(&value) {
            return Err("亮度必须在 1 到 100 之间".to_string());
        }
        if self.config.lighting.brightness == value {
            return Ok(());
        }
        let mut cfg = self.config.clone();
        cfg.lighting.brightness = value;
        self.commit_config(cfg, now, "亮度调整", false)?;
        let note = if self.persisted.lights_on { "" } else { "（灯光当前熄灭，下次点亮时生效）" };
        self.log(format!("亮度设为 {value}%{note}"));
        Ok(())
    }

    /// 调整颜色（#RRGGBB）。
    pub fn set_color_at(&mut self, color: &str, now: DateTime<Local>) -> Result<(), String> {
        let hex = Rgb::parse(color)?.hex();
        if self.config.lighting.color == hex {
            return Ok(());
        }
        let mut cfg = self.config.clone();
        cfg.lighting.color = hex.clone();
        self.commit_config(cfg, now, "颜色调整", false)?;
        let note = if self.persisted.lights_on { "" } else { "（灯光当前熄灭，下次点亮时生效）" };
        self.log(format!("颜色设为 {hex}{note}"));
        Ok(())
    }

    /// 是否在系统托盘通知区隐藏 Lumen 图标（隐藏后仅影响图标显示，灯光调度与后台守护继续运行）。
    pub fn hide_tray_icon(&self) -> bool {
        self.config.ui.hide_tray_icon
    }

    /// 设置是否隐藏系统托盘图标并立即持久化到配置；只影响界面托盘显示，不触发灯光重写。
    pub fn set_hide_tray_icon_at(&mut self, hide: bool, now: DateTime<Local>) -> Result<(), String> {
        if self.config.ui.hide_tray_icon == hide {
            return Ok(());
        }
        let mut cfg = self.config.clone();
        cfg.ui.hide_tray_icon = hide;
        self.commit_config(cfg, now, "托盘图标设置", false)?;
        self.log(if hide {
            "已隐藏系统托盘图标（程序继续在后台运行；可用 `lumen open` 或重新启动 Lumen 显示窗口）"
        } else {
            "已恢复显示系统托盘图标"
        });
        Ok(())
    }

    /// 是否配置为在开始菜单显示 Lumen 快捷方式。
    pub fn start_menu_shortcut(&self) -> bool {
        self.config.ui.start_menu_shortcut
    }

    /// 创建/移除开始菜单快捷方式并持久化开关。exe 为当前运行的 Lumen 可执行文件路径（由 GUI/CLI 传入）。
    pub fn set_start_menu_shortcut_at(&mut self, enabled: bool, exe: &std::path::Path, now: DateTime<Local>) -> Result<(), String> {
        crate::service::set_start_menu_shortcut(enabled, exe, &self.paths.config)?;
        if self.config.ui.start_menu_shortcut != enabled {
            let mut cfg = self.config.clone();
            cfg.ui.start_menu_shortcut = enabled;
            self.commit_config(cfg, now, "开始菜单快捷方式", false)?;
        }
        self.log(if enabled {
            "已创建开始菜单快捷方式（可在开始菜单搜索 Lumen）"
        } else {
            "已从开始菜单移除 Lumen 快捷方式"
        });
        Ok(())
    }

    // ---------- 单设备接管与独立灯光方案 ----------

    /// 在界面里单独接管/取消接管某台设备（按设备名精确保存覆盖；优先级高于默认类别与 include/exclude）。
    pub fn set_device_enabled_at(&mut self, device_name: &str, enabled: bool, now: DateTime<Local>) -> Result<(), String> {
        let name = device_name.trim();
        if name.is_empty() {
            return Err("设备名不能为空".to_string());
        }
        let mut cfg = self.config.clone();
        let mut setting = match cfg.backend.device_settings.iter().position(|s| s.key.eq_ignore_ascii_case(name)) {
            Some(i) => cfg.backend.device_settings.remove(i),
            None => DeviceSetting::new(name, &self.config.lighting.color, self.config.lighting.brightness),
        };
        setting.enabled = Some(enabled);
        cfg.backend.device_settings.push(setting);
        self.commit_config(cfg, now, "设备接管设置", true)?;
        self.log(format!("设备「{name}」：{}", if enabled { "已纳入接管" } else { "已取消接管" }));
        Ok(())
    }

    /// 设置某台设备的灯光方案：跟随全局 / 自定义颜色与亮度 / 保持熄灭。只重建后端对象，不重启 OpenRGB 进程。
    pub fn set_device_scheme_at(
        &mut self,
        device_name: &str,
        mode: DeviceSchemeMode,
        color: Option<&str>,
        brightness: Option<u8>,
        now: DateTime<Local>,
    ) -> Result<(), String> {
        let name = device_name.trim();
        if name.is_empty() {
            return Err("设备名不能为空".to_string());
        }
        let hex = match color {
            Some(c) => Some(Rgb::parse(c)?.hex()),
            None => None,
        };
        if let Some(b) = brightness {
            if !(1..=100).contains(&b) {
                return Err("亮度必须在 1 到 100 之间".to_string());
            }
        }
        let mut cfg = self.config.clone();
        let (mut setting, created) = match cfg.backend.device_settings.iter().position(|s| s.key.eq_ignore_ascii_case(name)) {
            Some(i) => (cfg.backend.device_settings.remove(i), false),
            None => (DeviceSetting::new(name, &self.config.lighting.color, self.config.lighting.brightness), true),
        };
        setting.mode = mode;
        if let Some(h) = hex {
            setting.color = h;
        }
        if let Some(b) = brightness {
            setting.brightness = b;
        }
        if mode == DeviceSchemeMode::Custom {
            Rgb::parse(&setting.color).map_err(|e| format!("自定义颜色无效：{e}"))?;
        }
        if created {
            // 界面只允许对已接管设备调方案；新建精确覆盖时显式接管，避免操作后反而被默认规则排除。
            setting.enabled = Some(true);
        }
        let custom_label = format!("{} / {}%", setting.color, setting.brightness);
        cfg.backend.device_settings.push(setting);
        self.commit_config(cfg, now, "设备灯光方案", true)?;
        let label = match mode {
            DeviceSchemeMode::Inherit => "跟随全局".to_string(),
            DeviceSchemeMode::Custom => format!("自定义颜色/亮度（{custom_label}）"),
            DeviceSchemeMode::Off => "保持熄灭".to_string(),
        };
        self.log(format!("设备「{name}」灯光方案：{label}"));
        Ok(())
    }

    // ---------- 定时规则管理 ----------

    /// 新增一条定时规则。
    pub fn add_schedule_at(&mut self, draft: ScheduleDraft, now: DateTime<Local>) -> Result<Schedule, String> {
        let schedule = build_schedule(&draft.name, draft.action, &draft.at, &draft.days, draft.enabled, &draft.targets)?;
        let mut cfg = self.config.clone();
        if cfg.schedules.iter().any(|s| s.name.to_lowercase() == schedule.name.to_lowercase()) {
            return Err(format!("已存在同名定时规则「{}」，请换一个名称", schedule.name));
        }
        cfg.schedules.push(schedule.clone());
        self.persisted.last_tick_at = Some(tick_text(now));
        self.save_state(now);
        self.commit_config(cfg, now, "新增定时", false)?;
        self.log(format!(
            "已添加定时「{}」：{} {} → {} · 适用：{}",
            schedule.name,
            days_label(&schedule.days),
            schedule.at,
            schedule.action.label_cn(),
            targets_label(&schedule.targets)
        ));
        Ok(schedule)
    }

    /// 编辑一条已有定时规则（按列表下标）。保留手动接管状态；规则改动不会伪装成“到点触发”。
    pub fn update_schedule_at(&mut self, index: usize, draft: ScheduleDraft, now: DateTime<Local>) -> Result<Schedule, String> {
        let schedule = build_schedule(&draft.name, draft.action, &draft.at, &draft.days, draft.enabled, &draft.targets)?;
        let mut cfg = self.config.clone();
        if index >= cfg.schedules.len() {
            return Err("定时规则不存在（列表可能已变化，请刷新）".to_string());
        }
        if cfg
            .schedules
            .iter()
            .enumerate()
            .any(|(i, s)| i != index && s.name.to_lowercase() == schedule.name.to_lowercase())
        {
            return Err(format!("已存在同名定时规则「{}」，请换一个名称", schedule.name));
        }
        let old_name = cfg.schedules[index].name.clone();
        cfg.schedules[index] = schedule.clone();
        self.persisted.last_tick_at = Some(tick_text(now));
        self.save_state(now);
        self.commit_config(cfg, now, "编辑定时", false)?;
        self.log(format!(
            "已更新定时「{}」→「{}」：{} {} → {} · 适用：{}",
            old_name,
            schedule.name,
            days_label(&schedule.days),
            schedule.at,
            schedule.action.label_cn(),
            targets_label(&schedule.targets)
        ));
        Ok(schedule)
    }

    /// 启用/停用一条定时规则。
    pub fn set_schedule_enabled_at(&mut self, index: usize, enabled: bool, now: DateTime<Local>) -> Result<(), String> {
        let mut cfg = self.config.clone();
        let existing = cfg.schedules.get(index).ok_or_else(|| "定时规则不存在（列表可能已变化，请刷新）".to_string())?;
        if existing.enabled == enabled {
            return Ok(());
        }
        let name = existing.name.clone();
        cfg.schedules[index].enabled = enabled;
        self.persisted.last_tick_at = Some(tick_text(now));
        self.save_state(now);
        self.commit_config(cfg, now, "定时启停", false)?;
        self.log(format!("已{}定时「{name}」", if enabled { "启用" } else { "停用" }));
        Ok(())
    }

    /// 删除一条定时规则。
    pub fn remove_schedule_at(&mut self, index: usize, now: DateTime<Local>) -> Result<Schedule, String> {
        let mut cfg = self.config.clone();
        if index >= cfg.schedules.len() {
            return Err("定时规则不存在（列表可能已变化，请刷新）".to_string());
        }
        let removed = cfg.schedules.remove(index);
        self.persisted.last_tick_at = Some(tick_text(now));
        self.save_state(now);
        self.commit_config(cfg, now, "删除定时", false)?;
        self.log(format!("已删除定时「{}」", removed.name));
        Ok(removed)
    }

    // ---------- 状态快照 ----------

    // ---------- 原生桌面界面的后端切换 ----------

    /// 桌面界面选择 OpenRGB.exe 后调用：切到真实后端并由 Lumen 托管 OpenRGB 进程。
    pub fn apply_openrgb_path_at(&mut self, executable: &Path, now: DateTime<Local>) -> Result<(), String> {
        if !executable.is_file() {
            return Err(format!("找不到 OpenRGB 可执行文件：{}", executable.display()));
        }
        let mut cfg = self.config.clone();
        cfg.backend.kind = BackendKind::OpenRgb;
        cfg.backend.host = "127.0.0.1".to_string();
        cfg.backend.manage_server = true;
        cfg.backend.executable = executable.display().to_string();
        self.log(format!("桌面界面：切换为 OpenRGB 后端（{}）", executable.display()));
        self.commit_config(cfg, now, "切换 OpenRGB 后端", true)
    }

    /// 桌面界面切回演示模式。
    pub fn apply_mock_backend_at(&mut self, now: DateTime<Local>) -> Result<(), String> {
        let mut cfg = self.config.clone();
        cfg.backend.kind = BackendKind::Mock;
        self.log("桌面界面：切换为 Mock 演示后端（不会控制真实硬件）");
        self.commit_config(cfg, now, "切换演示后端", true)
    }

    // ---------- 状态快照 ----------

    /// 生成给 CLI、桌面界面与本地 API 使用的完整 JSON 状态。
    pub fn status_json(&self, now: DateTime<Local>) -> Value {
        let outcome = evaluate_local(&self.config.schedules, now);
        let auto_frame = self.build_frame(now, true);
        let target_frame = self.build_frame(now, false);
        let auto_on = auto_frame.on;
        let desired_on = target_frame.on;
        let target = Spec::from_frame(&target_frame);
        let in_sync = self.backend_ok && self.applied_spec.as_ref() == Some(&target);
        let override_value = self.persisted.override_state.map(|on| if on { "on" } else { "off" });
        let mode = if override_value.is_some() { "manual" } else { "auto" };
        let current = outcome.latest.as_ref().map(|m| self.moment_json(m, now));
        let mut next = outcome.next.as_ref().map(|m| self.moment_json(m, now));
        if let Some(next_obj) = next.as_mut().and_then(Value::as_object_mut) {
            let secs = outcome.next.as_ref().map(|m| (m.at - now.naive_local()).num_seconds()).unwrap_or(0);
            next_obj.insert("in_seconds".into(), json!(secs));
            next_obj.insert("in_human".into(), json!(format_duration_cn(secs)));
        }

        let next_index = outcome.next.as_ref().map(|m| m.index);
        let schedules: Vec<Value> = self
            .config
            .schedules
            .iter()
            .enumerate()
            .map(|(index, s)| {
                json!({
                    "index": index,
                    "name": s.name,
                    "action": s.action.as_str(),
                    "action_label": s.action.label_cn(),
                    "at": s.at,
                    "days": s.days,
                    "days_label": days_label(&s.days),
                    "enabled": s.enabled,
                    "targets": s.targets,
                    "targets_label": targets_label(&s.targets),
                    "is_next": next_index == Some(index),
                })
            })
            .collect();

        let logs: Vec<Value> = self.logs.iter().rev().take(80).map(|l| json!({"time": l.time, "message": l.message})).collect();
        let selected_count = self.devices.iter().filter(|d| d.selected).count();
        let led_count: usize = self.devices.iter().filter(|d| d.selected).map(|d| d.leds).sum();
        let devices_json: Vec<Value> = self
            .devices
            .iter()
            .map(|d| {
                let mut v = json!(d);
                if d.selected {
                    let auto_dev = device_auto_on(&self.config.schedules, &d.vendor, &d.name, now);
                    let desired_dev = self.persisted.override_state.unwrap_or(auto_dev);
                    if let Some(obj) = v.as_object_mut() {
                        obj.insert("auto_on".into(), json!(auto_dev));
                        obj.insert("desired_on".into(), json!(desired_dev));
                    }
                }
                v
            })
            .collect();

        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "pid": self.pid,
            "port": self.bound_port,
            "now": now.format("%Y-%m-%d %H:%M:%S").to_string(),
            "started_at": self.started_at.format("%Y-%m-%d %H:%M:%S").to_string(),
            "uptime_seconds": (now - self.started_at).num_seconds().max(0),
            "updated_at": self.persisted.updated_at,
            "on": self.persisted.lights_on,
            "desired_on": desired_on,
            "in_sync": in_sync,
            "brightness": self.config.lighting.brightness,
            "color": self.config.lighting.rgb().hex(),
            "mode": mode,
            "override": override_value,
            "auto_on": auto_on,
            "hide_tray_icon": self.config.ui.hide_tray_icon,
            "start_menu_shortcut": self.config.ui.start_menu_shortcut,
            "current_event": current,
            "next_event": next,
            "schedules": schedules,
            "backend": {
                "kind": self.config.backend.kind.as_str(),
                "label": self.config.backend.kind.label(),
                "endpoint": self.backend.endpoint(),
                "ok": self.backend_ok,
                "error": self.backend_error,
                "mock": self.config.backend.kind == BackendKind::Mock,
                "device_count": self.devices.len(),
                "selected_device_count": selected_count,
                "led_count": led_count,
                "managed": self.config.backend.manage_server,
                "managed_pid": self.supervisor.child_pid(),
            },
            "devices": devices_json,
            "logs": logs,
            "paths": {
                "config": self.paths.config.display().to_string(),
                "state": self.paths.state.display().to_string(),
                "log": self.paths.log.display().to_string(),
            },
        })
    }

    fn moment_json(&self, m: &ScheduledMoment, now: DateTime<Local>) -> Value {
        json!({
            "index": m.index,
            "name": m.name,
            "action": m.action.as_str(),
            "action_label": m.action.label_cn(),
            "targets": m.targets,
            "targets_label": targets_label(&m.targets),
            "at": m.at.format("%Y-%m-%d %H:%M").to_string(),
            "date": m.at.format("%Y-%m-%d").to_string(),
            "time": m.at.format("%H:%M").to_string(),
            "in_seconds": (m.at - now.naive_local()).num_seconds(),
        })
    }

    // ---------- 内部实现 ----------

    /// 记录日志：内存环形队列 + 追加到 daemon.log。写日志失败不影响主流程。
    pub fn log(&mut self, message: impl AsRef<str>) {
        let message = message.as_ref().to_string();
        let time = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        self.logs.push_back(LogEntry { time: time.clone(), message: message.clone() });
        while self.logs.len() > LOG_MEMORY_CAPACITY {
            self.logs.pop_front();
        }
        if let Some(parent) = self.paths.log.parent() {
            let _ = fs::create_dir_all(parent);
        }
        // 长驻期间也保持日志有界：超过 2 MiB 时滚动为 daemon.log.1。
        if let Ok(meta) = fs::metadata(&self.paths.log) {
            if meta.len() > 2 * 1024 * 1024 {
                let backup = self.paths.log.with_extension("log.1");
                let _ = fs::remove_file(&backup);
                let _ = fs::rename(&self.paths.log, &backup);
            }
        }
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&self.paths.log) {
            let _ = writeln!(file, "[{time}] {message}");
        }
    }

    fn save_state(&mut self, now: DateTime<Local>) {
        self.persisted.updated_at = Some(now.format("%Y-%m-%d %H:%M:%S").to_string());
        match serde_json::to_vec_pretty(&self.persisted) {
            Ok(bytes) => {
                if let Err(e) = write_atomic(&self.paths.state, &bytes) {
                    let msg = format!("保存状态文件失败（{}）：{e}", self.paths.state.display());
                    self.log(msg);
                }
            }
            Err(e) => self.log(format!("序列化状态失败：{e}")),
        }
    }

    /// 定时求值与同步核心。返回的 bool 表示本次是否实际尝试了硬件应用（测试用）。
    fn reconcile_at(&mut self, now: DateTime<Local>, force: bool, initial: bool) -> bool {
        let outcome = evaluate_local(&self.config.schedules, now);
        let event_key = outcome.latest.as_ref().map(|m| m.key.clone());
        let now_naive = now.naive_local();
        let previous_tick = self.persisted.last_tick_at.as_deref().and_then(parse_tick);
        // 只有落在 (上次判定时刻, 本次判定时刻] 内的定时点才是真正「到点」；
        // 编辑规则导致最近定时点身份变化不算到点，不会结束手动接管。
        let triggered = previous_tick.is_some_and(|prev| {
            now_naive > prev && outcome.latest.as_ref().is_some_and(|m| m.at > prev)
        });
        let old_key = self.persisted.last_event_key.clone();
        let was_override = self.persisted.override_state.is_some();
        let mut force = force;
        let mut state_changed = false;
        if triggered {
            self.persisted.last_event_key = event_key.clone();
            self.persisted.override_state = None;
            force = true;
            state_changed = true;
        }
        // 纯自动计划（忽略手动接管）与当前有效计划都按设备计算；全局 on = 至少一台受接管设备点亮。
        let auto_frame = self.build_frame(now, true);
        let auto_any = auto_frame.on;
        let frame = self.build_frame(now, false);
        let desired_any = frame.on;
        if triggered {
            self.log_event_transition(&outcome, now, auto_any, was_override, false, true);
        } else if old_key != event_key {
            self.persisted.last_event_key = event_key;
            state_changed = true;
            if was_override {
                let msg = if initial {
                    "启动同步：保持手动接管状态，直到下一个定时点"
                } else {
                    "定时规则已变化；保持手动接管，直到下一个定时点到达"
                };
                self.log(msg);
            } else {
                self.log_event_transition(&outcome, now, auto_any, false, initial, false);
            }
        } else if initial {
            if was_override {
                self.log("启动同步：保持手动接管状态，直到下一个定时点");
            } else {
                self.log_event_transition(&outcome, now, auto_any, false, true, false);
            }
        }
        if !was_override || triggered {
            let off_names: Vec<&str> = frame.device_power.iter().filter(|p| !p.on).map(|p| p.name.as_str()).collect();
            if !off_names.is_empty() {
                self.log(format!("按设备定时目标：{} 保持熄灭", off_names.join("、")));
            }
        }
        self.persisted.last_tick_at = Some(tick_text(now));
        if state_changed || initial {
            self.save_state(now);
        }

        self.desired_on = desired_any;
        let target = Spec::from_frame(&frame);
        let spec_changed = self.applied_spec.as_ref() != Some(&target);
        let retry_due = !self.backend_ok
            && self.last_apply_attempt.map_or(true, |t| t.elapsed() >= RETRY_INTERVAL);
        let periodic_due = self.backend_ok
            && self.last_success.map_or(true, |t| t.elapsed() >= PERIODIC_CHECK);

        if force {
            self.apply_target(now, true, if initial { "启动同步" } else { "状态同步" });
            true
        } else if (spec_changed && self.backend_ok) || retry_due {
            let (context, verbose) = if retry_due { ("自动重试", false) } else { ("状态变更", true) };
            self.apply_target(now, verbose, context);
            true
        } else if periodic_due {
            // 只在连接/设备清单层面做健康检查：不写入硬件，因此不会触发 ARGB/内存/显卡闪烁。
            self.health_check();
            false
        } else {
            false
        }
    }

    /// 轻量巡检：读取 OpenRGB 设备清单，确认连接仍正常；仅在设备接管集合/数量发生变化时才让下一轮重写灯光。
    fn health_check(&mut self) {
        let signature = |devices: &[DeviceInfo]| -> Vec<(String, usize, String)> {
            devices
                .iter()
                .filter(|d| d.selected)
                .map(|d| (d.name.clone(), d.leds, d.scheme.clone()))
                .collect()
        };
        match self.backend.discover() {
            Ok(devices) => {
                let changed = signature(&self.devices) != signature(&devices);
                self.devices = devices;
                self.last_success = Some(Instant::now());
                self.backend_ok = true;
                self.backend_error = None;
                if changed {
                    self.applied_spec = None;
                }
            }
            Err(e) => {
                let msg = e.to_string();
                let changed = self.backend_error.as_deref() != Some(msg.as_str());
                self.backend_ok = false;
                self.backend_error = Some(msg.clone());
                if changed {
                    self.log(format!("后端巡检失败：{msg}"));
                }
                // 下一轮立即走自动重试/托管拉起流程。
                self.last_apply_attempt = None;
                if matches!(e, BackendError::Unavailable { .. }) {
                    if let Some(launch_msg) = self.supervisor.maintain(false) {
                        self.log(launch_msg);
                    }
                }
            }
        }
    }

    fn log_event_transition(
        &mut self,
        outcome: &ScheduleOutcome,
        now: DateTime<Local>,
        auto_on: bool,
        was_override: bool,
        initial: bool,
        triggered: bool,
    ) {
        let action_label = if auto_on { "点亮" } else { "熄灭" };
        if initial {
            match &outcome.latest {
                Some(m) => self.log(format!(
                    "自动模式：当前时段应{action_label}（最近定时「{}」{} {}，适用：{}）",
                    m.name,
                    m.at.format("%m-%d"),
                    m.at.format("%H:%M"),
                    targets_label(&m.targets)
                )),
                None => self.log("自动模式：当前没有启用的定时规则，默认点亮"),
            }
            return;
        }
        if triggered {
            let Some(m) = &outcome.latest else {
                return;
            };
            let delta = (now.naive_local() - m.at).num_seconds();
            if (0..=15).contains(&delta) {
                self.log(format!(
                    "定时任务「{}」触发：{}（{}，适用：{}）",
                    m.name,
                    m.action.label_cn(),
                    m.at.format("%H:%M"),
                    targets_label(&m.targets)
                ));
            } else {
                self.log(format!(
                    "自动模式：按最近定时点「{}」执行{}（{} {}，适用：{}）{}",
                    m.name,
                    m.action.label_cn(),
                    m.at.format("%m-%d"),
                    m.at.format("%H:%M"),
                    targets_label(&m.targets),
                    if delta > 15 { "，已补齐错过的定时点" } else { "" }
                ));
            }
            if was_override {
                self.log("定时点已到，结束手动接管，恢复自动模式");
            }
            return;
        }
        // 规则变化但并未到点，且当前不是手动接管：说明自动目标随规则更新。
        match &outcome.latest {
            Some(m) => self.log(format!(
                "定时规则已变化：自动模式当前应{action_label}（最近定时「{}」{} {}，适用：{}）",
                m.name,
                m.at.format("%m-%d"),
                m.at.format("%H:%M"),
                targets_label(&m.targets)
            )),
            None => self.log("当前没有启用的定时规则，自动模式默认点亮"),
        }
    }

    /// 把期望状态写入后端。失败时保留上一次成功的状态并等待自动重试。
    fn apply_target(&mut self, now: DateTime<Local>, log_success: bool, context: &str) {
        let frame = self.build_frame(now, false);
        let was_ok = self.backend_ok;
        let had_error = self.backend_error.is_some();
        let previous_spec = self.applied_spec.clone();
        let result: Result<ApplyReport, _> = self.backend.apply(&frame);
        self.last_apply_attempt = Some(Instant::now());
        match result {
            Ok(report) => {
                self.persisted.lights_on = frame.on;
                self.applied_spec = Some(Spec::from_frame(&frame));
                self.backend_ok = true;
                self.backend_error = None;
                self.devices = report.devices;
                // 首次应用或设备选择刚变化时，设备清单在本次 apply 后才更新；按最新设备重算目标，
                // 若不等于本次已写入的帧，则清空 applied_spec，让下一次 tick 立即按设备规则补齐。
                let refreshed_frame = self.build_frame(now, false);
                if Spec::from_frame(&refreshed_frame) != Spec::from_frame(&frame) {
                    self.applied_spec = None;
                }
                self.last_success = Some(Instant::now());
                let _ = self.supervisor.maintain(true);
                self.save_state(now);
                let recovered = !was_ok || had_error;
                let changed = previous_spec.as_ref() != Some(&Spec::from_frame(&frame));
                if log_success || recovered || changed {
                    let partial = frame.on && frame.device_power.iter().any(|p| !p.on);
                    let state = if !frame.on { "熄灭" } else if partial { "点亮（部分设备按定时熄灭）" } else { "点亮" };
                    let detail = if frame.on {
                        format!("{}%，{}，{} 颗 LED", frame.brightness, frame.color.hex(), report.leds_updated)
                    } else {
                        format!("{} 颗 LED 已设为全黑", report.leds_updated)
                    };
                    let prefix = if recovered && was_ok == false && had_error {
                        "与后端的连接已恢复，灯光状态已同步："
                    } else {
                        ""
                    };
                    self.log(format!("{prefix}灯光已{state}（{context}；{detail}）"));
                }
            }
            Err(e) => {
                let msg = e.to_string();
                let changed = self.backend_error.as_deref() != Some(msg.as_str());
                self.backend_ok = false;
                self.backend_error = Some(msg.clone());
                if changed || log_success {
                    self.log(format!("应用灯光失败：{msg}"));
                }
                // 仅当是“连不上 OpenRGB”时才尝试托管拉起，协议错误不会触发重启风暴。
                if matches!(e, BackendError::Unavailable { .. }) {
                    if let Some(launch_msg) = self.supervisor.maintain(false) {
                        self.log(launch_msg);
                    }
                }
            }
        }
    }

    /// 配置热重载：读取磁盘，与上次已知哈希比较；无效配置只记录一次错误并继续使用旧配置。
    fn maybe_reload_at(&mut self, now: DateTime<Local>, manual: bool) {
        let bytes = match fs::read(&self.paths.config) {
            Ok(b) => b,
            Err(e) => {
                if manual {
                    self.log(format!("读取配置文件失败（{}）：{e}", self.paths.config.display()));
                }
                return;
            }
        };
        let hash = fnv1a64(&bytes);
        if Some(hash) == self.known_config_hash {
            self.pending_config_hash = None;
            if manual {
                self.log("配置检查完成：文件没有变化");
            }
            return;
        }
        if Some(hash) == self.bad_config_hash {
            self.pending_config_hash = None;
            if manual {
                self.log("配置文件仍有错误，尚未重新加载；请修正后重试");
            }
            return;
        }
        if bytes.iter().all(|b| b.is_ascii_whitespace()) {
            self.pending_config_hash = None;
            self.bad_config_hash = Some(hash);
            self.log("配置文件为空或仅含空白，已忽略并继续使用上一份有效配置");
            return;
        }
        // 普通文本编辑器保存文件不是原子的：连续两次轮询读到相同内容才采纳新配置，
        // 避免把清空到一半/写了一半的内容当成有效配置。
        if self.pending_config_hash != Some(hash) {
            self.pending_config_hash = Some(hash);
            return;
        }
        self.pending_config_hash = None;
        let text = match std::str::from_utf8(&bytes) {
            Ok(t) => t,
            Err(_) => {
                self.bad_config_hash = Some(hash);
                self.log("配置文件不是有效的 UTF-8，继续使用上一份有效配置");
                return;
            }
        };
        match Config::from_toml_str(text) {
            Ok(cfg) => {
                self.bad_config_hash = None;
                self.known_config_hash = Some(hash);
                let port_changed = cfg.server.port != self.bound_port;
                let old_backend = self.config.backend.clone();
                let backend_changed = cfg.backend != old_backend;
                self.config = cfg;
                if backend_changed {
                    self.adopt_backend_change(&old_backend, "配置文件热重载");
                }
                self.log("检测到配置文件变更，已热重载");
                if port_changed {
                    self.log(format!(
                        "提示：本地 API 端口已改为 {}，需重启 Lumen（lumen stop 后重新运行，或 lumen restart）后生效",
                        self.config.server.port
                    ));
                }
                self.reconcile_at(now, backend_changed, false);
            }
            Err(e) => {
                self.bad_config_hash = Some(hash);
                self.log(format!("配置文件热重载失败，继续使用上一份有效配置：{e}"));
            }
        }
    }

    /// 校验、保存并采用新配置，然后做一次状态同步。
    fn commit_config(&mut self, new_cfg: Config, now: DateTime<Local>, context: &str, force_apply: bool) -> Result<(), String> {
        new_cfg.validate()?;
        let rendered = new_cfg.render().map_err(|e: crate::config::ConfigError| e.to_string())?;
        write_atomic(&self.paths.config, rendered.as_bytes()).map_err(|e| format!("保存配置失败：{e}"))?;
        let old_backend = self.config.backend.clone();
        let backend_changed = new_cfg.backend != old_backend;
        let port_changed = new_cfg.server.port != self.bound_port;
        self.config = new_cfg;
        self.known_config_hash = Some(fnv1a64(rendered.as_bytes()));
        self.bad_config_hash = None;
        self.pending_config_hash = None;
        if backend_changed {
            self.adopt_backend_change(&old_backend, context);
        }
        if port_changed {
            self.log(format!(
                "提示：本地 API 端口已改为 {}，需重启 Lumen（lumen stop 后重新运行，或 lumen restart）后生效",
                self.config.server.port
            ));
        }
        self.reconcile_at(now, force_apply || backend_changed, false);
        Ok(())
    }

    /// 后端配置发生变化时：连接/进程相关字段变了才重启后端和托管 OpenRGB；只改设备筛选或独立方案则原地重建后端对象，OpenRGB 进程保持不动。
    fn adopt_backend_change(&mut self, old_backend: &BackendConfig, reason: &str) {
        if backend_connection_changed(old_backend, &self.config.backend) {
            self.switch_backend(reason);
            return;
        }
        self.backend = create_backend(&self.config.backend);
        self.applied_spec = None;
        self.backend_error = None;
        self.log(format!("设备接管范围/独立灯光方案已更新（{reason}）"));
    }

    fn switch_backend(&mut self, reason: &str) {
        if self.supervisor.terminate_child() {
            self.log("已结束此前由 Lumen 托管的 OpenRGB 进程（切换后端）");
        }
        self.backend = create_backend(&self.config.backend);
        self.supervisor = OpenRgbSupervisor::new(self.config.backend.clone());
        self.applied_spec = None;
        self.backend_ok = false;
        self.backend_error = None;
        self.devices.clear();
        self.last_success = None;
        self.last_apply_attempt = None;
        let label = self.config.backend.kind.label();
        let endpoint = self.backend.endpoint();
        self.log(format!("切换灯光后端：{label} · {endpoint}（{reason}）"));
    }
}

/// 读取持久化状态。文件不存在时返回默认值；文件损坏时备份后回退默认值。
/// 规则适用设备的日志摘要。
fn targets_label(targets: &[String]) -> String {
    if targets.is_empty() {
        "全部设备".to_string()
    } else if targets.len() <= 2 {
        targets.join("、")
    } else {
        format!("{} 等 {} 台设备", targets[0], targets.len())
    }
}

/// 后端配置是否改动了连接或托管进程相关字段（这些变化需要重启后端/OpenRGB；纯设备筛选与独立方案不需要）。
fn backend_connection_changed(a: &BackendConfig, b: &BackendConfig) -> bool {
    a.kind != b.kind
        || a.host != b.host
        || a.port != b.port
        || a.manage_server != b.manage_server
        || a.executable != b.executable
        || a.server_args != b.server_args
}

fn tick_text(now: DateTime<Local>) -> String {
    now.naive_local().format("%Y-%m-%dT%H:%M:%S").to_string()
}

fn parse_tick(text: &str) -> Option<chrono::NaiveDateTime> {
    chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S").ok()
}

/// 读取持久化状态。文件不存在时返回默认值；文件损坏时备份后回退默认值。
fn load_persisted(path: &Path, warnings: &mut Vec<String>) -> PersistedState {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return PersistedState::default(),
        Err(e) => {
            warnings.push(format!("读取状态文件失败，将使用默认状态：{e}"));
            return PersistedState::default();
        }
    };
    match serde_json::from_slice::<PersistedState>(&bytes) {
        Ok(state) => state,
        Err(e) => {
            let backup = path.with_extension("json.corrupt");
            let _ = fs::copy(path, &backup);
            warnings.push(format!(
                "状态文件损坏（{e}），已备份到 {} 并使用默认状态",
                backup.display()
            ));
            PersistedState::default()
        }
    }
}

impl BackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BackendKind::OpenRgb => "openrgb",
            BackendKind::Mock => "mock",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Local, TimeZone};
    use tempfile::TempDir;

    fn at(s: &str) -> DateTime<Local> {
        let naive = chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap();
        Local.from_local_datetime(&naive).single().unwrap()
    }

    fn setup() -> (TempDir, Core) {
        // 某些受限环境（例如企业策略/EDR）会阻止受限目录下编译出的未签名测试程序写入 %TEMP%；
        // 把测试临时目录放到项目 target/test-tmp 下，既不依赖外部目录权限，也方便清理。
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("test-tmp");
        fs::create_dir_all(&base).unwrap();
        let dir = tempfile::Builder::new().prefix("lumen-core-").tempdir_in(&base).unwrap();
        let config_path = dir.path().join("config.toml");
        let paths = Paths {
            config: config_path.clone(),
            state: dir.path().join("state.json"),
            log: dir.path().join("daemon.log"),
        };
        let mut cfg = Config::initial(true);
        cfg.schedules = vec![
            Schedule { name: "夜间熄灯".into(), action: Action::Off, at: "23:30".into(), days: Day::ALL.to_vec(), enabled: true, targets: Vec::new() },
            Schedule { name: "清晨亮灯".into(), action: Action::On, at: "07:00".into(), days: Day::ALL.to_vec(), enabled: true, targets: Vec::new() },
        ];
        cfg.save(&config_path).unwrap();
        let mut core = Core::new(paths, cfg).unwrap();
        // 把核心置于确定性的测试时间线：以 2026-12-25 22:00 重新做启动同步。
        core.persisted = PersistedState::default();
        core.applied_spec = None;
        core.logs.clear();
        core.reconcile_at(at("2026-12-25 22:00"), true, true);
        (dir, core)
    }

    #[test]
    fn hide_tray_icon_setting_persists_and_does_not_change_lighting() {
        let (_dir, mut core) = setup();
        let lights_before = core.persisted.lights_on;
        assert!(!core.hide_tray_icon());
        assert_eq!(core.status_json(at("2026-12-25 22:00"))["hide_tray_icon"], false);
        core.set_hide_tray_icon_at(true, at("2026-12-25 22:01")).unwrap();
        assert!(core.hide_tray_icon());
        assert_eq!(core.status_json(at("2026-12-25 22:01"))["hide_tray_icon"], true);
        let reloaded = crate::config::Config::load(&core.paths.config).unwrap();
        assert!(reloaded.ui.hide_tray_icon);
        assert_eq!(core.persisted.lights_on, lights_before);
        assert!(core.logs.iter().any(|l| l.message.contains("已隐藏系统托盘图标")));
        core.set_hide_tray_icon_at(false, at("2026-12-25 22:02")).unwrap();
        assert!(!core.hide_tray_icon());
        let reloaded = crate::config::Config::load(&core.paths.config).unwrap();
        assert!(!reloaded.ui.hide_tray_icon);
        assert!(core.logs.iter().any(|l| l.message.contains("已恢复显示系统托盘图标")));
    }

    #[test]
    fn default_daily_rules_auto_on_and_off_including_manual_override_until_next_timer() {
        let (_dir, mut core) = setup();
        assert!(core.persisted.lights_on);
        assert_eq!(core.persisted.override_state, None);
        let s = core.status_json(at("2026-12-25 22:00"));
        assert_eq!(s["mode"], "auto");
        assert_eq!(s["next_event"]["at"], "2026-12-25 23:30");
        assert!(s["backend"]["ok"].as_bool().unwrap());

        // 22:05 手动熄灭：应进入手动接管，并一直保持到 23:30 的定时熄灯点。
        core.set_power_at(false, at("2026-12-25 22:05"));
        assert!(!core.persisted.lights_on);
        assert_eq!(core.persisted.override_state, Some(false));
        assert_eq!(core.status_json(at("2026-12-25 22:05"))["mode"], "manual");
        core.reconcile_at(at("2026-12-25 23:00"), false, false);
        assert!(!core.persisted.lights_on);
        assert_eq!(core.persisted.override_state, Some(false));

        // 23:30 定时点到达：清除接管，自动模式继续熄灯。
        core.reconcile_at(at("2026-12-25 23:30"), false, false);
        assert!(!core.persisted.lights_on);
        assert_eq!(core.persisted.override_state, None);
        assert!(core.logs.iter().any(|l| l.message.contains("定时任务「夜间熄灯」触发")));

        // 凌晨 02:00 手动点亮：手动接管，直到 07:00 定时点亮；定时点后自动模式恢复（仍点亮）。
        core.set_power_at(true, at("2026-12-26 02:00"));
        assert!(core.persisted.lights_on);
        assert_eq!(core.persisted.override_state, Some(true));
        core.reconcile_at(at("2026-12-26 02:05"), false, false);
        assert!(core.persisted.lights_on);
        assert_eq!(core.persisted.override_state, Some(true));
        core.reconcile_at(at("2026-12-26 07:00"), false, false);
        assert!(core.persisted.lights_on);
        assert_eq!(core.persisted.override_state, None);
        assert!(core.logs.iter().any(|l| l.message.contains("结束手动接管")));
    }

    #[test]
    fn manual_override_with_same_target_as_auto_does_not_enter_manual_mode() {
        let (_dir, mut core) = setup();
        // 自动目标为点亮时，手动点亮相当于保持自动。
        core.set_power_at(true, at("2026-12-25 22:10"));
        assert!(core.persisted.lights_on);
        assert_eq!(core.persisted.override_state, None);
        // 自动目标为熄灭时，手动熄灭也是自动。
        core.reconcile_at(at("2026-12-25 23:35"), false, false);
        core.set_power_at(false, at("2026-12-25 23:40"));
        assert_eq!(core.persisted.override_state, None);
    }

    #[test]
    fn toggle_uses_last_applied_state() {
        let (_dir, mut core) = setup();
        core.toggle_at(at("2026-12-25 22:10"));
        assert!(!core.persisted.lights_on);
        assert_eq!(core.persisted.override_state, Some(false));
        core.toggle_at(at("2026-12-25 22:11"));
        assert!(core.persisted.lights_on);
        assert_eq!(core.persisted.override_state, None);
    }

    #[test]
    fn clear_override_returns_to_auto_target() {
        let (_dir, mut core) = setup();
        core.set_power_at(false, at("2026-12-25 22:05"));
        assert_eq!(core.persisted.override_state, Some(false));
        core.clear_override_at(at("2026-12-25 22:06"));
        assert_eq!(core.persisted.override_state, None);
        assert!(core.persisted.lights_on, "auto target at 22:06 is on");
        assert_eq!(core.status_json(at("2026-12-25 22:06"))["mode"], "auto");
    }

    #[test]
    fn adding_a_rule_does_not_clobber_manual_override_when_latest_event_is_unchanged() {
        let (_dir, mut core) = setup();
        // 23:35 自动熄灭后，凌晨 02:00 手动点亮。
        core.reconcile_at(at("2026-12-25 23:35"), false, false);
        core.set_power_at(true, at("2026-12-26 02:00"));
        assert_eq!(core.persisted.override_state, Some(true));
        // 新增一条每天 12:00 熄灭的规则：最近一次定时点仍是昨天 23:30 的熄灭，因此手动接管保留。
        let added = core
            .add_schedule_at(
                ScheduleDraft { name: "午休熄灯".into(), action: Action::Off, at: "12:00".into(), days: Day::ALL.to_vec(), enabled: true, targets: Vec::new() },
                at("2026-12-26 02:05"),
            )
            .unwrap();
        assert_eq!(added.at, "12:00");
        assert_eq!(core.persisted.override_state, Some(true));
        assert!(core.persisted.lights_on);
        // 到了 07:00，旧的清晨亮灯触发，接管结束并保持自动点亮。
        core.reconcile_at(at("2026-12-26 07:00"), false, false);
        assert_eq!(core.persisted.override_state, None);
        assert!(core.persisted.lights_on);
        // 12:00 新规则触发后自动熄灭。
        core.reconcile_at(at("2026-12-26 12:00"), false, false);
        assert!(!core.persisted.lights_on);
        assert_eq!(core.status_json(at("2026-12-26 12:00"))["current_event"]["name"], "午休熄灯");
        // 配置文件确实已写入新规则。
        let saved = Config::load(&core.paths.config).unwrap();
        assert_eq!(saved.schedules.len(), 3);
        assert_eq!(saved.schedules[2].name, "午休熄灯");
    }

    #[test]
    fn adding_duplicate_or_invalid_schedule_is_rejected_without_side_effects() {
        let (_dir, mut core) = setup();
        let before = core.config.clone();
        let dup = core.add_schedule_at(
            ScheduleDraft { name: "夜间熄灯".into(), action: Action::On, at: "08:00".into(), days: Day::ALL.to_vec(), enabled: true, targets: Vec::new() },
            at("2026-12-25 22:00"),
        );
        assert!(dup.unwrap_err().contains("同名"));
        let bad = core.add_schedule_at(
            ScheduleDraft { name: "坏时间".into(), action: Action::Off, at: "25:99".into(), days: Day::ALL.to_vec(), enabled: true, targets: Vec::new() },
            at("2026-12-25 22:00"),
        );
        assert!(bad.is_err());
        let empty = core.add_schedule_at(
            ScheduleDraft { name: "没有星期".into(), action: Action::Off, at: "08:00".into(), days: vec![], enabled: true, targets: Vec::new() },
            at("2026-12-25 22:00"),
        );
        assert!(empty.is_err());
        assert_eq!(core.config, before);
    }

    #[test]
    fn disable_remove_enable_schedules_work() {
        let (_dir, mut core) = setup();
        // 停用夜间熄灯 -> 最近定时点变成当天清晨亮灯 -> 自动点亮。
        core.reconcile_at(at("2026-12-25 23:35"), false, false);
        assert!(!core.persisted.lights_on);
        core.set_schedule_enabled_at(0, false, at("2026-12-25 23:40")).unwrap();
        assert!(core.persisted.lights_on, "without the off rule the latest enabled event is the morning on");
        assert!(!core.config.schedules[0].enabled);
        // 手动熄灭后删除剩余规则：规则编辑不会结束手动接管，灯保持熄灭。
        core.set_power_at(false, at("2026-12-25 23:45"));
        let removed = core.remove_schedule_at(1, at("2026-12-25 23:46")).unwrap();
        assert_eq!(removed.name, "清晨亮灯");
        assert!(!core.persisted.lights_on, "rule edits must not clear a manual override");
        assert_eq!(core.persisted.override_state, Some(false));
        let saved = Config::load(&core.paths.config).unwrap();
        assert_eq!(saved.schedules.len(), 1);
        assert!(!saved.schedules[0].enabled);
        // 显式恢复自动模式后，没有启用规则 -> 默认点亮。
        core.clear_override_at(at("2026-12-25 23:47"));
        assert_eq!(core.persisted.override_state, None);
        assert!(core.persisted.lights_on);
        // 越界删除给出友好错误。
        assert!(core.remove_schedule_at(9, at("2026-12-25 23:46")).is_err());
    }

    #[test]
    fn adding_a_rule_that_becomes_latest_does_not_flip_a_manual_off() {
        let (_dir, mut core) = setup();
        // 清空默认规则，自动模式默认点亮。
        core.remove_schedule_at(1, at("2026-12-25 22:01")).unwrap();
        core.remove_schedule_at(0, at("2026-12-25 22:02")).unwrap();
        core.set_power_at(false, at("2026-12-25 22:05"));
        assert_eq!(core.persisted.override_state, Some(false));
        assert!(!core.persisted.lights_on);

        // 22:05 新增一条每天 12:00 点亮的规则：它成为「最近定时点」（今天 12:00 已过），
        // 但这是规则编辑，不是时间流逝触发的定时点，因此不能清掉手动接管、不能把灯点亮。
        core.add_schedule_at(
            ScheduleDraft { name: "午间亮灯".into(), action: Action::On, at: "12:00".into(), days: Day::ALL.to_vec(), enabled: true, targets: Vec::new() },
            at("2026-12-25 22:05"),
        )
        .unwrap();
        assert_eq!(core.persisted.override_state, Some(false));
        assert!(!core.persisted.lights_on, "adding an already-past rule must not flip the lights");
        // 到第二天 12:00 定时点真正到达，才结束手动接管并点亮。
        core.reconcile_at(at("2026-12-26 12:00"), false, false);
        assert_eq!(core.persisted.override_state, None);
        assert!(core.persisted.lights_on);
        assert!(core.logs.iter().any(|l| l.message.contains("定时任务「午间亮灯」触发")));
    }

    #[test]
    fn brightness_and_color_are_persisted_and_validated() {
        let (_dir, mut core) = setup();
        core.set_brightness_at(42, at("2026-12-25 22:10")).unwrap();
        assert_eq!(core.config.lighting.brightness, 42);
        assert_eq!(Config::load(&core.paths.config).unwrap().lighting.brightness, 42);
        assert!(core.set_brightness_at(0, at("2026-12-25 22:10")).is_err());
        assert!(core.set_brightness_at(101, at("2026-12-25 22:10")).is_err());
        core.set_color_at("#ff8800", at("2026-12-25 22:11")).unwrap();
        assert_eq!(core.config.lighting.color, "#FF8800");
        assert_eq!(Config::load(&core.paths.config).unwrap().lighting.color, "#FF8800");
        assert!(core.set_color_at("orange", at("2026-12-25 22:11")).is_err());
        let status = core.status_json(at("2026-12-25 22:11"));
        assert_eq!(status["brightness"], 42);
        assert_eq!(status["color"], "#FF8800");
    }

    #[test]
    fn colors_changed_while_off_do_not_trigger_reapply_but_next_on_uses_them() {
        let (_dir, mut core) = setup();
        core.reconcile_at(at("2026-12-25 23:35"), false, false);
        assert!(!core.persisted.lights_on);
        let old_spec = core.applied_spec.clone().unwrap();
        core.set_color_at("#00FF00", at("2026-12-25 23:40")).unwrap();
        core.set_brightness_at(30, at("2026-12-25 23:41")).unwrap();
        assert_eq!(core.applied_spec.as_ref().unwrap(), &old_spec, "off spec ignores color/brightness");
        core.reconcile_at(at("2026-12-26 07:00"), false, false);
        assert!(core.persisted.lights_on);
        let frame = core.backend.apply(&LightFrame { on: true, color: core.config.lighting.rgb(), brightness: 30, device_power: Vec::new() }).unwrap();
        assert_eq!(frame.leds_updated, 24 + 48);
        assert_eq!(core.applied_spec.as_ref().unwrap().brightness, 30);
        assert_eq!(core.applied_spec.as_ref().unwrap().color.hex(), "#00FF00");
    }

    #[test]
    fn config_hot_reload_accepts_valid_file_and_ignores_invalid_file_until_fixed() {
        let (_dir, mut core) = setup();
        // 将磁盘配置改成只保留一条 08:00 熄灭的规则。
        let mut cfg = Config::load(&core.paths.config).unwrap();
        cfg.schedules = vec![Schedule { name: "早八熄灯".into(), action: Action::Off, at: "08:00".into(), days: Day::ALL.to_vec(), enabled: true, targets: Vec::new() }];
        cfg.save(&core.paths.config).unwrap();
        core.tick();
        // 新内容第一次出现只登记候选哈希，连续第二次读到相同内容才采纳。
        assert_eq!(core.config.schedules.len(), 2, "first read is only a stabilization pass");
        core.tick();
        assert_eq!(core.config.schedules.len(), 1);
        assert_eq!(core.config.schedules[0].name, "早八熄灯");
        assert!(core.logs.iter().any(|l| l.message.contains("已热重载")));

        // 被清空成 0 字节（非原子保存的瞬时状态）必须当作无效内容，不能回退成默认配置。
        fs::write(&core.paths.config, "").unwrap();
        core.tick();
        core.tick();
        core.tick();
        assert_eq!(core.config.schedules[0].name, "早八熄灯", "empty file must not replace the valid config");
        assert!(core.logs.iter().any(|l| l.message.contains("为空或仅含空白")));

        // 写入非法 TOML：应保留旧配置且只记录一次错误。
        fs::write(&core.paths.config, "this is not toml = [").unwrap();
        core.tick();
        core.tick();
        core.tick();
        assert_eq!(core.config.schedules[0].name, "早八熄灯");
        let errors = core.logs.iter().filter(|l| l.message.contains("热重载失败")).count();
        assert_eq!(errors, 1);

        // 修复后应自动恢复热重载。
        let mut fixed = Config::initial(true);
        fixed.schedules = vec![Schedule { name: "修复后的规则".into(), action: Action::On, at: "09:00".into(), days: Day::ALL.to_vec(), enabled: true, targets: Vec::new() }];
        fixed.save(&core.paths.config).unwrap();
        core.tick();
        core.tick();
        assert_eq!(core.config.schedules[0].name, "修复后的规则");
    }

    #[test]
    fn state_roundtrip_and_status_shape() {
        let (_dir, mut core) = setup();
        core.set_power_at(false, at("2026-12-25 22:05"));
        let saved = fs::read_to_string(&core.paths.state).unwrap();
        let parsed: PersistedState = serde_json::from_str(&saved).unwrap();
        assert_eq!(parsed.override_state, Some(false));
        assert!(!parsed.lights_on);
        assert_eq!(parsed.updated_at.as_deref(), Some("2026-12-25 22:05:00"));
        let status = core.status_json(at("2026-12-25 22:05"));
        for key in ["on", "brightness", "color", "mode", "next_event", "schedules", "backend", "devices", "logs", "paths"] {
            assert!(status.get(key).is_some(), "status missing {key}");
        }
        assert_eq!(status["mode"], "manual");
        assert_eq!(status["override"], "off");
        assert_eq!(status["desired_on"], false);
        assert!(status["in_sync"].as_bool().unwrap(), "manual off was applied successfully");
    }

    #[test]
    fn per_device_takeover_and_custom_scheme_persist_without_restarting_backend() {
        let (_dir, mut core) = setup();
        let status = core.status_json(at("2026-12-25 22:10"));
        let devices = status["devices"].as_array().unwrap();
        assert_eq!(devices.len(), 3);
        assert_eq!(devices.iter().filter(|d| d["selected"] == true).count(), 2, "默认只接管主板与机箱风扇");
        let ram = devices.iter().find(|d| d["kind"] == "内存").unwrap();
        assert_eq!(ram["selected"], false);
        assert_eq!(ram["scheme"], "inherit");

        // 在软件里单独接管内存条，默认方案先跟随全局。
        core.set_device_enabled_at("演示内存条 · RGB", true, at("2026-12-25 22:11")).unwrap();
        let status = core.status_json(at("2026-12-25 22:11"));
        let ram = status["devices"].as_array().unwrap().iter().find(|d| d["kind"] == "内存").unwrap().clone();
        assert_eq!(ram["selected"], true);
        assert_eq!(ram["scheme"], "inherit");
        assert!(core.persisted.lights_on);
        assert!(status["in_sync"].as_bool().unwrap());

        // 给内存条单独设置暖橙 55%，不应影响全局颜色/亮度或其它设备。
        core.set_device_scheme_at("演示内存条 · RGB", DeviceSchemeMode::Custom, Some("#FF8800"), Some(55), at("2026-12-25 22:12")).unwrap();
        let status = core.status_json(at("2026-12-25 22:12"));
        let ram = status["devices"].as_array().unwrap().iter().find(|d| d["kind"] == "内存").unwrap().clone();
        assert_eq!(ram["selected"], true);
        assert_eq!(ram["scheme"], "custom");
        assert_eq!(ram["scheme_color"], "#FF8800");
        assert_eq!(ram["scheme_brightness"], 55);
        assert_eq!(core.config.lighting.color, "#4FC3F7");
        assert_eq!(core.config.lighting.brightness, 80);
        let mb = status["devices"].as_array().unwrap().iter().find(|d| d["kind"] == "主板").unwrap();
        assert_eq!(mb["scheme"], "inherit");
        // 配置已落盘且能重新加载。
        let saved = Config::load(&core.paths.config).unwrap();
        let saved_ram = saved.backend.device_settings.iter().find(|s| s.key == "演示内存条 · RGB").unwrap();
        assert_eq!(saved_ram.enabled, Some(true));
        assert_eq!(saved_ram.mode, DeviceSchemeMode::Custom);
        assert_eq!(saved_ram.color, "#FF8800");
        assert_eq!(saved_ram.brightness, 55);
        // 只重建后端对象，没有切换/重启 OpenRGB 后端。
        let log_text: Vec<String> = status["logs"].as_array().unwrap().iter().filter_map(|l| l["message"].as_str()).map(|s| s.to_string()).collect();
        assert!(log_text.iter().any(|l| l.contains("设备接管范围/独立灯光方案已更新")));
        assert!(!log_text.iter().any(|l| l.contains("切换灯光后端")));

        // 切换为保持熄灭，再取消接管默认选中的机箱风扇。
        core.set_device_scheme_at("演示内存条 · RGB", DeviceSchemeMode::Off, None, None, at("2026-12-25 22:13")).unwrap();
        core.set_device_enabled_at("演示机箱风扇 ×3", false, at("2026-12-25 22:14")).unwrap();
        let status = core.status_json(at("2026-12-25 22:14"));
        let arr = status["devices"].as_array().unwrap();
        let ram = arr.iter().find(|d| d["kind"] == "内存").unwrap();
        assert_eq!(ram["scheme"], "off");
        let fan = arr.iter().find(|d| d["kind"] == "机箱风扇").unwrap();
        assert_eq!(fan["selected"], false);
        assert!(status["in_sync"].as_bool().unwrap());
    }

    #[test]
    fn targeted_schedules_edit_rules_and_manual_override_behave_consistently() {
        let (_dir, mut core) = setup();
        // 22:10 添加只针对机箱风扇的 22:30 熄灯规则。
        let draft = ScheduleDraft {
            name: "关风扇".into(),
            action: Action::Off,
            at: "22:30".into(),
            days: Day::ALL.to_vec(),
            enabled: true,
            targets: vec!["演示机箱风扇 ×3".into()],
        };
        let added = core.add_schedule_at(draft, at("2026-12-25 22:10")).unwrap();
        assert_eq!(added.targets, vec!["演示机箱风扇 ×3".to_string()]);
        // 未到点前其他设备不受影响。
        let s = core.status_json(at("2026-12-25 22:20"));
        assert_eq!(s["on"], true);
        assert!(s["in_sync"].as_bool().unwrap());
        // 到 22:30（真实到点窗口内）：定向规则触发，风扇熄灭，主板仍亮。
        core.reconcile_at(at("2026-12-25 22:30"), false, false);
        let s = core.status_json(at("2026-12-25 22:31"));
        assert_eq!(s["mode"], "auto");
        assert_eq!(s["on"], true, "主板仍点亮，所以汇总 on 为 true");
        assert_eq!(s["desired_on"], true);
        assert!(s["in_sync"].as_bool().unwrap(), "混合开关计划应已成功写入");
        let arr = s["devices"].as_array().unwrap();
        let fan = arr.iter().find(|d| d["kind"] == "机箱风扇").unwrap();
        assert_eq!(fan["auto_on"], false);
        assert_eq!(fan["desired_on"], false);
        let mb = arr.iter().find(|d| d["kind"] == "主板").unwrap();
        assert_eq!(mb["auto_on"], true);
        assert_eq!(mb["desired_on"], true);
        let logs: Vec<String> = s["logs"].as_array().unwrap().iter().filter_map(|l| l["message"].as_str()).map(|m| m.to_string()).collect();
        assert!(logs.iter().any(|l| l.contains("定时任务「关风扇」触发：熄灭")), "{logs:?}");
        assert!(logs.iter().any(|l| l.contains("按设备定时目标：演示机箱风扇 ×3 保持熄灭")), "{logs:?}");
        // 编辑已有规则：改名为关主板，并改 targets 为主板；未到点不算触发，自动目标随之改变。
        let edited = ScheduleDraft {
            name: "关主板".into(),
            action: Action::Off,
            at: "22:30".into(),
            days: Day::ALL.to_vec(),
            enabled: true,
            targets: vec!["演示主板 · Aura Addressable".into()],
        };
        let updated = core.update_schedule_at(2, edited, at("2026-12-25 22:32")).unwrap();
        assert_eq!(updated.name, "关主板");
        let s = core.status_json(at("2026-12-25 22:32"));
        assert_eq!(s["mode"], "auto");
        assert_eq!(s["on"], true, "风扇恢复自动点亮");
        assert!(s["in_sync"].as_bool().unwrap());
        let arr = s["devices"].as_array().unwrap();
        assert_eq!(arr.iter().find(|d| d["kind"] == "机箱风扇").unwrap()["desired_on"], true);
        assert_eq!(arr.iter().find(|d| d["kind"] == "主板").unwrap()["desired_on"], false);
        let saved = Config::load(&core.paths.config).unwrap();
        assert_eq!(saved.schedules[2].name, "关主板");
        assert_eq!(saved.schedules[2].targets, vec!["演示主板 · Aura Addressable".to_string()]);
        let sched_json = s["schedules"].as_array().unwrap();
        assert_eq!(sched_json[2]["targets"][0], "演示主板 · Aura Addressable");
        // 手动关灯覆盖所有设备并进入手动接管。
        core.set_power_at(false, at("2026-12-25 22:33"));
        let s = core.status_json(at("2026-12-25 22:33"));
        assert_eq!(s["mode"], "manual");
        assert_eq!(s["override"], "off");
        assert_eq!(s["on"], false);
        assert_eq!(s["devices"].as_array().unwrap().iter().filter(|d| d["selected"] == true).count(), 2);
        assert!(s["devices"].as_array().unwrap().iter().filter(|d| d["selected"] == true).all(|d| d["desired_on"] == false));
        assert!(s["in_sync"].as_bool().unwrap());
        // 手动接管期间再编辑规则：不清除手动接管，也不按新规则立即改灯。
        let edit_while_manual = ScheduleDraft {
            name: "定时关风扇".into(),
            action: Action::Off,
            at: "22:30".into(),
            days: Day::ALL.to_vec(),
            enabled: true,
            targets: vec!["演示机箱风扇 ×3".into()],
        };
        core.update_schedule_at(2, edit_while_manual, at("2026-12-25 22:34")).unwrap();
        let s = core.status_json(at("2026-12-25 22:34"));
        assert_eq!(s["mode"], "manual");
        assert_eq!(s["override"], "off");
        assert!(s["in_sync"].as_bool().unwrap());
        // 恢复自动：主板亮、风扇按定向规则保持熄灭。
        core.clear_override_at(at("2026-12-25 22:35"));
        let s = core.status_json(at("2026-12-25 22:35"));
        assert_eq!(s["mode"], "auto");
        assert_eq!(s["on"], true);
        assert!(s["in_sync"].as_bool().unwrap());
        let arr = s["devices"].as_array().unwrap();
        assert_eq!(arr.iter().find(|d| d["kind"] == "机箱风扇").unwrap()["desired_on"], false);
        assert_eq!(arr.iter().find(|d| d["kind"] == "主板").unwrap()["desired_on"], true);
        // 重名校验：编辑成其他规则已有的名字会被拒绝，且原规则不变。
        let dup = ScheduleDraft {
            name: "夜间熄灯".into(),
            action: Action::Off,
            at: "22:30".into(),
            days: Day::ALL.to_vec(),
            enabled: true,
            targets: vec![],
        };
        assert!(core.update_schedule_at(2, dup, at("2026-12-25 22:36")).unwrap_err().contains("同名"));
        assert_eq!(core.config.schedules[2].name, "定时关风扇");
        assert!(core.update_schedule_at(99, ScheduleDraft { name: "x".into(), action: Action::On, at: "08:00".into(), days: Day::ALL.to_vec(), enabled: true, targets: vec![] }, at("2026-12-25 22:36")).is_err());
    }
}
