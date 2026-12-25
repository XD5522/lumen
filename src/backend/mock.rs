//! Mock 后端：不访问任何真实硬件，用于首次体验、自动化测试和界面演示。

use super::{ApplyReport, BackendError, DeviceInfo, LightFrame, LightingBackend, apply_device_settings};
use crate::config::{BackendConfig, BackendKind};
use std::sync::Mutex;

/// 内置模拟设备。名称明确标注「演示」，避免被误认为真实硬件。
const MOCK_DEVICES: [(&str, &str, &str, usize); 3] = [
    ("演示主板 · Aura Addressable", "Demo ASUS", "主板", 24),
    ("演示机箱风扇 ×3", "Demo Lian Li", "机箱风扇", 48),
    ("演示内存条 · RGB", "Demo G.SKILL", "内存", 10),
];

pub struct MockBackend {
    cfg: BackendConfig,
    last_frame: Mutex<Option<LightFrame>>,
}

impl MockBackend {
    pub fn new(cfg: BackendConfig) -> Self {
        Self { cfg, last_frame: Mutex::new(None) }
    }

    fn all_devices(&self) -> Vec<DeviceInfo> {
        let mut devices: Vec<DeviceInfo> = MOCK_DEVICES
            .iter()
            .map(|(name, vendor, kind, leds)| DeviceInfo {
                name: (*name).to_string(),
                vendor: (*vendor).to_string(),
                kind: (*kind).to_string(),
                leds: *leds,
                selected: false,
                scheme: "inherit".to_string(),
                scheme_color: None,
                scheme_brightness: None,
            })
            .collect();
        apply_device_settings(&mut devices, &self.cfg);
        devices
    }

    /// 最近一次成功应用的帧（测试辅助）。
    pub fn last_frame(&self) -> Option<LightFrame> {
        self.last_frame.lock().ok().and_then(|g| g.clone())
    }
}

impl LightingBackend for MockBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Mock
    }

    fn endpoint(&self) -> String {
        "内置模拟设备".to_string()
    }

    fn discover(&self) -> Result<Vec<DeviceInfo>, BackendError> {
        Ok(self.all_devices())
    }

    fn apply(&self, frame: &LightFrame) -> Result<ApplyReport, BackendError> {
        let devices = self.all_devices();
        let leds_updated: usize = devices.iter().filter(|d| d.selected).map(|d| d.leds).sum();
        if !devices.iter().any(|d| d.selected) {
            return Err(BackendError::Other(
                "没有设备被接管，请检查 include/include_kinds/exclude 或单设备接管设置。".to_string(),
            ));
        }
        if let Ok(mut slot) = self.last_frame.lock() {
            *slot = Some(frame.clone());
        }
        Ok(ApplyReport { devices, leds_updated })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DeviceSchemeMode, DeviceSetting, Rgb};

    fn mock_cfg() -> BackendConfig {
        BackendConfig { kind: BackendKind::Mock, ..Default::default() }
    }

    #[test]
    fn mock_default_only_takes_chassis_and_case_fans() {
        let backend = MockBackend::new(mock_cfg());
        let devices = backend.discover().unwrap();
        assert_eq!(devices.len(), 3);
        let selected: Vec<&str> = devices.iter().filter(|d| d.selected).map(|d| d.name.as_str()).collect();
        assert_eq!(selected, vec!["演示主板 · Aura Addressable", "演示机箱风扇 ×3"]);
        assert!(!devices[2].selected, "演示内存条默认不接管");
        let frame = LightFrame { on: false, color: Rgb::default(), brightness: 80, device_power: Vec::new() };
        let report = backend.apply(&frame).unwrap();
        assert_eq!(report.leds_updated, 24 + 48);
        assert_eq!(backend.last_frame(), Some(frame));
    }

    #[test]
    fn mock_explicit_device_override_can_take_over_ram_with_custom_scheme() {
        let cfg = BackendConfig {
            kind: BackendKind::Mock,
            device_settings: vec![DeviceSetting {
                key: "演示内存条 · RGB".into(),
                enabled: Some(true),
                mode: DeviceSchemeMode::Custom,
                color: "#FF8800".into(),
                brightness: 42,
            }],
            ..mock_cfg()
        };
        let backend = MockBackend::new(cfg);
        let devices = backend.discover().unwrap();
        assert_eq!(devices.len(), 3);
        assert!(devices.iter().all(|d| d.selected));
        let ram = devices.iter().find(|d| d.kind == "内存").unwrap();
        assert_eq!(ram.scheme, "custom");
        assert_eq!(ram.scheme_color.as_deref(), Some("#FF8800"));
        assert_eq!(ram.scheme_brightness, Some(42));
        let report = backend.apply(&LightFrame { on: true, color: Rgb::default(), brightness: 80, device_power: Vec::new() }).unwrap();
        assert_eq!(report.leds_updated, 24 + 48 + 10);
    }

    #[test]
    fn mock_respects_include_filters_when_kinds_empty() {
        let backend = MockBackend::new(BackendConfig {
            kind: BackendKind::Mock,
            include: vec!["*风扇*".into()],
            include_kinds: vec![],
            ..Default::default()
        });
        let devices = backend.discover().unwrap();
        assert_eq!(devices.iter().filter(|d| d.selected).count(), 1);
        assert_eq!(devices.iter().find(|d| d.selected).unwrap().leds, 48);
    }

    #[test]
    fn mock_explicit_disable_keeps_device_out_even_if_base_rule_matches() {
        let backend = MockBackend::new(BackendConfig {
            kind: BackendKind::Mock,
            device_settings: vec![DeviceSetting {
                key: "演示机箱风扇 ×3".into(),
                enabled: Some(false),
                mode: DeviceSchemeMode::Inherit,
                color: "#4FC3F7".into(),
                brightness: 80,
            }],
            ..mock_cfg()
        });
        let devices = backend.discover().unwrap();
        assert!(devices.iter().find(|d| d.kind == "机箱风扇").is_some_and(|d| !d.selected));
        assert!(devices.iter().find(|d| d.kind == "主板").is_some_and(|d| d.selected));
    }

    #[test]
    fn mock_errors_when_nothing_is_selected() {
        let backend = MockBackend::new(BackendConfig {
            kind: BackendKind::Mock,
            include: vec!["no-such-device".into()],
            include_kinds: vec![],
            ..Default::default()
        });
        let err = backend.apply(&LightFrame { on: true, color: Rgb::default(), brightness: 80, device_power: Vec::new() }).unwrap_err();
        assert!(err.to_string().contains("没有设备被接管"));
    }
}
