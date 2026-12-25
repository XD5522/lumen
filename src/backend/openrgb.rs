//! 最小化、零额外依赖的 OpenRGB SDK 客户端（协议版本 5 足够覆盖 OpenRGB 0.6–1.0）。
//!
//! 协议要点（根据 OpenRGB SDK 文档）：
//! - TCP 帧：`ORGB` + u32 device_id + u32 packet_id + u32 payload_len + payload，全部小端。
//! - 请求 40 协商协议版本；请求 0 获取控制器数量；请求 1（device=控制器下标）获取控制器数据。
//! - 1101 更新模式（切到 Direct 可逐灯控制）；1050 更新整条 LED 颜色。
//! - 每次操作建立短连接，避免 OpenRGB 重启或长时间空闲造成的半开连接。

use super::{ApplyReport, BackendError, DeviceInfo, LightFrame, LightingBackend, apply_device_settings, device_kind_cn, device_led_color};
use crate::config::{BackendConfig, BackendKind};
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

const MAGIC: &[u8; 4] = b"ORGB";
const MAX_PACKET: usize = 16 * 1024 * 1024;
const PROTOCOL_MAX: u32 = 5;
const CLIENT_NAME: &str = "Lumen";
const PACKET_REQUEST_CONTROLLER_COUNT: u32 = 0;
const PACKET_REQUEST_CONTROLLER_DATA: u32 = 1;
const PACKET_REQUEST_PROTOCOL_VERSION: u32 = 40;
const PACKET_SET_CLIENT_NAME: u32 = 50;
const PACKET_UPDATE_LEDS: u32 = 1050;
const PACKET_UPDATE_MODE: u32 = 1101;
const MODE_FLAG_HAS_BRIGHTNESS: u32 = 1 << 4;
const MODE_FLAG_HAS_PER_LED_COLOR: u32 = 1 << 5;

/// OpenRGB 服务器主动推送的通知包，等待响应时应忽略。
fn is_server_event(packet_id: u32) -> bool {
    matches!(packet_id, 51..=53 | 100..=103 | 157..=160 | 304 | 1150)
}

#[derive(Debug)]
enum WireError {
    Connect(String),
    Protocol(String),
}

/// 解析后的 OpenRGB 模式数据；保留原始字段以便原样回写（除亮度外不做改动）。
#[derive(Clone, Debug)]
struct Mode {
    name: String,
    value: i32,
    flags: u32,
    speed_min: u32,
    speed_max: u32,
    brightness_min: u32,
    brightness_max: u32,
    brightness: u32,
    colors_min: u32,
    colors_max: u32,
    speed: u32,
    direction: u32,
    color_mode: u32,
    colors: Vec<[u8; 4]>,
}

#[derive(Clone, Debug)]
struct Controller {
    name: String,
    vendor: String,
    device_type: u32,
    /// 当前激活的模式下标（-1 表示未知）。已经是目标模式时避免重复发送 UpdateMode，减少无谓的灯效重置/闪烁。
    active_mode: i32,
    modes: Vec<Mode>,
    leds: usize,
}

impl Controller {
    /// 优先选择名为 Direct 的模式；否则选择支持逐灯颜色的模式。
    fn controllable_mode(&self) -> Option<usize> {
        if let Some(i) = self.modes.iter().position(|m| m.name.eq_ignore_ascii_case("Direct")) {
            return Some(i);
        }
        self.modes.iter().position(|m| m.flags & MODE_FLAG_HAS_PER_LED_COLOR != 0)
    }

    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            name: self.name.clone(),
            vendor: self.vendor.clone(),
            kind: device_kind_cn(self.device_type),
            leds: self.leds,
            selected: false,
            scheme: "inherit".to_string(),
            scheme_color: None,
            scheme_brightness: None,
        }
    }
}

/// 简单的小端二进制读取器，所有越界都返回协议错误而不是 panic。
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        let end = self.pos.checked_add(n).ok_or_else(|| WireError::Protocol("长度溢出".into()))?;
        if end > self.data.len() {
            return Err(WireError::Protocol(format!(
                "OpenRGB 数据包不完整（需要 {n} 字节，剩余 {} 字节）",
                self.data.len().saturating_sub(self.pos)
            )));
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u16(&mut self) -> Result<u16, WireError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, WireError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i32(&mut self) -> Result<i32, WireError> {
        Ok(self.u32()? as i32)
    }

    fn string(&mut self) -> Result<String, WireError> {
        let len = self.u16()? as usize;
        if len == 0 {
            return Ok(String::new());
        }
        let mut bytes = self.take(len)?.to_vec();
        if bytes.last() == Some(&0) {
            bytes.pop();
        }
        String::from_utf8(bytes).map_err(|_| WireError::Protocol("OpenRGB 字符串不是有效 UTF-8".into()))
    }

    fn mode(&mut self) -> Result<Mode, WireError> {
        let name = self.string()?;
        let value = self.i32()?;
        let flags = self.u32()?;
        let speed_min = self.u32()?;
        let speed_max = self.u32()?;
        let brightness_min = self.u32()?;
        let brightness_max = self.u32()?;
        let brightness = self.u32()?;
        let colors_min = self.u32()?;
        let colors_max = self.u32()?;
        let speed = self.u32()?;
        let direction = self.u32()?;
        let color_mode = self.u32()?;
        let count = self.u16()? as usize;
        if count > 4096 {
            return Err(WireError::Protocol("模式颜色数量异常".into()));
        }
        let mut colors = Vec::with_capacity(count);
        for _ in 0..count {
            let c = self.take(4)?;
            colors.push([c[0], c[1], c[2], c[3]]);
        }
        Ok(Mode {
            name,
            value,
            flags,
            speed_min,
            speed_max,
            brightness_min,
            brightness_max,
            brightness,
            colors_min,
            colors_max,
            speed,
            direction,
            color_mode,
            colors,
        })
    }
}

fn put_string(out: &mut Vec<u8>, s: &str) -> Result<(), WireError> {
    if s.len() + 1 > u16::MAX as usize {
        return Err(WireError::Protocol("字符串过长".into()));
    }
    out.extend_from_slice(&((s.len() + 1) as u16).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
    out.push(0);
    Ok(())
}

fn encode_mode(mode: &Mode) -> Result<Vec<u8>, WireError> {
    let mut out = Vec::new();
    put_string(&mut out, &mode.name)?;
    out.extend_from_slice(&mode.value.to_le_bytes());
    out.extend_from_slice(&mode.flags.to_le_bytes());
    out.extend_from_slice(&mode.speed_min.to_le_bytes());
    out.extend_from_slice(&mode.speed_max.to_le_bytes());
    out.extend_from_slice(&mode.brightness_min.to_le_bytes());
    out.extend_from_slice(&mode.brightness_max.to_le_bytes());
    out.extend_from_slice(&mode.brightness.to_le_bytes());
    out.extend_from_slice(&mode.colors_min.to_le_bytes());
    out.extend_from_slice(&mode.colors_max.to_le_bytes());
    out.extend_from_slice(&mode.speed.to_le_bytes());
    out.extend_from_slice(&mode.direction.to_le_bytes());
    out.extend_from_slice(&mode.color_mode.to_le_bytes());
    out.extend_from_slice(&(mode.colors.len() as u16).to_le_bytes());
    for c in &mode.colors {
        out.extend_from_slice(c);
    }
    Ok(out)
}

/// 按协议 v3–v5 的布局解析控制器数据。
fn parse_controller(payload: &[u8], protocol: u32) -> Result<Controller, WireError> {
    let mut r = Reader::new(payload);
    let _data_size = r.u32()?;
    let device_type = r.u32()?;
    let name = r.string()?;
    let vendor = r.string()?;
    let _description = r.string()?;
    let _version = r.string()?;
    let _serial = r.string()?;
    let _location = r.string()?;
    let num_modes = r.u16()? as usize;
    let active_mode = r.i32()?;
    if num_modes > 4096 {
        return Err(WireError::Protocol("模式数量异常".into()));
    }
    let mut modes = Vec::with_capacity(num_modes);
    for _ in 0..num_modes {
        modes.push(r.mode()?);
    }

    // 区域：解析出每区 LED 数量并跳过矩阵、分段等字段。
    let zone_count = r.u16()? as usize;
    if zone_count > 4096 {
        return Err(WireError::Protocol("区域数量异常".into()));
    }
    let mut leds = 0usize;
    for _ in 0..zone_count {
        let _zone_name = r.string()?;
        let _zone_type = r.u32()?;
        let _leds_min = r.u32()?;
        let _leds_max = r.u32()?;
        let leds_count = r.u32()? as usize;
        leds = leds.saturating_add(leds_count);
        // 矩阵：u16 长度；非 0 时后面是 height、width 和 width*height 个 u32。
        let matrix_len = r.u16()? as usize;
        if matrix_len > 0 {
            let height = r.u32()? as usize;
            let width = r.u32()? as usize;
            let cells = height.checked_mul(width).ok_or_else(|| WireError::Protocol("矩阵尺寸溢出".into()))?;
            if cells > 1_000_000 {
                return Err(WireError::Protocol("矩阵尺寸异常".into()));
            }
            let _ = r.take(cells * 4)?;
        }
        if protocol >= 4 {
            let segments = r.u16()? as usize;
            for _ in 0..segments {
                let _seg_name = r.string()?;
                let _seg_type = r.u32()?;
                let _start = r.u32()?;
                let _count = r.u32()?;
            }
        }
        if protocol >= 5 {
            let _flags = r.u32()?;
        }
    }

    // LED 描述列表。
    let led_desc_count = r.u16()? as usize;
    if led_desc_count > 65535 {
        return Err(WireError::Protocol("LED 数量异常".into()));
    }
    for _ in 0..led_desc_count {
        let _led_name = r.string()?;
        let _value = r.u32()?;
    }
    // 颜色列表（每项 4 字节）。
    let color_count = r.u16()? as usize;
    let _ = r.take(color_count.saturating_mul(4))?;
    // v5：额外 LED 名称列表与控制器 flags；这里不需要，直接结束解析。

    Ok(Controller { name, vendor, device_type, active_mode, modes, leds })
}

struct Client {
    stream: TcpStream,
    protocol: u32,
}

impl Client {
    fn connect(host: &str, port: u16) -> Result<Self, WireError> {
        let addrs: Vec<_> = (host, port)
            .to_socket_addrs()
            .map_err(|e| WireError::Connect(format!("无法解析地址：{e}")))?
            .collect();
        if addrs.is_empty() {
            return Err(WireError::Connect("地址没有解析出任何结果".into()));
        }
        let mut last_err: Option<io::Error> = None;
        let mut stream: Option<TcpStream> = None;
        for addr in addrs {
            match TcpStream::connect_timeout(&addr, Duration::from_millis(1500)) {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        let stream = stream.ok_or_else(|| {
            WireError::Connect(last_err.map(|e| e.to_string()).unwrap_or_else(|| "连接被拒绝".into()))
        })?;
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(Duration::from_millis(3000)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(3000)));
        let mut client = Client { stream, protocol: PROTOCOL_MAX };
        let response = client.request(0, PACKET_REQUEST_PROTOCOL_VERSION, &PROTOCOL_MAX.to_le_bytes())?;
        if response.len() < 4 {
            return Err(WireError::Protocol("协议版本响应过短".into()));
        }
        let server_protocol = u32::from_le_bytes([response[0], response[1], response[2], response[3]]);
        client.protocol = server_protocol.min(PROTOCOL_MAX);
        if client.protocol == 0 {
            return Err(WireError::Protocol("服务器报告协议版本为 0".into()));
        }
        let mut name = Vec::with_capacity(CLIENT_NAME.len() + 1);
        name.extend_from_slice(CLIENT_NAME.as_bytes());
        name.push(0);
        client.write_packet(0, PACKET_SET_CLIENT_NAME, &name)?;
        Ok(client)
    }

    fn write_packet(&mut self, device_id: u32, packet_id: u32, payload: &[u8]) -> Result<(), WireError> {
        if payload.len() > MAX_PACKET {
            return Err(WireError::Protocol("发送的数据包过大".into()));
        }
        let mut frame = Vec::with_capacity(16 + payload.len());
        frame.extend_from_slice(MAGIC);
        frame.extend_from_slice(&device_id.to_le_bytes());
        frame.extend_from_slice(&packet_id.to_le_bytes());
        frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        frame.extend_from_slice(payload);
        self.stream
            .write_all(&frame)
            .and_then(|_| self.stream.flush())
            .map_err(|e| WireError::Protocol(format!("向 OpenRGB 发送数据失败：{e}")))
    }

    fn read_packet(&mut self) -> Result<(u32, u32, Vec<u8>), WireError> {
        let mut header = [0u8; 16];
        self.stream
            .read_exact(&mut header)
            .map_err(|e| WireError::Protocol(format!("读取 OpenRGB 响应失败：{e}")))?;
        if &header[0..4] != MAGIC {
            return Err(WireError::Protocol("响应不是 OpenRGB 数据包（缺少 ORGB 标识）".into()));
        }
        let device_id = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
        let packet_id = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
        let len = u32::from_le_bytes([header[12], header[13], header[14], header[15]]) as usize;
        if len > MAX_PACKET {
            return Err(WireError::Protocol(format!("OpenRGB 数据包长度异常：{len} 字节")));
        }
        let mut payload = vec![0u8; len];
        self.stream
            .read_exact(&mut payload)
            .map_err(|e| WireError::Protocol(format!("读取 OpenRGB 数据负载失败：{e}")))?;
        Ok((device_id, packet_id, payload))
    }

    fn request(&mut self, device_id: u32, packet_id: u32, payload: &[u8]) -> Result<Vec<u8>, WireError> {
        self.write_packet(device_id, packet_id, payload)?;
        for _ in 0..64 {
            let (got_device, got_packet, body) = self.read_packet()?;
            if got_packet == packet_id {
                if got_device != device_id {
                    return Err(WireError::Protocol(format!(
                        "响应设备编号不匹配：期望 {device_id}，实际 {got_device}"
                    )));
                }
                return Ok(body);
            }
            if is_server_event(got_packet) {
                continue;
            }
            return Err(WireError::Protocol(format!(
                "期望 OpenRGB 数据包 {packet_id}，但收到 {got_packet}"
            )));
        }
        Err(WireError::Protocol("收到过多无关数据包".into()))
    }

    fn controllers(&mut self) -> Result<Vec<Controller>, WireError> {
        let payload = self.request(0, PACKET_REQUEST_CONTROLLER_COUNT, &[])?;
        if payload.len() < 4 {
            return Err(WireError::Protocol("控制器数量响应过短".into()));
        }
        let count = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
        if count > 512 {
            return Err(WireError::Protocol(format!("控制器数量异常：{count}")));
        }
        let mut controllers = Vec::with_capacity(count as usize);
        for index in 0..count {
            let data = self.request(index, PACKET_REQUEST_CONTROLLER_DATA, &self.protocol.to_le_bytes())?;
            controllers.push(parse_controller(&data, self.protocol)?);
        }
        Ok(controllers)
    }

    fn send_mode(&mut self, controller_index: u32, controller: &Controller, mode_index: usize) -> Result<(), WireError> {
        let mut mode = controller.modes[mode_index].clone();
        if mode.flags & MODE_FLAG_HAS_BRIGHTNESS != 0 {
            // 交由 Lumen 通过 RGB 缩放调光；设备自身亮度先拉到最大，避免双重衰减。
            mode.brightness = mode.brightness_max.max(mode.brightness);
        }
        let mode_bytes = encode_mode(&mode)?;
        let mut inner = Vec::with_capacity(4 + mode_bytes.len());
        inner.extend_from_slice(&(mode_index as u32).to_le_bytes());
        inner.extend_from_slice(&mode_bytes);
        let mut payload = Vec::with_capacity(4 + inner.len());
        payload.extend_from_slice(&((inner.len() + 4) as u32).to_le_bytes());
        payload.extend_from_slice(&inner);
        self.write_packet(controller_index, PACKET_UPDATE_MODE, &payload)
    }

    fn send_leds(&mut self, controller_index: u32, colors: &[[u8; 3]]) -> Result<(), WireError> {
        if colors.len() > u16::MAX as usize {
            return Err(WireError::Protocol("LED 数量超过协议上限".into()));
        }
        let mut inner = Vec::with_capacity(2 + colors.len() * 4);
        inner.extend_from_slice(&(colors.len() as u16).to_le_bytes());
        for [r, g, b] in colors {
            inner.extend_from_slice(&[*r, *g, *b, 0]);
        }
        let mut payload = Vec::with_capacity(4 + inner.len());
        payload.extend_from_slice(&((inner.len() + 4) as u32).to_le_bytes());
        payload.extend_from_slice(&inner);
        self.write_packet(controller_index, PACKET_UPDATE_LEDS, &payload)
    }
}

/// OpenRGB SDK 后端。
pub struct OpenRgbBackend {
    cfg: BackendConfig,
}

impl OpenRgbBackend {
    pub fn new(cfg: BackendConfig) -> Self {
        Self { cfg }
    }

    fn endpoint(&self) -> String {
        format!("{}:{}", self.cfg.host, self.cfg.port)
    }

    fn map_error(&self, err: WireError) -> BackendError {
        match err {
            WireError::Connect(reason) => BackendError::Unavailable { endpoint: self.endpoint(), reason },
            WireError::Protocol(msg) => BackendError::Protocol(msg),
        }
    }

    fn selected_infos(&self, controllers: &[Controller]) -> Vec<DeviceInfo> {
        let mut devices: Vec<DeviceInfo> = controllers.iter().map(Controller::info).collect();
        apply_device_settings(&mut devices, &self.cfg);
        devices
    }
}

impl LightingBackend for OpenRgbBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::OpenRgb
    }

    fn endpoint(&self) -> String {
        self.endpoint()
    }

    fn discover(&self) -> Result<Vec<DeviceInfo>, BackendError> {
        let mut client = Client::connect(&self.cfg.host, self.cfg.port).map_err(|e| self.map_error(e))?;
        let controllers = client.controllers().map_err(|e| self.map_error(e))?;
        Ok(self.selected_infos(&controllers))
    }

    fn apply(&self, frame: &LightFrame) -> Result<ApplyReport, BackendError> {
        let mut client = Client::connect(&self.cfg.host, self.cfg.port).map_err(|e| self.map_error(e))?;
        let controllers = client.controllers().map_err(|e| self.map_error(e))?;
        if controllers.is_empty() {
            return Err(BackendError::Other(
                "OpenRGB 已连接，但没有发现任何 RGB 设备。请检查 OpenRGB 的设备识别与权限设置。".to_string(),
            ));
        }
        let devices = self.selected_infos(&controllers);
        let selected: Vec<(u32, usize)> = devices
            .iter()
            .enumerate()
            .filter(|(_, d)| d.selected)
            .map(|(i, _)| (i as u32, i))
            .collect();
        if selected.is_empty() {
            return Err(BackendError::Other(
                "没有设备匹配当前 include/exclude 规则，请检查 Lumen 配置中的设备过滤。".to_string(),
            ));
        }

        // 先验证所有选中设备都有可直控模式，避免只控制了一部分设备。
        let mut plan: Vec<(u32, &Controller, usize, [u8; 3], bool)> = Vec::new();
        for (index, pos) in selected {
            let controller = &controllers[pos];
            if controller.leds == 0 {
                continue;
            }
            let kind = device_kind_cn(controller.device_type);
            let effective = self.cfg.effective_device(&controller.vendor, &controller.name, &kind);
            let device_on = frame.device_on(&controller.name);
            let color = device_led_color(frame, &effective, device_on);
            let mode_index = controller.controllable_mode().ok_or_else(|| {
                BackendError::Other(format!(
                    "设备「{}」没有 Direct 或逐灯（Per-LED）模式，无法软件控光。请在 Lumen 配置的 backend.exclude 中排除它，或在 OpenRGB 中检查设备模式。",
                    controller.name
                ))
            })?;
            // 已经是目标模式且该模式没有亮度字段时跳过 UpdateMode：反复重设 Aura/DRAM 的 Direct 模式可能造成整机闪一下。
            // 带亮度字段的设备（如部分显卡）仍需发送以把设备自身亮度拉到最大，交给 Lumen 统一缩放。
            let already_target_without_brightness = controller.active_mode == mode_index as i32
                && (controller.modes[mode_index].flags & MODE_FLAG_HAS_BRIGHTNESS) == 0;
            plan.push((index, controller, mode_index, color, !already_target_without_brightness));
        }
        if plan.is_empty() {
            return Err(BackendError::Other(
                "选中的设备没有可控制的 LED（LED 数量为 0）。请检查 OpenRGB 的区域/LED 数量配置。".to_string(),
            ));
        }

        let mut leds_updated = 0usize;
        for (index, controller, mode_index, color, send_mode) in &plan {
            if *send_mode {
                client
                    .send_mode(*index, controller, *mode_index)
                    .map_err(|e| self.map_error(e))?;
            }
            let colors = vec![*color; controller.leds];
            client.send_leds(*index, &colors).map_err(|e| self.map_error(e))?;
            leds_updated += controller.leds;
        }
        Ok(ApplyReport { devices, leds_updated })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Rgb;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::Instant;

    fn push_str(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(&((s.len() + 1) as u16).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
        out.push(0);
    }

    /// 构造一个测试模式：Direct，带亮度标志，亮度当前 30、最大 100。
    fn test_mode(name: &str, flags: u32, brightness: u32, brightness_max: u32) -> Vec<u8> {
        let mut m = Vec::new();
        push_str(&mut m, name);
        m.extend_from_slice(&0i32.to_le_bytes()); // value
        m.extend_from_slice(&flags.to_le_bytes());
        m.extend_from_slice(&0u32.to_le_bytes()); // speed_min
        m.extend_from_slice(&100u32.to_le_bytes()); // speed_max
        m.extend_from_slice(&0u32.to_le_bytes()); // brightness_min
        m.extend_from_slice(&brightness_max.to_le_bytes());
        m.extend_from_slice(&brightness.to_le_bytes());
        m.extend_from_slice(&0u32.to_le_bytes()); // colors_min
        m.extend_from_slice(&0u32.to_le_bytes()); // colors_max
        m.extend_from_slice(&0u32.to_le_bytes()); // speed
        m.extend_from_slice(&0u32.to_le_bytes()); // direction
        m.extend_from_slice(&1u32.to_le_bytes()); // color_mode = per LED
        m.extend_from_slice(&0u16.to_le_bytes()); // colors
        m
    }

    /// 构造一个完整的控制器数据包，包含 1 个 4 灯的区域和两种模式。
    fn controller_blob(name: &str, vendor: &str, leds: u32, modes: &[Vec<u8>]) -> Vec<u8> {
        let mut inner = Vec::new();
        inner.extend_from_slice(&0u32.to_le_bytes()); // device_type = Motherboard
        push_str(&mut inner, name);
        push_str(&mut inner, vendor);
        push_str(&mut inner, "Test controller");
        push_str(&mut inner, "1.0");
        push_str(&mut inner, "SN123");
        push_str(&mut inner, "HID: /dev/test");
        inner.extend_from_slice(&(modes.len() as u16).to_le_bytes());
        inner.extend_from_slice(&0i32.to_le_bytes()); // active_mode = 0（非 Direct，测试需要时由 Lumen 切换）
        for mode in modes {
            inner.extend_from_slice(mode);
        }
        inner.extend_from_slice(&1u16.to_le_bytes()); // 1 zone
        push_str(&mut inner, "Zone 1");
        inner.extend_from_slice(&1u32.to_le_bytes()); // linear
        inner.extend_from_slice(&leds.to_le_bytes()); // leds_min
        inner.extend_from_slice(&leds.to_le_bytes()); // leds_max
        inner.extend_from_slice(&leds.to_le_bytes()); // leds_count
        inner.extend_from_slice(&0u16.to_le_bytes()); // matrix len 0
        inner.extend_from_slice(&0u16.to_le_bytes()); // segments len 0
        inner.extend_from_slice(&0u32.to_le_bytes()); // zone flags
        inner.extend_from_slice(&(leds as u16).to_le_bytes()); // LED descriptors
        for i in 0..leds {
            push_str(&mut inner, &format!("LED {i}"));
            inner.extend_from_slice(&i.to_le_bytes());
        }
        inner.extend_from_slice(&(leds as u16).to_le_bytes()); // colors
        for _ in 0..leds {
            inner.extend_from_slice(&[0, 0, 0, 0]);
        }
        inner.extend_from_slice(&0u16.to_le_bytes()); // v5 alt names
        inner.extend_from_slice(&0u32.to_le_bytes()); // v5 flags
        let mut blob = Vec::new();
        blob.extend_from_slice(&((inner.len() + 4) as u32).to_le_bytes());
        blob.extend_from_slice(&inner);
        blob
    }

    struct FakeServer {
        port: u16,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
        log: Arc<Mutex<Vec<(u32, u32, Vec<u8>)>>>,
    }

    impl FakeServer {
        fn start(controllers: Vec<Vec<u8>>) -> Self {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            listener.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let log: Arc<Mutex<Vec<(u32, u32, Vec<u8>)>>> = Arc::new(Mutex::new(Vec::new()));
            let stop2 = stop.clone();
            let log2 = log.clone();
            let handle = std::thread::spawn(move || {
                while !stop2.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => handle_connection(stream, &controllers, &log2),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(3));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self { port, stop, handle: Some(handle), log }
        }
    }

    impl Drop for FakeServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    fn send_packet(stream: &mut TcpStream, device: u32, packet_id: u32, payload: &[u8]) {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&device.to_le_bytes());
        out.extend_from_slice(&packet_id.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        let _ = stream.write_all(&out);
        let _ = stream.flush();
    }

    fn handle_connection(mut stream: TcpStream, controllers: &[Vec<u8>], log: &Arc<Mutex<Vec<(u32, u32, Vec<u8>)>>>) {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        loop {
            let mut header = [0u8; 16];
            if stream.read_exact(&mut header).is_err() {
                break;
            }
            if &header[0..4] != MAGIC {
                break;
            }
            let device = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
            let packet = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
            let len = u32::from_le_bytes([header[12], header[13], header[14], header[15]]) as usize;
            let mut payload = vec![0u8; len];
            if stream.read_exact(&mut payload).is_err() {
                break;
            }
            if let Ok(mut g) = log.lock() {
                g.push((device, packet, payload.clone()));
            }
            match packet {
                PACKET_REQUEST_PROTOCOL_VERSION => send_packet(&mut stream, 0, 40, &5u32.to_le_bytes()),
                PACKET_SET_CLIENT_NAME => {}
                PACKET_REQUEST_CONTROLLER_COUNT => {
                    send_packet(&mut stream, 0, 0, &(controllers.len() as u32).to_le_bytes());
                }
                PACKET_REQUEST_CONTROLLER_DATA => {
                    let idx = device as usize;
                    if let Some(blob) = controllers.get(idx) {
                        send_packet(&mut stream, device, 1, blob);
                    } else {
                        send_packet(&mut stream, device, 1, &[]);
                    }
                }
                _ => {}
            }
        }
    }

    fn decode_leds(payload: &[u8]) -> Vec<[u8; 3]> {
        let len = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
        assert_eq!(len, payload.len());
        let count = u16::from_le_bytes([payload[4], payload[5]]) as usize;
        let mut out = Vec::new();
        for i in 0..count {
            let p = 6 + i * 4;
            out.push([payload[p], payload[p + 1], payload[p + 2]]);
        }
        assert_eq!(payload[6 + count * 4 - 1], 0, "alpha byte must be zero");
        out
    }

    /// 客户端写完 1050/1101 后不等待响应就关闭连接，服务端日志可能稍晚才落笔；
    /// 测试必须等到目标数据包确实被服务端处理后再断言，避免竞态导致的偶发失败。
    fn wait_for_packet(server: &FakeServer, packet_id: u32) -> Vec<(u32, u32, Vec<u8>)> {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            {
                let log = server.log.lock().unwrap();
                if log.iter().any(|(_, id, _)| *id == packet_id) {
                    return log.clone();
                }
            }
            if Instant::now() >= deadline {
                panic!("服务端在 3 秒内没有收到数据包 {packet_id}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn test_backend(port: u16) -> OpenRgbBackend {
        OpenRgbBackend::new(BackendConfig {
            kind: BackendKind::OpenRgb,
            host: "127.0.0.1".into(),
            port,
            include: vec![],
            exclude: vec![],
            ..Default::default()
        })
    }

    #[test]
    fn discovers_controller_and_parses_modes() {
        let modes = vec![
            test_mode("Rainbow", 0, 0, 0),
            test_mode("Direct", MODE_FLAG_HAS_BRIGHTNESS | MODE_FLAG_HAS_PER_LED_COLOR, 30, 100),
        ];
        let server = FakeServer::start(vec![controller_blob("Fake Aura Fan", "TestVendor", 4, &modes)]);
        let backend = test_backend(server.port);
        let devices = backend.discover().unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "Fake Aura Fan");
        assert_eq!(devices[0].vendor, "TestVendor");
        assert_eq!(devices[0].leds, 4);
        assert_eq!(devices[0].kind, "主板");
        assert!(devices[0].selected);
        // discover 只读取，不应写入任何模式或 LED 数据。
        let log = server.log.lock().unwrap();
        assert!(log.iter().all(|(_, id, _)| *id != PACKET_UPDATE_MODE && *id != PACKET_UPDATE_LEDS));
    }

    #[test]
    fn apply_switches_to_direct_mode_and_writes_scaled_leds() {
        let modes = vec![
            test_mode("Rainbow", 0, 0, 0),
            test_mode("Direct", MODE_FLAG_HAS_BRIGHTNESS | MODE_FLAG_HAS_PER_LED_COLOR, 30, 100),
        ];
        let server = FakeServer::start(vec![controller_blob("Fake Aura Fan", "TestVendor", 4, &modes)]);
        let backend = test_backend(server.port);
        let frame = LightFrame { on: true, color: Rgb { r: 255, g: 128, b: 64 }, brightness: 50, device_power: Vec::new() };
        let report = backend.apply(&frame).unwrap();
        assert_eq!(report.leds_updated, 4);
        assert_eq!(report.devices[0].selected, true);

        let log = wait_for_packet(&server, PACKET_UPDATE_LEDS);
        let mode_updates: Vec<_> = log.iter().filter(|(d, id, _)| *d == 0 && *id == PACKET_UPDATE_MODE).collect();
        assert_eq!(mode_updates.len(), 1);
        let payload = &mode_updates[0].2;
        let inner_len = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
        assert_eq!(inner_len, payload.len());
        let selected_mode = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
        assert_eq!(selected_mode, 1, "should choose Direct mode");
        // 模式名 "Direct" 的字符串长度为 6+1，随后是 value(4)+flags(4)+speed_min(4)+speed_max(4)+bmin(4)+bmax(4)+brightness(4)
        // brightness 起始偏移：4(len)+4(mode_index)+2+7 + 4*? 计算：mode 前缀后：name(9) value(4) flags(4) smin(4) smax(4) bmin(4) bmax(4) brightness(4)
        let brightness_off = 8 + 9 + 4 + 4 + 4 + 4 + 4 + 4;
        let brightness = u32::from_le_bytes([payload[brightness_off], payload[brightness_off + 1], payload[brightness_off + 2], payload[brightness_off + 3]]);
        assert_eq!(brightness, 100, "device brightness should be raised to max");

        let led_updates: Vec<_> = log.iter().filter(|(d, id, _)| *d == 0 && *id == PACKET_UPDATE_LEDS).collect();
        assert_eq!(led_updates.len(), 1);
        assert_eq!(decode_leds(&led_updates[0].2), vec![[128, 64, 32]; 4]);
    }

    #[test]
    fn apply_off_writes_black() {
        let modes = vec![test_mode("Direct", MODE_FLAG_HAS_PER_LED_COLOR, 0, 0)];
        let server = FakeServer::start(vec![controller_blob("Fake Strip", "TestVendor", 2, &modes)]);
        let backend = test_backend(server.port);
        let report = backend.apply(&LightFrame { on: false, color: Rgb::default(), brightness: 90, device_power: Vec::new() }).unwrap();
        assert_eq!(report.leds_updated, 2);
        let log = wait_for_packet(&server, PACKET_UPDATE_LEDS);
        let led_updates: Vec<_> = log.iter().filter(|(_, id, _)| *id == PACKET_UPDATE_LEDS).collect();
        assert_eq!(decode_leds(&led_updates[0].2), vec![[0, 0, 0]; 2]);
    }

    #[test]
    fn falls_back_to_any_per_led_mode_when_direct_is_absent() {
        let modes = vec![
            test_mode("Rainbow", 0, 0, 0),
            test_mode("Static Custom", MODE_FLAG_HAS_PER_LED_COLOR, 0, 0),
        ];
        let server = FakeServer::start(vec![controller_blob("Fake GPU", "TestVendor", 1, &modes)]);
        let backend = test_backend(server.port);
        backend.apply(&LightFrame { on: true, color: Rgb::default(), brightness: 100, device_power: Vec::new() }).unwrap();
        let log = wait_for_packet(&server, PACKET_UPDATE_MODE);
        let mode_update = log.iter().find(|(_, id, _)| *id == PACKET_UPDATE_MODE).unwrap();
        let selected = u32::from_le_bytes([mode_update.2[4], mode_update.2[5], mode_update.2[6], mode_update.2[7]]);
        assert_eq!(selected, 1);
    }

    #[test]
    fn already_active_direct_without_brightness_skips_redundant_mode_write() {
        // active_mode = 0 且唯一模式就是 Direct（无亮度字段）：不应再发送 UpdateMode，只写 LED。
        let modes = vec![test_mode("Direct", MODE_FLAG_HAS_PER_LED_COLOR, 0, 0)];
        let server = FakeServer::start(vec![controller_blob("Fake Aura", "TestVendor", 2, &modes)]);
        let backend = test_backend(server.port);
        let report = backend.apply(&LightFrame { on: true, color: Rgb { r: 10, g: 20, b: 30 }, brightness: 100, device_power: Vec::new() }).unwrap();
        assert_eq!(report.leds_updated, 2);
        let log = wait_for_packet(&server, PACKET_UPDATE_LEDS);
        assert!(log.iter().all(|(_, id, _)| *id != PACKET_UPDATE_MODE), "already-active Direct must not be rewritten");
    }

    #[test]
    fn controller_without_controllable_mode_is_reported() {
        let modes = vec![test_mode("Rainbow", 0, 0, 0)];
        let server = FakeServer::start(vec![controller_blob("Only Rainbow", "TestVendor", 3, &modes)]);
        let backend = test_backend(server.port);
        let err = backend.apply(&LightFrame { on: true, color: Rgb::default(), brightness: 70, device_power: Vec::new() }).unwrap_err();
        assert!(err.to_string().contains("Only Rainbow"));
        assert!(err.to_string().contains("Direct"));
        // 出错时不应写入任何模式或 LED。
        let log = server.log.lock().unwrap();
        assert!(log.iter().all(|(_, id, _)| *id != PACKET_UPDATE_MODE && *id != PACKET_UPDATE_LEDS));
    }

    #[test]
    fn include_exclude_filters_devices() {
        let modes = vec![test_mode("Direct", MODE_FLAG_HAS_PER_LED_COLOR, 0, 0)];
        let server = FakeServer::start(vec![
            controller_blob("Aura Mainboard", "ASUS", 4, &modes),
            controller_blob("Trident RAM", "G.SKILL", 2, &modes),
        ]);
        let mut cfg = BackendConfig { host: "127.0.0.1".into(), port: server.port, ..Default::default() };
        cfg.include = vec!["*aura*".into()];
        cfg.include_kinds.clear(); // 只测 include/exclude 白名单：清空默认机箱类别
        let backend = OpenRgbBackend::new(cfg);
        let devices = backend.discover().unwrap();
        assert_eq!(devices.len(), 2);
        assert!(devices[0].selected);
        assert!(!devices[1].selected);
        let report = backend.apply(&LightFrame { on: true, color: Rgb::default(), brightness: 100, device_power: Vec::new() }).unwrap();
        assert_eq!(report.leds_updated, 4);
        let log = wait_for_packet(&server, PACKET_UPDATE_LEDS);
        let updated_devices: Vec<_> = log.iter().filter(|(_, id, _)| *id == PACKET_UPDATE_LEDS).map(|(d, _, _)| *d).collect();
        assert_eq!(updated_devices, vec![0]);
    }

    #[test]
    fn unreachable_server_is_a_clear_unavailable_error() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let backend = test_backend(port);
        let err = backend.discover().unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("无法连接 OpenRGB SDK"), "unexpected message: {msg}");
        assert!(msg.contains("SDK Server"), "unexpected message: {msg}");
    }
}
