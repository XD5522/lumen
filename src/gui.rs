//! Lumen 原生桌面界面：eframe/egui 自绘的 WinUI / Fluent 风格窗口 + 系统托盘。
//!
//! 设计要点：
//! - 完全原生窗口，不启动浏览器、不使用 WebView/HTML；直接读写与 300ms 调度线程共享的 Arc<Mutex<Core>>。
//! - 所有对 Core 的访问都在锁内完成并立即释放；界面只持有克隆出来的只读 Snapshot。
//! - 关闭窗口 X = 收进系统托盘通知区（任务栏和 Alt+Tab 都不再显示，托盘图标保留）；任务栏「—」按钮 = 普通最小化；只有托盘「退出」或 GuiSignals::quit_requested() 才真正退出。
//! - 托盘菜单/图标事件与 GuiSignals 由后台线程轮询处理；即使窗口隐藏后不再重绘，托盘操作仍然生效。
//! - 后端切换/刷新等可能耗时数秒的操作放到后台线程，期间界面保持响应（不阻塞等 Core 锁）。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, NaiveDate, NaiveDateTime};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Layout,
    Margin, Response, RichText, Sense, Stroke, StrokeKind, TextStyle, Theme, Ui, ViewportCommand, vec2,
};
use lumen::config::DeviceSchemeMode;
use lumen::core::{Core, ScheduleDraft};
use lumen::guictl::GuiSignals;
use lumen::schedule::{Action, Day};
use serde::Deserialize;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

const APP_TITLE: &str = "Lumen · 机箱灯光管家";
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const FAMILY_BOLD: &str = "lumen-bold";
const TRAY_SHOW: &str = "lumen.show";
const TRAY_ON: &str = "lumen.on";
const TRAY_OFF: &str = "lumen.off";
const TRAY_AUTO: &str = "lumen.auto";
const TRAY_QUIT: &str = "lumen.quit";

/// 颜色预设（十六进制, 中文名）。
const COLOR_PRESETS: [(&str, &str); 9] = [
    ("#005FB8", "蓝"),
    ("#00B7C3", "青"),
    ("#00CC6A", "绿"),
    ("#FFB900", "琥珀"),
    ("#FF7A00", "橙"),
    ("#E81123", "红"),
    ("#E3008C", "玫红"),
    ("#8764B8", "紫"),
    ("#FFE9C7", "暖白"),
];

const DAY_CHARS: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];

// ===========================================================================
// 入口
// ===========================================================================

/// 启动 Lumen 桌面窗口。minimized=true 时启动后只显示托盘图标（托盘创建失败会回退为显示窗口）。
/// 正常返回（用户从托盘或 API 退出）前会调用 signals.request_quit() 通知后台调度/API 线程收尾。
pub fn run(core: Arc<Mutex<Core>>, signals: GuiSignals, port: u16, minimized: bool) -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_TITLE)
            .with_inner_size([1080.0, 720.0])
            .with_min_inner_size([900.0, 600.0])
            .with_icon(egui::IconData { rgba: make_icon_rgba(64), width: 64, height: 64 })
            .with_app_id("lumen")
            // 始终先以普通窗口创建：以 --minimized 启动时在首帧改为“最小化 + 工具窗口”驻留托盘。
            // 实测直接隐藏窗口（ViewportCommand::Visible(false) 或原生 SW_HIDE）会让 wgpu/DX12 空转吃满一个核；
            // 最小化窗口则 CPU 空闲，配合 WS_EX_TOOLWINDOW 同样不在任务栏留下按钮。
            .with_visible(true),
        centered: true,
        vsync: true,
        persist_window: false,
        ..Default::default()
    };
    let app_signals = signals.clone();
    let result = eframe::run_native(
        APP_TITLE,
        options,
        Box::new(move |cc| {
            let app = LumenApp::new(cc, core, app_signals, port, minimized)
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
            Ok(Box::new(app) as Box<dyn eframe::App>)
        }),
    );
    // 无论正常退出还是窗口启动失败，都通知后台守护线程收尾，避免留下看不见的常驻线程。
    signals.request_quit();
    result.map_err(|err| format!("启动桌面窗口失败：{err}"))
}

// ===========================================================================
// Core 状态快照（只读展示）
// ===========================================================================

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Snapshot {
    version: String,
    pid: u32,
    port: u16,
    uptime_seconds: i64,
    on: bool,
    desired_on: bool,
    in_sync: bool,
    brightness: u8,
    color: String,
    mode: String,
    auto_on: bool,
    next_event: Option<MomentSnap>,
    schedules: Vec<ScheduleSnap>,
    backend: BackendSnap,
    devices: Vec<DeviceSnap>,
    logs: Vec<LogSnap>,
    paths: PathsSnap,
    /// 是否隐藏系统托盘图标（来自 config [ui] hide_tray_icon；仅影响托盘图标显示，不影响后台运行）。
    #[serde(default)]
    hide_tray_icon: bool,
    /// 是否已启用开始菜单快捷方式（来自 config [ui] start_menu_shortcut；热重载/CLI 变更后随快照自动同步开关）。
    #[serde(default)]
    start_menu_shortcut: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct MomentSnap {
    index: usize,
    name: String,
    action: String,
    action_label: String,
    at: String,
    date: String,
    time: String,
    in_seconds: i64,
    /// 规则适用设备（空 = 全部受接管设备）。
    #[serde(default)]
    targets: Vec<String>,
    /// 后端生成的适用范围摘要（全部设备 / 设备名 / … 等 N 台设备）。
    #[serde(default)]
    targets_label: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ScheduleSnap {
    index: usize,
    name: String,
    action: String,
    action_label: String,
    at: String,
    days_label: String,
    enabled: bool,
    is_next: bool,
    /// 触发星期（"mon".."sun"），编辑规则时回填表单。
    #[serde(default)]
    days: Vec<String>,
    /// 规则适用设备（空 = 全部受接管设备）。
    #[serde(default)]
    targets: Vec<String>,
    /// 后端生成的适用范围摘要。
    #[serde(default)]
    targets_label: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct BackendSnap {
    kind: String,
    label: String,
    endpoint: String,
    ok: bool,
    error: Option<String>,
    mock: bool,
    device_count: usize,
    selected_device_count: usize,
    led_count: usize,
    managed: bool,
    managed_pid: Option<u32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct DeviceSnap {
    name: String,
    vendor: String,
    kind: String,
    leds: usize,
    selected: bool,
    /// 有效方案：inherit（跟随全局）/ custom（独立颜色亮度）/ off（保持熄灭）。
    #[serde(default)]
    scheme: String,
    /// 仅 custom 时存在：独立颜色 #RRGGBB。
    #[serde(default)]
    scheme_color: Option<String>,
    /// 仅 custom 时存在：独立亮度 1..=100。
    #[serde(default)]
    scheme_brightness: Option<u8>,
    /// 仅 selected=true 的设备存在：按定时规则这台设备当前自动应亮/应灭。
    #[serde(default)]
    auto_on: Option<bool>,
    /// 仅 selected=true 的设备存在：考虑手动接管后这台设备实际应亮/应灭。
    #[serde(default)]
    desired_on: Option<bool>,
}

/// 一台已接管设备的本地编辑草稿（实时轮询不会覆盖正在编辑的内容）。
#[derive(Clone)]
struct DeviceDraft {
    /// 分段按钮当前显示的选择；可能处于尚未应用的「自定义」待提交状态。
    selected_mode: DeviceSchemeMode,
    /// #RRGGBB 文本草稿（可能暂时非法，应用时再校验）。
    color_input: String,
    /// 亮度草稿（1..=100）。
    brightness: u8,
    /// 用户是否已进入编辑/有待应用修改；为 true 时轮询同步不会用 Core 值覆盖草稿。
    dirty: bool,
    /// 最近一次与 Core 同步时的 (scheme, color, brightness)，用于发现外部变化。
    seed: (String, String, u8),
    /// 卡片内的校验/应用错误。
    error: Option<String>,
    /// 该设备的调色盘是否展开（与草稿一起保留，不因轮询刷新而收起）。
    wheel_open: bool,
    /// 调色盘本地状态（色轮 HSV + 上次同步的十六进制值）。
    wheel: WheelState,
}

fn scheme_mode(value: &str) -> DeviceSchemeMode {
    match value.trim().to_ascii_lowercase().as_str() {
        "custom" => DeviceSchemeMode::Custom,
        "off" => DeviceSchemeMode::Off,
        _ => DeviceSchemeMode::Inherit,
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct LogSnap {
    time: String,
    message: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct PathsSnap {
    config: String,
    #[allow(dead_code)]
    state: String,
    #[allow(dead_code)]
    log: String,
}

fn lock_core(core: &Arc<Mutex<Core>>) -> MutexGuard<'_, Core> {
    // 即使后台线程曾 panic 导致锁中毒，也继续使用内部状态，绝不让界面崩溃。
    core.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 取一份只读状态快照；锁只在读取 JSON 的瞬间持有，绝不在绘制/调用其它 Core 方法时持锁。
fn read_snapshot(core: &Arc<Mutex<Core>>) -> Result<Snapshot, String> {
    let now = Local::now();
    let value = {
        let core = lock_core(core);
        core.status_json(now)
    };
    serde_json::from_value(value).map_err(|err| format!("解析运行状态失败：{err}"))
}

// ===========================================================================
// 配色（WinUI 3 / Fluent：浅色 #F3F3F3 + #FFFFFF + #005FB8；深色 #202020 + #2B2B2B + #60CDFF）
// ===========================================================================

fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb(((hex >> 16) & 0xFF) as u8, ((hex >> 8) & 0xFF) as u8, (hex & 0xFF) as u8)
}

fn fade(color: Color32, factor: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), (color.a() as f32 * factor.clamp(0.0, 1.0)).round() as u8)
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

#[derive(Clone, Copy)]
struct Palette {
    #[allow(dead_code)]
    dark: bool,
    bg: Color32,
    card: Color32,
    card_border: Color32,
    divider: Color32,
    text: Color32,
    text_secondary: Color32,
    text_tertiary: Color32,
    accent: Color32,
    accent_hover: Color32,
    accent_pressed: Color32,
    on_accent: Color32,
    accent_soft: Color32,
    subtle: Color32,
    subtle_hover: Color32,
    control: Color32,
    control_hover: Color32,
    control_pressed: Color32,
    control_border: Color32,
    control_border_hover: Color32,
    row_hover: Color32,
    nav_hover: Color32,
    nav_selected: Color32,
    success: Color32,
    success_bg: Color32,
    warning: Color32,
    warning_bg: Color32,
    danger: Color32,
    danger_bg: Color32,
    info: Color32,
    info_bg: Color32,
    switch_off_border: Color32,
    switch_off_knob: Color32,
    off_fill: Color32,
    off_ring: Color32,
}

impl Palette {
    fn new(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                bg: rgb(0x202020),
                card: rgb(0x2B2B2B),
                card_border: rgb(0x3B3B3B),
                divider: rgb(0x363636),
                text: rgb(0xFFFFFF),
                text_secondary: rgb(0xC7C7C7),
                text_tertiary: rgb(0x9B9B9B),
                accent: rgb(0x60CDFF),
                accent_hover: rgb(0x79D6FF),
                accent_pressed: rgb(0x4FBBE8),
                on_accent: rgb(0x0B0B0B),
                accent_soft: Color32::from_rgba_unmultiplied(96, 205, 255, 26),
                subtle: rgb(0x343434),
                subtle_hover: rgb(0x3D3D3D),
                control: rgb(0x323232),
                control_hover: rgb(0x3C3C3C),
                control_pressed: rgb(0x464646),
                control_border: rgb(0x4B4B4B),
                control_border_hover: rgb(0x6A6A6A),
                row_hover: rgb(0x333333),
                nav_hover: rgb(0x2A2A2A),
                nav_selected: rgb(0x333333),
                success: rgb(0x6CCB5F),
                success_bg: rgb(0x2E3B20),
                warning: rgb(0xFCE100),
                warning_bg: rgb(0x463B16),
                danger: rgb(0xFF99A4),
                danger_bg: rgb(0x442726),
                info: rgb(0x60CDFF),
                info_bg: rgb(0x1F3340),
                switch_off_border: rgb(0xB0B0B0),
                switch_off_knob: rgb(0xC7C7C7),
                off_fill: rgb(0x3A3A3A),
                off_ring: rgb(0x4A4A4A),
            }
        } else {
            Self {
                dark,
                bg: rgb(0xF3F3F3),
                card: rgb(0xFFFFFF),
                card_border: rgb(0xE3E3E3),
                divider: rgb(0xEDEDED),
                text: rgb(0x1A1A1A),
                text_secondary: rgb(0x5B5B5B),
                text_tertiary: rgb(0x8A8A8A),
                accent: rgb(0x005FB8),
                accent_hover: rgb(0x1B70C4),
                accent_pressed: rgb(0x004E99),
                on_accent: rgb(0xFFFFFF),
                accent_soft: Color32::from_rgba_unmultiplied(0, 95, 184, 22),
                subtle: rgb(0xF0F0F0),
                subtle_hover: rgb(0xE7E7E7),
                control: rgb(0xFDFDFD),
                control_hover: rgb(0xF5F5F5),
                control_pressed: rgb(0xEFEFEF),
                control_border: rgb(0xD9D9D9),
                control_border_hover: rgb(0xBDBDBD),
                row_hover: rgb(0xF4F4F4),
                nav_hover: rgb(0xECECEC),
                nav_selected: rgb(0xE5E5E5),
                success: rgb(0x0F7B0F),
                success_bg: rgb(0xDFF6DD),
                warning: rgb(0x8A5700),
                warning_bg: rgb(0xFFF4CE),
                danger: rgb(0xC42B1C),
                danger_bg: rgb(0xFDE7E9),
                info: rgb(0x005FB8),
                info_bg: rgb(0xE8F2FC),
                switch_off_border: rgb(0x767676),
                switch_off_knob: rgb(0x5D5D5D),
                off_fill: rgb(0xDADADA),
                off_ring: rgb(0xC8C8C8),
            }
        }
    }
}

fn visuals_for(pal: &Palette) -> egui::Visuals {
    let mut v = if pal.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.override_text_color = Some(pal.text);
    v.panel_fill = pal.bg;
    v.window_fill = pal.card;
    v.window_stroke = Stroke::new(1.0, pal.card_border);
    v.window_corner_radius = CornerRadius::same(8);
    v.menu_corner_radius = CornerRadius::same(6);
    v.extreme_bg_color = pal.control;
    v.faint_bg_color = pal.subtle;
    v.code_bg_color = pal.subtle;
    v.hyperlink_color = pal.accent;
    v.selection.bg_fill = pal.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, pal.text);
    v.widgets.noninteractive.bg_fill = pal.card;
    v.widgets.noninteractive.weak_bg_fill = pal.card;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.card_border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, pal.text);
    v.widgets.noninteractive.corner_radius = CornerRadius::same(6);
    v.widgets.inactive.bg_fill = pal.control;
    v.widgets.inactive.weak_bg_fill = pal.control;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.control_border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, pal.text);
    v.widgets.inactive.corner_radius = CornerRadius::same(4);
    v.widgets.inactive.expansion = 0.0;
    v.widgets.hovered.bg_fill = pal.control_hover;
    v.widgets.hovered.weak_bg_fill = pal.control_hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, pal.control_border_hover);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, pal.text);
    v.widgets.hovered.corner_radius = CornerRadius::same(4);
    v.widgets.hovered.expansion = 0.0;
    v.widgets.active.bg_fill = pal.control_pressed;
    v.widgets.active.weak_bg_fill = pal.control_pressed;
    v.widgets.active.bg_stroke = Stroke::new(1.0, pal.control_border_hover);
    v.widgets.active.fg_stroke = Stroke::new(1.0, pal.text);
    v.widgets.active.corner_radius = CornerRadius::same(4);
    v.widgets.active.expansion = 0.0;
    v.widgets.open.bg_fill = pal.control_hover;
    v.widgets.open.weak_bg_fill = pal.control_hover;
    v.widgets.open.bg_stroke = Stroke::new(1.0, pal.control_border_hover);
    v.widgets.open.fg_stroke = Stroke::new(1.0, pal.text);
    v.widgets.open.corner_radius = CornerRadius::same(4);
    v
}

// ===========================================================================
// 字体与全局样式
// ===========================================================================

fn bold_family() -> FontFamily {
    FontFamily::Name(FAMILY_BOLD.into())
}

fn body_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

fn bold_font(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

fn load_first(paths: &[PathBuf]) -> Option<Vec<u8>> {
    paths.iter().find_map(|p| std::fs::read(p).ok())
}

/// 加载系统中文字体（Windows 优先微软雅黑 / 黑体，Linux/macOS 尝试常见 Noto CJK 路径），
/// 并注册一个加粗字族用于标题。找不到中文字体时仍可运行（中文可能显示为方块）。
fn install_fonts(ctx: &egui::Context) {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
    let win = |name: &str| PathBuf::from(&windir).join("Fonts").join(name);
    let mut fonts = FontDefinitions::default();

    let latin_regular = load_first(&[win("segoeui.ttf"), win("segoeuif.ttf")]);
    let cjk_regular = load_first(&[
        win("msyh.ttc"),
        win("msyh.ttf"),
        win("simhei.ttf"),
        win("simsun.ttc"),
        PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
        PathBuf::from("/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc"),
        PathBuf::from("/usr/share/fonts/truetype/wqy/wqy-microhei.ttc"),
        PathBuf::from("/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf"),
        PathBuf::from("/System/Library/Fonts/PingFang.ttc"),
        PathBuf::from("/System/Library/Fonts/STHeiti Medium.ttc"),
    ]);
    let latin_bold = load_first(&[win("segoeuib.ttf"), win("seguisb.ttf"), win("seguisb.ttf")]);
    let cjk_bold = load_first(&[
        win("msyhbd.ttc"),
        win("msyhbd.ttf"),
        win("simhei.ttf"),
        PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc"),
        PathBuf::from("/usr/share/fonts/truetype/noto/NotoSansCJK-Bold.ttc"),
        PathBuf::from("/System/Library/Fonts/PingFang.ttc"),
        PathBuf::from("/System/Library/Fonts/STHeiti Medium.ttc"),
    ]);

    let mut prop_chain: Vec<String> = Vec::new();
    if let Some(bytes) = latin_regular {
        fonts.font_data.insert("lumen_latin".into(), Arc::new(FontData::from_owned(bytes)));
        prop_chain.push("lumen_latin".into());
    }
    let mut has_cjk = false;
    if let Some(bytes) = cjk_regular {
        fonts.font_data.insert("lumen_cjk".into(), Arc::new(FontData::from_owned(bytes)));
        prop_chain.push("lumen_cjk".into());
        has_cjk = true;
    }
    let defaults = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    prop_chain.extend(defaults.iter().cloned());
    fonts.families.insert(FontFamily::Proportional, prop_chain.clone());

    let mut bold_chain: Vec<String> = Vec::new();
    if let Some(bytes) = latin_bold {
        fonts.font_data.insert("lumen_latin_bold".into(), Arc::new(FontData::from_owned(bytes)));
        bold_chain.push("lumen_latin_bold".into());
    }
    if let Some(bytes) = cjk_bold {
        fonts.font_data.insert("lumen_cjk_bold".into(), Arc::new(FontData::from_owned(bytes)));
        bold_chain.push("lumen_cjk_bold".into());
    }
    if bold_chain.is_empty() {
        // 没有独立粗体文件时，用常规字重充当标题字族。
        bold_chain.extend(prop_chain.iter().cloned());
    } else {
        bold_chain.extend(prop_chain.iter().cloned());
    }
    fonts.families.insert(FontFamily::Name(FAMILY_BOLD.into()), bold_chain);

    if has_cjk {
        let mut mono = fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
        mono.push("lumen_cjk".into());
        fonts.families.insert(FontFamily::Monospace, mono);
    }
    ctx.set_fonts(fonts);
}

fn install_style(ctx: &egui::Context) {
    ctx.style_mut(|style| {
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.interact_size = vec2(32.0, 28.0);
        style.spacing.scroll.bar_width = 8.0;
        style.spacing.scroll.bar_inner_margin = 3.0;
        style.spacing.scroll.bar_outer_margin = 2.0;
        style.text_styles.insert(TextStyle::Heading, FontId::new(24.0, bold_family()));
        style.text_styles.insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
        style.text_styles.insert(TextStyle::Button, FontId::new(13.5, FontFamily::Proportional));
        style.text_styles.insert(TextStyle::Small, FontId::new(11.5, FontFamily::Proportional));
    });
}

// ===========================================================================
// 程序生成的 RGBA 应用图标（用于窗口和托盘，无需外部图片资源）
// ===========================================================================

/// 归一化坐标 (u, v) ∈ [0,1] 处的图标采样：蓝色渐变圆角方块 + 白色电源符号。
fn icon_sample(u: f32, v: f32) -> (f32, f32, f32, f32) {
    let half = 0.46;
    let r = 0.21;
    let dx = (u - 0.5).abs() - (half - r);
    let dy = (v - 0.5).abs() - (half - r);
    let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() + dx.max(dy).min(0.0) - r;
    if outside > 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let t = ((v - 0.04) / 0.92).clamp(0.0, 1.0);
    let mut col = [14.0 + (0.0 - 14.0) * t, 132.0 + (78.0 - 132.0) * t, 226.0 + (160.0 - 226.0) * t];
    // 电源符号：上方开口的圆环 + 竖条
    let gx = u - 0.5;
    let gy = v - 0.515;
    let dist = (gx * gx + gy * gy).sqrt();
    let ang = gy.atan2(gx).to_degrees();
    let in_gap = ang > -126.0 && ang < -54.0;
    let ring = (dist - 0.205).abs() <= 0.037 && !in_gap;
    let bar = (u - 0.5).abs() <= 0.037 && v >= 0.155 && v <= 0.49;
    if ring || bar {
        col = [246.0, 250.0, 255.0];
    }
    (col[0], col[1], col[2], 1.0)
}

/// 生成 size×size 的 RGBA8（直通 alpha，未预乘）图标像素，4×4 超采样抗锯齿。
fn make_icon_rgba(size: u32) -> Vec<u8> {
    let ss = 4u32;
    let total = (ss * ss) as f32;
    let mut out = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let mut sr = 0.0f32;
            let mut sg = 0.0f32;
            let mut sb = 0.0f32;
            let mut sa = 0.0f32;
            for sy in 0..ss {
                for sx in 0..ss {
                    let u = (x as f32 + (sx as f32 + 0.5) / ss as f32) / size as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / ss as f32) / size as f32;
                    let (r, g, b, a) = icon_sample(u, v);
                    sr += r * a;
                    sg += g * a;
                    sb += b * a;
                    sa += a;
                }
            }
            let idx = ((y * size + x) * 4) as usize;
            if sa > 0.0 {
                out[idx] = (sr / sa).round().clamp(0.0, 255.0) as u8;
                out[idx + 1] = (sg / sa).round().clamp(0.0, 255.0) as u8;
                out[idx + 2] = (sb / sa).round().clamp(0.0, 255.0) as u8;
                out[idx + 3] = (sa / total * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

// ===========================================================================
// 托盘与窗口显示/隐藏所需的 Win32 调用（仅 user32，无需额外依赖）
// ===========================================================================

#[cfg(target_os = "windows")]
mod win32 {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(callback: extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn GetWindowTextW(hwnd: isize, buffer: *mut u16, max_count: i32) -> i32;
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
        fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
        #[cfg(target_pointer_width = "64")]
        fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        #[cfg(target_pointer_width = "64")]
        fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
        #[cfg(target_pointer_width = "32")]
        fn GetWindowLongW(hwnd: isize, index: i32) -> i32;
        #[cfg(target_pointer_width = "32")]
        fn SetWindowLongW(hwnd: isize, index: i32, value: i32) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcessId() -> u32;
        fn GetCurrentProcess() -> isize;
        fn SetProcessWorkingSetSize(hprocess: isize, minimum: usize, maximum: usize) -> i32;
    }

    struct Search<'a> {
        pid: u32,
        title: &'a str,
        found: isize,
    }

    extern "system" fn enum_callback(hwnd: isize, lparam: isize) -> i32 {
        unsafe {
            let search = &mut *(lparam as *mut Search<'_>);
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != search.pid {
                return 1;
            }
            let mut buffer = [0u16; 256];
            let len = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
            if len > 0 {
                let text = String::from_utf16_lossy(&buffer[..len as usize]);
                if text == search.title {
                    search.found = hwnd;
                    return 0;
                }
            }
            1
        }
    }

    /// 查找「本进程 + 窗口标题完全一致」的顶层窗口（隐藏窗口同样可以找到）。
    /// 只按进程匹配，避免同机存在第二个 Lumen 实例时误操作其它实例的窗口。
    pub fn find_window(title: &str) -> Option<isize> {
        let mut search = Search { pid: unsafe { GetCurrentProcessId() }, title, found: 0 };
        unsafe {
            EnumWindows(enum_callback, &mut search as *mut Search<'_> as isize);
        }
        (search.found != 0).then_some(search.found)
    }

    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: isize = 0x0000_0080;
    const WS_EX_APPWINDOW: isize = 0x0004_0000;

    fn ex_style(hwnd: isize) -> isize {
        unsafe {
            #[cfg(target_pointer_width = "64")]
            {
                GetWindowLongPtrW(hwnd, GWL_EXSTYLE)
            }
            #[cfg(target_pointer_width = "32")]
            {
                GetWindowLongW(hwnd, GWL_EXSTYLE) as isize
            }
        }
    }

    fn set_ex_style(hwnd: isize, value: isize) {
        unsafe {
            #[cfg(target_pointer_width = "64")]
            {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, value);
            }
            #[cfg(target_pointer_width = "32")]
            {
                SetWindowLongW(hwnd, GWL_EXSTYLE, value as i32);
            }
        }
    }

    /// 收进托盘：把窗口改成工具窗口（不出现在任务栏/Alt-Tab）并最小化。
    /// 不真正隐藏窗口——隐藏的 wgpu 窗口在这台机器上会 100% 占用一个 CPU 核心；最小化则保持空闲。
    pub fn enter_tray(hwnd: isize) {
        let ex = ex_style(hwnd);
        let new = (ex & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW;
        if new != ex {
            set_ex_style(hwnd, new);
        }
        unsafe {
            ShowWindow(hwnd, 6); // SW_MINIMIZE：先让 wgpu 收到最小化、停止渲染
            ShowWindow(hwnd, 0); // SW_HIDE：隐藏“最小化工具窗口”在桌面左下角留下的细小标题栏残影；已最小化后隐藏不会再空转
        }
    }

    /// 收进托盘后让系统回收本进程的工作集（空闲物理内存占用从数百 MB 降到十几 MB 量级）。
    /// 这只是把暂时不用的页面换出/回收；重新打开窗口时 wgpu 会按需重新调入，私有提交量不变。
    pub fn trim_working_set() {
        unsafe {
            // (usize::MAX, usize::MAX) 即 -1/-1：尽可能回收工作集页面。
            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        }
    }

    /// 窗口当前是否处于最小化（任务栏/托盘）状态。
    pub fn is_iconic(hwnd: isize) -> bool {
        unsafe { IsIconic(hwnd) != 0 }
    }

    /// 从托盘线程恢复/显示窗口并尝试置前：先恢复任务栏/Alt-Tab 可见样式，再还原并显示。
    pub fn show_and_focus(hwnd: isize) {
        let ex = ex_style(hwnd);
        let new = (ex & !WS_EX_TOOLWINDOW) | WS_EX_APPWINDOW;
        if new != ex {
            set_ex_style(hwnd, new);
        }
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, 9); // SW_RESTORE
            }
            ShowWindow(hwnd, 5); // SW_SHOW
            SetForegroundWindow(hwnd);
        }
    }

    /// 投递 WM_CLOSE：即使窗口隐藏、eframe 不再重绘，也能触发 CloseRequested 让事件循环退出。
    pub fn request_close(hwnd: isize) {
        unsafe {
            PostMessageW(hwnd, 0x0010, 0, 0);
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod win32 {
    pub fn find_window(_title: &str) -> Option<isize> {
        None
    }
    pub fn enter_tray(_hwnd: isize) {}
    pub fn trim_working_set() {}
    pub fn is_iconic(_hwnd: isize) -> bool { false }
    pub fn show_and_focus(_hwnd: isize) {}
    pub fn request_close(_hwnd: isize) {}
}


fn create_tray() -> Result<TrayIcon, String> {
    let menu = Menu::new();
    let show = MenuItem::with_id(TRAY_SHOW, "显示 Lumen", true, None);
    let on = MenuItem::with_id(TRAY_ON, "开灯", true, None);
    let off = MenuItem::with_id(TRAY_OFF, "关灯", true, None);
    let auto = MenuItem::with_id(TRAY_AUTO, "恢复自动", true, None);
    let quit = MenuItem::with_id(TRAY_QUIT, "退出", true, None);
    let sep1 = PredefinedMenuItem::separator();
    let sep2 = PredefinedMenuItem::separator();
    menu.append_items(&[&show, &sep1, &on, &off, &auto, &sep2, &quit])
        .map_err(|e| format!("创建托盘菜单失败：{e}"))?;
    let icon = tray_icon::Icon::from_rgba(make_icon_rgba(32), 32, 32).map_err(|e| format!("创建托盘图标失败：{e}"))?;
    TrayIconBuilder::new()
        .with_id("lumen-tray")
        .with_tooltip(APP_TITLE)
        .with_menu(Box::new(menu))
        .with_icon(icon)
        .with_menu_on_left_click(false)
        .build()
        .map_err(|e| format!("创建托盘图标失败：{e}"))
}

fn worker_show(ctx: &egui::Context, hwnd_cache: &Mutex<Option<isize>>, visible: &AtomicBool, restore_request: &AtomicBool) {
    visible.store(true, Ordering::SeqCst);
    // Windows：只做原生 SW_RESTORE/SW_SHOW/SetForegroundWindow，然后唤醒 UI 线程；
    // 不由工作线程调用 ctx.send_viewport_cmd（隐藏/最小化状态下可能阻塞，导致后续关闭请求没人处理）。
    // restore_request 让 UI 线程在下一帧 update 里同步 winit/egui 的可见与焦点状态。
    #[cfg(target_os = "windows")]
    {
        let cached = *hwnd_cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(h) = cached {
            win32::show_and_focus(h);
        }
    }
    restore_request.store(true, Ordering::SeqCst);
    ctx.request_repaint();
}

fn worker_close(ctx: &egui::Context, hwnd_cache: &Mutex<Option<isize>>) {
    let mut guard = hwnd_cache.lock().unwrap_or_else(|e| e.into_inner());
    let hwnd = guard.or_else(|| win32::find_window(APP_TITLE));
    match hwnd {
        Some(h) => {
            *guard = Some(h);
            win32::request_close(h);
        }
        None => {
            // 找不到窗口句柄时不能静默失败：请求 eframe 关闭视口（配合 request_repaint 由下一帧处理）。
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
    drop(guard);
    ctx.request_repaint();
}

/// 托盘事件线程：轮询托盘菜单（开灯/关灯/恢复自动/显示/退出）、托盘左键单击/双击、GuiSignals。
/// 该线程独立于 egui 重绘循环，所以窗口隐藏后托盘依然可靠工作。
fn spawn_tray_worker(
    ctx: egui::Context,
    core: Arc<Mutex<Core>>,
    signals: GuiSignals,
    shutdown: Arc<AtomicBool>,
    quit_flag: Arc<AtomicBool>,
    dirty: Arc<AtomicBool>,
    visible: Arc<AtomicBool>,
    hide_request: Arc<AtomicBool>,
    hwnd_cache: Arc<Mutex<Option<isize>>>,
    restore_request: Arc<AtomicBool>,
) -> Option<JoinHandle<()>> {
    let spawned = std::thread::Builder::new().name("lumen-tray-worker".into()).spawn(move || {
        let started = Instant::now();
        let mut startup_trimmed = false;
        loop {
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        // 首次启动约 3 秒、窗口与 wgpu 初始化稳定后回收一次工作集：即使是直接显示窗口启动，常驻物理内存也保持在几十 MB 以内。
        if !startup_trimmed && started.elapsed() >= Duration::from_secs(3) {
            startup_trimmed = true;
            win32::trim_working_set();
        }
        // 关闭按钮/最小化启动的收托盘动作必须在工作线程执行：在 egui update 内直接 ShowWindow/SetWindowLongPtr
        // 会重入 winit 窗口过程并卡死 UI 线程（实测进程无响应）；工作线程调用则安全。Windows 上用“最小化 + 工具窗口”，
        // 避免真正隐藏 wgpu 窗口导致 100% CPU 空转。
        if hide_request.swap(false, Ordering::SeqCst) {
            let mut guard = hwnd_cache.lock().unwrap_or_else(|e| e.into_inner());
            let hwnd = guard.or_else(|| win32::find_window(APP_TITLE));
            if let Some(h) = hwnd {
                *guard = Some(h);
                win32::enter_tray(h);
            }
            drop(guard);
            // 等窗口最小化/样式切换的消息处理完后回收工作集，保持托盘常驻时低物理内存。
            std::thread::sleep(Duration::from_millis(120));
            win32::trim_working_set();
        }
        let mut need_show = false;
        let mut need_quit = false;

        // 托盘菜单事件（muda 全局通道）
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            match event.id.0.as_str() {
                TRAY_SHOW => need_show = true,
                TRAY_ON | TRAY_OFF | TRAY_AUTO => {
                    let action = event.id.0.clone();
                    let now = Local::now();
                    {
                        let mut guard = lock_core(&core);
                        match action.as_str() {
                            TRAY_ON => guard.set_power_at(true, now),
                            TRAY_OFF => guard.set_power_at(false, now),
                            _ => guard.clear_override_at(now),
                        }
                    }
                    dirty.store(true, Ordering::SeqCst);
                    ctx.request_repaint();
                }
                TRAY_QUIT => need_quit = true,
                _ => {}
            }
        }

        // 托盘图标鼠标事件：左键单击或双击都显示窗口；右键由 tray-icon 弹出菜单。
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            match event {
                TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => need_show = true,
                TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => need_show = true,
                _ => {}
            }
        }

        if signals.take_show() {
            need_show = true;
        }
        if signals.quit_requested() {
            need_quit = true;
        }

        if need_quit {
            quit_flag.store(true, Ordering::SeqCst);
            signals.request_quit();
            // 隐藏窗口收不到 WM_PAINT，eframe 不会运行 update 来响应关闭请求；
            // 因此退出时若窗口处于隐藏状态，先让它短暂可见（并通知 eframe 同步可见标志），再投递 WM_CLOSE，
            // 这样 CloseRequested 会触发一次 update，看到退出标志后真正结束事件循环。
            // 窗口最小化到任务栏时同理：先短暂恢复，再投递 WM_CLOSE，确保能正常退出。
            let minimized = {
                let mut guard = hwnd_cache.lock().unwrap_or_else(|e| e.into_inner());
                let hwnd = guard.or_else(|| win32::find_window(APP_TITLE));
                match hwnd {
                    Some(h) => {
                        *guard = Some(h);
                        win32::is_iconic(h)
                    }
                    None => false,
                }
            };
            if !visible.load(Ordering::SeqCst) || minimized {
                worker_show(&ctx, &hwnd_cache, &visible, &restore_request);
            }
            worker_close(&ctx, &hwnd_cache);
        } else if need_show {
            worker_show(&ctx, &hwnd_cache, &visible, &restore_request);
        }
        std::thread::sleep(Duration::from_millis(60));
        }
    });
    match spawned {
        Ok(handle) => Some(handle),
        Err(_) => None,
    }
}

// ===========================================================================
// 小工具函数
// ===========================================================================

fn normalize_hex(raw: &str) -> Option<String> {
    let t = raw.trim().trim_start_matches('#');
    if t.len() == 6 && t.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(format!("#{}", t.to_ascii_uppercase()))
    } else {
        None
    }
}

fn parse_hex_color(s: &str) -> Option<Color32> {
    let hex = normalize_hex(s)?;
    let r = u8::from_str_radix(&hex[1..3], 16).ok()?;
    let g = u8::from_str_radix(&hex[3..5], 16).ok()?;
    let b = u8::from_str_radix(&hex[5..7], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

fn valid_hhmm(s: &str) -> bool {
    let Some((h, m)) = s.trim().split_once(':') else {
        return false;
    };
    if h.len() != 2 || m.len() != 2 || !h.chars().all(|c| c.is_ascii_digit()) || !m.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    match (h.parse::<u32>(), m.parse::<u32>()) {
        (Ok(h), Ok(m)) => h < 24 && m < 60,
        _ => false,
    }
}

fn weekday_cn(d: chrono::Weekday) -> &'static str {
    match d {
        chrono::Weekday::Mon => "周一",
        chrono::Weekday::Tue => "周二",
        chrono::Weekday::Wed => "周三",
        chrono::Weekday::Thu => "周四",
        chrono::Weekday::Fri => "周五",
        chrono::Weekday::Sat => "周六",
        chrono::Weekday::Sun => "周日",
    }
}

fn format_date_cn(date: &str) -> String {
    match NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d") {
        Ok(d) => format!("{}月{}日 {}", d.month(), d.day(), weekday_cn(d.weekday())),
        Err(_) => date.to_string(),
    }
}

fn format_span(secs: i64) -> String {
    if secs <= 0 {
        return "即将触发".to_string();
    }
    let mins = (secs + 59) / 60;
    let days = mins / 1440;
    let hours = (mins % 1440) / 60;
    let minutes = mins % 60;
    if days > 0 {
        format!("{days} 天 {hours} 小时 {minutes} 分钟")
    } else if hours > 0 {
        format!("{hours} 小时 {minutes} 分钟")
    } else {
        format!("{} 分钟", minutes.max(1))
    }
}

fn countdown_text(next: &MomentSnap) -> String {
    let now = Local::now().naive_local();
    match NaiveDateTime::parse_from_str(next.at.trim(), "%Y-%m-%d %H:%M") {
        Ok(target) => {
            let secs = (target - now).num_seconds();
            if secs <= 0 {
                "即将触发".to_string()
            } else {
                format!("还有 {}", format_span(secs))
            }
        }
        Err(_) => format!("还有 {}", format_span(next.in_seconds)),
    }
}

fn format_uptime(secs: i64) -> String {
    let secs = secs.max(0);
    if secs < 60 {
        "不到 1 分钟".to_string()
    } else if secs < 3600 {
        format!("{} 分钟", secs / 60)
    } else if secs < 86400 {
        format!("{} 小时 {} 分钟", secs / 3600, (secs % 3600) / 60)
    } else {
        format!("{} 天 {} 小时", secs / 86400, (secs % 86400) / 3600)
    }
}

// ===========================================================================
// 图标（全部用 egui painter 矢量绘制，不依赖图标字体）
// ===========================================================================

// ===========================================================================
// HSV 调色盘（自绘色轮 + 明度滑条，不引入新依赖）
// ===========================================================================

#[derive(Clone, Copy, Debug, PartialEq)]
struct Hsv {
    /// 色相 0..360（度）。
    h: f32,
    /// 饱和度 0..1。
    s: f32,
    /// 明度 0..1。
    v: f32,
}

impl Default for Hsv {
    fn default() -> Self {
        Self { h: 0.0, s: 0.0, v: 1.0 }
    }
}

/// 调色盘的本地编辑状态：只影响颜色输入框与预览，不直接写 Core。
#[derive(Clone, Debug, Default)]
struct WheelState {
    hsv: Hsv,
    /// 最近一次与 hsv 对应的十六进制值（用于发现输入框/预设颜色被改成了别的颜色并同步色轮）。
    hex: String,
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let hh = h.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - ((hh % 2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match hh as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

fn hsv_to_color(hsv: Hsv) -> Color32 {
    let (r, g, b) = hsv_to_rgb(hsv.h, hsv.s, hsv.v);
    Color32::from_rgb(r, g, b)
}

fn hsv_to_hex(hsv: Hsv) -> String {
    let (r, g, b) = hsv_to_rgb(hsv.h, hsv.s, hsv.v);
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn rgb_to_hsv(r: u8, g: u8, b: u8) -> Hsv {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let d = max - min;
    let h = if d <= 1e-6 {
        0.0
    } else if (max - rf).abs() <= 1e-6 {
        60.0 * (((gf - bf) / d) % 6.0)
    } else if (max - gf).abs() <= 1e-6 {
        60.0 * ((bf - rf) / d + 2.0)
    } else {
        60.0 * ((rf - gf) / d + 4.0)
    };
    Hsv {
        h: h.rem_euclid(360.0),
        s: if max <= 1e-6 { 0.0 } else { (d / max).clamp(0.0, 1.0) },
        v: max.clamp(0.0, 1.0),
    }
}

/// 十六进制 → 色轮用 HSV。纯黑（V=0）时把 V 提升为 1，避免色轮整块黑色无法取色；
/// 其他暗色保留原 V，拖动色相/饱和度不会把暗色变亮。
fn hsv_seed_from_hex(hex: &str) -> Option<Hsv> {
    let c = parse_hex_color(hex)?;
    let mut hsv = rgb_to_hsv(c.r(), c.g(), c.b());
    if hsv.v <= 1e-4 {
        hsv.v = 1.0;
    }
    Some(hsv)
}

impl WheelState {
    /// 从给定颜色初始化调色盘（无效颜色回退到默认：红相、白、V=1）。
    fn from_hex_seed(hex: &str) -> Self {
        let hsv = hsv_seed_from_hex(hex).unwrap_or_default();
        Self { hsv, hex: normalize_hex(hex).unwrap_or_default() }
    }

    /// 输入框/预设把颜色改成了另一个合法十六进制值时同步色轮位置（无效文本保持色轮现状）。
    fn sync_from_input(&mut self, input: &str) {
        if let Some(hex) = normalize_hex(input) {
            if !hex.eq_ignore_ascii_case(&self.hex) {
                if let Some(hsv) = hsv_seed_from_hex(&hex) {
                    self.hsv = hsv;
                }
                self.hex = hex;
            }
        }
    }
}

/// 自绘调色盘面板：HSV 色轮（角度=色相、半径=饱和度）+ 明度 V 滑条 + 实时 HEX/HSV 预览。
/// 只修改 state 与 color_input，不写 Core；返回 true 表示用户本帧改动了颜色。
fn color_wheel_panel(ui: &mut Ui, pal: &Palette, fill: Color32, state: &mut WheelState, color_input: &mut String, enabled: bool) -> bool {
    state.sync_from_input(color_input);
    let mut changed = false;
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, pal.divider))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.add(egui::Label::new(RichText::new("调色盘 · 点击或拖动色轮取色").font(bold_font(12.8)).color(pal.text)));
            let avail = ui.available_width();
            let d = if avail < 340.0 { 112.0 } else { 140.0 };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;

                // ---- 色轮：所有三角形合并在一个 Mesh 中（8 环 × 64 段），只产生一次网格绘制 ----
                let (resp, painter) = ui.allocate_painter(vec2(d, d), Sense::click_and_drag());
                let rect = resp.rect;
                let center = rect.center();
                let radius = (d * 0.5 - 3.0).max(10.0);
                let v_now = state.hsv.v.clamp(0.0, 1.0);
                let rings = 8usize;
                let segs = 64usize;
                let mut mesh = egui::Mesh::default();
                for ri in 0..=rings {
                    let sat = ri as f32 / rings as f32;
                    for si in 0..segs {
                        let (pos, color) = if ri == 0 {
                            let (r, g, b) = hsv_to_rgb(0.0, 0.0, v_now);
                            (center, Color32::from_rgb(r, g, b))
                        } else {
                            let a = si as f32 / segs as f32 * std::f32::consts::TAU;
                            let (r, g, b) = hsv_to_rgb(a.to_degrees(), sat, v_now);
                            (center + vec2(a.cos(), a.sin()) * (radius * sat), Color32::from_rgb(r, g, b))
                        };
                        mesh.colored_vertex(pos, color);
                    }
                }
                for ri in 0..rings {
                    for si in 0..segs {
                        let next = (si + 1) % segs;
                        let s0 = (ri * segs + si) as u32;
                        let s1 = (ri * segs + next) as u32;
                        let o0 = ((ri + 1) * segs + si) as u32;
                        let o1 = ((ri + 1) * segs + next) as u32;
                        mesh.add_triangle(s0, o0, o1);
                        mesh.add_triangle(s0, o1, s1);
                    }
                }
                painter.add(egui::Shape::mesh(mesh));
                painter.circle_stroke(center, radius, Stroke::new(1.5, pal.card_border));

                // 选中标记（深色描边 + 白环，任何底色上都清晰）
                let sel = state.hsv.h.to_radians();
                let sel_pos = center + vec2(sel.cos(), sel.sin()) * (radius * state.hsv.s.clamp(0.0, 1.0));
                painter.circle_stroke(sel_pos, 7.5, Stroke::new(3.5, Color32::from_black_alpha(110)));
                painter.circle_stroke(sel_pos, 7.5, Stroke::new(2.0, Color32::WHITE));
                painter.circle_filled(sel_pos, 2.6, hsv_to_color(state.hsv));

                let dragging = enabled && (resp.is_pointer_button_down_on() || resp.dragged() || resp.clicked());
                let mut new_hsv: Option<Hsv> = None;
                if dragging {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let dv = pos - center;
                        let dist = (dv.x * dv.x + dv.y * dv.y).sqrt();
                        let sat = (dist / radius).clamp(0.0, 1.0);
                        let mut h = dv.y.atan2(dv.x).to_degrees();
                        if h < 0.0 {
                            h += 360.0;
                        }
                        // 关键：保持当前明度 V 不变，仅改变色相 H 与饱和度 S
                        new_hsv = Some(Hsv { h, s: sat, v: state.hsv.v });
                    }
                }
                if let Some(hsv) = new_hsv {
                    let hex = hsv_to_hex(hsv);
                    state.hsv = hsv;
                    state.hex = hex.clone();
                    *color_input = hex;
                    changed = true;
                }
                if enabled && (resp.hovered() || resp.dragged()) {
                    ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                }

                // ---- 右侧：预览 + HEX/HSV 读数 + 明度 V 滑条 ----
                let right_w = (ui.available_width() - 2.0).max(100.0);
                ui.allocate_ui_with_layout(vec2(right_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(right_w);
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let (prect, _) = ui.allocate_exact_size(vec2(38.0, 38.0), Sense::hover());
                        let chip = egui::Rect::from_center_size(prect.center(), vec2(34.0, 34.0));
                        ui.painter().rect(
                            chip,
                            CornerRadius::same(7),
                            hsv_to_color(state.hsv),
                            Stroke::new(1.0, fade(pal.text, 0.2)),
                            StrokeKind::Inside,
                        );
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.add(egui::Label::new(RichText::new("当前取色").font(body_font(11.5)).color(pal.text_tertiary)));
                            ui.add(egui::Label::new(RichText::new(hsv_to_hex(state.hsv)).font(bold_font(15.0)).color(pal.text)));
                        });
                    });
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("H {:.0}° · S {:.0}% · V {:.0}%", state.hsv.h, state.hsv.s * 100.0, state.hsv.v * 100.0))
                                .font(body_font(11.5))
                                .color(pal.text_secondary),
                        ),
                    );
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(RichText::new("明度 V").font(bold_font(12.5)).color(pal.text)));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(format!("{:.0}%", state.hsv.v * 100.0)).font(bold_font(12.5)).color(pal.accent)),
                            );
                        });
                    });
                    let (resp_v, new_v) = slider_range(ui, pal, state.hsv.v * 100.0, 0.0, 100.0, enabled);
                    let _ = resp_v;
                    if let Some(pct) = new_v {
                        let mut hsv = state.hsv;
                        hsv.v = (pct / 100.0).clamp(0.0, 1.0);
                        let hex = hsv_to_hex(hsv);
                        state.hsv = hsv;
                        state.hex = hex.clone();
                        *color_input = hex;
                        changed = true;
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new("拖动只更新色值与预览；点「应用」或「应用方案」后才会写入灯光。")
                                .font(body_font(11.3))
                                .color(pal.text_tertiary),
                        )
                        .wrap(),
                    );
                });
            });
        });
    changed
}

/// 定时表单「适用设备」选项行：左侧复选框样式方块 + 文本；warn=true 用于「指定：未知设备」额外条目。
fn target_option(ui: &mut Ui, pal: &Palette, label: &str, selected: bool, enabled: bool, warn: bool) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width().max(60.0), 30.0), Sense::click());
        let hovered = response.hovered();
        let bg = if warn {
            fade(pal.warning_bg, if hovered { 1.0 } else { 0.85 })
        } else if selected {
            pal.accent_soft
        } else if hovered {
            pal.row_hover
        } else {
            Color32::TRANSPARENT
        };
        let alpha = if enabled { 1.0 } else { 0.5 };
        let p = ui.painter();
        if bg.a() > 0 {
            p.rect_filled(rect, CornerRadius::same(5), fade(bg, alpha));
        }
        let box_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + 15.0, rect.center().y), vec2(16.0, 16.0));
        if selected {
            let fill = if warn { pal.warning } else { pal.accent };
            let glyph = if warn { pal.card } else { pal.on_accent };
            p.rect_filled(box_rect, CornerRadius::same(4), fade(fill, alpha));
            draw_icon(p, Icon::Check, box_rect.shrink(2.5), fade(glyph, alpha), fill, 1.8);
        } else {
            p.rect(
                box_rect,
                CornerRadius::same(4),
                Color32::TRANSPARENT,
                Stroke::new(1.5, fade(pal.control_border_hover, alpha)),
                StrokeKind::Inside,
            );
        }
        let text_left = rect.left() + 30.0;
        let text_w = (rect.right() - text_left - 8.0).max(20.0);
        let color = if enabled { pal.text } else { pal.text_tertiary };
        let clip = ui
            .clip_rect()
            .intersect(egui::Rect::from_min_max(egui::pos2(text_left, rect.top()), egui::pos2(text_left + text_w, rect.bottom())));
        p.with_clip_rect(clip)
            .text(egui::pos2(text_left, rect.center().y), Align2::LEFT_CENTER, label, body_font(12.5), color);
        if enabled && hovered {
            let tip = if warn {
                format!("{label} · 当前不在设备列表中，点击移除（保存规则时仍会保留）")
            } else {
                label.to_string()
            };
            response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip)
        } else {
            response
        }
    })
    .inner
}

/// 本地计算规则适用范围摘要（与后端 targets_label 规则一致，用于后端字段缺失时的回退与提示）。
fn schedule_targets_label(targets: &[String]) -> String {
    if targets.is_empty() {
        "全部设备".to_string()
    } else if targets.len() <= 2 {
        targets.join("、")
    } else {
        format!("{} 等 {} 台设备", targets[0], targets.len())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Icon {
    Grid,
    Clock,
    Chip,
    List,
    Sun,
    Moon,
    Power,
    Plus,
    Trash,
    Refresh,
    Close,
    Check,
    Info,
    Warning,
    Error,
    Success,
    Leds,
    Folder,
    Edit,
    Palette,
    Settings,
}

fn draw_icon(painter: &egui::Painter, icon: Icon, rect: egui::Rect, color: Color32, bg: Color32, sw: f32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.5;
    let stroke = Stroke::new(sw, color);
    let p = |x: f32, y: f32| egui::pos2(c.x + x * s, c.y + y * s);
    let line = |a: (f32, f32), b: (f32, f32)| {
        painter.line_segment([p(a.0, a.1), p(b.0, b.1)], stroke);
    };
    match icon {
        Icon::Grid => {
            let cell = 0.78 * s;
            let gap = 0.22 * s;
            for (ox, oy) in [(-cell - gap / 2.0, -cell - gap / 2.0), (gap / 2.0, -cell - gap / 2.0), (-cell - gap / 2.0, gap / 2.0), (gap / 2.0, gap / 2.0)] {
                let r = egui::Rect::from_min_size(egui::pos2(c.x + ox, c.y + oy), vec2(cell, cell));
                painter.rect_filled(r, CornerRadius::same(2), color);
            }
        }
        Icon::Clock => {
            painter.circle_stroke(c, 0.78 * s, stroke);
            line((0.0, -0.42), (0.0, 0.0));
            line((0.0, 0.0), (0.34, 0.18));
        }
        Icon::Chip => {
            let r = egui::Rect::from_center_size(c, vec2(1.08 * s, 1.08 * s));
            painter.rect_stroke(r, CornerRadius::same(2), stroke, StrokeKind::Middle);
            painter.rect_filled(egui::Rect::from_center_size(c, vec2(0.42 * s, 0.42 * s)), CornerRadius::same(1), color);
            for t in [-0.3f32, 0.0, 0.3] {
                line((t, -0.54), (t, -0.84));
                line((t, 0.54), (t, 0.84));
                line((-0.54, t), (-0.84, t));
                line((0.54, t), (0.84, t));
            }
        }
        Icon::List => {
            line((-0.8, -0.5), (0.8, -0.5));
            line((-0.8, 0.0), (0.8, 0.0));
            line((-0.8, 0.5), (0.3, 0.5));
        }
        Icon::Sun => {
            painter.circle_stroke(c, 0.36 * s, stroke);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let (sn, cs) = a.sin_cos();
                line((cs * 0.6, sn * 0.6), (cs * 0.86, sn * 0.86));
            }
        }
        Icon::Moon => {
            painter.circle_filled(p(c.x - 0.08 * s, c.y + 0.02 * s), 0.72 * s, color);
            painter.circle_filled(p(c.x + 0.26 * s, c.y - 0.2 * s), 0.62 * s, bg);
        }
        Icon::Power => {
            let r = 0.62 * s;
            let mut pts = Vec::new();
            let mut deg = -55.0f32;
            while deg <= 235.0 {
                let a = deg.to_radians();
                pts.push(egui::pos2(c.x + a.cos() * r, c.y + a.sin() * r));
                deg += 8.0;
            }
            painter.add(egui::Shape::line(pts, Stroke::new(sw, color)));
            line((0.0, -0.9), (0.0, -0.1));
        }
        Icon::Plus => {
            line((-0.7, 0.0), (0.7, 0.0));
            line((0.0, -0.7), (0.0, 0.7));
        }
        Icon::Trash => {
            line((-0.62, -0.36), (0.62, -0.36));
            line((-0.22, -0.36), (-0.22, -0.58));
            line((-0.22, -0.58), (0.22, -0.58));
            line((0.22, -0.58), (0.22, -0.36));
            line((-0.44, -0.36), (-0.34, 0.58));
            line((-0.34, 0.58), (0.34, 0.58));
            line((0.34, 0.58), (0.44, -0.36));
            line((-0.15, -0.12), (-0.15, 0.32));
            line((0.15, -0.12), (0.15, 0.32));
        }
        Icon::Refresh => {
            let r = 0.62 * s;
            let mut pts = Vec::new();
            let mut deg = -50.0f32;
            while deg <= 250.0 {
                let a = deg.to_radians();
                pts.push(egui::pos2(c.x + a.cos() * r, c.y + a.sin() * r));
                deg += 8.0;
            }
            painter.add(egui::Shape::line(pts, Stroke::new(sw, color)));
            // 箭头：弧线终点处沿切线反方向张开两条短线
            let end = 250.0f32.to_radians();
            let ex = end.cos() * r;
            let ey = end.sin() * r;
            let tx = -end.sin();
            let ty = end.cos();
            for sign in [-1.0f32, 1.0] {
                let (sa, ca) = (0.5f32 * sign).sin_cos();
                let bx = -(tx * ca - ty * sa) * 0.42;
                let by = -(tx * sa + ty * ca) * 0.42;
                painter.line_segment([egui::pos2(c.x + ex * s, c.y + ey * s), egui::pos2(c.x + (ex + bx) * s, c.y + (ey + by) * s)], Stroke::new(sw, color));
            }
        }
        Icon::Close => {
            line((-0.6, -0.6), (0.6, 0.6));
            line((-0.6, 0.6), (0.6, -0.6));
        }
        Icon::Check => {
            line((-0.62, 0.06), (-0.18, 0.5));
            line((-0.18, 0.5), (0.62, -0.42));
        }
        Icon::Info | Icon::Warning | Icon::Error | Icon::Success => {
            painter.circle_filled(c, 0.94 * s, color);
            let glyph = Stroke::new((sw * 1.15).max(1.8), bg);
            match icon {
                Icon::Info => {
                    painter.circle_filled(p(0.0, -0.42), 0.13 * s, bg);
                    painter.line_segment([p(0.0, -0.08), p(0.0, 0.48)], glyph);
                }
                Icon::Warning => {
                    painter.line_segment([p(0.0, -0.46), p(0.0, 0.12)], glyph);
                    painter.circle_filled(p(0.0, 0.42), 0.12 * s, bg);
                }
                Icon::Error => {
                    painter.line_segment([p(-0.32, -0.32), p(0.32, 0.32)], glyph);
                    painter.line_segment([p(-0.32, 0.32), p(0.32, -0.32)], glyph);
                }
                _ => {
                    painter.line_segment([p(-0.38, 0.02), p(-0.12, 0.3)], glyph);
                    painter.line_segment([p(-0.12, 0.3), p(0.4, -0.3)], glyph);
                }
            }
        }
        Icon::Leds => {
            painter.circle_stroke(c, 0.4 * s, stroke);
            painter.circle_filled(c, 0.16 * s, color);
            for i in 0..6 {
                let a = i as f32 * std::f32::consts::FRAC_PI_3;
                let (sn, cs) = a.sin_cos();
                line((cs * 0.64, sn * 0.64), (cs * 0.86, sn * 0.86));
            }
        }
        Icon::Folder => {
            let pts = vec![p(-0.82, -0.42), p(-0.28, -0.42), p(-0.1, -0.22), p(0.82, -0.22), p(0.82, 0.56), p(-0.82, 0.56), p(-0.82, -0.42)];
            painter.add(egui::Shape::line(pts, Stroke::new(sw, color)));
        }
        Icon::Settings => {
            // 齿轮：中心圆环 + 8 个齿
            painter.circle_stroke(c, 0.34 * s, Stroke::new(sw, color));
            painter.circle_filled(c, 0.1 * s, color);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let (sn, cs) = a.sin_cos();
                painter.line_segment(
                    [egui::pos2(c.x + cs * 0.52 * s, c.y + sn * 0.52 * s), egui::pos2(c.x + cs * 0.88 * s, c.y + sn * 0.88 * s)],
                    Stroke::new((sw * 1.7).max(2.2), color),
                );
            }
        }
        Icon::Edit => {
            // 铅笔：沿东北方向的笔杆 + 笔尖，笔杆尾部有一道笔箍线
            let dir = vec2(0.7071, -0.7071);
            let nor = vec2(0.7071, 0.7071) * (0.16 * s);
            let tip = c + vec2(-0.6, 0.6) * s;
            let b1 = tip + dir * (0.28 * s);
            let b2 = c + vec2(0.58, -0.58) * s;
            painter.add(egui::Shape::line(vec![tip, b1 + nor, b2 + nor, b2 - nor, b1 - nor, tip], Stroke::new(sw, color)));
            let g1 = b1 + dir * (0.34 * s);
            painter.line_segment([g1 + nor, g1 - nor], Stroke::new(sw * 0.85, color));
        }
        Icon::Palette => {
            painter.circle_stroke(c, 0.8 * s, stroke);
            painter.circle_stroke(c + vec2(0.3, 0.32) * s, 0.17 * s, Stroke::new(sw * 0.9, color));
            for (x, y) in [(-0.36, 0.26), (-0.45, -0.14), (-0.12, -0.45), (0.3, -0.3), (0.02, -0.02)] {
                painter.circle_filled(c + vec2(x, y) * s, 0.115 * s, color);
            }
        }
    }
}

fn draw_logo(painter: &egui::Painter, rect: egui::Rect, pal: &Palette) {
    painter.rect_filled(rect, CornerRadius::same(8), pal.accent);
    let inner = egui::Rect::from_center_size(rect.center(), vec2(rect.width() * 0.64, rect.height() * 0.64));
    draw_icon(painter, Icon::Power, inner, pal.on_accent, pal.accent, 2.1);
}

fn draw_light_preview(painter: &egui::Painter, rect: egui::Rect, pal: &Palette, snap: &Snapshot) {
    let center = rect.center();
    let max_r = rect.width().min(rect.height()) * 0.5;
    if snap.on {
        let base = parse_hex_color(&snap.color).unwrap_or(pal.accent);
        let bright = (snap.brightness.clamp(1, 100) as f32 / 100.0).clamp(0.0, 1.0);
        // 柔和光晕（多层低透明度圆）
        let glow_k = 0.45 + 0.55 * bright;
        for (f, a) in [(1.0f32, 20u8), (0.9, 30), (0.8, 44), (0.72, 60)] {
            painter.circle_filled(center, max_r * f, Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), (a as f32 * glow_k) as u8));
        }
        let k = 0.42 + 0.58 * bright;
        let core = Color32::from_rgb((base.r() as f32 * k) as u8, (base.g() as f32 * k) as u8, (base.b() as f32 * k) as u8);
        let r = max_r * 0.64;
        painter.circle_filled(center, r, core);
        // 高光
        painter.circle_filled(center + vec2(-r * 0.3, -r * 0.32), r * 0.3, Color32::from_white_alpha((26.0 * bright) as u8 + 6));
        painter.circle_stroke(center, r, Stroke::new(2.0, pal.card));
        painter.circle_stroke(center, r + 3.0, Stroke::new(1.0, fade(base, 0.35)));
    } else {
        let r = max_r * 0.64;
        painter.circle_filled(center, r, pal.off_fill);
        painter.circle_stroke(center, r, Stroke::new(2.0, pal.off_ring));
        let irect = egui::Rect::from_center_size(center, vec2(r * 0.95, r * 0.95));
        draw_icon(painter, Icon::Power, irect, pal.text_tertiary, pal.off_fill, 2.0);
    }
}

// ===========================================================================
// 基础控件（WinUI / Fluent 风格自绘）
// ===========================================================================

fn card<R>(ui: &mut Ui, pal: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(pal.card)
        .stroke(Stroke::new(1.0, pal.card_border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

fn divider(ui: &mut Ui, pal: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, pal.divider);
}

/// 圆角小徽章（自动模式 / 手动接管 / 已同步 / 点亮 / 熄灭 等）。
fn badge(ui: &mut Ui, pal: &Palette, text: &str, fg: Color32, bg: Color32) -> egui::Rect {
    let galley = ui.painter().layout_no_wrap(text.to_string(), body_font(11.5), fg);
    let w = (galley.size().x + 16.0).ceil();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(11), bg);
    p.galley(egui::pos2(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5), galley, fg);
    let _ = pal;
    rect
}

fn field_label(ui: &mut Ui, pal: &Palette, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).font(body_font(12.0)).color(pal.text_secondary)));
}

/// 设备页统计胶囊（强调色浅底 + 强调色加粗文字）。
fn stat_pill(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) -> egui::Rect {
    let galley = ui.painter().layout_no_wrap(text.to_string(), bold_font(12.3), fg);
    let w = (galley.size().x + 22.0).ceil();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 28.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(14), bg);
    p.galley(egui::pos2(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5), galley, fg);
    rect
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BtnKind {
    Primary,
    Standard,
    Subtle,
}

fn button(ui: &mut Ui, pal: &Palette, kind: BtnKind, label: &str, icon: Option<Icon>, enabled: bool) -> Response {
    button_ex(ui, pal, kind, label, icon, enabled, None)
}

fn button_ex(ui: &mut Ui, pal: &Palette, kind: BtnKind, label: &str, icon: Option<Icon>, enabled: bool, min_width: Option<f32>) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let galley = ui.painter().layout_no_wrap(label.to_string(), body_font(13.5), pal.text);
        let pad_x = 12.0;
        let icon_w = if icon.is_some() { 19.0 } else { 0.0 };
        let mut width = (galley.size().x + pad_x * 2.0 + icon_w).ceil();
        if let Some(mw) = min_width {
            width = width.max(mw);
        }
        let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
        let hovered = response.hovered();
        let pressed = response.is_pointer_button_down_on();
        let (bg, fg, border) = match kind {
            BtnKind::Primary => {
                let bg = if !enabled {
                    fade(pal.accent, 0.45)
                } else if pressed {
                    pal.accent_pressed
                } else if hovered {
                    pal.accent_hover
                } else {
                    pal.accent
                };
                (bg, fade(pal.on_accent, if enabled { 1.0 } else { 0.7 }), Stroke::NONE)
            }
            BtnKind::Standard => {
                let bg = if !enabled {
                    fade(pal.control, 0.6)
                } else if pressed {
                    pal.control_pressed
                } else if hovered {
                    pal.control_hover
                } else {
                    pal.control
                };
                let bcol = if !enabled {
                    fade(pal.control_border, 0.6)
                } else if hovered {
                    pal.control_border_hover
                } else {
                    pal.control_border
                };
                (bg, if enabled { pal.text } else { pal.text_tertiary }, Stroke::new(1.0, bcol))
            }
            BtnKind::Subtle => {
                let bg = if !enabled {
                    Color32::TRANSPARENT
                } else if pressed {
                    pal.control_pressed
                } else if hovered {
                    pal.nav_hover
                } else {
                    Color32::TRANSPARENT
                };
                (bg, if enabled { pal.text } else { pal.text_tertiary }, Stroke::NONE)
            }
        };
        let painter = ui.painter();
        painter.rect(rect, CornerRadius::same(4), bg, border, StrokeKind::Inside);
        let content_w = galley.size().x + icon_w;
        let start_x = rect.center().x - content_w * 0.5;
        if let Some(ic) = icon {
            let irect = egui::Rect::from_center_size(egui::pos2(start_x + 8.0, rect.center().y), vec2(16.0, 16.0));
            draw_icon(painter, ic, irect, fg, bg, 1.6);
        }
        let tx = start_x + icon_w;
        painter.galley(egui::pos2(tx, rect.center().y - galley.size().y * 0.5), galley, fg);
        if enabled && response.hovered() {
            response.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response
        }
    })
    .inner
}

fn icon_button(ui: &mut Ui, pal: &Palette, icon: Icon, enabled: bool, tooltip: &str) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(34.0, 32.0), Sense::click());
        let hovered = enabled && response.hovered();
        let pressed = enabled && response.is_pointer_button_down_on();
        let bg = if !enabled {
            Color32::TRANSPARENT
        } else if pressed {
            pal.control_pressed
        } else if hovered {
            pal.nav_hover
        } else {
            pal.bg
        };
        if bg != pal.bg && bg.a() > 0 {
            ui.painter().rect_filled(rect, CornerRadius::same(4), bg);
        }
        let fg = if enabled { pal.text } else { pal.text_tertiary };
        let irect = egui::Rect::from_center_size(rect.center(), vec2(18.0, 18.0));
        draw_icon(ui.painter(), icon, irect, fg, if bg == pal.bg { pal.bg } else { bg }, 1.7);
        if enabled && response.hovered() {
            response.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response
        }
    })
    .inner
    .on_hover_text(tooltip)
}

/// WinUI 风格 ToggleSwitch：胶囊轨道 + 圆形滑块，带状态切换动画。
fn toggle_switch(ui: &mut Ui, pal: &Palette, on: bool, enabled: bool) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(40.0, 24.0), Sense::click());
        let t = ui.ctx().animate_bool_responsive(response.id.with("switch"), on);
        let hovered = response.hovered();
        let alpha = if enabled { 1.0 } else { 0.45 };
        let track = egui::Rect::from_center_size(rect.center(), vec2(40.0, 20.0));
        let on_fill = if hovered { pal.accent_hover } else { pal.accent };
        let fill = mix(Color32::TRANSPARENT, fade(on_fill, alpha), t);
        let border_color = mix(fade(pal.switch_off_border, alpha), fade(pal.accent, alpha), t);
        let painter = ui.painter();
        painter.rect(track, CornerRadius::same(10), fill, Stroke::new(1.5, border_color), StrokeKind::Inside);
        let knob_x = egui::lerp((track.left() + 10.0)..=(track.right() - 10.0), t);
        let knob_r = if hovered { 6.4 } else { 6.0 };
        let knob_color = mix(fade(pal.switch_off_knob, alpha), fade(pal.on_accent, alpha), t);
        painter.circle_filled(egui::pos2(knob_x, track.center().y), knob_r, knob_color);
        if enabled && response.hovered() {
            response.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response
        }
    })
    .inner
}

/// 自定义 WinUI 风格亮度滑条（1..=100）。返回 (响应, 本帧指针给出的新值)。
fn slider(ui: &mut Ui, pal: &Palette, value: f32, enabled: bool) -> (Response, Option<f32>) {
    slider_range(ui, pal, value, 1.0, 100.0, enabled)
}

/// 通用 WinUI 风格滑条（min..=max，如明度 V 用 0..=100）。返回 (响应, 本帧指针给出的新值)。
fn slider_range(ui: &mut Ui, pal: &Palette, value: f32, min: f32, max: f32, enabled: bool) -> (Response, Option<f32>) {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width().max(120.0), 28.0), Sense::click_and_drag());
        let pad = 11.0;
        let x0 = rect.left() + pad;
        let x1 = rect.right() - pad;
        let mut new_value: Option<f32> = None;
        if response.is_pointer_button_down_on() || response.dragged() || response.clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                let t = ((pos.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
                new_value = Some(min + t * (max - min));
            }
        }
        let shown = new_value.unwrap_or(value).clamp(min, max);
        let t = if max > min { (shown - min) / (max - min) } else { 0.0 };
        let cy = rect.center().y;
        let alpha = if enabled { 1.0 } else { 0.45 };
        let track_rect = egui::Rect::from_min_max(egui::pos2(x0, cy - 2.0), egui::pos2(x1, cy + 2.0));
        ui.painter().rect_filled(track_rect, CornerRadius::same(2), fade(pal.control_border_hover, alpha));
        let knob_x = x0 + (x1 - x0) * t;
        if knob_x > x0 + 0.5 {
            let fill_rect = egui::Rect::from_min_max(egui::pos2(x0, cy - 2.0), egui::pos2(knob_x, cy + 2.0));
            ui.painter().rect_filled(fill_rect, CornerRadius::same(2), fade(pal.accent, alpha));
        }
        let r = if response.hovered() || response.dragged() { 10.5 } else { 9.5 };
        let knob_center = egui::pos2(knob_x, cy);
        // 外圈先画一圈强调色淡边，再画实心圆和内部圆点
        ui.painter().circle_filled(knob_center, r + 3.0, fade(pal.accent, 0.16 * alpha));
        ui.painter().circle_filled(knob_center, r, fade(pal.accent, alpha));
        ui.painter().circle_filled(knob_center, r * 0.42, fade(pal.card, alpha));
        let response = if enabled && (response.hovered() || response.dragged()) {
            response.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response
        };
        (response, new_value)
    })
    .inner
}

/// 颜色预设色块；选中时外圈有强调色描边和勾。
fn swatch(ui: &mut Ui, pal: &Palette, hex: &str, selected: bool, name: &str, enabled: bool) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(38.0, 38.0), Sense::click());
        let color = parse_hex_color(hex).unwrap_or(pal.accent);
        let hovered = response.hovered();
        let p = ui.painter();
        if selected {
            p.rect_stroke(rect.shrink(1.0), CornerRadius::same(9), Stroke::new(2.0, fade(pal.accent, if enabled { 1.0 } else { 0.5 })), StrokeKind::Inside);
        } else if hovered {
            p.rect_stroke(rect.shrink(1.0), CornerRadius::same(9), Stroke::new(1.0, pal.card_border), StrokeKind::Inside);
        }
        let inner = rect.shrink(if selected { 5.0 } else { 4.0 });
        let alpha = if enabled { 1.0 } else { 0.45 };
        p.rect(inner, CornerRadius::same(6), fade(color, alpha), Stroke::new(1.0, fade(pal.text, 0.16 * alpha)), StrokeKind::Inside);
        if selected {
            let lum = 0.2126 * color.r() as f32 + 0.7152 * color.g() as f32 + 0.0722 * color.b() as f32;
            let tick = if lum > 170.0 { Color32::from_rgb(0x1A, 0x1A, 0x1A) } else { Color32::from_rgb(0xFF, 0xFF, 0xFF) };
            draw_icon(p, Icon::Check, egui::Rect::from_center_size(inner.center(), vec2(16.0, 16.0)), tick, color, 2.2);
        }
        if enabled && hovered {
            response.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response
        }
    })
    .inner
    .on_hover_text(format!("{name} {hex}"))
}

fn weekday_chip(ui: &mut Ui, pal: &Palette, label: &str, selected: bool, width: f32, enabled: bool) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
        let hovered = response.hovered();
        let (bg, fg, border) = if selected {
            (pal.accent, pal.on_accent, Stroke::NONE)
        } else {
            let bg = if hovered { pal.control_hover } else { pal.control };
            let border = if hovered { pal.control_border_hover } else { pal.control_border };
            (bg, pal.text, Stroke::new(1.0, border))
        };
        let alpha = if enabled { 1.0 } else { 0.5 };
        let p = ui.painter();
        p.rect(rect, CornerRadius::same(4), fade(bg, alpha), border, StrokeKind::Inside);
        p.text(rect.center(), Align2::CENTER_CENTER, label, body_font(12.5), fade(fg, alpha));
        if enabled && hovered {
            response.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response
        }
    })
    .inner
}

fn segment_button(ui: &mut Ui, pal: &Palette, label: &str, selected: bool, width: f32, enabled: bool) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
        let hovered = response.hovered();
        let (bg, fg, border) = if selected {
            (pal.accent, pal.on_accent, Stroke::NONE)
        } else {
            let bg = if hovered { pal.control_hover } else { pal.control };
            let border = if hovered { pal.control_border_hover } else { pal.control_border };
            (bg, pal.text, Stroke::new(1.0, border))
        };
        let alpha = if enabled { 1.0 } else { 0.5 };
        let p = ui.painter();
        p.rect(rect, CornerRadius::same(4), fade(bg, alpha), border, StrokeKind::Inside);
        p.text(rect.center(), Align2::CENTER_CENTER, label, if selected { bold_font(13.2) } else { body_font(13.2) }, fade(fg, alpha));
        if enabled && hovered {
            response.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response
        }
    })
    .inner
}

/// 轻量文字链按钮（强调色文字 + 悬停底色，高 24px），用于卡片右上角的「查看全部」等。
fn link_button(ui: &mut Ui, pal: &Palette, label: &str, enabled: bool) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let galley = ui.painter().layout_no_wrap(label.to_string(), body_font(12.5), pal.accent);
        let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 16.0, 24.0), Sense::click());
        let bg = if response.hovered() { pal.nav_hover } else { Color32::TRANSPARENT };
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(4), bg);
        p.galley(
            egui::pos2(rect.center().x - galley.size().x * 0.5, rect.center().y - galley.size().y * 0.5),
            galley,
            if enabled { pal.accent } else { pal.text_tertiary },
        );
        if enabled && response.hovered() {
            response.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response
        }
    })
    .inner
}

fn header_chip(ui: &mut Ui, pal: &Palette, dot: Color32, label: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), body_font(12.3), pal.text);
    let w = (galley.size().x + 16.0 + 8.0 + 14.0).ceil();
    let (rect, response) = ui.allocate_exact_size(vec2(w, 30.0), Sense::click());
    let hovered = response.hovered();
    let bg = if hovered { pal.subtle_hover } else { pal.subtle };
    let border = if hovered { pal.control_border_hover } else { pal.card_border };
    let p = ui.painter();
    p.rect(rect, CornerRadius::same(15), bg, Stroke::new(1.0, border), StrokeKind::Inside);
    p.circle_filled(egui::pos2(rect.left() + 14.0, rect.center().y), 4.0, dot);
    p.galley(egui::pos2(rect.left() + 25.0, rect.center().y - galley.size().y * 0.5), galley, pal.text);
    if response.hovered() {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
    .on_hover_text("查看后端与设备")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BarKind {
    Info,
    Success,
    Warning,
    Error,
}

/// WinUI InfoBar：圆角浅色底 + 状态图标 + 可换行说明 + 可选关闭按钮 + 额外操作区。
fn info_bar<R>(ui: &mut Ui, pal: &Palette, kind: BarKind, title: Option<&str>, text: &str, closable: bool, add: impl FnOnce(&mut Ui) -> R) -> (bool, R) {
    let (icon, color, bg) = match kind {
        BarKind::Info => (Icon::Info, pal.info, pal.info_bg),
        BarKind::Success => (Icon::Success, pal.success, pal.success_bg),
        BarKind::Warning => (Icon::Warning, pal.warning, pal.warning_bg),
        BarKind::Error => (Icon::Error, pal.danger, pal.danger_bg),
    };
    let mut closed = false;
    let mut extra: Option<R> = None;
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, fade(color, 0.25)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (irect, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                draw_icon(ui.painter(), icon, irect.shrink(0.5), color, pal.card, 1.8);
                // 关闭按钮 34px + 与文字列的 8px 间距
                let reserve = if closable { 42.0 } else { 0.0 };
                let text_w = (ui.available_width() - reserve - 2.0).max(80.0);
                ui.allocate_ui_with_layout(vec2(text_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(text_w);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    if let Some(t) = title {
                        ui.add(egui::Label::new(RichText::new(t).font(bold_font(13.5)).color(pal.text)).wrap());
                    }
                    ui.add(egui::Label::new(RichText::new(text).font(body_font(12.8)).color(pal.text_secondary)).wrap());
                    extra = Some(add(ui));
                });
                if closable {
                    if icon_button(ui, pal, Icon::Close, true, "关闭提示").clicked() {
                        closed = true;
                    }
                }
            });
        });
    (closed, extra.expect("info_bar 内容闭包必定会被调用"))
}

/// 「标签 —— 值」信息行（右对齐值）。
fn kv_row(ui: &mut Ui, pal: &Palette, key: &str, value: &str, wrap: bool) {
    ui.horizontal(|ui| {
        ui.add(egui::Label::new(RichText::new(key).font(body_font(12.5)).color(pal.text_secondary)));
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            let label = egui::Label::new(RichText::new(value).font(body_font(12.5)).color(pal.text));
            if wrap {
                ui.add(label.wrap());
            } else {
                ui.add(label);
            }
        });
    });
}

// ===========================================================================
// 应用状态与生命周期
// ===========================================================================

/// 开机自启状态缓存（来自 lumen::service::autostart_status；只在进入设置页/刷新/操作完成后读取）。
#[derive(Clone, Default)]
struct AutostartSnap {
    installed: bool,
    mechanism: String,
    detail: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Overview,
    Schedule,
    Devices,
    Logs,
    Settings,
}

const PAGES: [Page; 5] = [Page::Overview, Page::Schedule, Page::Devices, Page::Logs, Page::Settings];

impl Page {
    fn title(self) -> &'static str {
        match self {
            Page::Overview => "概览",
            Page::Schedule => "定时",
            Page::Devices => "设备",
            Page::Logs => "日志",
            Page::Settings => "设置",
        }
    }
    fn subtitle(self) -> &'static str {
        match self {
            Page::Overview => "实时掌握机箱灯光的开关、亮度与定时安排",
            Page::Schedule => "按星期与时间自动点亮或熄灭灯光，到点自动生效",
            Page::Devices => "管理后端连接，逐台接管设备并设置独立灯光方案",
            Page::Logs => "最近的控制、定时与同步记录（最新在上）",
            Page::Settings => "开机自启、托盘与后台、运行环境与版本信息",
        }
    }
    fn nav_label(self) -> &'static str {
        self.title()
    }
    fn icon(self) -> Icon {
        match self {
            Page::Overview => Icon::Grid,
            Page::Schedule => Icon::Clock,
            Page::Devices => Icon::Chip,
            Page::Logs => Icon::List,
            Page::Settings => Icon::Settings,
        }
    }
}

struct ThemeState {
    dark: bool,
    user_set: bool,
}

struct LumenApp {
    core: Arc<Mutex<Core>>,
    signals: GuiSignals,
    port: u16,
    /// 当前托盘图标；None 可能是「主动隐藏」或「系统托盘不可用」，需结合 tray_supported 判断。
    tray: Option<TrayIcon>,
    /// 系统托盘功能是否可用（create_tray 是否成功；与当前是否显示托盘图标无关）。
    tray_supported: bool,
    /// 当前托盘图标显隐是否已按快照中的 hide_tray_icon 应用（避免每帧重复创建/丢弃）。
    hide_tray_applied: bool,
    worker: Option<JoinHandle<()>>,
    shutdown: Arc<AtomicBool>,
    quit_flag: Arc<AtomicBool>,
    dirty: Arc<AtomicBool>,
    visible_flag: Arc<AtomicBool>,
    /// 请求托盘工作线程把窗口收进托盘（不能在 UI 线程直接操作原生窗口）。
    hide_request: Arc<AtomicBool>,
    /// 首帧在 UI 线程获取并缓存的原生窗口句柄；托盘工作线程恢复/退出时直接复用，避免跨线程枚举窗口。
    hwnd_cache: Arc<Mutex<Option<isize>>>,
    /// 托盘工作线程完成原生恢复后置位，由 UI 线程在 update 里发送 ViewportCommand 同步 winit/egui 可见与焦点状态。
    restore_request: Arc<AtomicBool>,
    egui_ctx: egui::Context,
    task_tx: Sender<Result<String, String>>,
    task_rx: Receiver<Result<String, String>>,
    busy: Arc<AtomicBool>,
    busy_label: Option<String>,
    page: Page,
    theme: ThemeState,
    snapshot: Snapshot,
    snapshot_ok: bool,
    last_refresh: Instant,
    first_frame: bool,
    start_minimized: bool,
    hidden_to_tray: bool,
    quitting: bool,
    global_error: Option<String>,
    notice: Option<(String, Instant)>,
    color_input: String,
    color_error: Option<String>,
    brightness_draft: Option<u8>,
    schedule_name: String,
    schedule_time: String,
    schedule_action_on: bool,
    schedule_days: [bool; 7],
    schedule_enabled: bool,
    schedule_error: Option<String>,
    /// 定时表单：适用设备（空 = 全部受接管设备；非空 = 设备名列表，保留未发现/通配符 target）。
    schedule_targets: Vec<String>,
    /// 定时表单：正在编辑的规则 (index, 开始编辑时的规则名)；None 表示新增模式。
    editing_schedule: Option<(usize, String)>,
    /// 概览颜色：调色盘是否展开与其本地状态（只影响 color_input/预览，不直接写 Core）。
    color_wheel_open: bool,
    color_wheel: WheelState,
    detected_openrgb: Option<PathBuf>,
    confirm_mock: bool,
    /// 设备页：按设备名维护的自定义方案草稿。
    device_drafts: HashMap<String, DeviceDraft>,
    /// 当前后台任务对应的设备名（成功完成后丢弃该设备的草稿并按 Core 重建）。
    pending_device: Option<String>,
    /// 设置页：开机自启状态缓存（首次进入设置页/手动刷新/操作完成后读取，不在每帧查询）。
    autostart_status: Option<AutostartSnap>,
    autostart_loaded: bool,
    /// 是否有正在执行的开机自启安装/卸载任务（完成后重新读取状态，成功失败都刷新）。
    pending_autostart: bool,
}

impl LumenApp {
    fn new(cc: &eframe::CreationContext<'_>, core: Arc<Mutex<Core>>, signals: GuiSignals, port: u16, minimized: bool) -> Result<Self, String> {
        install_fonts(&cc.egui_ctx);
        install_style(&cc.egui_ctx);
        let theme_dark = cc.egui_ctx.system_theme().map(|t| t == Theme::Dark).unwrap_or(false);

        let (snapshot, snapshot_ok, mut global_error) = match read_snapshot(&core) {
            Ok(snap) => (snap, true, None),
            Err(err) => (Snapshot::default(), false, Some(err)),
        };

        // 先尝试创建托盘图标以判断系统托盘是否可用；即使配置要求隐藏图标，也保留 TrayIcon 对象，
        // 只是调用 tray-icon 的 set_visible(false) 从通知区域移除（之后 set_visible(true) 即可恢复，无需销毁重建）。
        let (tray, tray_error) = match create_tray() {
            Ok(tray) => (Some(tray), None),
            Err(err) => (None, Some(err)),
        };
        let tray_supported = tray.is_some();
        // 配置要求隐藏托盘图标（且托盘可用）：创建后立即隐藏，不显示图标，也不报“托盘不可用”。
        let hide_tray_applied = tray_supported && snapshot.hide_tray_icon;
        if hide_tray_applied {
            if let Some(t) = tray.as_ref() {
                let _ = t.set_visible(false);
            }
        }
        if let Some(err) = &tray_error {
            let msg = format!("系统托盘不可用（{err}）。窗口会正常显示，关闭窗口将直接退出 Lumen。");
            global_error = Some(match global_error {
                Some(prev) => format!("{prev}\n{msg}"),
                None => msg,
            });
        }

        let shutdown = Arc::new(AtomicBool::new(false));
        let quit_flag = Arc::new(AtomicBool::new(false));
        let dirty = Arc::new(AtomicBool::new(false));
        // 只有「以最小化启动且托盘功能可用」时窗口初始才是隐藏的；托盘不可用必须显示窗口。
        // 注意：托盘图标被配置隐藏（hide_tray_icon=true）时仍算托盘可用，--minimized 启动依旧安静驻留后台。
        let visible_flag = Arc::new(AtomicBool::new(!minimized || !tray_supported));
        let hide_request = Arc::new(AtomicBool::new(false));
        let hwnd_cache = Arc::new(Mutex::new(None::<isize>));
        let restore_request = Arc::new(AtomicBool::new(false));
        let busy = Arc::new(AtomicBool::new(false));
        let (task_tx, task_rx) = mpsc::channel::<Result<String, String>>();
        let worker = spawn_tray_worker(
            cc.egui_ctx.clone(),
            core.clone(),
            signals.clone(),
            shutdown.clone(),
            quit_flag.clone(),
            dirty.clone(),
            visible_flag.clone(),
            hide_request.clone(),
            hwnd_cache.clone(),
            restore_request.clone(),
        );

        let color_input = if snapshot.color.is_empty() { "#005FB8".to_string() } else { snapshot.color.clone() };
        let detected_openrgb = lumen::backend::openrgb_service::resolve_openrgb_executable("");
        let color_wheel = WheelState::from_hex_seed(&color_input);

        Ok(Self {
            core,
            signals,
            port,
            tray,
            tray_supported,
            hide_tray_applied,
            worker,
            shutdown,
            quit_flag,
            dirty,
            visible_flag,
            hide_request,
            hwnd_cache,
            restore_request,
            egui_ctx: cc.egui_ctx.clone(),
            task_tx,
            task_rx,
            busy,
            busy_label: None,
            page: Page::Overview,
            theme: ThemeState { dark: theme_dark, user_set: false },
            snapshot,
            snapshot_ok,
            last_refresh: Instant::now(),
            first_frame: true,
            start_minimized: minimized,
            hidden_to_tray: false,
            quitting: false,
            global_error,
            notice: None,
            color_input,
            color_error: None,
            brightness_draft: None,
            schedule_name: String::new(),
            schedule_time: "23:30".to_string(),
            schedule_action_on: false,
            schedule_days: [true; 7],
            schedule_enabled: true,
            schedule_error: None,
            schedule_targets: Vec::new(),
            editing_schedule: None,
            color_wheel_open: false,
            color_wheel,
            detected_openrgb,
            confirm_mock: false,
            device_drafts: HashMap::new(),
            pending_device: None,
            autostart_status: None,
            autostart_loaded: false,
            pending_autostart: false,
        })
    }

    // ---------- 窗口 / 信号 ----------

    fn show_window(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        self.visible_flag.store(true, Ordering::SeqCst);
        self.hidden_to_tray = false;
    }

    /// 处理关闭按钮、托盘/API 的显示与退出请求。
    fn handle_window_events(&mut self, ctx: &egui::Context) {
        // 托盘工作线程已用原生 ShowWindow 还原窗口；这里由 UI 线程同步 winit/egui 视口状态并唤醒重绘。
        if self.restore_request.swap(false, Ordering::SeqCst) {
            self.show_window(ctx);
        }
        if self.signals.take_show() {
            self.show_window(ctx);
        }
        if self.signals.quit_requested() || self.quit_flag.load(Ordering::SeqCst) {
            self.quitting = true;
        }
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if close_requested {
            if self.quitting || !self.tray_supported {
                // 真正退出（或系统托盘功能不可用，不能让窗口变成看不见的僵尸进程）：不发送 CancelClose，允许关闭。
                // 注意：托盘图标被用户主动隐藏（tray_supported=true 但 tray=None）时仍走下面的收后台分支，点 X 不退出。
                self.quitting = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            } else {
                // 关闭按钮 X = 收进系统托盘通知区（隐藏图标溢出区）：切工具窗口 + 最小化，
                // 任务栏按钮消失且 Alt+Tab 切不到；进程与托盘继续运行。任务栏的“—”最小化按钮仍是普通最小化到任务栏。
                // 只有托盘「退出」/API shutdown 才真正退出。
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.hide_request.store(true, Ordering::SeqCst);
                #[cfg(not(target_os = "windows"))]
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                self.visible_flag.store(false, Ordering::SeqCst);
                self.hidden_to_tray = true;
                self.brightness_draft = None;
                self.confirm_mock = false;
            }
        } else if self.quitting {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    // ---------- 快照 / Core 操作 ----------

    fn refresh_snapshot(&mut self) {
        match read_snapshot(&self.core) {
            Ok(snap) => {
                self.snapshot = snap;
                self.snapshot_ok = true;
            }
            Err(err) => {
                if !self.snapshot_ok {
                    self.global_error = Some(err);
                }
            }
        }
        self.last_refresh = Instant::now();
        // 快照刷新后同步托盘图标显隐（覆盖：设置页开关、配置文件热重载、启动后首次同步等）
        self.sync_tray_visibility();
    }

    /// 让托盘图标的显示/隐藏与快照中的 hide_tray_icon 一致：只在状态变化时动作一次。
    /// 使用 tray-icon 自带的 `TrayIcon::set_visible(false/true)` 向托盘图标窗口发送 WM_USER_HIDE/SHOW_TRAYICON：
    /// 只移除/恢复通知区图标，不销毁 TrayIcon、不影响托盘工作线程、全局 MenuEvent/TrayIconEvent receiver 与后台 Core。
    /// 相比 drop 后重建：不会触发 tray-icon Drop 的 NIM_DELETE 报错，也不会丢失托盘图标对象；主动隐藏时程序照常后台运行。
    fn sync_tray_visibility(&mut self) {
        if !self.tray_supported {
            return;
        }
        let want_hide = self.snapshot.hide_tray_icon;
        if want_hide == self.hide_tray_applied {
            return;
        }
        let result = match self.tray.as_ref() {
            Some(tray) => tray.set_visible(!want_hide),
            None => return,
        };
        match result {
            Ok(()) => {
                self.hide_tray_applied = want_hide;
                if !want_hide {
                    self.notice = Some(("已恢复显示系统托盘图标。".to_string(), Instant::now()));
                }
            }
            Err(err) => {
                self.hide_tray_applied = want_hide;
                self.global_error = Some(format!(
                    "切换托盘图标显示失败：{err}。Lumen 仍在后台运行；可再次切换「隐藏系统托盘图标」重试。"
                ));
            }
        }
    }

    /// 同步执行一次 Core 操作（短操作）。成功后立即刷新快照；失败返回错误文本由调用方决定显示位置。
    fn core_try<R>(&mut self, f: impl FnOnce(&mut Core) -> Result<R, String>) -> Result<R, String> {
        if self.busy.load(Ordering::SeqCst) {
            return Err("正在处理后端操作，请稍候片刻再试。".to_string());
        }
        let result = {
            let mut guard = lock_core(&self.core);
            f(&mut guard)
        };
        if result.is_ok() {
            self.refresh_snapshot();
        }
        result
    }

    /// 把可能耗时数秒的操作（连接 OpenRGB、刷新设备）放到后台线程，期间界面不拿 Core 锁、保持响应。
    fn spawn_task(&mut self, label: &str, f: impl FnOnce(&mut Core) -> Result<String, String> + Send + 'static) {
        if self.busy.load(Ordering::SeqCst) {
            self.notice = Some(("已有后台操作正在进行，请稍候…".to_string(), Instant::now()));
            return;
        }
        self.busy.store(true, Ordering::SeqCst);
        self.busy_label = Some(label.to_string());
        self.global_error = None;
        let core = self.core.clone();
        let tx = self.task_tx.clone();
        let ctx = self.egui_ctx.clone();
        let spawned = std::thread::Builder::new().name("lumen-gui-task".into()).spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut guard = lock_core(&core);
                f(&mut *guard)
            }));
            let result = match outcome {
                Ok(result) => result,
                Err(_) => Err("后台操作意外中断，请重试。".to_string()),
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        if let Err(err) = spawned {
            self.busy.store(false, Ordering::SeqCst);
            self.busy_label = None;
            self.pending_device = None;
            self.pending_autostart = false;
            self.global_error = Some(format!("无法启动后台操作线程：{err}"));
        }
    }

    fn poll_task(&mut self) {
        loop {
            match self.task_rx.try_recv() {
                Ok(result) => {
                    self.busy.store(false, Ordering::SeqCst);
                    self.busy_label = None;
                    let pending_device = self.pending_device.take();
                    let pending_autostart = std::mem::take(&mut self.pending_autostart);
                    match result {
                        Ok(msg) => {
                            self.global_error = None;
                            self.notice = Some((msg, Instant::now()));
                            // 设备接管/方案操作成功：把该设备草稿标记为干净；下一次同步会按 Core 最新状态重建色值/方案
                            // （保留 wheel_open，让调色盘在「应用方案」后保持展开；不覆盖失败的草稿）。
                            if let Some(name) = pending_device {
                                if let Some(draft) = self.device_drafts.get_mut(&name) {
                                    draft.dirty = false;
                                    draft.error = None;
                                }
                            }
                        }
                        Err(err) => {
                            // 失败时保留设备草稿，方便用户修正后重试。
                            self.global_error = Some(err);
                        }
                    }
                    self.detected_openrgb = lumen::backend::openrgb_service::resolve_openrgb_executable("");
                    self.refresh_snapshot();
                    // 开机自启安装/卸载任务结束（无论成功或失败）：重新读取并缓存真实状态
                    if pending_autostart {
                        self.refresh_autostart();
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.busy.store(false, Ordering::SeqCst);
                    self.busy_label = None;
                    self.pending_device = None;
                    self.pending_autostart = false;
                    break;
                }
            }
        }
    }

    // ---------- 设备接管与独立方案 ----------

    /// 让每台已接管设备的本地自定义草稿与 Core 状态同步：未编辑的草稿跟随最新 Core 值，
    /// 正在编辑（dirty）或待应用的草稿不会被轮询刷新覆盖；不再接管的设备移除草稿。
    fn sync_device_drafts(&mut self, snap: &Snapshot) {
        self.device_drafts.retain(|name, _| snap.devices.iter().any(|d| d.selected && &d.name == name));
        let global_color = normalize_hex(&snap.color).unwrap_or_else(|| snap.color.to_ascii_uppercase());
        let global_brightness = snap.brightness.clamp(1, 100);
        for dev in snap.devices.iter().filter(|d| d.selected) {
            let mode = scheme_mode(&dev.scheme);
            let (seed_color, seed_brightness) = if mode == DeviceSchemeMode::Custom {
                (
                    dev.scheme_color.as_deref().and_then(normalize_hex).unwrap_or_else(|| global_color.clone()),
                    dev.scheme_brightness.unwrap_or(global_brightness).clamp(1, 100),
                )
            } else {
                (global_color.clone(), global_brightness)
            };
            let seed = (mode.as_str().to_string(), seed_color.clone(), seed_brightness);
            match self.device_drafts.get_mut(&dev.name) {
                Some(draft) => {
                    if draft.seed != seed && !draft.dirty {
                        draft.seed = seed;
                        draft.selected_mode = mode;
                        draft.color_input = seed_color.clone();
                        draft.brightness = seed_brightness;
                        draft.error = None;
                        draft.wheel = WheelState::from_hex_seed(&seed_color);
                    }
                }
                None => {
                    self.device_drafts.insert(
                        dev.name.clone(),
                        DeviceDraft {
                            selected_mode: mode,
                            wheel: WheelState::from_hex_seed(&seed_color),
                            color_input: seed_color,
                            brightness: seed_brightness,
                            dirty: false,
                            seed,
                            error: None,
                            wheel_open: false,
                        },
                    );
                }
            }
        }
    }

    /// 启动一个与某台设备相关的后台 Core 操作。成功后 poll_task 丢弃该设备草稿并按 Core 重建；失败保留草稿并显示错误。
    fn spawn_device_task(&mut self, device_name: &str, label: &str, f: impl FnOnce(&mut Core) -> Result<String, String> + Send + 'static) {
        if self.busy.load(Ordering::SeqCst) {
            self.notice = Some(("正在处理后端操作，请稍候片刻再试。".to_string(), Instant::now()));
            return;
        }
        self.pending_device = Some(device_name.to_string());
        self.spawn_task(label, f);
    }

    fn toggle_device_enabled(&mut self, dev: &DeviceSnap, target: bool) {
        let name = dev.name.clone();
        let label = format!("正在{}对「{name}」的接管…", if target { "开启" } else { "取消" });
        let key = name.clone();
        self.spawn_device_task(&key, &label, move |core| {
            core.set_device_enabled_at(&name, target, Local::now())?;
            Ok(if target {
                format!("已接管「{name}」，可在它的卡片下方选择独立灯光方案。")
            } else {
                format!("已取消接管「{name}」，Lumen 不再向这台设备写入灯光。")
            })
        });
    }

    /// 立即切换为「跟随全局」或「保持熄灭」（自定义方案由卡片内「应用方案」提交）。
    fn set_device_scheme_now(&mut self, dev: &DeviceSnap, mode: DeviceSchemeMode) {
        if mode == DeviceSchemeMode::Custom {
            return;
        }
        let name = dev.name.clone();
        let label = format!("正在更新「{name}」的灯光方案…");
        let key = name.clone();
        self.spawn_device_task(&key, &label, move |core| {
            core.set_device_scheme_at(&name, mode, None, None, Local::now())?;
            let msg = match mode {
                DeviceSchemeMode::Inherit => format!("「{name}」已改为跟随全局颜色与亮度。"),
                DeviceSchemeMode::Off => format!("「{name}」已改为保持熄灭（全局开灯时也不亮）。"),
                DeviceSchemeMode::Custom => format!("「{name}」已改为自定义方案。"),
            };
            Ok(msg)
        });
    }

    /// 校验本地草稿后，把自定义颜色/亮度写入 Core（后台执行，不在 egui 帧里长时间持锁）。
    fn apply_device_custom(&mut self, dev: &DeviceSnap) {
        let Some((raw_color, brightness)) = self
            .device_drafts
            .get(&dev.name)
            .map(|d| (d.color_input.trim().to_string(), d.brightness.clamp(1, 100)))
        else {
            return;
        };
        let Some(hex) = normalize_hex(&raw_color) else {
            if let Some(draft) = self.device_drafts.get_mut(&dev.name) {
                draft.error = Some("颜色格式不正确，请输入 #RRGGBB（6 位十六进制，例如 #FF8800）。".to_string());
            }
            return;
        };
        if let Some(draft) = self.device_drafts.get_mut(&dev.name) {
            draft.error = None;
            draft.color_input = hex.clone();
        }
        let name = dev.name.clone();
        let label = format!("正在为「{name}」应用自定义灯光方案…");
        let key = name.clone();
        self.spawn_device_task(&key, &label, move |core| {
            core.set_device_scheme_at(&name, DeviceSchemeMode::Custom, Some(&hex), Some(brightness), Local::now())?;
            Ok(format!("「{name}」已应用自定义方案：{hex} · {brightness}%。"))
        });
    }

    // ---------- 各操作 ----------

    fn apply_color_input(&mut self, snap: &Snapshot) {
        let raw = self.color_input.trim().to_string();
        let Some(hex) = normalize_hex(&raw) else {
            self.color_error = Some("颜色格式不正确，请输入 #RRGGBB（6 位十六进制，例如 #00A2FF）。".to_string());
            return;
        };
        if hex.eq_ignore_ascii_case(&snap.color) {
            self.color_error = None;
            self.color_input = hex;
            return;
        }
        let wanted = hex.clone();
        match self.core_try(move |core| core.set_color_at(&wanted, Local::now())) {
            Ok(()) => {
                self.color_error = None;
                self.global_error = None;
                self.color_input = hex.clone();
                self.notice = Some((format!("颜色已设为 {hex}"), Instant::now()));
            }
            Err(err) => {
                self.color_error = Some(format!("设置颜色失败：{err}"));
            }
        }
    }

    /// 重置定时表单为「新增」默认值并退出编辑态。
    fn reset_schedule_form(&mut self) {
        self.editing_schedule = None;
        self.schedule_name.clear();
        self.schedule_time = "23:30".to_string();
        self.schedule_action_on = false;
        self.schedule_days = [true; 7];
        self.schedule_enabled = true;
        self.schedule_targets.clear();
        self.schedule_error = None;
    }

    fn cancel_schedule_edit(&mut self) {
        self.reset_schedule_form();
    }

    /// 用一条已有规则回填右侧表单并进入编辑模式。
    fn start_edit_schedule(&mut self, s: &ScheduleSnap) {
        self.editing_schedule = Some((s.index, s.name.clone()));
        self.schedule_name = s.name.clone();
        self.schedule_time = s.at.clone();
        self.schedule_action_on = s.action == "on";
        self.schedule_days = [false; 7];
        for d in &s.days {
            if let Some(day) = Day::parse(d) {
                let idx = match day {
                    Day::Mon => 0,
                    Day::Tue => 1,
                    Day::Wed => 2,
                    Day::Thu => 3,
                    Day::Fri => 4,
                    Day::Sat => 5,
                    Day::Sun => 6,
                };
                self.schedule_days[idx] = true;
            }
        }
        self.schedule_enabled = s.enabled;
        self.schedule_targets = s.targets.clone();
        self.schedule_error = None;
    }

    /// 点击「适用设备」里的某台设备：当前为「全部设备」时切换为「仅选该设备」；否则切换该设备选中状态；
    /// 若取消后列表为空，自动回到「全部设备」。
    fn toggle_schedule_target(&mut self, name: &str) {
        if self.schedule_targets.is_empty() {
            self.schedule_targets.push(name.to_string());
        } else if let Some(pos) = self.schedule_targets.iter().position(|t| t.eq_ignore_ascii_case(name)) {
            self.schedule_targets.remove(pos);
        } else {
            self.schedule_targets.push(name.to_string());
        }
        self.schedule_error = None;
    }

    /// 每帧（定时页）核对正在编辑的规则是否仍在列表中：索引变化时按原规则名重新定位；
    /// 规则被删除（或列表变化后再也找不到）则退出编辑态并重置表单。
    fn reconcile_schedule_edit(&mut self) {
        let Some((idx, name)) = self.editing_schedule.clone() else {
            return;
        };
        let schedules = self.snapshot.schedules.clone();
        if let Some(s) = schedules.get(idx) {
            if s.index == idx && s.name.eq_ignore_ascii_case(&name) {
                return;
            }
        }
        if let Some(s) = schedules.iter().find(|s| s.name.eq_ignore_ascii_case(&name)) {
            self.editing_schedule = Some((s.index, name));
        } else {
            self.reset_schedule_form();
            self.notice = Some((format!("正在编辑的规则「{name}」已不存在，已退出编辑模式。"), Instant::now()));
        }
    }

    fn submit_schedule(&mut self) {
        let name = self.schedule_name.trim().to_string();
        if name.is_empty() {
            self.schedule_error = Some("请填写规则名称，例如「晚安熄灯」。".to_string());
            return;
        }
        let at = self.schedule_time.trim().to_string();
        if !valid_hhmm(&at) {
            self.schedule_error = Some("时间格式应为 HH:MM（24 小时制），例如 23:30 或 07:00。".to_string());
            return;
        }
        let days: Vec<Day> = Day::ALL
            .iter()
            .zip(self.schedule_days.iter())
            .filter(|(_, on)| **on)
            .map(|(day, _)| *day)
            .collect();
        if days.is_empty() {
            self.schedule_error = Some("请至少选择一个重复星期（一 至 日）。".to_string());
            return;
        }
        // 适用设备：去空白并按名称去重（忽略大小写）；空列表 = 全部受接管设备。未发现/通配符 target 原样保留。
        let mut targets: Vec<String> = Vec::new();
        for t in &self.schedule_targets {
            let t = t.trim();
            if t.is_empty() {
                continue;
            }
            if !targets.iter().any(|existing| existing.eq_ignore_ascii_case(t)) {
                targets.push(t.to_string());
            }
        }
        if targets.len() > 64 {
            self.schedule_error = Some("一条定时规则最多指定 64 台设备，请减少适用设备。".to_string());
            return;
        }
        let action = if self.schedule_action_on { Action::On } else { Action::Off };
        let draft = ScheduleDraft { name, action, at, days, enabled: self.schedule_enabled, targets };
        let editing = self.editing_schedule.clone();
        if let Some((index, _)) = editing {
            // 编辑已有规则：调用 update_schedule_at，成功后退出编辑态并重置表单；失败保留输入与错误提示。
            match self.core_try(move |core| core.update_schedule_at(index, draft, Local::now())) {
                Ok(updated) => {
                    self.reset_schedule_form();
                    self.global_error = None;
                    self.notice = Some((
                        format!(
                            "已保存定时「{}」：{} {} · 适用：{}",
                            updated.name,
                            updated.at,
                            updated.action.label_cn(),
                            schedule_targets_label(&updated.targets)
                        ),
                        Instant::now(),
                    ));
                }
                Err(err) => {
                    self.schedule_error = Some(err);
                }
            }
        } else {
            match self.core_try(move |core| core.add_schedule_at(draft, Local::now())) {
                Ok(added) => {
                    self.reset_schedule_form();
                    self.global_error = None;
                    self.notice = Some((
                        format!(
                            "已添加定时「{}」：{} {} · 适用：{}",
                            added.name,
                            added.at,
                            added.action.label_cn(),
                            schedule_targets_label(&added.targets)
                        ),
                        Instant::now(),
                    ));
                }
                Err(err) => {
                    self.schedule_error = Some(err);
                }
            }
        }
    }

    fn start_refresh(&mut self) {
        self.spawn_task("正在刷新设备并重新同步灯光状态…", |core| {
            core.refresh_now()?;
            Ok("已刷新设备并重新同步灯光状态。".to_string())
        });
    }

    fn start_mock_switch(&mut self) {
        self.spawn_task("正在切换到演示模式…", |core| {
            core.apply_mock_backend_at(Local::now())?;
            Ok("已切换到演示模式（不会控制真实硬件），可随时重新选择 OpenRGB.exe 切回。".to_string())
        });
    }

    fn start_openrgb_switch(&mut self, path: PathBuf) {
        let label = format!("正在连接 OpenRGB 并启动后端（{}）…", path.display());
        let display = path.display().to_string();
        self.confirm_mock = false;
        self.spawn_task(&label, move |core| {
            core.apply_openrgb_path_at(&path, Local::now())?;
            Ok(format!("已切换到 OpenRGB 后端：{display}。若 OpenRGB 刚被拉起，设备列表可能需要几秒才会更新，可稍后点击「刷新设备」。"))
        });
    }

    fn pick_openrgb(&mut self) {
        let picked = rfd::FileDialog::new().set_title("选择 OpenRGB.exe").add_filter("OpenRGB 可执行文件", &["exe"]).pick_file();
        if let Some(path) = picked {
            self.start_openrgb_switch(path);
        }
    }

    // ---------- 侧栏与页头 ----------

    fn ui_sidebar(&mut self, ui: &mut Ui, pal: &Palette, compact: bool) {
        let w = ui.available_width();
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if compact {
                ui.add_space(((w - 32.0) * 0.5).max(0.0));
                let (irect, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
                draw_logo(ui.painter(), irect, pal);
            } else {
                ui.add_space(16.0);
                let (irect, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
                draw_logo(ui.painter(), irect, pal);
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add(egui::Label::new(RichText::new("Lumen").font(bold_font(17.0)).color(pal.text)));
                    ui.add(egui::Label::new(RichText::new("机箱灯光管家").font(body_font(11.0)).color(pal.text_tertiary)));
                });
            }
        });
        ui.add_space(20.0);
        if !compact {
            ui.horizontal(|ui| {
                ui.add_space(18.0);
                ui.add(egui::Label::new(RichText::new("导航").font(body_font(11.0)).color(pal.text_tertiary)));
            });
            ui.add_space(2.0);
        }
        for page in PAGES {
            let selected = self.page == page;
            let (id, full) = ui.allocate_space(vec2(w, 42.0));
            let rect = full.shrink2(vec2(10.0, 1.0));
            let resp = ui.interact(rect, id, Sense::click());
            let bg = if selected {
                Some(pal.nav_selected)
            } else if resp.hovered() {
                Some(pal.nav_hover)
            } else {
                None
            };
            let p = ui.painter();
            if let Some(bg) = bg {
                p.rect_filled(rect, CornerRadius::same(6), bg);
            }
            if selected {
                p.rect_filled(
                    egui::Rect::from_min_size(egui::pos2(rect.left(), rect.center().y - 8.0), vec2(3.0, 16.0)),
                    CornerRadius::same(2),
                    pal.accent,
                );
            }
            let fg = pal.text;
            let irect = if compact {
                egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.center().y), vec2(19.0, 19.0))
            } else {
                egui::Rect::from_center_size(egui::pos2(rect.left() + 23.0, rect.center().y), vec2(19.0, 19.0))
            };
            draw_icon(p, page.icon(), irect, fg, bg.unwrap_or(pal.bg), 1.7);
            if !compact {
                let font = if selected { bold_font(13.8) } else { body_font(13.8) };
                p.text(egui::pos2(rect.left() + 42.0, rect.center().y), Align2::LEFT_CENTER, page.nav_label(), font, fg);
            }
            let resp = if resp.hovered() { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
            let resp = if compact { resp.on_hover_text(page.nav_label()) } else { resp };
            if resp.clicked() && self.page != page {
                self.page = page;
                self.confirm_mock = false;
                if page == Page::Devices {
                    self.detected_openrgb = lumen::backend::openrgb_service::resolve_openrgb_executable("");
                }
                if page == Page::Settings {
                    // 进入设置页时读取一次开机自启状态（只在点击切换页面时调用，不每帧查询）
                    self.refresh_autostart();
                }
            }
        }

        // 底部：守护/同步状态徽章 + 版本
        let sn = &self.snapshot;
        let (guard_text, guard_fg, guard_bg) = if sn.pid != 0 {
            ("守护运行中", pal.success, pal.success_bg)
        } else {
            ("守护未运行", pal.text_secondary, pal.subtle)
        };
        let (sync_text, sync_fg, sync_bg) = if !sn.backend.ok {
            ("后端未连接", pal.danger, pal.danger_bg)
        } else if sn.in_sync {
            ("已同步", pal.success, pal.success_bg)
        } else {
            ("同步中", pal.warning, pal.warning_bg)
        };
        let bottom_h = if compact { 42.0 } else { 92.0 };
        ui.add_space((ui.available_height() - bottom_h).max(8.0));
        if compact {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.5, sync_fg);
            });
        } else {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add_space(14.0);
                badge(ui, pal, guard_text, guard_fg, guard_bg);
                badge(ui, pal, sync_text, sync_fg, sync_bg);
            });
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                let port = if sn.port != 0 { sn.port } else { self.port };
                ui.add(egui::Label::new(RichText::new(format!("v{APP_VERSION} · 本地 API :{port}")).font(body_font(11.0)).color(pal.text_tertiary)));
            });
        }
        ui.add_space(14.0);
    }

    fn ui_header(&mut self, ui: &mut Ui, pal: &Palette, snap: &Snapshot) {
        let page = self.page;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(egui::Label::new(RichText::new(page.title()).font(bold_font(28.0)).color(pal.text)));
                ui.add(egui::Label::new(RichText::new(page.subtitle()).font(body_font(13.0)).color(pal.text_secondary)));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let tip = if self.theme.dark { "切换到浅色外观" } else { "切换到深色外观" };
                let theme_icon = if self.theme.dark { Icon::Sun } else { Icon::Moon };
                if icon_button(ui, pal, theme_icon, true, tip).clicked() {
                    self.theme.dark = !self.theme.dark;
                    self.theme.user_set = true;
                }
                ui.add_space(4.0);
                let (dot, label) = if snap.backend.mock {
                    (pal.warning, "演示模式".to_string())
                } else if snap.backend.ok {
                    (pal.success, format!("{} 已连接", snap.backend.label))
                } else {
                    (pal.danger, "后端未连接".to_string())
                };
                if header_chip(ui, pal, dot, &label).clicked() {
                    self.page = Page::Devices;
                    self.confirm_mock = false;
                    self.detected_openrgb = lumen::backend::openrgb_service::resolve_openrgb_executable("");
                }
            });
        });
        ui.add_space(10.0);
    }
}

impl Drop for LumenApp {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        // 不 join：托盘线程最多 60ms 内自行退出；若正阻塞在慢速 Core 操作上，也不应拖住进程退出。
        self.worker.take();
        self.tray.take();
    }
}

// ===========================================================================
// 四个页面
// ===========================================================================

impl LumenApp {
    // ------------------------------ 概览 ------------------------------

    fn ui_overview(&mut self, ui: &mut Ui, pal: &Palette, snap: &Snapshot) {
        let avail = ui.available_width();
        let gap = 20.0;
        let right_w = (avail * 0.36).clamp(288.0, 336.0);
        let left_w = (avail - right_w - gap).max(260.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(vec2(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(left_w);
                ui.spacing_mut().item_spacing.y = 14.0;
                self.ui_overview_status(ui, pal, snap, left_w);
                self.ui_overview_brightness(ui, pal, snap);
            });
            ui.allocate_ui_with_layout(vec2(right_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(right_w);
                ui.spacing_mut().item_spacing.y = 14.0;
                self.ui_overview_next(ui, pal, snap);
                self.ui_overview_preview(ui, pal, snap);
                self.ui_overview_env(ui, pal, snap);
            });
        });
    }

    fn ui_overview_status(&mut self, ui: &mut Ui, pal: &Palette, snap: &Snapshot, left_w: f32) {
        let busy = self.busy.load(Ordering::SeqCst);
        card(ui, pal, |ui| {
            ui.add(egui::Label::new(RichText::new("实际灯光状态").font(bold_font(15.5)).color(pal.text)));
            ui.add_space(2.0);
            let d = if left_w < 400.0 { 88.0 } else { 112.0 };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                let (irect, _) = ui.allocate_exact_size(vec2(d, d), Sense::hover());
                draw_light_preview(ui.painter(), irect, pal, snap);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.add_space(4.0);
                    if snap.on {
                        ui.add(egui::Label::new(RichText::new("灯光已点亮").font(bold_font(24.0)).color(pal.text)));
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("当前亮度 {}% · 颜色 {}", snap.brightness, snap.color.to_ascii_uppercase()))
                                    .font(body_font(12.8))
                                    .color(pal.text_secondary),
                            )
                            .wrap(),
                        );
                    } else {
                        ui.add(egui::Label::new(RichText::new("灯光已熄灭").font(bold_font(24.0)).color(pal.text)));
                        ui.add(
                            egui::Label::new(RichText::new("当前已关闭，到下一个定时点会自动点亮。").font(body_font(12.8)).color(pal.text_secondary))
                                .wrap(),
                        );
                    }
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                        if snap.mode == "manual" {
                            badge(ui, pal, "手动接管", pal.warning, pal.warning_bg);
                        } else {
                            badge(ui, pal, "自动模式", pal.accent, pal.accent_soft);
                        }
                        if snap.in_sync {
                            badge(ui, pal, "已同步", pal.success, pal.success_bg);
                        } else if !snap.backend.ok {
                            badge(ui, pal, "后端未连接", pal.danger, pal.danger_bg);
                        } else {
                            badge(ui, pal, "同步中…", pal.warning, pal.warning_bg);
                        }
                    });
                });
            });
            ui.add_space(4.0);
            divider(ui, pal);
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                // 开关反映期望状态（正常时与实际状态一致；后端异常时也能看出用户意图）
                if toggle_switch(ui, pal, snap.desired_on, !busy).clicked() {
                    let target = !snap.desired_on;
                    match self.core_try(move |core| {
                        core.set_power_at(target, Local::now());
                        Ok(())
                    }) {
                        Ok(()) => {
                            self.global_error = None;
                            self.notice = Some((if target { "已开灯".to_string() } else { "已关灯".to_string() }, Instant::now()));
                        }
                        Err(err) => self.global_error = Some(format!("切换灯光失败：{err}")),
                    }
                }
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new("点亮灯光").font(body_font(13.5)).color(pal.text)));
                if snap.mode == "manual" {
                    ui.add_space(8.0);
                    if button(ui, pal, BtnKind::Standard, "恢复自动", None, !busy).clicked() {
                        match self.core_try(|core| {
                            core.clear_override_at(Local::now());
                            Ok(())
                        }) {
                            Ok(()) => {
                                self.global_error = None;
                                self.notice = Some(("已恢复自动模式，按定时规则自动开关。".to_string(), Instant::now()));
                            }
                            Err(err) => self.global_error = Some(format!("恢复自动失败：{err}")),
                        }
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let hint = if snap.mode == "manual" { "手动接管将在下一个定时点结束" } else { "按定时规则自动开关" };
                    ui.add(egui::Label::new(RichText::new(hint).font(body_font(11.5)).color(pal.text_tertiary)));
                });
            });
        });
    }

    fn ui_overview_brightness(&mut self, ui: &mut Ui, pal: &Palette, snap: &Snapshot) {
        let busy = self.busy.load(Ordering::SeqCst);
        card(ui, pal, |ui| {
            let shown = self.brightness_draft.unwrap_or(snap.brightness).clamp(1, 100);
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new("亮度").font(bold_font(14.0)).color(pal.text)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(format!("{shown}%")).font(bold_font(14.0)).color(pal.accent)));
                });
            });
            let (resp, new_value) = slider(ui, pal, shown as f32, !busy);
            if let Some(v) = new_value {
                self.brightness_draft = Some(v.round().clamp(1.0, 100.0) as u8);
            }
            let released = resp.drag_stopped() || (resp.clicked() && !resp.dragged());
            if released {
                if let Some(v) = self.brightness_draft.take() {
                    if v != snap.brightness {
                        match self.core_try(move |core| core.set_brightness_at(v, Local::now())) {
                            Ok(()) => self.global_error = None,
                            Err(err) => self.global_error = Some(format!("设置亮度失败：{err}")),
                        }
                    }
                }
            }
            if !snap.on {
                ui.add_space(2.0);
                let (_, _) = info_bar(ui, pal, BarKind::Info, None, "灯光当前已熄灭，修改将在下次点亮时生效。", false, |_ui| ());
            }
            ui.add_space(4.0);
            divider(ui, pal);
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new("颜色").font(bold_font(14.0)).color(pal.text)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let wheel_label = if self.color_wheel_open { "收起调色盘" } else { "调色盘" };
                    if button(ui, pal, BtnKind::Standard, wheel_label, Some(Icon::Palette), !busy).clicked() {
                        if !self.color_wheel_open {
                            // 打开时从当前输入框（合法则用其 HSV）初始化；否则回退到当前实际颜色/默认色
                            let seed = normalize_hex(&self.color_input)
                                .or_else(|| normalize_hex(&snap.color))
                                .unwrap_or_else(|| "#4FC3F7".to_string());
                            self.color_wheel = WheelState::from_hex_seed(&seed);
                        }
                        self.color_wheel_open = !self.color_wheel_open;
                    }
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("当前 {}", snap.color.to_ascii_uppercase())).font(body_font(12.0)).color(pal.text_secondary),
                        ),
                    );
                });
            });
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                for (hex, name) in COLOR_PRESETS {
                    let selected = snap.color.eq_ignore_ascii_case(hex);
                    if swatch(ui, pal, hex, selected, name, !busy).clicked() {
                        let wanted = hex.to_string();
                        match self.core_try(move |core| core.set_color_at(&wanted, Local::now())) {
                            Ok(()) => {
                                self.global_error = None;
                                self.color_error = None;
                                self.color_input = hex.to_string();
                                self.notice = Some((format!("颜色已设为 {hex}（{name}）"), Instant::now()));
                            }
                            Err(err) => self.color_error = Some(format!("设置颜色失败：{err}")),
                        }
                    }
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new("自定义").font(body_font(12.8)).color(pal.text_secondary)));
                let input_w = (ui.available_width() - 74.0).clamp(92.0, 130.0);
                let edit = egui::TextEdit::singleline(&mut self.color_input)
                    .hint_text(RichText::new("#RRGGBB").color(pal.text_tertiary).font(body_font(13.0)))
                    .font(body_font(13.0))
                    .text_color(pal.text)
                    .desired_width(input_w)
                    .margin(Margin::symmetric(10, 7))
                    .char_limit(16);
                let resp = ui.add_enabled(!busy, edit);
                let entered = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let clicked = button(ui, pal, BtnKind::Standard, "应用", None, !busy).clicked();
                if clicked || entered {
                    self.apply_color_input(snap);
                }
            });
            if self.color_wheel_open {
                ui.add_space(4.0);
                let changed = color_wheel_panel(ui, pal, pal.row_hover, &mut self.color_wheel, &mut self.color_input, !busy);
                if changed {
                    self.color_error = None;
                }
            }
            if let Some(err) = self.color_error.clone() {
                ui.add_space(4.0);
                let (_, _) = info_bar(ui, pal, BarKind::Error, None, &err, false, |_ui| ());
            }
        });
    }

    fn ui_overview_next(&mut self, ui: &mut Ui, pal: &Palette, snap: &Snapshot) {
        card(ui, pal, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.add(egui::Label::new(RichText::new("下次定时").font(bold_font(15.5)).color(pal.text)));
            if let Some(next) = &snap.next_event {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    ui.add(egui::Label::new(RichText::new(next.time.as_str()).font(bold_font(30.0)).color(pal.text)));
                    ui.add_space(2.0);
                    if next.action == "on" {
                        badge(ui, pal, "点亮", pal.success, pal.success_bg);
                    } else {
                        badge(ui, pal, "熄灭", pal.warning, pal.warning_bg);
                    }
                });
                ui.add(egui::Label::new(RichText::new(next.name.as_str()).font(bold_font(14.0)).color(pal.text)).wrap());
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{} · {}", format_date_cn(&next.date), countdown_text(next)))
                            .font(body_font(12.3))
                            .color(pal.text_secondary),
                    )
                    .wrap(),
                );
                let scope = if next.targets_label.trim().is_empty() {
                    schedule_targets_label(&next.targets)
                } else {
                    next.targets_label.clone()
                };
                ui.add(
                    egui::Label::new(RichText::new(format!("适用设备：{scope}")).font(body_font(12.3)).color(pal.text_tertiary)).wrap(),
                );
            } else {
                ui.add_space(2.0);
                ui.add(egui::Label::new(RichText::new("默认点亮").font(bold_font(24.0)).color(pal.text_secondary)));
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(RichText::new("当前没有启用的定时规则，Lumen 会保持默认点亮。").font(body_font(12.5)).color(pal.text_secondary))
                        .wrap(),
                );
                ui.add_space(6.0);
                if button(ui, pal, BtnKind::Standard, "去添加规则", Some(Icon::Plus), true).clicked() {
                    self.page = Page::Schedule;
                }
            }
        });
    }

    fn ui_overview_preview(&mut self, ui: &mut Ui, pal: &Palette, snap: &Snapshot) {
        card(ui, pal, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new("规则预览").font(bold_font(15.5)).color(pal.text)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if link_button(ui, pal, "查看全部", true).clicked() {
                        self.page = Page::Schedule;
                    }
                });
            });
            if snap.schedules.is_empty() {
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(RichText::new("还没有定时规则，灯光将保持默认点亮。").font(body_font(12.5)).color(pal.text_secondary))
                        .wrap(),
                );
                return;
            }
            let total = snap.schedules.len();
            for (i, s) in snap.schedules.iter().take(4).enumerate() {
                if i > 0 {
                    ui.add_space(3.0);
                    divider(ui, pal);
                    ui.add_space(3.0);
                }
                let (id, rect) = ui.allocate_space(vec2(ui.available_width(), 32.0));
                let resp = ui.interact(rect, id, Sense::click());
                let bg = if s.is_next {
                    pal.accent_soft
                } else if resp.hovered() {
                    pal.row_hover
                } else {
                    Color32::TRANSPARENT
                };
                let p = ui.painter();
                p.rect_filled(rect, CornerRadius::same(6), bg);
                let cy = rect.center().y;
                let tcol = if s.enabled { pal.text } else { pal.text_tertiary };
                let mut x = rect.left() + 8.0;
                p.text(egui::pos2(x, cy), Align2::LEFT_CENTER, s.at.as_str(), bold_font(13.0), tcol);
                x += 46.0;
                let dot = if s.action == "on" { pal.success } else { pal.warning };
                p.circle_filled(egui::pos2(x + 4.0, cy), 3.3, if s.enabled { dot } else { pal.text_tertiary });
                x += 15.0;
                let tag = if !s.enabled { "已停用" } else if s.is_next { "下一条" } else { "" };
                let tag_w = if tag.is_empty() { 0.0 } else { 52.0 };
                let name_w = (rect.right() - x - tag_w - 6.0).max(20.0);
                p.with_clip_rect(egui::Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(x + name_w, rect.bottom())))
                    .text(egui::pos2(x, cy), Align2::LEFT_CENTER, s.name.as_str(), body_font(12.8), tcol);
                if !tag.is_empty() {
                    // 下一条：实心强调色胶囊 + 对比文字（on_accent），深/浅主题都清晰可读
                    let (fg, bg2) = if s.enabled {
                        (pal.on_accent, pal.accent)
                    } else {
                        (pal.text_tertiary, pal.subtle)
                    };
                    let galley = p.layout_no_wrap(tag.to_string(), bold_font(10.8), fg);
                    let w = galley.size().x + 12.0;
                    let r = egui::Rect::from_min_size(egui::pos2(rect.right() - w - 3.0, cy - 9.0), vec2(w, 18.0));
                    p.rect_filled(r, CornerRadius::same(9), bg2);
                    p.galley(egui::pos2(r.left() + 6.0, r.center().y - galley.size().y * 0.5), galley, fg);
                }
                let resp = if resp.hovered() { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
                let scope = if s.targets_label.trim().is_empty() {
                    schedule_targets_label(&s.targets)
                } else {
                    s.targets_label.clone()
                };
                let resp = resp.on_hover_text(format!("{} · {} · {} · 适用：{}", s.name, s.days_label, s.action_label, scope));
                if resp.clicked() {
                    self.page = Page::Schedule;
                }
            }
            if total > 4 {
                ui.add_space(3.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("另有 {} 条规则，点击「查看全部」在定时页查看。", total - 4))
                            .font(body_font(11.5))
                            .color(pal.text_tertiary),
                    )
                    .wrap(),
                );
            }
        });
    }

    fn ui_overview_env(&mut self, ui: &mut Ui, pal: &Palette, snap: &Snapshot) {
        card(ui, pal, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.add(egui::Label::new(RichText::new("运行环境").font(bold_font(15.5)).color(pal.text)));
            ui.add_space(1.0);
            kv_row(ui, pal, "后端", &format!("{} · {}", snap.backend.label, if snap.backend.mock { "演示" } else { "真实设备" }), true);
            kv_row(ui, pal, "端点", &snap.backend.endpoint, true);
            kv_row(
                ui,
                pal,
                "接管设备",
                &format!("{} / {} 台 · {} 颗 LED", snap.backend.selected_device_count, snap.backend.device_count, snap.backend.led_count),
                false,
            );
            kv_row(ui, pal, "运行时长", &format_uptime(snap.uptime_seconds), false);
        });
    }

    // ------------------------------ 定时 ------------------------------

    fn ui_schedule(&mut self, ui: &mut Ui, pal: &Palette, snap: &Snapshot) {
        // 编辑中的规则若被删除/列表索引变化，先按规则名对齐（找不到则退出编辑态并重置表单）
        self.reconcile_schedule_edit();
        let avail = ui.available_width();
        let gap = 20.0;
        let form_w = (avail * 0.4).clamp(300.0, 344.0);
        let list_w = (avail - form_w - gap).max(280.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(vec2(list_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(list_w);
                self.ui_schedule_list(ui, pal, snap);
            });
            ui.allocate_ui_with_layout(vec2(form_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(form_w);
                self.ui_schedule_form(ui, pal, snap);
            });
        });
    }

    fn ui_schedule_list(&mut self, ui: &mut Ui, pal: &Palette, snap: &Snapshot) {
        card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new("定时规则").font(bold_font(15.5)).color(pal.text)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(format!("共 {} 条", snap.schedules.len())).font(body_font(12.0)).color(pal.text_tertiary)));
                });
            });
            ui.add_space(4.0);
            if snap.schedules.is_empty() {
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new("还没有定时规则").font(bold_font(14.0)).color(pal.text)).wrap());
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        RichText::new("在右侧填写名称、时间、星期与适用设备，即可让 Lumen 按你的作息自动点亮或熄灭灯光。没有启用的规则时灯光保持默认点亮。")
                            .font(body_font(12.5))
                            .color(pal.text_secondary),
                    )
                    .wrap(),
                );
                ui.add_space(6.0);
            } else {
                for (i, s) in snap.schedules.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(2.0);
                        divider(ui, pal);
                        ui.add_space(2.0);
                    }
                    self.ui_schedule_row(ui, pal, s);
                }
            }
        });
    }

    fn ui_schedule_row(&mut self, ui: &mut Ui, pal: &Palette, s: &ScheduleSnap) {
        let busy = self.busy.load(Ordering::SeqCst);
        let editing_this = self.editing_schedule.as_ref().map(|(idx, _)| *idx == s.index).unwrap_or(false);
        let bg = if s.is_next || editing_this { pal.accent_soft } else { Color32::TRANSPARENT };
        let tag = if editing_this {
            Some("编辑中")
        } else if s.is_next {
            Some("下一条")
        } else {
            None
        };
        let scope_label = if s.targets_label.trim().is_empty() {
            schedule_targets_label(&s.targets)
        } else {
            s.targets_label.clone()
        };
        egui::Frame::new()
            .fill(bg)
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                // 第一行：时间 + 名称/动作徽章 + 状态标签（下一条 / 编辑中）
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Label::new(RichText::new(s.at.as_str()).font(bold_font(19.0)).color(if s.enabled { pal.text } else { pal.text_tertiary })),
                    );
                    let tag_w = if tag.is_some() { 56.0 } else { 0.0 };
                    let name_w = (ui.available_width() - tag_w - 8.0).max(60.0);
                    ui.allocate_ui_with_layout(vec2(name_w, 0.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(name_w);
                        ui.add(
                            egui::Label::new(RichText::new(s.name.as_str()).font(bold_font(14.0)).color(if s.enabled { pal.text } else { pal.text_tertiary }))
                                .truncate(),
                        );
                        if s.action == "on" {
                            badge(ui, pal, "点亮", pal.success, pal.success_bg);
                        } else {
                            badge(ui, pal, "熄灭", pal.warning, pal.warning_bg);
                        }
                    });
                    if let Some(tag) = tag {
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            badge(ui, pal, tag, pal.on_accent, pal.accent);
                        });
                    }
                });
                // 第二行：星期 + 启用开关 / 编辑 / 删除
                ui.horizontal(|ui| {
                    let days_label = if s.enabled { s.days_label.clone() } else { format!("{} · 已停用", s.days_label) };
                    // 右侧控件：编辑(34) + 删除(34) + 开关(40) + 间距 ≈ 120
                    let controls_w = 126.0;
                    let days_w = (ui.available_width() - controls_w).max(60.0);
                    ui.allocate_ui_with_layout(vec2(days_w, 26.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_width(days_w);
                        ui.add(egui::Label::new(RichText::new(days_label).font(body_font(12.0)).color(pal.text_secondary)).truncate());
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        // 删除（最右）
                        if icon_button(ui, pal, Icon::Trash, !busy, "删除这条规则").clicked() {
                            let index = s.index;
                            let name = s.name.clone();
                            let was_editing = self.editing_schedule.as_ref().map(|(idx, _)| *idx == index).unwrap_or(false);
                            match self.core_try(move |core| core.remove_schedule_at(index, Local::now())) {
                                Ok(removed) => {
                                    if was_editing {
                                        // 删除正在编辑的规则：退出编辑态并重置表单
                                        self.reset_schedule_form();
                                    }
                                    self.global_error = None;
                                    self.notice = Some((format!("已删除定时「{}」", removed.name), Instant::now()));
                                }
                                Err(err) => self.global_error = Some(format!("删除定时「{name}」失败：{err}")),
                            }
                        }
                        // 编辑
                        if icon_button(ui, pal, Icon::Edit, !busy, "编辑规则").clicked() {
                            self.start_edit_schedule(s);
                        }
                        // 启用开关
                        if toggle_switch(ui, pal, s.enabled, !busy).clicked() {
                            let index = s.index;
                            let enabled = !s.enabled;
                            let name = s.name.clone();
                            match self.core_try(move |core| core.set_schedule_enabled_at(index, enabled, Local::now())) {
                                Ok(()) => {
                                    self.global_error = None;
                                    self.notice = Some((
                                        format!("已{}定时「{name}」", if enabled { "启用" } else { "停用" }),
                                        Instant::now(),
                                    ));
                                }
                                Err(err) => {
                                    self.global_error =
                                        Some(format!("{}定时「{name}」失败：{err}", if enabled { "启用" } else { "停用" }));
                                }
                            }
                        }
                    });
                });
                // 第三行：适用范围（targets_label；按名称去重/未知设备保留后的准确摘要）
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add(egui::Label::new(RichText::new("适用").font(body_font(11.5)).color(pal.text_tertiary)));
                    let scope_w = (ui.available_width() - 2.0).max(60.0);
                    let full_scope = if s.targets.is_empty() { "全部受接管设备".to_string() } else { s.targets.join("、") };
                    ui.allocate_ui_with_layout(vec2(scope_w, 18.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_width(scope_w);
                        let resp = ui.add(egui::Label::new(RichText::new(scope_label.as_str()).font(body_font(12.0)).color(pal.text_secondary)).truncate());
                        let _ = resp.on_hover_text(format!("适用设备：{full_scope}"));
                    });
                });
            });
    }

    fn ui_schedule_form(&mut self, ui: &mut Ui, pal: &Palette, snap: &Snapshot) {
        let busy = self.busy.load(Ordering::SeqCst);
        let editing = self.editing_schedule.clone();
        let mut submit = false;
        let mut cancel_edit = false;
        card(ui, pal, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            let title = if editing.is_some() { "编辑规则" } else { "添加规则" };
            ui.add(egui::Label::new(RichText::new(title).font(bold_font(15.5)).color(pal.text)));
            let subtitle = if editing.is_some() {
                "修改后点击「保存修改」立即生效；编辑规则不会重置当前的手动接管状态。"
            } else {
                "按星期与时间自动点亮或熄灭灯光，到点自动生效。"
            };
            ui.add(egui::Label::new(RichText::new(subtitle).font(body_font(12.0)).color(pal.text_secondary)).wrap());
            if editing.is_some() {
                ui.add(
                    egui::Label::new(RichText::new(format!("正在编辑「{}」", self.schedule_name)).font(body_font(11.5)).color(pal.accent))
                        .truncate(),
                );
            }
            ui.add_space(4.0);

            field_label(ui, pal, "名称");
            let name_resp = ui.add_enabled(
                !busy,
                egui::TextEdit::singleline(&mut self.schedule_name)
                    .hint_text(RichText::new("例如：晚安熄灯").color(pal.text_tertiary).font(body_font(13.0)))
                    .font(body_font(13.0))
                    .text_color(pal.text)
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(10, 8))
                    .char_limit(40),
            );
            let name_enter = name_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

            ui.add_space(4.0);
            field_label(ui, pal, "动作");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let half = ((ui.available_width() - 6.0) * 0.5).max(60.0);
                if segment_button(ui, pal, "点亮", self.schedule_action_on, half, !busy).clicked() {
                    self.schedule_action_on = true;
                    self.schedule_error = None;
                }
                if segment_button(ui, pal, "熄灭", !self.schedule_action_on, half, !busy).clicked() {
                    self.schedule_action_on = false;
                    self.schedule_error = None;
                }
            });

            ui.add_space(4.0);
            field_label(ui, pal, "时间（24 小时制）");
            let time_resp = ui
                .horizontal(|ui| {
                    let resp = ui.add_enabled(
                        !busy,
                        egui::TextEdit::singleline(&mut self.schedule_time)
                            .hint_text(RichText::new("23:30").color(pal.text_tertiary).font(body_font(13.5)))
                            .font(body_font(14.0))
                            .text_color(pal.text)
                            .desired_width(78.0)
                            .margin(Margin::symmetric(10, 8))
                            .char_limit(5),
                    );
                    ui.add(egui::Label::new(RichText::new("如 23:30 熄灭、07:00 点亮").font(body_font(11.5)).color(pal.text_tertiary)));
                    resp
                })
                .inner;
            let time_enter = time_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

            ui.add_space(4.0);
            field_label(ui, pal, "重复星期");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let chip_w = ((ui.available_width() - 30.0) / 7.0).clamp(28.0, 40.0);
                for i in 0..7 {
                    if weekday_chip(ui, pal, DAY_CHARS[i], self.schedule_days[i], chip_w, !busy).clicked() {
                        self.schedule_days[i] = !self.schedule_days[i];
                        self.schedule_error = None;
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if button(ui, pal, BtnKind::Subtle, "每天", None, !busy).clicked() {
                    self.schedule_days = [true; 7];
                    self.schedule_error = None;
                }
                if button(ui, pal, BtnKind::Subtle, "工作日", None, !busy).clicked() {
                    self.schedule_days = [true, true, true, true, true, false, false];
                    self.schedule_error = None;
                }
                if button(ui, pal, BtnKind::Subtle, "周末", None, !busy).clicked() {
                    self.schedule_days = [false, false, false, false, false, true, true];
                    self.schedule_error = None;
                }
            });

            // ---------------- 适用设备 ----------------
            ui.add_space(4.0);
            field_label(ui, pal, "适用设备");
            ui.add(
                egui::Label::new(
                    RichText::new("“全部设备”作用于所有受接管灯光（含以后新接管的）；也可只指定几台；警示色条目为当前未发现的指定设备，点击可移除。")
                        .font(body_font(11.3))
                        .color(pal.text_tertiary),
                )
                .wrap(),
            );
            ui.add_space(1.0);
            // 按名称去重（重复名称的设备只保留一个 name），保留设备在快照中的顺序
            let mut rows: Vec<(String, String, bool)> = Vec::new();
            let mut seen: Vec<String> = Vec::new();
            for dev in &snap.devices {
                if seen.iter().any(|n| n.eq_ignore_ascii_case(&dev.name)) {
                    continue;
                }
                seen.push(dev.name.clone());
                let selected = !self.schedule_targets.is_empty()
                    && self.schedule_targets.iter().any(|t| t.eq_ignore_ascii_case(&dev.name));
                let label = if dev.selected {
                    format!("{} · {}", dev.name, dev.kind)
                } else {
                    format!("{} · {}（未接管）", dev.name, dev.kind)
                };
                rows.push((dev.name.clone(), label, selected));
            }
            egui::Frame::new()
                .fill(pal.control)
                .stroke(Stroke::new(1.0, pal.control_border))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(5))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 4.0;
                    if target_option(ui, pal, "全部设备 · 所有受接管灯光", self.schedule_targets.is_empty(), !busy, false).clicked() {
                        self.schedule_targets.clear();
                        self.schedule_error = None;
                    }
                    if rows.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new("当前未发现任何设备；可保持“全部设备”，或保留下方已指定的设备名。")
                                    .font(body_font(11.3))
                                    .color(pal.text_tertiary),
                            )
                            .wrap(),
                        );
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("lumen_schedule_targets_scroll")
                            .max_height(150.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 4.0;
                                for (name, label, selected) in &rows {
                                    if target_option(ui, pal, label, *selected, !busy, false).clicked() {
                                        self.toggle_schedule_target(name);
                                    }
                                }
                            });
                    }
                    // 不在当前设备列表中的额外 target（未发现的设备 / CLI 写入的通配符）：原样保留并显示为警示条目，点击移除
                    let extras: Vec<String> = self
                        .schedule_targets
                        .iter()
                        .filter(|t| !seen.iter().any(|n| n.eq_ignore_ascii_case(t)))
                        .cloned()
                        .collect();
                    for extra in extras {
                        let label = format!("指定：{extra}");
                        if target_option(ui, pal, &label, true, !busy, true).clicked() {
                            self.schedule_targets.retain(|t| !t.eq_ignore_ascii_case(&extra));
                            self.schedule_error = None;
                        }
                    }
                });
            let scope_summary = if self.schedule_targets.is_empty() {
                "当前选择：全部设备".to_string()
            } else {
                format!(
                    "当前选择：{} 台（{}）",
                    self.schedule_targets.len(),
                    schedule_targets_label(&self.schedule_targets)
                )
            };
            ui.add(egui::Label::new(RichText::new(scope_summary).font(body_font(11.3)).color(pal.text_tertiary)).wrap());

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if toggle_switch(ui, pal, self.schedule_enabled, !busy).clicked() {
                    self.schedule_enabled = !self.schedule_enabled;
                }
                let enabled_label = if editing.is_some() { "启用这条规则" } else { "添加后立即启用" };
                ui.add(egui::Label::new(RichText::new(enabled_label).font(body_font(13.0)).color(pal.text)));
            });

            if let Some(err) = self.schedule_error.clone() {
                ui.add_space(2.0);
                let (_, _) = info_bar(ui, pal, BarKind::Error, None, &err, false, |_ui| ());
            }

            ui.add_space(6.0);
            let full_w = ui.available_width();
            let (primary_label, primary_icon) = if editing.is_some() { ("保存修改", Icon::Check) } else { ("添加规则", Icon::Plus) };
            if button_ex(ui, pal, BtnKind::Primary, primary_label, Some(primary_icon), !busy, Some(full_w)).clicked() {
                submit = true;
            }
            if editing.is_some() {
                ui.add_space(4.0);
                if button_ex(ui, pal, BtnKind::Standard, "取消编辑", None, !busy, Some(full_w)).clicked() {
                    cancel_edit = true;
                }
            }
            if name_enter || time_enter {
                submit = true;
            }
        });
        if cancel_edit {
            self.cancel_schedule_edit();
        } else if submit {
            self.submit_schedule();
        }
    }

    // ------------------------------ 设备 ------------------------------

    fn ui_devices(&mut self, ui: &mut Ui, pal: &Palette, snap: &Snapshot) {
        let busy = self.busy.load(Ordering::SeqCst);
        ui.spacing_mut().item_spacing.y = 12.0;
        // 先让每台已接管设备的草稿与最新 Core 状态同步（正在编辑的草稿不会被覆盖）
        self.sync_device_drafts(snap);

        // 顶部提示：默认接管范围
        let (_, _) = info_bar(
            ui,
            pal,
            BarKind::Info,
            None,
            "默认仅接管主板、机箱、机箱风扇、灯带、电源、散热器类灯光；显卡、内存、键盘、手柄等其他设备可在下方逐台打开「接管」，并为每台已接管设备选择「跟随全局 / 自定义 / 保持熄灭」方案。",
            false,
            |_ui| (),
        );

        if snap.backend.mock {
            let detected = self.detected_openrgb.clone();
            let (_, _) = info_bar(
                ui,
                pal,
                BarKind::Warning,
                Some("当前为演示模式"),
                "演示后端只模拟设备状态，不会控制机箱上的真实灯光。选择 OpenRGB.exe 后，Lumen 会切换到真实后端并自动拉起、守护 OpenRGB。",
                false,
                |ui| {
                    ui.add_space(7.0);
                    ui.horizontal_wrapped(|ui| {
                        if button(ui, pal, BtnKind::Primary, "选择 OpenRGB.exe…", Some(Icon::Folder), !busy).clicked() {
                            self.pick_openrgb();
                        }
                        if let Some(path) = &detected {
                            if button(ui, pal, BtnKind::Standard, "使用已检测到的 OpenRGB", None, !busy).clicked() {
                                self.start_openrgb_switch(path.clone());
                            }
                        }
                    });
                    ui.add_space(2.0);
                    match &detected {
                        Some(path) => {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("已检测到 OpenRGB：{}", path.display())).font(body_font(11.8)).color(pal.text_secondary),
                                )
                                .wrap(),
                            );
                        }
                        None => {
                            ui.add(
                                egui::Label::new(
                                    RichText::new("未在常见位置检测到 OpenRGB，请手动选择 OpenRGB.exe（通常在 OpenRGB 安装目录中）。")
                                        .font(body_font(11.8))
                                        .color(pal.text_secondary),
                                )
                                .wrap(),
                            );
                        }
                    }
                },
            );
        } else if let Some(err) = &snap.backend.error {
            let (_, _) = info_bar(ui, pal, BarKind::Error, Some("后端连接失败"), err, false, |_ui| ());
        } else if !snap.backend.ok {
            let (_, _) = info_bar(
                ui,
                pal,
                BarKind::Info,
                Some("正在连接后端"),
                "Lumen 正在连接并同步设备状态。若使用 OpenRGB，首次启动 OpenRGB Server 可能需要几秒，请稍候。",
                false,
                |_ui| (),
            );
        }

        if self.confirm_mock && !snap.backend.mock {
            let mut do_switch = false;
            let mut cancel = false;
            let (_, _) = info_bar(
                ui,
                pal,
                BarKind::Warning,
                Some("切换到演示模式？"),
                "切换后将断开 OpenRGB，由演示设备接管，不会控制真实硬件。之后可以随时重新选择 OpenRGB.exe 切回真实后端。",
                false,
                |ui| {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if button(ui, pal, BtnKind::Primary, "确认切换", None, !busy).clicked() {
                            do_switch = true;
                        }
                        if button(ui, pal, BtnKind::Standard, "取消", None, !busy).clicked() {
                            cancel = true;
                        }
                    });
                },
            );
            if cancel {
                self.confirm_mock = false;
            }
            if do_switch {
                self.confirm_mock = false;
                self.start_mock_switch();
            }
        }

        // 设备统计一律以 devices 列表为准（与状态栏一致）
        let total = snap.devices.len();
        let selected = snap.devices.iter().filter(|d| d.selected).count();
        let selected_leds: usize = snap.devices.iter().filter(|d| d.selected).map(|d| d.leds).sum();

        card(ui, pal, |ui| {
            ui.spacing_mut().item_spacing.y = 7.0;
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new("后端连接").font(bold_font(15.5)).color(pal.text)));
                ui.add_space(4.0);
                if snap.backend.mock {
                    badge(ui, pal, "演示模式", pal.warning, pal.warning_bg);
                } else if snap.backend.ok {
                    badge(ui, pal, "已连接", pal.success, pal.success_bg);
                } else {
                    badge(ui, pal, "未连接", pal.danger, pal.danger_bg);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, pal, BtnKind::Standard, "刷新设备", Some(Icon::Refresh), !busy).clicked() {
                        self.start_refresh();
                    }
                    if !snap.backend.mock {
                        ui.add_space(4.0);
                        if button(ui, pal, BtnKind::Standard, "切换到演示模式", None, !busy).clicked() {
                            self.confirm_mock = true;
                        }
                    }
                });
            });
            ui.add_space(2.0);
            kv_row(
                ui,
                pal,
                "后端类型",
                &format!("{}（{}）", snap.backend.label, if snap.backend.mock { "不会控制真实硬件" } else { "真实设备控制" }),
                true,
            );
            kv_row(ui, pal, "服务端点", &snap.backend.endpoint, true);
            let managed_text = if snap.backend.mock {
                "无需托管（演示后端）".to_string()
            } else if snap.backend.managed {
                match snap.backend.managed_pid {
                    Some(pid) => format!("由 Lumen 托管（OpenRGB PID {pid}）"),
                    None => "由 Lumen 托管（等待 OpenRGB 启动）".to_string(),
                }
            } else {
                "未托管（连接外部 OpenRGB Server）".to_string()
            };
            kv_row(ui, pal, "进程托管", &managed_text, true);
            kv_row(ui, pal, "接管设备", &format!("{selected} / {total} 台已接管 · {selected_leds} 颗 LED"), false);
            if !snap.paths.config.is_empty() {
                kv_row(ui, pal, "配置文件", &snap.paths.config, true);
            }
        });

        // 设备列表标题 + 统计（用 devices 计算：已接管 X/Y 台 · N 颗 LED）
        ui.add_space(2.0);
        let row_w = ui.available_width();
        let pill_text = format!("已接管 {selected}/{total} 台 · {selected_leds} 颗 LED");
        ui.horizontal(|ui| {
            let pill_w = (ui.painter().layout_no_wrap(pill_text.clone(), bold_font(12.3), pal.accent).size().x + 22.0).ceil();
            let left_w = (row_w - pill_w - 16.0).max(220.0);
            ui.allocate_ui_with_layout(vec2(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(left_w);
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.add(egui::Label::new(RichText::new("灯光设备").font(bold_font(18.0)).color(pal.text)));
                ui.add(
                    egui::Label::new(
                        RichText::new("已接管的设备按各自方案输出；未纳入接管的设备不会收到 Lumen 的灯光指令。")
                            .font(body_font(12.0))
                            .color(pal.text_secondary),
                    )
                    .wrap(),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                stat_pill(ui, &pill_text, pal.accent, pal.accent_soft);
            });
        });

        if snap.devices.is_empty() {
            card(ui, pal, |ui| {
                ui.add(egui::Label::new(RichText::new("暂未发现设备").font(bold_font(14.0)).color(pal.text)).wrap());
                ui.add_space(2.0);
                let hint = if snap.backend.mock {
                    "演示后端没有报告任何模拟设备。可以切换到 OpenRGB 后端查看真实硬件。"
                } else {
                    "OpenRGB 尚未报告任何灯光设备。请确认 OpenRGB 已检测到主板、内存或风扇灯光，然后点击上方「刷新设备」。"
                };
                ui.add(egui::Label::new(RichText::new(hint).font(body_font(12.5)).color(pal.text_secondary)).wrap());
            });
        } else {
            for dev in &snap.devices {
                self.ui_device_card(ui, pal, snap, dev, busy);
            }
        }
    }

    /// 单台设备卡片：名称/厂商/类别/LED 数 + 接管 ToggleSwitch；已接管时下方显示方案选择与（自定义时的）草稿编辑器。
    fn ui_device_card(&mut self, ui: &mut Ui, pal: &Palette, snap: &Snapshot, dev: &DeviceSnap, busy: bool) {
        let enabled = !busy;
        let scheme_now = scheme_mode(&dev.scheme);
        let global_color = normalize_hex(&snap.color).unwrap_or_else(|| snap.color.to_ascii_uppercase());
        let global_brightness = snap.brightness.clamp(1, 100);

        card(ui, pal, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;

            // ---- 头部：图标 + 名称/详情 + 状态徽标 + 「接管」开关 ----
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (irect, _) = ui.allocate_exact_size(vec2(38.0, 38.0), Sense::hover());
                let c = irect.center();
                let col = if dev.selected { pal.accent } else { pal.text_tertiary };
                ui.painter().circle_filled(c, 18.0, if dev.selected { fade(pal.accent, 0.14) } else { pal.subtle });
                draw_icon(ui.painter(), Icon::Leds, egui::Rect::from_center_size(c, vec2(21.0, 21.0)), col, pal.subtle, 1.6);

                let right_min = 148.0;
                let info_w = (ui.available_width() - right_min - 10.0).max(120.0);
                // 已接管设备附带当前应亮/应灭（来自 devices[].desired_on / auto_on，未接管设备没有这两个字段）
                let mut sub = format!("{} · {} · {} 颗 LED", dev.vendor, dev.kind, dev.leds);
                if dev.selected {
                    if let Some(desired) = dev.desired_on {
                        sub.push_str(if desired { " · 应亮" } else { " · 应灭" });
                        if dev.auto_on.is_some() && dev.auto_on != dev.desired_on {
                            sub.push_str("（手动接管）");
                        }
                    }
                }
                ui.allocate_ui_with_layout(vec2(info_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(info_w);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add(egui::Label::new(RichText::new(dev.name.as_str()).font(bold_font(14.8)).color(pal.text)).truncate());
                    ui.add(
                        egui::Label::new(RichText::new(sub.as_str()).font(body_font(12.0)).color(pal.text_secondary)).truncate(),
                    );
                });

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let toggle = toggle_switch(ui, pal, dev.selected, enabled);
                    let toggle = if dev.selected {
                        toggle.on_hover_text("关闭后 Lumen 不再接管这台设备")
                    } else {
                        toggle.on_hover_text("打开后 Lumen 将接管这台设备，可在卡片下方为它单独设置灯光方案")
                    };
                    if toggle.clicked() {
                        self.toggle_device_enabled(dev, !dev.selected);
                    }
                    ui.add(egui::Label::new(RichText::new("接管").font(body_font(13.0)).color(pal.text)));
                    if dev.selected {
                        badge(ui, pal, "已接管", pal.success, pal.success_bg);
                    } else {
                        badge(ui, pal, "未纳入", pal.text_secondary, pal.subtle);
                    }
                });
            });

            if !dev.selected {
                ui.add(
                    egui::Label::new(
                        RichText::new("未纳入接管：Lumen 不会向这台设备写入灯光。打开右侧「接管」即可将它纳入，并能为它单独设置方案。")
                            .font(body_font(11.8))
                            .color(pal.text_tertiary),
                    )
                    .wrap(),
                );
                return;
            }

            ui.add_space(2.0);
            divider(ui, pal);
            ui.add_space(2.0);

            // ---- 方案选择：跟随全局 / 自定义 / 保持熄灭 ----
            let selected_mode = self.device_drafts.get(&dev.name).map(|d| d.selected_mode).unwrap_or(scheme_now);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add(egui::Label::new(RichText::new("灯光方案").font(bold_font(13.2)).color(pal.text)));
                ui.add_space(4.0);
                for (mode, label) in [
                    (DeviceSchemeMode::Inherit, "跟随全局"),
                    (DeviceSchemeMode::Custom, "自定义"),
                    (DeviceSchemeMode::Off, "保持熄灭"),
                ] {
                    let w = (ui.painter().layout_no_wrap(label.to_string(), body_font(13.2), pal.text).size().x + 26.0)
                        .max(78.0)
                        .ceil();
                    let selected = selected_mode == mode;
                    if segment_button(ui, pal, label, selected, w, enabled).clicked() {
                        match mode {
                            DeviceSchemeMode::Custom => {
                                // 只切换到本地编辑状态；点「应用方案」才会写入 Core
                                if let Some(draft) = self.device_drafts.get_mut(&dev.name) {
                                    draft.selected_mode = DeviceSchemeMode::Custom;
                                    draft.dirty = true;
                                    draft.error = None;
                                }
                            }
                            _ => {
                                if mode == scheme_now {
                                    // Core 已是该方案：若之前在选择自定义但未应用，点击即放弃草稿
                                    let pending_custom = self
                                        .device_drafts
                                        .get(&dev.name)
                                        .map(|d| d.selected_mode != scheme_now)
                                        .unwrap_or(false);
                                    if pending_custom {
                                        self.device_drafts.remove(&dev.name);
                                    }
                                } else {
                                    // 跟随全局 / 保持熄灭：立即写入 Core（后台任务，完成后按 Core 重建草稿）
                                    self.set_device_scheme_now(dev, mode);
                                }
                            }
                        }
                    }
                }
            });

            // ---- 当前生效方案摘要（始终来自 Core 快照） ----
            let (sum_color, sum_text) = match scheme_now {
                DeviceSchemeMode::Custom => {
                    let c = dev.scheme_color.as_deref().and_then(normalize_hex).unwrap_or_else(|| global_color.clone());
                    let b = dev.scheme_brightness.unwrap_or(global_brightness).clamp(1, 100);
                    (
                        parse_hex_color(&c).unwrap_or(pal.accent),
                        format!("当前生效：自定义 {c} · {b}%（只对这台设备生效）"),
                    )
                }
                DeviceSchemeMode::Off => (
                    pal.text_tertiary,
                    "当前生效：保持熄灭（全局开灯时也保持熄灭；定时熄灯仍会全部熄灭）".to_string(),
                ),
                DeviceSchemeMode::Inherit => (
                    parse_hex_color(&global_color).unwrap_or(pal.accent),
                    format!("当前生效：跟随全局 · 全局 {global_color} · {global_brightness}%"),
                ),
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (dot, _) = ui.allocate_exact_size(vec2(9.0, 16.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 3.5, sum_color);
                let w = (ui.available_width() - 4.0).max(80.0);
                ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(w);
                    ui.add(egui::Label::new(RichText::new(sum_text).font(body_font(12.2)).color(pal.text_secondary)).wrap());
                });
            });

            // ---- 自定义方案编辑器（本地草稿，点「应用方案」才写入 Core） ----
            if selected_mode == DeviceSchemeMode::Custom {
                self.ui_device_custom_editor(ui, pal, dev, scheme_now, enabled, &global_color);
            }
        });
    }

    /// 自定义方案编辑器：颜色预设 + #RRGGBB 输入/预览 + 亮度滑块 + 应用方案（本地草稿，不随轮询刷新被覆盖）。
    fn ui_device_custom_editor(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        dev: &DeviceSnap,
        scheme_now: DeviceSchemeMode,
        enabled: bool,
        global_color: &str,
    ) {
        let mut apply_clicked = false;
        let mut cancel_clicked = false;
        {
            let Some(draft) = self.device_drafts.get_mut(&dev.name) else {
                return;
            };
            egui::Frame::new()
                .fill(pal.row_hover)
                .stroke(Stroke::new(1.0, pal.divider))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 8.0;

                    if scheme_now != DeviceSchemeMode::Custom {
                        ui.add(
                            egui::Label::new(
                                RichText::new("自定义方案尚未应用：选好颜色与亮度后点击「应用方案」，这台设备才会切换到自定义方案。")
                                    .font(body_font(11.8))
                                    .color(pal.warning),
                            )
                            .wrap(),
                        );
                    }

                    // 颜色预设色块
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add(egui::Label::new(RichText::new("颜色").font(bold_font(12.8)).color(pal.text)));
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                            let current = normalize_hex(&draft.color_input);
                            for (hex, name) in COLOR_PRESETS {
                                let selected = current.as_deref().map(|c| c.eq_ignore_ascii_case(hex)).unwrap_or(false);
                                if swatch(ui, pal, hex, selected, name, enabled).clicked() {
                                    draft.color_input = hex.to_string();
                                    draft.dirty = true;
                                    draft.error = None;
                                }
                            }
                        });
                    });

                    // #RRGGBB 输入 + 预览 + 应用/取消
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add(egui::Label::new(RichText::new("色值").font(body_font(12.5)).color(pal.text_secondary)));
                        let edit = egui::TextEdit::singleline(&mut draft.color_input)
                            .hint_text(RichText::new("#RRGGBB").color(pal.text_tertiary).font(body_font(13.0)))
                            .font(body_font(13.0))
                            .text_color(pal.text)
                            .desired_width(112.0)
                            .margin(Margin::symmetric(10, 7))
                            .char_limit(16);
                        let resp = ui.add_enabled(enabled, edit);
                        if resp.changed() {
                            draft.dirty = true;
                            draft.error = None;
                        }
                        let (prect, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                        let chip = egui::Rect::from_center_size(prect.center(), vec2(24.0, 24.0));
                        match normalize_hex(&draft.color_input).and_then(|h| parse_hex_color(&h)) {
                            Some(c) => {
                                ui.painter().rect(
                                    chip,
                                    CornerRadius::same(5),
                                    c,
                                    Stroke::new(1.0, fade(pal.text, 0.22)),
                                    StrokeKind::Inside,
                                );
                            }
                            None => {
                                ui.painter().rect_stroke(chip, CornerRadius::same(5), Stroke::new(1.0, pal.control_border), StrokeKind::Inside);
                                ui.painter().text(chip.center(), Align2::CENTER_CENTER, "?", body_font(12.0), pal.text_tertiary);
                            }
                        }
                        // 调色盘开关：展开色轮可视取色（只改本地草稿，点「应用方案」才写 Core）
                        let wheel_label = if draft.wheel_open { "收起调色盘" } else { "调色盘" };
                        if button(ui, pal, BtnKind::Standard, wheel_label, Some(Icon::Palette), enabled).clicked() {
                            if !draft.wheel_open {
                                // 打开时从当前草稿色值初始化（非法则回退到全局颜色）
                                let seed = normalize_hex(&draft.color_input).unwrap_or_else(|| global_color.to_string());
                                draft.wheel = WheelState::from_hex_seed(&seed);
                            }
                            draft.wheel_open = !draft.wheel_open;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if button(ui, pal, BtnKind::Primary, "应用方案", None, enabled).clicked() {
                                apply_clicked = true;
                            }
                            if scheme_now != DeviceSchemeMode::Custom
                                && button(ui, pal, BtnKind::Subtle, "取消", None, enabled).clicked()
                            {
                                cancel_clicked = true;
                            }
                        });
                    });

                    // 调色盘面板（展开时才绘制；拖动只改草稿并置 dirty，不写 Core）
                    if draft.wheel_open {
                        let changed = color_wheel_panel(ui, pal, pal.card, &mut draft.wheel, &mut draft.color_input, enabled);
                        if changed {
                            draft.dirty = true;
                            draft.error = None;
                        }
                    }

                    // 亮度（本地草稿，拖动不写配置；点「应用方案」才提交）
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add(egui::Label::new(RichText::new("亮度").font(bold_font(12.8)).color(pal.text)));
                        ui.add(egui::Label::new(RichText::new("只作用于这台设备（1–100%）").font(body_font(11.5)).color(pal.text_tertiary)));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(format!("{}%", draft.brightness)).font(bold_font(13.0)).color(pal.accent)));
                        });
                    });
                    let (resp, new_val) = slider(ui, pal, draft.brightness as f32, enabled);
                    let _ = resp;
                    if let Some(v) = new_val {
                        let nv = v.round().clamp(1.0, 100.0) as u8;
                        if nv != draft.brightness {
                            draft.brightness = nv;
                            draft.dirty = true;
                            draft.error = None;
                        }
                    }

                    if let Some(err) = draft.error.clone() {
                        let (_, _) = info_bar(ui, pal, BarKind::Error, None, &err, false, |_ui| ());
                    }
                });
        }
        if cancel_clicked {
            // 放弃未应用的自定义草稿，下一帧按 Core 实际方案重建
            self.device_drafts.remove(&dev.name);
        } else if apply_clicked {
            self.apply_device_custom(dev);
        }
    }

    // ------------------------------ 日志 ------------------------------

    fn ui_logs(&mut self, ui: &mut Ui, pal: &Palette, snap: &Snapshot) {
        let avail_h = ui.available_height();
        let list_h = (avail_h - 42.0 - 44.0).max(140.0);
        card(ui, pal, |ui| {
            ui.set_min_height((avail_h - 42.0).max(120.0));
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new("最近日志").font(bold_font(15.5)).color(pal.text)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("{} 条 · 最新在上", snap.logs.len())).font(body_font(12.0)).color(pal.text_tertiary),
                        ),
                    );
                });
            });
            ui.add_space(4.0);
            if snap.logs.is_empty() {
                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(RichText::new("暂无日志。灯光开关、定时触发与后端同步记录会显示在这里。").font(body_font(12.8)).color(pal.text_secondary))
                        .wrap(),
                );
                return;
            }
            egui::ScrollArea::vertical()
                .id_salt("lumen_logs_scroll")
                .auto_shrink([false, false])
                .max_height(list_h)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (i, log) in snap.logs.iter().enumerate() {
                        if i > 0 {
                            divider(ui, pal);
                        }
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            let (_, _) = (0, 0);
                            let time_w = 132.0;
                            ui.allocate_ui_with_layout(vec2(time_w, 0.0), Layout::top_down(Align::Min), |ui| {
                                ui.set_width(time_w);
                                ui.add(egui::Label::new(RichText::new(log.time.as_str()).font(body_font(12.0)).color(pal.text_tertiary)));
                            });
                            let msg_w = (ui.available_width() - 4.0).max(80.0);
                            ui.allocate_ui_with_layout(vec2(msg_w, 0.0), Layout::top_down(Align::Min), |ui| {
                                ui.set_width(msg_w);
                                ui.add(egui::Label::new(RichText::new(log.message.as_str()).font(body_font(12.8)).color(pal.text)).wrap());
                            });
                        });
                    }
                });
        });
    }

    // ------------------------------ 设置 ------------------------------

    /// 读取并缓存开机自启状态（Windows 下会查询计划任务/注册表，耗时几十 ms；只在进入设置页、手动刷新或操作完成后调用）。
    fn refresh_autostart(&mut self) {
        let status = lumen::service::autostart_status();
        self.autostart_status = Some(AutostartSnap {
            installed: status.installed,
            mechanism: status.mechanism,
            detail: status.detail,
        });
        self.autostart_loaded = true;
    }

    /// 在后台线程安装/卸载开机自启（使用当前正在运行的 exe 与快照里的配置文件路径）。
    /// 任务结束（成功或失败）后由 poll_task 重新读取并刷新开机自启状态。
    fn start_autostart_switch(&mut self, enable: bool) {
        if self.busy.load(Ordering::SeqCst) {
            self.notice = Some(("正在处理其它操作，请稍候片刻再试。".to_string(), Instant::now()));
            return;
        }
        let exe = match std::env::current_exe() {
            Ok(path) => path,
            Err(err) => {
                self.global_error = Some(format!("无法获取当前 Lumen 程序路径，暂不能设置开机自启：{err}"));
                return;
            }
        };
        let config_text = self.snapshot.paths.config.trim().to_string();
        if config_text.is_empty() {
            self.global_error = Some("无法获取当前配置文件路径，暂不能设置开机自启。".to_string());
            return;
        }
        let config = PathBuf::from(config_text);
        self.pending_autostart = true;
        let label = if enable { "正在启用开机自启（注册登录启动任务）…" } else { "正在关闭开机自启（移除登录启动任务）…" };
        self.spawn_task(label, move |_core| {
            if enable {
                lumen::service::install_autostart(&exe, &config)
            } else {
                lumen::service::uninstall_autostart()
            }
        });
    }

    fn ui_settings(&mut self, ui: &mut Ui, pal: &Palette, snap: &Snapshot) {
        let busy = self.busy.load(Ordering::SeqCst);
        // 首次进入设置页时读取一次；之后仅在点击「重新读取状态」或自启操作完成后刷新，不在每帧/快照轮询里查询。
        if !self.autostart_loaded && !self.pending_autostart {
            self.refresh_autostart();
        }
        ui.spacing_mut().item_spacing.y = 12.0;

        // ---------------- 开机自启 ----------------
        card(ui, pal, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (irect, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
                let c = irect.center();
                ui.painter().circle_filled(c, 17.0, fade(pal.accent, 0.14));
                draw_icon(
                    ui.painter(),
                    Icon::Settings,
                    egui::Rect::from_center_size(c, vec2(19.0, 19.0)),
                    pal.accent,
                    pal.subtle,
                    1.6,
                );
                ui.add_space(2.0);
                ui.add(egui::Label::new(RichText::new("开机自启").font(bold_font(15.5)).color(pal.text)));
                ui.add_space(2.0);
                match &self.autostart_status {
                    Some(st) if st.installed => {
                        badge(ui, pal, "已启用", pal.success, pal.success_bg);
                    }
                    Some(_) => {
                        badge(ui, pal, "未启用", pal.text_secondary, pal.subtle);
                    }
                    None => {
                        badge(ui, pal, "读取中…", pal.text_secondary, pal.subtle);
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if link_button(ui, pal, "重新读取状态", !busy).clicked() {
                        self.refresh_autostart();
                    }
                });
            });
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "登录 Windows 后自动启动 Lumen 到系统托盘（不弹出窗口），让定时开关灯与后端守护持续生效。优先使用最高权限的登录计划任务，失败时回退到当前用户的启动项；更高权限可保证 OpenRGB 稳定访问主板、内存等灯光设备。",
                    )
                    .font(body_font(12.8))
                    .color(pal.text_secondary),
                )
                .wrap(),
            );
            ui.add_space(2.0);
            divider(ui, pal);
            ui.add_space(2.0);

            match self.autostart_status.clone() {
                Some(st) => {
                    let mech = if st.mechanism.trim().is_empty() { "—" } else { st.mechanism.trim() };
                    let detail = if st.detail.trim().is_empty() { "—" } else { st.detail.trim() };
                    kv_row(ui, pal, "当前机制", mech, true);
                    kv_row(ui, pal, "详细信息", detail, true);
                    ui.add_space(2.0);
                    if st.installed {
                        ui.horizontal(|ui| {
                            if button(ui, pal, BtnKind::Standard, "关闭开机自启", None, !busy).clicked() {
                                self.start_autostart_switch(false);
                            }
                            ui.add_space(2.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new("关闭后，下次登录 Windows 时 Lumen 不会自动启动到托盘；当前正在运行的 Lumen 不受影响。")
                                        .font(body_font(11.8))
                                        .color(pal.text_tertiary),
                                )
                                .wrap(),
                            );
                        });
                    } else {
                        ui.horizontal(|ui| {
                            if button(ui, pal, BtnKind::Primary, "启用开机自启", Some(Icon::Check), !busy).clicked() {
                                self.start_autostart_switch(true);
                            }
                            ui.add_space(2.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new("启用后会注册登录启动任务；若系统拒绝最高权限计划任务，会自动回退为当前用户启动项。")
                                        .font(body_font(11.8))
                                        .color(pal.text_tertiary),
                                )
                                .wrap(),
                            );
                        });
                    }
                    if self.busy.load(Ordering::SeqCst) && self.pending_autostart {
                        let (_, _) = info_bar(ui, pal, BarKind::Info, None, "正在更新开机自启设置，请稍候…", false, |_ui| ());
                    }
                }
                None => {
                    ui.add(
                        egui::Label::new(RichText::new("正在读取开机自启状态…").font(body_font(12.5)).color(pal.text_secondary)).wrap(),
                    );
                }
            }
        });

        // ---------------- 托盘与后台 ----------------
        card(ui, pal, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new("托盘与后台").font(bold_font(15.5)).color(pal.text)));
                ui.add_space(4.0);
                if !self.tray_supported {
                    badge(ui, pal, "托盘不可用", pal.text_secondary, pal.subtle);
                } else if snap.hide_tray_icon {
                    badge(ui, pal, "托盘图标已隐藏", pal.warning, pal.warning_bg);
                } else {
                    badge(ui, pal, "托盘图标显示中", pal.success, pal.success_bg);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // 主开关：隐藏系统托盘图标（绑定 snap.hide_tray_icon；busy 时禁用）
                    if toggle_switch(ui, pal, snap.hide_tray_icon, !busy).clicked() {
                        let target = !snap.hide_tray_icon;
                        match self.core_try(move |core| core.set_hide_tray_icon_at(target, Local::now())) {
                            Ok(()) => {
                                self.global_error = None;
                                self.notice = Some((
                                    if target {
                                        "已隐藏系统托盘图标，Lumen 继续在后台运行；需要时运行 lumen open 或再次打开 Lumen 可显示窗口。".to_string()
                                    } else {
                                        "已恢复显示系统托盘图标。".to_string()
                                    },
                                    Instant::now(),
                                ));
                            }
                            Err(err) => self.global_error = Some(format!("切换托盘图标显示失败：{err}")),
                        }
                    }
                    ui.add_space(2.0);
                    ui.add(egui::Label::new(RichText::new("隐藏系统托盘图标").font(body_font(13.2)).color(pal.text)));
                });
            });
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "开启后，Lumen 的托盘图标会从任务栏右下角的通知区域（Windows 11 的 ^ 隐藏图标面板）移除，但程序仍继续在后台运行，定时开关灯与灯光守护不受影响。",
                    )
                    .font(body_font(12.8))
                    .color(pal.text_secondary),
                )
                .wrap(),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "隐藏图标后，点窗口右上角的 X 仍会把窗口收进后台而不退出；想重新显示界面，可运行「lumen open」或再次打开 Lumen（会唤出已有窗口）。要彻底退出，请运行「lumen stop」，或先关闭本开关恢复托盘图标，再从托盘菜单选择「退出」。该开关会保存到配置文件，重启后保持。",
                    )
                    .font(body_font(12.5))
                    .color(pal.text_secondary),
                )
                .wrap(),
            );
            ui.add_space(2.0);
            divider(ui, pal);
            ui.add_space(2.0);
            let state_text = if !self.tray_supported {
                "托盘功能不可用（关闭窗口将直接退出 Lumen）"
            } else if snap.hide_tray_icon {
                "托盘图标已隐藏 · 程序继续在后台运行，定时与灯光守护正常"
            } else {
                "托盘图标显示中 · 左键单击唤出窗口，右键打开菜单"
            };
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new("当前状态").font(body_font(12.5)).color(pal.text_secondary)));
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    ui.add(egui::Label::new(RichText::new(state_text).font(body_font(12.5)).color(pal.text)).wrap());
                });
            });
            if !self.tray_supported && snap.hide_tray_icon {
                ui.add(
                    egui::Label::new(
                        RichText::new("注意：当前系统托盘功能不可用，此开关不会改变程序行为；关闭窗口仍会直接退出 Lumen。")
                            .font(body_font(11.8))
                            .color(pal.text_tertiary),
                    )
                    .wrap(),
                );
            }
        });

        // ---------------- 开始菜单 ----------------
        card(ui, pal, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new("开始菜单").font(bold_font(15.5)).color(pal.text)));
                ui.add_space(4.0);
                if snap.start_menu_shortcut {
                    badge(ui, pal, "快捷方式已启用", pal.success, pal.success_bg);
                } else {
                    badge(ui, pal, "未启用", pal.text_secondary, pal.subtle);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // 主开关：在开始菜单显示 Lumen（绑定 snap.start_menu_shortcut；busy 时禁用）
                    if toggle_switch(ui, pal, snap.start_menu_shortcut, !busy).clicked() {
                        let target = !snap.start_menu_shortcut;
                        match std::env::current_exe() {
                            Ok(exe) => {
                                let label = if target { "正在创建开始菜单快捷方式…" } else { "正在移除开始菜单快捷方式…" };
                                // 创建/移除快捷方式会调用 PowerShell，约需半秒到一秒：放后台线程不卡 UI；
                                // 完成后 poll_task 统一提示成功/失败并 refresh_snapshot，开关随快照自动更新。
                                self.spawn_task(label, move |core| {
                                    core.set_start_menu_shortcut_at(target, &exe, Local::now()).map(|_| {
                                        if target {
                                            "已创建开始菜单快捷方式，可在开始菜单搜索 Lumen。".to_string()
                                        } else {
                                            "已从开始菜单移除 Lumen 快捷方式。".to_string()
                                        }
                                    })
                                });
                            }
                            Err(err) => {
                                self.global_error =
                                    Some(format!("无法获取当前 Lumen 程序路径，暂不能创建开始菜单快捷方式：{err}"));
                            }
                        }
                    }
                    ui.add_space(2.0);
                    ui.add(egui::Label::new(RichText::new("在开始菜单显示 Lumen").font(body_font(13.2)).color(pal.text)));
                });
            });
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "开启后会在 Windows 开始菜单的程序目录创建带 Lumen 应用图标的快捷方式，之后可以在开始菜单直接搜索「Lumen」并打开桌面窗口；关闭会移除该快捷方式。",
                    )
                    .font(body_font(12.8))
                    .color(pal.text_secondary),
                )
                .wrap(),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "该开关只影响开始菜单入口，不会影响托盘图标、后台运行、定时开关灯与灯光守护；设置会保存到配置文件，热重载或重启后保持同步。",
                    )
                    .font(body_font(12.5))
                    .color(pal.text_secondary),
                )
                .wrap(),
            );
            ui.add_space(2.0);
            divider(ui, pal);
            ui.add_space(2.0);
            let state_text = if snap.start_menu_shortcut {
                "已创建开始菜单快捷方式 · 可在开始菜单搜索 Lumen 打开窗口"
            } else {
                "未创建开始菜单快捷方式"
            };
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new("当前状态").font(body_font(12.5)).color(pal.text_secondary)));
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    ui.add(egui::Label::new(RichText::new(state_text).font(body_font(12.5)).color(pal.text)).wrap());
                });
            });
        });

        // ---------------- 运行环境 ----------------
        card(ui, pal, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.add(egui::Label::new(RichText::new("运行环境").font(bold_font(15.5)).color(pal.text)));
            ui.add_space(2.0);
            let version = if snap.version.trim().is_empty() { APP_VERSION } else { snap.version.trim() };
            kv_row(ui, pal, "版本", &format!("Lumen v{version}"), false);
            kv_row(
                ui,
                pal,
                "配置文件",
                if snap.paths.config.trim().is_empty() { "—" } else { snap.paths.config.as_str() },
                true,
            );
            let backend_desc = if snap.backend.mock {
                "演示模式（不控制真实硬件）"
            } else if snap.backend.ok {
                "已连接"
            } else {
                "未连接"
            };
            kv_row(ui, pal, "灯光后端", &format!("{} · {}", snap.backend.label, backend_desc), true);
            let running = if snap.pid != 0 {
                format!(
                    "运行中（PID {}）· {}",
                    snap.pid,
                    if snap.mode == "manual" { "手动接管" } else { "自动模式" }
                )
            } else {
                "守护未运行".to_string()
            };
            kv_row(ui, pal, "运行状态", &running, false);
            let port = if snap.port != 0 { snap.port } else { self.port };
            kv_row(ui, pal, "本地 API", &format!("127.0.0.1:{port}"), false);
        });
    }
}

// ===========================================================================
// eframe App
// ===========================================================================

impl eframe::App for LumenApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // 主题：未手动切换时跟随系统，可在右上角手动切换。
        if !self.theme.user_set {
            if let Some(system) = ctx.system_theme() {
                self.theme.dark = system == Theme::Dark;
            }
        }
        let pal = Palette::new(self.theme.dark);
        ctx.set_visuals(visuals_for(&pal));

        // 0. 从 eframe 的原始窗口句柄缓存 HWND，供托盘工作线程后续恢复/退出使用。
        // 不在这里调用 find_window：最小化窗口时跨线程/消息枚举窗口可能阻塞，直接拿句柄最稳定。
        #[cfg(target_os = "windows")]
        if self.first_frame {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = frame.window_handle() {
                if let RawWindowHandle::Win32(win32_handle) = handle.as_raw() {
                    let mut cache = self.hwnd_cache.lock().unwrap_or_else(|e| e.into_inner());
                    *cache = Some(win32_handle.hwnd.get() as isize);
                }
            }
        }
        // 1. 窗口显示/隐藏、托盘/API 信号、真正退出
        self.handle_window_events(ctx);
        // 2. 后台慢任务完成通知
        self.poll_task();

        // 3. 首帧：eframe 会在首帧绘制后强制显示窗口；若以最小化启动且托盘可用，此处再把它隐藏。
        if self.first_frame {
            self.first_frame = false;
            if self.start_minimized {
                // 若托盘/API 已在首帧前请求显示（visible_flag 已为 true），不要再次隐藏。
                // 用 tray_supported（而非 tray.is_some()）：托盘图标被配置隐藏时，--minimized 启动仍安静驻留后台。
                if self.tray_supported && !self.visible_flag.load(Ordering::SeqCst) {
                    self.hide_request.store(true, Ordering::SeqCst);
                    #[cfg(not(target_os = "windows"))]
                    ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                    self.visible_flag.store(false, Ordering::SeqCst);
                    self.hidden_to_tray = true;
                } else {
                    // 托盘创建失败的兜底：确保窗口可见，绝不留下看不见的进程。
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                    self.visible_flag.store(true, Ordering::SeqCst);
                }
            }
        }

        // 4. 节流刷新只读快照（约 220ms 一次；托盘动作通过 dirty 立即触发）。后台慢任务持锁期间跳过，避免 UI 冻结。
        let busy = self.busy.load(Ordering::SeqCst);
        let dirty = self.dirty.swap(false, Ordering::SeqCst);
        if !busy && (dirty || self.last_refresh.elapsed() >= Duration::from_millis(220)) {
            self.refresh_snapshot();
        }

        // 5. 左侧 NavigationView
        let compact = ctx.input(|i| i.screen_rect().width()) < 880.0;
        egui::SidePanel::left("lumen_sidebar")
            .resizable(false)
            .exact_width(if compact { 64.0 } else { 208.0 })
            .frame(egui::Frame::NONE.fill(pal.bg).inner_margin(Margin::ZERO))
            .show(ctx, |ui| {
                self.ui_sidebar(ui, &pal, compact);
            });

        // 6. 主内容区
        let snap = self.snapshot.clone();
        let busy_label = self.busy_label.clone();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(pal.bg).inner_margin(Margin { left: 28, right: 28, top: 18, bottom: 12 }))
            .show(ctx, |ui| {
                self.ui_header(ui, &pal, &snap);

                if let Some(err) = self.global_error.clone() {
                    let (closed, _) = info_bar(ui, &pal, BarKind::Error, Some("操作未完成"), &err, true, |_ui| ());
                    if closed {
                        self.global_error = None;
                    }
                    ui.add_space(10.0);
                }
                if self.busy.load(Ordering::SeqCst) {
                    let text = busy_label.clone().unwrap_or_else(|| "正在处理后端操作，请稍候…".to_string());
                    let (_, _) = info_bar(ui, &pal, BarKind::Info, None, &text, false, |_ui| ());
                    ui.add_space(10.0);
                }
                if let Some((msg, at)) = self.notice.clone() {
                    if at.elapsed() < Duration::from_secs(6) {
                        let (closed, _) = info_bar(ui, &pal, BarKind::Success, None, &msg, true, |_ui| ());
                        if closed {
                            self.notice = None;
                        }
                        ui.add_space(10.0);
                    }
                }

                match self.page {
                    Page::Logs => self.ui_logs(ui, &pal, &snap),
                    page => {
                        egui::ScrollArea::vertical()
                            .id_salt(page.title())
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                match page {
                                    Page::Overview => self.ui_overview(ui, &pal, &snap),
                                    Page::Schedule => self.ui_schedule(ui, &pal, &snap),
                                    Page::Devices => self.ui_devices(ui, &pal, &snap),
                                    Page::Settings => self.ui_settings(ui, &pal, &snap),
                                    Page::Logs => {}
                                }
                                ui.add_space(4.0);
                            });
                    }
                }
            });

        // 7. 收尾：过期提示自动消失；离开设备页时取消未确认的切换；可见时轮询刷新。
        if let Some((_, at)) = &self.notice {
            if at.elapsed() > Duration::from_secs(6) {
                self.notice = None;
            }
        }
        if self.page != Page::Devices {
            self.confirm_mock = false;
        }
        // 托盘隐藏/收后台时 visible_flag=false，停止定时重绘（CPU 空闲）；
        // 只要窗口被唤出（visible_flag=true）就保持轻量刷新，不再依赖 egui 的 minimized 状态，
        // 避免从托盘原生恢复后 UI 线程误以为仍最小化而停止处理关闭/设置信号。
        if self.visible_flag.load(Ordering::SeqCst) {
            let busy_now = self.busy.load(Ordering::SeqCst);
            ctx.request_repaint_after(Duration::from_millis(if busy_now { 80 } else { 250 }));
        }
    }
}
