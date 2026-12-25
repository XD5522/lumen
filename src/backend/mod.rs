//! 灯光后端抽象，以及 OpenRGB SDK / Mock 两种实现。

pub mod mock;
pub mod openrgb;
pub mod openrgb_service;

use crate::config::{BackendConfig, BackendKind, DeviceSchemeMode, EffectiveDevice, Rgb};
use serde::Serialize;
use thiserror::Error;

/// 发现到的设备信息。
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub vendor: String,
    /// 设备类别（主板、内存、风扇等），来自 OpenRGB 设备类型。
    pub kind: String,
    pub leds: usize,
    /// 是否被 include/exclude 规则选中并会被 Lumen 接管。
    pub selected: bool,
    /// 接管后的有效方案：inherit（跟随全局）/ custom（独立颜色亮度）/ off（保持熄灭）。
    pub scheme: String,
    /// 仅 custom 方案时存在：独立颜色（#RRGGBB）。
    pub scheme_color: Option<String>,
    /// 仅 custom 方案时存在：独立亮度（1-100）。
    pub scheme_brightness: Option<u8>,
}

/// 要写入硬件的一帧灯光状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LightFrame {
    /// 对未在 `device_power` 中列出的设备：true=点亮，false=全部熄灭。
    pub on: bool,
    pub color: Rgb,
    /// 1-100。
    pub brightness: u8,
    /// 按设备单独指定的开关（来自定向定时规则）。未列出的设备沿用 `on`。
    pub device_power: Vec<DevicePower>,
}

/// 单台设备的开关目标。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevicePower {
    pub name: String,
    pub on: bool,
}

impl LightFrame {
    /// 计算最终写入每颗 LED 的 RGB：熄灭时全黑；点亮时按亮度缩放。
    pub fn led_color(&self) -> [u8; 3] {
        if self.on { self.color.scale(self.brightness) } else { [0, 0, 0] }
    }

    /// 某台设备当前是否应点亮（设备名忽略大小写）。
    pub fn device_on(&self, device_name: &str) -> bool {
        self.device_power
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(device_name))
            .map(|p| p.on)
            .unwrap_or(self.on)
    }
}

/// 一次应用操作的结果。
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct ApplyReport {
    /// 全部设备（含未选中的），供界面展示。
    pub devices: Vec<DeviceInfo>,
    /// 实际写入的 LED 数量。
    pub leds_updated: usize,
}

/// 后端错误，直接面向用户展示。
#[derive(Debug, Error, Clone)]
pub enum BackendError {
    #[error("无法连接 OpenRGB SDK（{endpoint}）：{reason}。请确认 OpenRGB 已启动并开启 SDK Server（菜单 Settings → SDK Server → Start Server，默认端口 6742）。")]
    Unavailable { endpoint: String, reason: String },
    #[error("OpenRGB 协议错误：{0}")]
    Protocol(String),
    #[error("{0}")]
    Other(String),
}

/// 灯光控制后端。守护进程通过该接口发现设备并应用整帧状态。
pub trait LightingBackend: Send {
    fn kind(&self) -> BackendKind;
    fn endpoint(&self) -> String;
    /// 发现设备并标记哪些会被接管；不改变硬件状态。
    fn discover(&self) -> Result<Vec<DeviceInfo>, BackendError>;
    /// 应用整帧状态；重复调用是幂等的。
    fn apply(&self, frame: &LightFrame) -> Result<ApplyReport, BackendError>;
}

/// 根据配置创建后端。
pub fn create_backend(cfg: &BackendConfig) -> Box<dyn LightingBackend> {
    match cfg.kind {
        BackendKind::Mock => Box::new(mock::MockBackend::new(cfg.clone())),
        BackendKind::OpenRgb => Box::new(openrgb::OpenRgbBackend::new(cfg.clone())),
    }
}

/// 给设备列表打上 selected 标记（按 include/exclude 规则）。
/// 根据后端配置（默认类别 + include/exclude + 单设备覆盖）刷新每台设备的接管状态与有效方案。
pub fn apply_device_settings(devices: &mut [DeviceInfo], cfg: &BackendConfig) {
    for d in devices {
        let eff = cfg.effective_device(&d.vendor, &d.name, &d.kind);
        d.selected = eff.selected;
        d.scheme = eff.scheme.as_str().to_string();
        d.scheme_color = eff.custom_color.map(Rgb::hex);
        d.scheme_brightness = eff.custom_brightness;
    }
}

/// 计算单台设备最终写入的 LED 颜色：全局关灯/设备保持熄灭时全黑；自定义方案使用自己的颜色亮度；否则跟随全局。
pub fn device_led_color(frame: &LightFrame, eff: &EffectiveDevice, device_on: bool) -> [u8; 3] {
    if !device_on || eff.scheme == DeviceSchemeMode::Off {
        return [0, 0, 0];
    }
    match eff.scheme {
        DeviceSchemeMode::Custom => eff
            .custom_color
            .unwrap_or(frame.color)
            .scale(eff.custom_brightness.unwrap_or(frame.brightness)),
        DeviceSchemeMode::Inherit => frame.led_color(),
        DeviceSchemeMode::Off => [0, 0, 0],
    }
}

/// OpenRGB 设备类型数字到中文类别的映射（0-15 为主要类型）。
pub fn device_kind_cn(device_type: u32) -> String {
    match device_type {
        0 => "主板",
        1 => "内存",
        2 => "显卡",
        3 => "散热器",
        4 => "灯带",
        5 => "键盘",
        6 => "鼠标",
        7 => "耳机",
        8 => "内存条",
        9 => "游戏手柄",
        12 => "机箱",
        13 => "电源",
        14 => "显示器",
        15 => "笔记本",
        16 => "机箱风扇",
        _ => "其他 RGB 设备",
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Rgb;

    #[test]
    fn frame_color_is_scaled_or_black() {
        let frame = LightFrame { on: true, color: Rgb { r: 255, g: 100, b: 50 }, brightness: 50, device_power: Vec::new() };
        assert_eq!(frame.led_color(), [128, 50, 25]);
        let frame = LightFrame { on: false, ..frame };
        assert_eq!(frame.led_color(), [0, 0, 0]);
    }

    #[test]
    fn device_kind_mapping() {
        assert_eq!(device_kind_cn(0), "主板");
        assert_eq!(device_kind_cn(16), "机箱风扇");
        assert_eq!(device_kind_cn(999), "其他 RGB 设备");
    }
}
