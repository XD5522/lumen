//! Lumen CLI / 守护进程端到端集成测试（只用 std + serde_json + tempfile）。
//!
//! 约定：
//! - 每个测试使用 target/test-tmp 下的独立临时目录（tempfile::Builder::tempdir_in）与独立的空闲 TCP 端口，
//!   并通过 --config 显式指定配置，不会读写真实的 %APPDATA%\Lumen。
//! - 后端只用 mock；不调用 install / uninstall（不创建系统计划任务）。
//! - 定时规则为空时自动目标恒为点亮（不依赖运行时刻）；涉及默认规则的测试只断言与当前时间无关的事实。
//! - 每个守护进程由 Daemon guard 持有：正常路径先用 lumen --config ... stop 优雅停止；
//!   Drop 时若仍存活，先尝试 /api/shutdown，再兜底 kill + wait，避免孤儿进程。

use lumen::config::{Config, Paths};
use lumen::core::Core;
use lumen::guictl::GuiSignals;
use lumen::server::spawn_gui_backend;
use serde_json::Value;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_lumen");

// ---------------------------------------------------------------------------
// 端口、临时目录与配置
// ---------------------------------------------------------------------------

/// 绑定 127.0.0.1:0 取一个空闲端口后立即释放，交给被测守护进程使用。
fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind 127.0.0.1:0");
    let port = listener.local_addr().expect("local_addr").port();
    drop(listener);
    port
}

/// 临时目录放在工程 target/test-tmp 下（而不是系统 %TEMP%）：某些受限环境下写系统临时目录会被拒绝。
fn temp_base() -> PathBuf {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("test-tmp");
    fs::create_dir_all(&base).expect("创建 target/test-tmp");
    base
}

/// 默认两条定时规则（每天 23:30 熄灭、07:00 点亮）。
const DEFAULT_SCHEDULES: &str = r#"
[[schedules]]
name = "夜间熄灯"
action = "off"
at = "23:30"
days = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
enabled = true

[[schedules]]
name = "清晨亮灯"
action = "on"
at = "07:00"
days = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
enabled = true
"#;

/// 生成合法 TOML。extra_schedules 为空时写 schedules = []（自动目标恒为点亮）；
/// 非空时原样追加在文件末尾（应为若干 [[schedules]] 块）。
fn toml_config(port: u16, color: &str, brightness: u8, extra_schedules: &str) -> String {
    let mut text = String::new();
    if extra_schedules.trim().is_empty() {
        text.push_str("schedules = []\n\n");
    }
    text.push_str(&format!(
        r#"[server]
port = {port}

[backend]
kind = "mock"
host = "127.0.0.1"
port = 6742
include = []
exclude = []
manage_server = false
executable = ""
server_args = ["--server"]

[lighting]
color = "{color}"
brightness = {brightness}
"#
    ));
    text.push_str(extra_schedules);
    text
}

struct Env {
    dir: TempDir,
    port: u16,
}

impl Env {
    fn with_schedules(schedules: &str) -> Env {
        let dir = tempfile::Builder::new()
            .prefix("lumen-e2e-")
            .tempdir_in(temp_base())
            .expect("在 target/test-tmp 下创建临时目录");
        let port = free_port();
        let env = Env { dir, port };
        env.write_config(&toml_config(port, "#4FC3F7", 80, schedules));
        env
    }

    /// 无定时规则：自动目标恒为点亮。
    fn empty() -> Env {
        Env::with_schedules("")
    }

    /// 带默认两条规则。
    fn defaults() -> Env {
        Env::with_schedules(DEFAULT_SCHEDULES)
    }

    fn config_path(&self) -> PathBuf {
        self.dir.path().join("config.toml")
    }

    fn state_path(&self) -> PathBuf {
        self.dir.path().join("state.json")
    }

    fn log_path(&self) -> PathBuf {
        self.dir.path().join("daemon.log")
    }

    /// 模拟外部工具修改配置：先写同目录临时文件再 rename，避免守护进程读到“截断后尚未写完”的半成品。
    fn write_config(&self, text: &str) {
        let tmp = self.dir.path().join("config.toml.qa-edit.tmp");
        fs::write(&tmp, text).expect("写临时配置");
        fs::rename(&tmp, self.config_path()).expect("原子替换 config.toml");
    }

    fn read_config(&self) -> String {
        fs::read_to_string(self.config_path()).expect("读取 config.toml")
    }

    fn read_log(&self) -> String {
        fs::read_to_string(self.log_path()).unwrap_or_default()
    }

    fn cli(&self, args: &[&str]) -> Output {
        Command::new(BIN)
            .arg("--config")
            .arg(self.config_path())
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap_or_else(|e| panic!("无法运行 lumen {args:?}：{e}"))
    }

    fn status(&self) -> Value {
        let out = self.cli(&["status", "--json"]);
        assert_ok(&out, "status --json");
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
            panic!(
                "status --json 输出不是合法 JSON：{e}\nstdout：{}\nstderr：{}",
                stdout(&out),
                stderr(&out)
            )
        })
    }

}

// ---------------------------------------------------------------------------
// 守护进程 guard
// ---------------------------------------------------------------------------

struct Daemon {
    child: Option<Child>,
    port: u16,
}

impl Daemon {
    fn start(env: &Env) -> Daemon {
        let child = Command::new(BIN)
            .arg("--config")
            .arg(env.config_path())
            .arg("daemon")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("启动 lumen daemon");
        let mut daemon = Daemon { child: Some(child), port: env.port };
        daemon.wait_healthy(Duration::from_secs(10));
        daemon
    }

    fn pid(&self) -> u32 {
        self.child.as_ref().expect("守护进程已被回收").id()
    }

    /// 轮询 raw TCP GET /api/health，直到 ok=true 且 service=lumen；期间若子进程提前退出立即失败。
    fn wait_healthy(&mut self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(child) = self.child.as_mut() {
                if let Ok(Some(status)) = child.try_wait() {
                    self.child = None;
                    panic!("守护进程提前退出（{status}）");
                }
            }
            if let Ok(resp) = raw_http(self.port, "GET", "/api/health", None) {
                if resp.status == 200 {
                    if let Ok(v) = serde_json::from_slice::<Value>(&resp.body) {
                        if v["ok"] == true && v["service"] == "lumen" {
                            return;
                        }
                    }
                }
            }
            if Instant::now() >= deadline {
                panic!("等待守护进程就绪超时（{timeout:?}，端口 {}）", self.port);
            }
            sleep(Duration::from_millis(60));
        }
    }

    fn health_ok(&self) -> bool {
        matches!(raw_http(self.port, "GET", "/api/health", None), Ok(r) if r.status == 200)
    }

    /// 轮询 try_wait 直到子进程退出；超时则 kill + wait 并 panic（不留孤儿进程）。
    fn wait_exit(&mut self, timeout: Duration) -> ExitStatus {
        let deadline = Instant::now() + timeout;
        let child = self.child.as_mut().expect("守护进程已被回收");
        loop {
            match child.try_wait().expect("try_wait") {
                Some(status) => {
                    self.child = None;
                    return status;
                }
                None if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let after = child.wait().ok();
                    self.child = None;
                    panic!("守护进程未在 {timeout:?} 内退出（kill 后状态：{after:?}）");
                }
                None => sleep(Duration::from_millis(40)),
            }
        }
    }

    fn wait_port_closed(&self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        while self.health_ok() {
            if Instant::now() >= deadline {
                panic!("守护进程停止后端口 {} 仍然响应 /api/health", self.port);
            }
            sleep(Duration::from_millis(60));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let Some(child) = self.child.as_mut() else {
            return;
        };
        if matches!(child.try_wait(), Ok(Some(_))) {
            self.child = None;
            return;
        }
        // 测试中途失败（panic）路径：先尝试 /api/shutdown 让守护进程优雅退出，
        // 等待 1.5 秒仍未退出则 kill + wait 兜底。
        let _ = raw_http(self.port, "POST", "/api/shutdown", Some("{}"));
        let deadline = Instant::now() + Duration::from_millis(1500);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => {
                    self.child = None;
                    return;
                }
                _ if Instant::now() >= deadline => break,
                _ => sleep(Duration::from_millis(40)),
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        self.child = None;
    }
}

// ---------------------------------------------------------------------------
// raw TCP HTTP 客户端
// ---------------------------------------------------------------------------

struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("响应体不是合法 JSON：{e}\n状态：{}\n正文：{}", self.status, self.text()))
    }
}

fn raw_http(port: u16, method: &str, path: &str, body: Option<&str>) -> io::Result<HttpResponse> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let payload = body.unwrap_or("");
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: */*\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    stream.write_all(request.as_bytes())?;
    stream.flush()?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    parse_http_response(&raw)
}

fn parse_http_response(raw: &[u8]) -> io::Result<HttpResponse> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "HTTP 响应缺少头部结束标记"))?;
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("无法解析状态行：{status_line}")))?;
    let mut headers = Vec::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    let mut body = raw[split + 4..].to_vec();
    let chunked = headers.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked")
    });
    if chunked {
        body = decode_chunked(&body)?;
    } else if let Some(len) = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse::<usize>().ok())
    {
        if body.len() >= len {
            body.truncate(len);
        }
    }
    Ok(HttpResponse { status, headers, body })
}

fn decode_chunked(mut data: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let line_end = data
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "chunked 响应缺少块长度"))?;
        let line = std::str::from_utf8(&data[..line_end])
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "chunked 块长度不是 UTF-8"))?;
        let size_text = line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, format!("chunked 块长度无效：{size_text}")))?;
        data = &data[line_end + 2..];
        if size == 0 {
            break;
        }
        if data.len() < size + 2 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "chunked 响应不完整"));
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 断言 / 轮询辅助
// ---------------------------------------------------------------------------

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn assert_ok(out: &Output, what: &str) {
    assert!(
        out.status.success(),
        "{what} 应成功退出，但退出码为 {:?}\nstdout：{}\nstderr：{}",
        out.status.code(),
        stdout(out),
        stderr(out)
    );
}

/// 断言命令失败（非 0 退出）并返回合并后的输出文本，便于继续断言错误信息。
fn assert_fail(out: &Output, what: &str) -> String {
    assert!(
        !out.status.success(),
        "{what} 应以非 0 退出码失败，但实际成功\nstdout：{}\nstderr：{}",
        stdout(out),
        stderr(out)
    );
    format!("{}\n{}", stdout(out), stderr(out))
}

fn wait_until<T>(timeout: Duration, what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(value) = probe() {
            return value;
        }
        if Instant::now() >= deadline {
            panic!("等待超时（{timeout:?}）：{what}");
        }
        sleep(Duration::from_millis(80));
    }
}

/// 把持久化配置文本按 [[schedules]] 切成若干块（不引入 TOML 解析依赖）。
fn schedule_blocks(config_text: &str) -> Vec<String> {
    config_text.split("[[schedules]]").skip(1).map(str::to_string).collect()
}

fn find_schedule_block<'a>(blocks: &'a [String], name: &str) -> &'a str {
    let needle = format!(r#"name = "{name}""#);
    blocks
        .iter()
        .find(|block| block.contains(&needle))
        .unwrap_or_else(|| panic!("config.toml 中找不到规则「{name}」：{blocks:?}"))
}

/// 以 JSON 形式读取 state.json。
fn read_state(env: &Env) -> Value {
    let text = fs::read_to_string(env.state_path()).expect("读取 state.json");
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("state.json 不是合法 JSON：{e}\n{text}"))
}

// ---------------------------------------------------------------------------
// 测试 1：启动 + status / health
// ---------------------------------------------------------------------------

#[test]
fn daemon_starts_and_reports_health_and_status() {
    let env = Env::empty();
    let daemon = Daemon::start(&env);
    let pid = daemon.pid() as u64;

    // raw HTTP /api/health
    let health = raw_http(env.port, "GET", "/api/health", None).expect("GET /api/health");
    assert_eq!(health.status, 200);
    assert!(health.header("content-type").unwrap_or("").contains("application/json"));
    let h = health.json();
    assert_eq!(h["ok"], true);
    assert_eq!(h["service"], "lumen");
    assert_eq!(h["pid"].as_u64(), Some(pid), "health.pid 应等于守护进程子进程 PID");
    assert!(h["version"].as_str().is_some_and(|v| !v.is_empty()));

    // CLI status --json
    let s = env.status();
    assert_eq!(s["pid"].as_u64(), Some(pid));
    assert_eq!(s["port"].as_u64(), Some(env.port as u64));
    assert_eq!(s["backend"]["ok"], true);
    assert_eq!(s["backend"]["mock"], true);
    assert_eq!(s["backend"]["kind"], "mock");
    assert_eq!(s["backend"]["managed"], false);
    assert!(s["backend"]["error"].is_null());
    assert_eq!(s["backend"]["device_count"], 3, "mock 后端应报告 3 台演示设备");
    assert_eq!(s["backend"]["selected_device_count"], 2, "默认只接管演示主板与机箱风扇，不接管内存条");
    assert_eq!(s["backend"]["led_count"], 72, "默认接管 24 + 48 颗 LED");
    let devices = s["devices"].as_array().unwrap();
    let ram = devices.iter().find(|d| d["kind"] == "内存").unwrap();
    assert_eq!(ram["selected"], false);
    assert_eq!(ram["scheme"], "inherit");
    assert!(devices.iter().find(|d| d["kind"] == "主板").unwrap()["selected"].as_bool().unwrap());
    assert_eq!(s["on"], true);
    assert_eq!(s["desired_on"], true);
    assert_eq!(s["in_sync"], true);
    assert_eq!(s["mode"], "auto");
    assert_eq!(s["override"], Value::Null);
    assert_eq!(s["auto_on"], true);
    assert_eq!(s["brightness"], 80);
    assert_eq!(s["color"], "#4FC3F7");
    assert_eq!(s["schedules"].as_array().map(Vec::len), Some(0));
    assert!(s["next_event"].is_null());
    assert!(s["devices"].as_array().is_some_and(|d| d.len() == 3));
    assert!(s["logs"].as_array().is_some_and(|l| !l.is_empty()), "状态应带日志");
    assert!(s["autostart"].is_object(), "status --json 应附带 autostart 信息");

    // 状态 / 日志 / 配置路径都在临时目录内，未触碰真实配置目录
    assert_eq!(
        fs::canonicalize(s["paths"]["config"].as_str().expect("paths.config")).expect("canonicalize"),
        fs::canonicalize(env.config_path()).expect("canonicalize"),
        "守护进程应使用 --config 指定的临时配置"
    );
    assert_eq!(PathBuf::from(s["paths"]["state"].as_str().unwrap()), env.state_path());
    assert_eq!(PathBuf::from(s["paths"]["log"].as_str().unwrap()), env.log_path());
    assert!(env.log_path().is_file(), "daemon.log 应写入临时目录");
    assert!(env.state_path().is_file(), "state.json 应写入临时目录");

    // 人类可读 status
    let human = env.cli(&["status"]);
    assert_ok(&human, "status");
    let text = stdout(&human);
    assert!(text.contains("Lumen 机箱灯光管家"), "status 输出：\n{text}");
    assert!(text.contains("Mock 演示设备"), "status 输出：\n{text}");
    assert!(text.contains("演示模式"), "status 应标注演示模式：\n{text}");
    assert!(text.contains("模式    自动模式"), "status 输出：\n{text}");
    assert!(text.contains("原生桌面窗口与系统托盘"), "status 应说明原生桌面界面：\n{text}");
    assert!(!text.contains("异常"), "mock 后端不应显示异常：\n{text}");

    drop(daemon);
}

// ---------------------------------------------------------------------------
// 测试 2：on / off / toggle / auto / brightness / color 与持久化
// ---------------------------------------------------------------------------

#[test]
fn power_brightness_color_control_and_persistence() {
    let env = Env::empty();
    let mut daemon = Daemon::start(&env);

    // 初始：空定时 → 自动模式、点亮
    let s = env.status();
    assert_eq!(s["mode"], "auto");
    assert_eq!(s["on"], true);
    assert_eq!(s["override"], Value::Null);

    // on：与自动目标一致，保持自动模式
    let out = env.cli(&["on"]);
    assert_ok(&out, "on");
    assert!(stdout(&out).contains("已点亮"), "on 输出：{}", stdout(&out));
    let s = env.status();
    assert_eq!(s["on"], true);
    assert_eq!(s["mode"], "auto");
    assert_eq!(s["override"], Value::Null);
    assert_eq!(s["in_sync"], true);

    // off：自动目标为点亮 → 手动接管
    let out = env.cli(&["off"]);
    assert_ok(&out, "off");
    let text = stdout(&out);
    assert!(text.contains("已熄灭"), "off 输出：{text}");
    assert!(text.contains("手动接管"), "off 输出应说明进入手动接管：{text}");
    let s = env.status();
    assert_eq!(s["on"], false);
    assert_eq!(s["desired_on"], false);
    assert_eq!(s["mode"], "manual");
    assert_eq!(s["override"], "off");
    assert_eq!(s["auto_on"], true);
    assert_eq!(s["in_sync"], true);
    assert_eq!(s["backend"]["ok"], true);
    // state.json 持久化：手动熄灭 + 接管标记
    let state = read_state(&env);
    assert_eq!(state["lights_on"], false);
    assert_eq!(state["override_state"], false);
    assert!(state["updated_at"].is_string());

    // 再次 on：与自动目标一致 → 退出手动接管
    let out = env.cli(&["on"]);
    assert_ok(&out, "on again");
    let s = env.status();
    assert_eq!(s["on"], true);
    assert_eq!(s["mode"], "auto");
    assert_eq!(s["override"], Value::Null);
    assert_eq!(s["in_sync"], true);
    let state = read_state(&env);
    assert_eq!(state["lights_on"], true);
    assert!(state["override_state"].is_null());

    // off → auto：恢复自动目标（点亮）
    assert_ok(&env.cli(&["off"]), "off before auto");
    assert_eq!(env.status()["override"], "off");
    let out = env.cli(&["auto"]);
    assert_ok(&out, "auto");
    assert!(stdout(&out).contains("已恢复自动模式"), "auto 输出：{}", stdout(&out));
    let s = env.status();
    assert_eq!(s["on"], true);
    assert_eq!(s["desired_on"], true);
    assert_eq!(s["mode"], "auto");
    assert_eq!(s["override"], Value::Null);
    assert_eq!(s["in_sync"], true);

    // toggle 两次：on → off(manual) → on(auto)
    let out = env.cli(&["toggle"]);
    assert_ok(&out, "toggle #1");
    let s = env.status();
    assert_eq!(s["on"], false);
    assert_eq!(s["mode"], "manual");
    assert_eq!(s["override"], "off");
    assert_eq!(s["in_sync"], true);
    let out = env.cli(&["toggle"]);
    assert_ok(&out, "toggle #2");
    assert!(stdout(&out).contains("已点亮"), "toggle #2 输出：{}", stdout(&out));
    let s = env.status();
    assert_eq!(s["on"], true);
    assert_eq!(s["mode"], "auto");
    assert_eq!(s["override"], Value::Null);
    assert_eq!(s["in_sync"], true);
    let state = read_state(&env);
    assert_eq!(state["lights_on"], true);
    assert!(state["override_state"].is_null());

    // 亮度：0 / 101 拒绝且非 0 退出，状态不变
    for bad in ["0", "101"] {
        let out = env.cli(&["brightness", bad]);
        let text = assert_fail(&out, &format!("brightness {bad}"));
        assert!(text.contains("亮度"), "brightness {bad} 错误信息：{text}");
        assert_eq!(env.status()["brightness"], 80, "非法亮度 {bad} 不应改变状态");
    }
    // 亮度：1 / 100 边界可用，最终设为 42
    for good in ["1", "100", "42"] {
        let out = env.cli(&["brightness", good]);
        assert_ok(&out, &format!("brightness {good}"));
        let s = env.status();
        assert_eq!(s["brightness"], i64::from(good.parse::<u8>().unwrap()));
        assert_eq!(s["in_sync"], true);
        assert_eq!(s["backend"]["ok"], true);
    }
    let cfg_text = env.read_config();
    assert!(cfg_text.contains("brightness = 42"), "config.toml 未持久化亮度：\n{cfg_text}");
    assert_eq!(read_state(&env)["lights_on"], true, "调亮度不应改变开关状态");

    // 颜色：非法值拒绝且非 0 退出，状态不变
    for bad in ["#gggggg", "red", "#fff", "#1234567", ""] {
        let out = env.cli(&["color", bad]);
        let text = assert_fail(&out, &format!("color {bad:?}"));
        assert!(text.contains("无效"), "color {bad:?} 错误信息：{text}");
        assert_eq!(env.status()["color"], "#4FC3F7", "非法颜色 {bad:?} 不应改变状态");
    }
    // 颜色：#rrggbb 规范化为大写
    let out = env.cli(&["color", "#aabbcc"]);
    assert_ok(&out, "color #aabbcc");
    assert!(stdout(&out).contains("#AABBCC"), "color 输出应规范化大写：{}", stdout(&out));
    let s = env.status();
    assert_eq!(s["color"], "#AABBCC");
    assert_eq!(s["in_sync"], true);
    // 省略 # 且混合大小写
    let out = env.cli(&["color", "00Ff7f"]);
    assert_ok(&out, "color 00Ff7f");
    let s = env.status();
    assert_eq!(s["color"], "#00FF7F");
    let cfg_text = env.read_config();
    assert!(cfg_text.contains(r##"color = "#00FF7F""##), "config.toml 未持久化颜色：\n{cfg_text}");
    assert!(cfg_text.contains("brightness = 42"), "config.toml 应同时保留亮度：\n{cfg_text}");
    assert!(cfg_text.contains(r#"kind = "mock""#), "config.toml 应保留 mock 后端：\n{cfg_text}");
    assert!(cfg_text.contains("schedules = []"), "config.toml 应保留空调度：\n{cfg_text}");

    // 手动接管状态跨重启持久化：off → stop → 重新启动仍为手动熄灭
    assert_ok(&env.cli(&["off"]), "off before restart");
    let out = env.cli(&["stop"]);
    assert_ok(&out, "stop before restart");
    let status = daemon.wait_exit(Duration::from_secs(5));
    assert!(status.success(), "stop 后守护进程应以 0 退出：{status}");

    let _restarted = Daemon::start(&env);
    let s = env.status();
    assert_eq!(s["on"], false, "重启后应恢复持久化的熄灭状态");
    assert_eq!(s["mode"], "manual", "重启后应保持手动接管（未到定时点）");
    assert_eq!(s["override"], "off");
    assert_eq!(s["in_sync"], true);
    assert_eq!(s["brightness"], 42);
    assert_eq!(s["color"], "#00FF7F");
    assert_eq!(s["backend"]["mock"], true);
}

// ---------------------------------------------------------------------------
// 测试 3：schedule add / list / enable / disable / remove（daemon 运行时）
// ---------------------------------------------------------------------------

#[test]
fn schedule_crud_via_cli_updates_daemon_and_config() {
    let env = Env::defaults();
    let _daemon = Daemon::start(&env);

    // 初始默认两条
    let s = env.status();
    let list = s["schedules"].as_array().expect("schedules 应为数组");
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["index"], 0);
    assert_eq!(list[0]["name"], "夜间熄灯");
    assert_eq!(list[0]["action"], "off");
    assert_eq!(list[0]["at"], "23:30");
    assert_eq!(list[0]["days"].as_array().map(Vec::len), Some(7));
    assert_eq!(list[0]["enabled"], true);
    assert_eq!(list[1]["index"], 1);
    assert_eq!(list[1]["name"], "清晨亮灯");
    assert_eq!(list[1]["action"], "on");
    assert_eq!(list[1]["at"], "07:00");
    assert_eq!(list[1]["enabled"], true);
    // 只断言与运行时刻无关的事实：两条启用规则中恰好一条是下一跳
    assert_eq!(list.iter().filter(|r| r["is_next"] == true).count(), 1);
    let listed = env.cli(&["schedule", "list"]);
    assert_ok(&listed, "schedule list");
    let text = stdout(&listed);
    assert!(text.contains("夜间熄灯") && text.contains("清晨亮灯"), "schedule list 输出：\n{text}");

    // 停用两条默认规则 → 没有启用的规则时自动目标恒为点亮
    assert_ok(&env.cli(&["schedule", "disable", "夜间熄灯"]), "disable 夜间熄灯");
    assert_ok(&env.cli(&["schedule", "disable", "清晨亮灯"]), "disable 清晨亮灯");
    let s = env.status();
    assert_eq!(s["schedules"][0]["enabled"], false);
    assert_eq!(s["schedules"][1]["enabled"], false);
    assert_eq!(s["auto_on"], true, "没有启用规则时自动目标应恒为点亮");
    assert!(s["next_event"].is_null(), "没有启用规则时不应有 next_event");
    let cfg_text = env.read_config();
    let blocks = schedule_blocks(&cfg_text);
    assert_eq!(blocks.len(), 2, "config.toml 应有 2 条规则：\n{cfg_text}");
    assert!(blocks.iter().all(|b| b.contains("enabled = false")), "停用状态应写入 config.toml：\n{cfg_text}");
    // 重新启用第一条：停用/启用可逆
    let out = env.cli(&["schedule", "enable", "夜间熄灯"]);
    assert_ok(&out, "enable 夜间熄灯");
    assert!(stdout(&out).contains("已启用"), "enable 输出：{}", stdout(&out));
    let s = env.status();
    assert_eq!(s["schedules"][0]["enabled"], true);
    assert_eq!(s["schedules"][1]["enabled"], false);
    let blocks = schedule_blocks(&env.read_config());
    let night = find_schedule_block(&blocks, "夜间熄灯");
    assert!(night.contains(r#"action = "off""#) && night.contains("enabled = true"));
    assert!(find_schedule_block(&blocks, "清晨亮灯").contains("enabled = false"));

    // add：列表与 config.toml 同步更新
    let added = env.cli(&[
        "schedule", "add", "--name", "午休熄灯", "--action", "off", "--at", "12:00", "--days", "mon,wed,fri",
    ]);
    assert_ok(&added, "schedule add");
    let text = stdout(&added);
    assert!(text.contains("已添加定时") && text.contains("午休熄灯"), "schedule add 输出：\n{text}");
    let s = env.status();
    let list = s["schedules"].as_array().unwrap();
    assert_eq!(list.len(), 3, "add 后 daemon 应列出 3 条规则：{list:?}");
    let rule = list
        .iter()
        .find(|r| r["name"] == "午休熄灯")
        .unwrap_or_else(|| panic!("新增规则未出现在状态中：{list:?}"));
    assert_eq!(rule["index"], 2);
    assert_eq!(rule["action"], "off");
    assert_eq!(rule["at"], "12:00");
    assert_eq!(rule["days"], serde_json::json!(["mon", "wed", "fri"]));
    assert_eq!(rule["enabled"], true);
    // 新规则当前处于自动模式的哪一侧取决于运行时刻，这里只断言静态字段与持久化
    let cfg_text = env.read_config();
    let blocks = schedule_blocks(&cfg_text);
    assert_eq!(blocks.len(), 3, "config.toml 应写入 3 条规则：\n{cfg_text}");
    let block = find_schedule_block(&blocks, "午休熄灯");
    assert!(block.contains(r#"action = "off""#), "配置块：{block}");
    assert!(block.contains(r#"at = "12:00""#), "配置块：{block}");
    assert!(block.contains("enabled = true"), "配置块：{block}");
    assert!(
        block.contains(r#""mon""#) && block.contains(r#""wed""#) && block.contains(r#""fri""#),
        "配置块应包含所选星期：{block}"
    );

    // 同名 add 被拒绝且不产生重复规则 / 配置不变
    let dup = env.cli(&[
        "schedule", "add", "--name", "午休熄灯", "--action", "on", "--at", "13:00", "--days", "all",
    ]);
    let text = assert_fail(&dup, "同名 schedule add");
    assert!(text.contains("同名"), "同名 add 错误信息：{text}");
    let s = env.status();
    let list = s["schedules"].as_array().unwrap();
    assert_eq!(list.len(), 3, "同名 add 不应新增规则：{list:?}");
    assert_eq!(list.iter().filter(|r| r["name"] == "午休熄灯").count(), 1);
    let cfg_text = env.read_config();
    assert_eq!(schedule_blocks(&cfg_text).len(), 3);
    assert_eq!(cfg_text.matches("午休熄灯").count(), 1, "重复 add 不应写入配置：\n{cfg_text}");
    assert!(!cfg_text.contains("13:00"), "被拒绝的规则内容不应写入配置：\n{cfg_text}");

    // 大小写不同的同名 add 也被拒绝（名称去重不区分大小写）
    let added = env.cli(&[
        "schedule", "add", "--name", "QaDup", "--action", "on", "--at", "6:05", "--days", "sat,sun",
    ]);
    assert_ok(&added, "schedule add QaDup");
    let s = env.status();
    let list = s["schedules"].as_array().unwrap();
    assert_eq!(list.len(), 4);
    let rule = list.iter().find(|r| r["name"] == "QaDup").expect("QaDup 应存在");
    assert_eq!(rule["at"], "06:05", "时间应规范化为 HH:MM");
    assert_eq!(rule["action"], "on");
    assert_eq!(rule["days"], serde_json::json!(["sat", "sun"]));
    let dup2 = env.cli(&[
        "schedule", "add", "--name", "qadup", "--action", "off", "--at", "10:00", "--days", "all",
    ]);
    let text = assert_fail(&dup2, "大小写不同的同名 schedule add");
    assert!(text.contains("同名"), "大小写同名 add 错误信息：{text}");
    assert_eq!(env.status()["schedules"].as_array().unwrap().len(), 4);
    assert_ok(&env.cli(&["schedule", "remove", "QaDup"]), "remove QaDup");
    assert_eq!(env.status()["schedules"].as_array().unwrap().len(), 3);

    // 非法参数 add 被拒绝且不影响现有规则
    for (what, args) in [
        ("非法时间", vec!["schedule", "add", "--name", "坏时间", "--action", "on", "--at", "25:00", "--days", "all"]),
        ("空白名称", vec!["schedule", "add", "--name", "   ", "--action", "on", "--at", "10:00", "--days", "all"]),
        ("非法星期", vec!["schedule", "add", "--name", "坏星期", "--action", "on", "--at", "10:00", "--days", "funday"]),
        ("非法动作", vec!["schedule", "add", "--name", "坏动作", "--action", "blink", "--at", "10:00", "--days", "all"]),
    ] {
        let out = env.cli(&args);
        let _ = assert_fail(&out, what);
    }
    assert_eq!(env.status()["schedules"].as_array().unwrap().len(), 3, "非法 add 不应改变规则列表");

    // disable：状态与 config.toml 同步
    let out = env.cli(&["schedule", "disable", "午休熄灯"]);
    assert_ok(&out, "schedule disable 午休熄灯");
    assert!(stdout(&out).contains("已停用"), "disable 输出：{}", stdout(&out));
    let s = env.status();
    let rule = s["schedules"].as_array().unwrap().iter().find(|r| r["name"] == "午休熄灯").expect("午休熄灯应存在");
    assert_eq!(rule["enabled"], false);
    assert_eq!(rule["at"], "12:00", "启停不应改动其它字段");
    let blocks = schedule_blocks(&env.read_config());
    assert_eq!(blocks.len(), 3);
    assert!(find_schedule_block(&blocks, "午休熄灯").contains("enabled = false"));
    // 只改动目标规则
    assert!(find_schedule_block(&blocks, "夜间熄灯").contains("enabled = true"));

    // enable：状态与 config.toml 同步
    let out = env.cli(&["schedule", "enable", "午休熄灯"]);
    assert_ok(&out, "schedule enable 午休熄灯");
    assert!(stdout(&out).contains("已启用"), "enable 输出：{}", stdout(&out));
    let s = env.status();
    let rule = s["schedules"].as_array().unwrap().iter().find(|r| r["name"] == "午休熄灯").expect("午休熄灯应存在");
    assert_eq!(rule["enabled"], true);
    let blocks = schedule_blocks(&env.read_config());
    assert!(find_schedule_block(&blocks, "午休熄灯").contains("enabled = true"));

    // remove：从 daemon 列表与 config.toml 中移除
    let out = env.cli(&["schedule", "remove", "午休熄灯"]);
    assert_ok(&out, "schedule remove 午休熄灯");
    assert!(stdout(&out).contains("已删除定时"), "remove 输出：{}", stdout(&out));
    let s = env.status();
    let list = s["schedules"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert!(list.iter().all(|r| r["name"] != "午休熄灯"), "删除后不应再列出：{list:?}");
    let cfg_text = env.read_config();
    assert_eq!(schedule_blocks(&cfg_text).len(), 2, "删除后 config.toml 应只剩 2 条：\n{cfg_text}");
    assert!(!cfg_text.contains("午休熄灯"), "删除后配置不应残留规则：\n{cfg_text}");

    // 不存在名称：remove / enable / disable 都报错（非 0 退出）
    for args in [
        vec!["schedule", "remove", "不存在的规则"],
        vec!["schedule", "disable", "不存在的规则"],
        vec!["schedule", "enable", "不存在的规则"],
    ] {
        let out = env.cli(&args);
        let text = assert_fail(&out, &format!("{args:?}"));
        assert!(text.contains("找不到名为"), "{args:?} 错误信息：{text}");
    }
    assert_eq!(env.status()["schedules"].as_array().unwrap().len(), 2, "失败的操作不应改动规则列表");
    // 守护进程全程存活
    assert!(raw_http(env.port, "GET", "/api/health", None).map(|r| r.status == 200).unwrap_or(false));
}

// ---------------------------------------------------------------------------
// 测试 4：配置热重载（合法生效 / 非法保留旧值并记日志 / 修复后恢复）
// ---------------------------------------------------------------------------

#[test]
fn config_hot_reload_applies_valid_keeps_old_on_invalid_and_recovers() {
    let env = Env::empty();
    let mut daemon = Daemon::start(&env);
    let pid = daemon.pid() as u64;

    let s = env.status();
    assert_eq!(s["brightness"], 80);
    assert_eq!(s["color"], "#4FC3F7");
    assert_eq!(s["schedules"].as_array().unwrap().len(), 0);
    assert_eq!(s["in_sync"], true);

    // 1) 外部写入合法新配置：新规则 + 新亮度 + 新颜色
    let rule_a = r#"
[[schedules]]
name = "热重载规则"
action = "off"
at = "08:00"
days = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
enabled = true
"#;
    env.write_config(&toml_config(env.port, "#00ff00", 42, rule_a));
    let s = wait_until(
        Duration::from_secs(6),
        "热重载后 status --json 应反映新规则 / 新亮度 42 / 新颜色 #00FF00",
        || {
            let out = env.cli(&["status", "--json"]);
            if !out.status.success() {
                return None;
            }
            let s: Value = serde_json::from_slice(&out.stdout).ok()?;
            let ready = s["brightness"] == 42
                && s["color"] == "#00FF00"
                && s["schedules"].as_array().is_some_and(|a| a.len() == 1 && a[0]["name"] == "热重载规则")
                && s["in_sync"] == true;
            ready.then_some(s)
        },
    );
    assert_eq!(s["schedules"][0]["at"], "08:00");
    assert_eq!(s["schedules"][0]["action"], "off");
    assert_eq!(s["schedules"][0]["enabled"], true);
    assert_eq!(s["backend"]["mock"], true);
    assert_eq!(s["backend"]["ok"], true);
    assert_eq!(s["pid"].as_u64(), Some(pid), "热重载不应重启守护进程");

    // 2) 写入非法 TOML：保留旧配置，日志出现一次「热重载失败」
    let bad = "this is not valid toml = [\n";
    env.write_config(bad);
    let log = wait_until(Duration::from_secs(6), "daemon.log 应出现「热重载失败」", || {
        let log = env.read_log();
        log.contains("热重载失败").then_some(log)
    });
    assert!(log.contains("继续使用上一份有效配置"), "日志应说明保留旧配置：\n{log}");
    assert_eq!(env.read_config(), bad, "非法配置应仍在磁盘上（确认走的是失败路径）");

    // 非法配置期间 CLI status 需要解析 config.toml 才能拿到端口，可能失败；
    // 因此直接向守护进程的临时端口发 raw HTTP 读取内存中的旧配置。
    let resp = raw_http(env.port, "GET", "/api/status", None).expect("非法配置期间守护进程仍应提供服务");
    assert_eq!(resp.status, 200);
    let s = resp.json();
    assert_eq!(s["brightness"], 42, "非法配置不应改变内存中的旧配置（亮度）");
    assert_eq!(s["color"], "#00FF00", "非法配置不应改变内存中的旧配置（颜色）");
    let list = s["schedules"].as_array().expect("schedules 应为数组");
    assert_eq!(list.len(), 1, "非法配置不应改变内存中的旧规则列表：{list:?}");
    assert_eq!(list[0]["name"], "热重载规则");
    assert_eq!(s["in_sync"], true);
    assert_eq!(s["backend"]["ok"], true);
    assert_eq!(s["pid"].as_u64(), Some(pid));

    // 同一份坏配置只记录一次失败（多个 tick 不刷屏）
    sleep(Duration::from_millis(1000));
    let log = env.read_log();
    assert_eq!(
        log.matches("热重载失败").count(),
        1,
        "同一份坏配置只应记录一次失败：\n{log}"
    );
    let s = raw_http(env.port, "GET", "/api/status", None).expect("GET /api/status").json();
    assert_eq!(s["brightness"], 42);
    assert_eq!(s["color"], "#00FF00");
    assert_eq!(s["schedules"].as_array().unwrap().len(), 1);
    assert_eq!(s["schedules"][0]["name"], "热重载规则");
    assert_eq!(s["backend"]["ok"], true);

    // 3) 修复配置后自动重新加载
    let rule_b = r#"
[[schedules]]
name = "修复后的规则"
action = "on"
at = "09:15"
days = ["mon", "tue", "wed", "thu", "fri"]
enabled = true
"#;
    env.write_config(&toml_config(env.port, "#112233", 55, rule_b));
    let s = wait_until(
        Duration::from_secs(6),
        "修复配置后 status --json 应自动反映 brightness 55 / #112233 / 修复后的规则",
        || {
            let out = env.cli(&["status", "--json"]);
            if !out.status.success() {
                return None;
            }
            let s: Value = serde_json::from_slice(&out.stdout).ok()?;
            let ready = s["brightness"] == 55
                && s["color"] == "#112233"
                && s["schedules"].as_array().is_some_and(|a| {
                    a.len() == 1 && a[0]["name"] == "修复后的规则" && a[0]["at"] == "09:15"
                })
                && s["in_sync"] == true;
            ready.then_some(s)
        },
    );
    assert_eq!(s["schedules"][0]["action"], "on");
    assert_eq!(s["backend"]["mock"], true);
    assert_eq!(s["backend"]["ok"], true);
    assert_eq!(s["pid"].as_u64(), Some(pid), "坏配置与修复都不应导致守护进程重启");
    let log = env.read_log();
    assert!(
        log.matches("已热重载").count() >= 2,
        "合法配置两次生效都应记录「已热重载」：\n{log}"
    );

    // 配置此时合法，用 CLI stop 优雅结束
    let out = env.cli(&["stop"]);
    assert_ok(&out, "stop after hot reload");
    let status = daemon.wait_exit(Duration::from_secs(5));
    assert!(status.success(), "stop 后守护进程应以 0 退出：{status}");
}

// ---------------------------------------------------------------------------
// 测试 5：stop 后 health 不可达、子进程退出
// ---------------------------------------------------------------------------

#[test]
fn stop_command_stops_daemon_and_closes_port() {
    let env = Env::empty();
    let mut daemon = Daemon::start(&env);
    let pid = daemon.pid();
    let health = raw_http(env.port, "GET", "/api/health", None).expect("GET /api/health");
    assert_eq!(health.json()["pid"].as_u64(), Some(pid as u64));

    let out = env.cli(&["stop"]);
    assert_ok(&out, "stop");
    assert!(stdout(&out).contains("已停止守护进程"), "stop 输出：{}", stdout(&out));

    // 子进程真正退出（带超时；超时则 wait_exit 内部 kill + wait 后 panic）
    let status = daemon.wait_exit(Duration::from_secs(5));
    assert!(status.success(), "stop 后守护进程退出码应为 0，实际：{status}");

    // health 不可达
    daemon.wait_port_closed(Duration::from_secs(3));
    assert!(raw_http(env.port, "GET", "/api/health", None).is_err(), "stop 后端口应拒绝连接");

    // 守护进程停止后 status 应报错（非 0 退出）而不是挂起/崩溃
    let out = env.cli(&["status", "--json"]);
    let text = assert_fail(&out, "status after stop");
    assert!(
        text.contains("守护进程未运行") || text.contains("无法连接"),
        "停服后 status 错误信息应友好：{text}"
    );

    // 再次 stop 幂等
    let out = env.cli(&["stop"]);
    assert_ok(&out, "second stop");
    assert!(stdout(&out).contains("守护进程未运行"), "第二次 stop 输出：{}", stdout(&out));

    // 日志记录了停止指令
    let log = env.read_log();
    assert!(log.contains("收到停止指令"), "daemon.log 应记录停止指令：\n{log}");
}

// ---------------------------------------------------------------------------
// 测试 6：直接请求本地 HTTP API（根路径 JSON、无网页控制台、参数校验）
// ---------------------------------------------------------------------------

#[test]
fn http_api_covers_endpoints_and_validation() {
    let env = Env::empty();
    let mut daemon = Daemon::start(&env);

    // ---- 根路径只返回 JSON 说明：不再有网页控制台 ----
    let index = raw_http(env.port, "GET", "/", None).expect("GET /");
    assert_eq!(index.status, 200);
    let ct = index.header("content-type").unwrap_or("").to_ascii_lowercase();
    assert!(ct.contains("application/json"), "根路径应为 JSON 而不是 HTML：{ct}");
    let root = index.json();
    assert_eq!(root["service"], "lumen");
    assert_eq!(root["interface"], "native-desktop");
    let body = index.text();
    assert!(!body.to_ascii_lowercase().contains("<html"), "不应再提供网页控制台：{body}");
    assert!(!body.contains("<script"), "不应再提供网页脚本：{body}");

    // 旧 favicon 路由已移除
    let icon = raw_http(env.port, "GET", "/favicon.svg", None).expect("GET /favicon.svg");
    assert_eq!(icon.status, 404, "旧网页 favicon 不应再存在");

    // 无界面 daemon 没有桌面窗口可显示：/api/gui/show 返回 409 与清晰说明
    let gui = raw_http(env.port, "POST", "/api/gui/show", Some("{}")).expect("POST /api/gui/show");
    assert_eq!(gui.status, 409, "无界面 daemon 下 /api/gui/show 应返回 409：{}", gui.text());
    let gui_json = gui.json();
    assert!(gui_json["error"].as_str().is_some_and(|e| e.contains("无界面")), "应说明当前是无界面进程：{}", gui.text());

    // 未知路由
    let nf = raw_http(env.port, "GET", "/api/definitely-not-a-route", None).expect("GET 未知路由");
    assert_eq!(nf.status, 404);

    // ---- /api/brightness 边界 ----
    for bad in [
        serde_json::json!({"value": 0}),
        serde_json::json!({"value": 101}),
        serde_json::json!({"value": -1}),
        serde_json::json!({"value": 256}),
        serde_json::json!({"value": "50"}),
        serde_json::json!({"value": 50.5}),
        serde_json::json!({}),
    ] {
        let body = bad.to_string();
        let resp = raw_http(env.port, "POST", "/api/brightness", Some(&body)).unwrap();
        assert_eq!(resp.status, 400, "POST /api/brightness {body} 应返回 400，实际 {}：{}", resp.status, resp.text());
        let v = resp.json();
        assert!(v["error"].as_str().is_some_and(|e| !e.is_empty()), "错误响应应包含非空 error 字段：{v}");
    }
    let s = raw_http(env.port, "GET", "/api/status", None).expect("GET /api/status").json();
    assert_eq!(s["brightness"], 80, "被拒绝的亮度请求不应修改配置");

    for good in [1u8, 100, 37] {
        let body = serde_json::json!({"value": good}).to_string();
        let resp = raw_http(env.port, "POST", "/api/brightness", Some(&body)).unwrap();
        assert_eq!(resp.status, 200, "POST /api/brightness {body} 应返回 200：{}", resp.text());
        let v = resp.json();
        assert_eq!(v["brightness"], good);
        assert_eq!(v["in_sync"], true);
        assert_eq!(v["backend"]["ok"], true);
    }

    // ---- /api/color ----
    for bad in [
        serde_json::json!({"value": "red"}),
        serde_json::json!({"value": "#fff"}),
        serde_json::json!({"value": "#12345G"}),
        serde_json::json!({"value": "#1234567"}),
        serde_json::json!({"value": 123}),
        serde_json::json!({}),
    ] {
        let body = bad.to_string();
        let resp = raw_http(env.port, "POST", "/api/color", Some(&body)).unwrap();
        assert_eq!(resp.status, 400, "POST /api/color {body} 应返回 400，实际 {}：{}", resp.status, resp.text());
        let v = resp.json();
        assert!(
            v["error"].as_str().is_some_and(|e| e.contains("颜色") || e.contains("value")),
            "颜色错误响应信息不明确：{v}"
        );
    }
    let s = raw_http(env.port, "GET", "/api/status", None).expect("GET /api/status").json();
    assert_eq!(s["color"], "#4FC3F7", "被拒绝的颜色请求不应修改配置");
    let resp = raw_http(env.port, "POST", "/api/color", Some(r##"{"value":"#12abEF"}"##)).unwrap();
    assert_eq!(resp.status, 200, "合法颜色应返回 200：{}", resp.text());
    assert_eq!(resp.json()["color"], "#12ABEF", "颜色应规范化为大写 #RRGGBB");
    let resp = raw_http(env.port, "POST", "/api/color", Some(r#"{"value":"00ff7f"}"#)).unwrap();
    assert_eq!(resp.status, 200);
    let v = resp.json();
    assert_eq!(v["color"], "#00FF7F");
    assert_eq!(v["in_sync"], true);
    let v = raw_http(env.port, "POST", "/api/color", Some(r##"{"value":"#00ff7f"}"##)).unwrap().json();
    assert_eq!(v["color"], "#00FF7F", "已是目标颜色时应保持幂等");
    // 通过 HTTP 的修改同样持久化到 config.toml
    let cfg_text = env.read_config();
    assert!(cfg_text.contains(r##"color = "#00FF7F""##), "HTTP 颜色修改未写入 config.toml：\n{cfg_text}");
    assert!(cfg_text.contains("brightness = 37"), "HTTP 亮度修改未写入 config.toml：\n{cfg_text}");

    // ---- /api/power ----
    for body in ["{}", r#"{"on":"yes"}"#, r#"{"on":1}"#, r#"{"on":null}"#] {
        let resp = raw_http(env.port, "POST", "/api/power", Some(body)).unwrap();
        assert_eq!(resp.status, 400, "POST /api/power {body} 应返回 400，实际 {}：{}", resp.status, resp.text());
        assert!(resp.json()["error"].as_str().is_some_and(|e| e.contains("on")));
    }
    let s = raw_http(env.port, "GET", "/api/status", None).expect("GET /api/status").json();
    assert_eq!(s["on"], true, "非法 power 请求不应改变开关状态");
    assert_eq!(s["mode"], "auto");

    // off：空定时下自动目标为点亮 → 手动接管
    let resp = raw_http(env.port, "POST", "/api/power", Some(r#"{"on":false}"#)).unwrap();
    assert_eq!(resp.status, 200);
    let v = resp.json();
    assert_eq!(v["on"], false);
    assert_eq!(v["desired_on"], false);
    assert_eq!(v["mode"], "manual");
    assert_eq!(v["override"], "off");
    assert_eq!(v["auto_on"], true);
    assert_eq!(v["in_sync"], true);
    let v = raw_http(env.port, "GET", "/api/status", None).unwrap().json();
    assert_eq!(v["on"], false);
    assert_eq!(v["mode"], "manual");
    assert_eq!(v["override"], "off");

    // /api/auto 恢复自动（恒点亮）
    let v = raw_http(env.port, "POST", "/api/auto", None).unwrap().json();
    assert_eq!(v["mode"], "auto");
    assert_eq!(v["override"], Value::Null);
    assert_eq!(v["on"], true);
    assert_eq!(v["desired_on"], true);
    assert_eq!(v["in_sync"], true);

    // on 与自动目标一致 → 保持自动
    let v = raw_http(env.port, "POST", "/api/power", Some(r#"{"on":true}"#)).unwrap().json();
    assert_eq!(v["on"], true);
    assert_eq!(v["mode"], "auto");
    assert_eq!(v["override"], Value::Null);

    // toggle 两次：on → off(manual) → on(auto)
    let v = raw_http(env.port, "POST", "/api/toggle", None).unwrap().json();
    assert_eq!(v["on"], false);
    assert_eq!(v["mode"], "manual");
    assert_eq!(v["override"], "off");
    assert_eq!(v["in_sync"], true);
    let v = raw_http(env.port, "POST", "/api/toggle", None).unwrap().json();
    assert_eq!(v["on"], true);
    assert_eq!(v["mode"], "auto");
    assert_eq!(v["override"], Value::Null);
    assert_eq!(v["in_sync"], true);

    // ---- /api/schedules 新增与校验 ----
    let resp = raw_http(
        env.port,
        "POST",
        "/api/schedules",
        Some(r#"{"name":"api-午休","action":"off","at":"9:05","days":["fri","mon"],"enabled":true}"#),
    )
    .unwrap();
    assert_eq!(resp.status, 200, "合法新增规则应返回 200：{}", resp.text());
    let v = resp.json();
    let list = v["schedules"].as_array().expect("schedules 应为数组");
    assert_eq!(list.len(), 1, "应新增 1 条规则：{list:?}");
    assert_eq!(list[0]["index"], 0);
    assert_eq!(list[0]["name"], "api-午休");
    assert_eq!(list[0]["action"], "off");
    assert_eq!(list[0]["at"], "09:05", "时间应规范化为 HH:MM");
    assert_eq!(list[0]["days"], serde_json::json!(["mon", "fri"]), "星期应排序规范化");
    assert_eq!(list[0]["enabled"], true);
    // 新增后当前自动状态取决于运行时刻，不断言 on/override
    let cfg_text = env.read_config();
    let blocks = schedule_blocks(&cfg_text);
    assert_eq!(blocks.len(), 1, "HTTP 新增规则应写入 config.toml：\n{cfg_text}");
    assert!(find_schedule_block(&blocks, "api-午休").contains(r#"at = "09:05""#));
    assert!(
        cfg_text.contains("brightness = 37") && cfg_text.contains(r##"color = "#00FF7F""##),
        "新增规则不应丢失灯光设置：\n{cfg_text}"
    );
    assert!(cfg_text.contains(r#"kind = "mock""#), "新增规则不应改动后端：\n{cfg_text}");

    // 同名重复新增被拒绝，列表与配置不重复
    let resp = raw_http(
        env.port,
        "POST",
        "/api/schedules",
        Some(r#"{"name":"api-午休","action":"on","at":"10:00","days":["mon"],"enabled":true}"#),
    )
    .unwrap();
    assert_eq!(resp.status, 400, "同名新增应返回 400：{}", resp.text());
    assert!(resp.json()["error"].as_str().is_some_and(|e| e.contains("同名")));
    let v = raw_http(env.port, "GET", "/api/status", None).unwrap().json();
    assert_eq!(v["schedules"].as_array().unwrap().len(), 1);
    let cfg_text = env.read_config();
    assert_eq!(schedule_blocks(&cfg_text).len(), 1, "被拒绝的同名新增不应写入配置：\n{cfg_text}");
    assert_eq!(cfg_text.matches("api-午休").count(), 1, "被拒绝的同名新增不应写入配置：\n{cfg_text}");

    // 其它非法新增请求
    for (what, body) in [
        ("重复星期", r#"{"name":"api-重复星期","action":"on","at":"10:00","days":["mon","mon"]}"#),
        ("空星期", r#"{"name":"api-空星期","action":"on","at":"10:00","days":[]}"#),
        ("非法动作", r#"{"name":"api-坏动作","action":"blink","at":"10:00","days":["mon"]}"#),
        ("非法时间", r#"{"name":"api-坏时间","action":"on","at":"25:61","days":["mon"]}"#),
        ("空白名称", r#"{"name":"   ","action":"on","at":"10:00","days":["mon"]}"#),
        ("缺少字段", r#"{"name":"api-缺字段"}"#),
    ] {
        let resp = raw_http(env.port, "POST", "/api/schedules", Some(body)).unwrap();
        assert_eq!(resp.status, 400, "{what} 应返回 400，实际 {}：{}", resp.status, resp.text());
        assert!(resp.json()["error"].as_str().is_some_and(|e| !e.is_empty()), "{what} 应返回 error 字段");
    }
    let v = raw_http(env.port, "GET", "/api/status", None).unwrap().json();
    assert_eq!(v["schedules"].as_array().unwrap().len(), 1, "非法新增请求不应改变规则列表");

    // ---- /api/schedules/{index} PATCH ----
    let resp = raw_http(env.port, "PATCH", "/api/schedules/0", Some(r#"{"enabled":false}"#)).unwrap();
    assert_eq!(resp.status, 200, "PATCH 停用应返回 200：{}", resp.text());
    let v = resp.json();
    assert_eq!(v["schedules"][0]["enabled"], false);
    assert_eq!(v["schedules"][0]["at"], "09:05", "PATCH 不应改动其它字段");
    let blocks = schedule_blocks(&env.read_config());
    assert!(find_schedule_block(&blocks, "api-午休").contains("enabled = false"), "PATCH 停用应写入 config.toml");
    let resp = raw_http(env.port, "PATCH", "/api/schedules/0", Some(r#"{"enabled":true}"#)).unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.json()["schedules"][0]["enabled"], true);
    assert!(find_schedule_block(&schedule_blocks(&env.read_config()), "api-午休").contains("enabled = true"));

    // PATCH 参数校验 / 越界
    for body in ["{}", r#"{"enabled":"no"}"#, r#"{"enabled":null}"#] {
        let resp = raw_http(env.port, "PATCH", "/api/schedules/0", Some(body)).unwrap();
        assert_eq!(resp.status, 400, "PATCH {body} 应返回 400，实际 {}：{}", resp.status, resp.text());
    }
    let resp = raw_http(env.port, "PATCH", "/api/schedules/99", Some(r#"{"enabled":true}"#)).unwrap();
    assert_eq!(resp.status, 404, "PATCH 越界下标应返回 404：{}", resp.text());
    assert!(resp.json()["error"].as_str().is_some_and(|e| e.contains("不存在")));
    let v = raw_http(env.port, "GET", "/api/status", None).unwrap().json();
    assert_eq!(v["schedules"].as_array().unwrap().len(), 1, "非法 PATCH 不应改变规则列表");
    assert_eq!(v["schedules"][0]["enabled"], true);

    // ---- DELETE /api/schedules/{index} ----
    let resp = raw_http(env.port, "DELETE", "/api/schedules/99", None).unwrap();
    assert_eq!(resp.status, 404, "DELETE 越界下标应返回 404：{}", resp.text());
    let resp = raw_http(env.port, "DELETE", "/api/schedules/0", None).unwrap();
    assert_eq!(resp.status, 200, "DELETE 应返回 200：{}", resp.text());
    assert_eq!(resp.json()["schedules"].as_array().map(Vec::len), Some(0));
    let cfg_text = env.read_config();
    assert!(!cfg_text.contains("api-午休"), "DELETE 后配置不应残留规则：\n{cfg_text}");
    assert_eq!(schedule_blocks(&cfg_text).len(), 0);
    assert!(
        cfg_text.contains("brightness = 37") && cfg_text.contains(r##"color = "#00FF7F""##),
        "DELETE 规则不应丢失灯光设置：\n{cfg_text}"
    );
    // 再删一次同一下标 → 404
    let resp = raw_http(env.port, "DELETE", "/api/schedules/0", None).unwrap();
    assert_eq!(resp.status, 404, "重复 DELETE 应返回 404：{}", resp.text());

    // ---- /api/shutdown 直接停止 ----
    let resp = raw_http(env.port, "POST", "/api/shutdown", Some("{}")).expect("POST /api/shutdown");
    assert_eq!(resp.status, 200);
    assert_eq!(resp.json()["ok"], true);
    let status = daemon.wait_exit(Duration::from_secs(5));
    assert!(status.success(), "收到 /api/shutdown 后守护进程应正常退出（exit 0），实际：{status}");
    daemon.wait_port_closed(Duration::from_secs(3));
}


// ---------------------------------------------------------------------------
// 测试 7：GUI 模式后台服务（库 API 直接驱动 spawn_gui_backend，不创建窗口/托盘）
// ---------------------------------------------------------------------------

/// 与 raw_http 相同，但可自定义 Host / Origin / Sec-Fetch-Site，用于验证本地 API 的 Host/Origin 防护。
fn raw_http_custom(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&str>,
    host: &str,
    origin: Option<&str>,
    sec_fetch_site: Option<&str>,
) -> HttpResponse {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500)).expect("连接本地 API 端口");
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let payload = body.unwrap_or("");
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nAccept: */*\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
        payload.len()
    );
    if let Some(origin) = origin {
        request.push_str(&format!("Origin: {origin}\r\n"));
    }
    if let Some(site) = sec_fetch_site {
        request.push_str(&format!("Sec-Fetch-Site: {site}\r\n"));
    }
    request.push_str("Connection: close\r\n\r\n");
    request.push_str(payload);
    stream.write_all(request.as_bytes()).expect("写请求");
    stream.flush().expect("flush");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("读响应");
    parse_http_response(&raw).expect("解析 HTTP 响应")
}

#[test]
fn gui_mode_backend_signals_show_quit_and_clean_shutdown() {
    let env = Env::empty();
    // 直接用库 API 启动 GUI 模式的本地 API/调度线程（不调用 gui::run，不创建窗口/托盘，后端为 mock）。
    let cfg = Config::load(&env.config_path()).expect("读取临时配置");
    let paths = Paths { config: env.config_path(), state: env.state_path(), log: env.log_path() };
    let core = Arc::new(Mutex::new(Core::new(paths, cfg).expect("Core::new")));
    let signals = GuiSignals::new();
    let handle = spawn_gui_backend(core, env.port, signals.clone()).expect("spawn_gui_backend 应成功绑定端口");

    let health = wait_until(Duration::from_secs(5), "GUI 模式后台服务应就绪", || {
        raw_http(env.port, "GET", "/api/health", None).ok().filter(|r| r.status == 200).map(|r| r.json())
    });
    assert_eq!(health["ok"], true);
    assert_eq!(health["service"], "lumen");
    assert_eq!(health["pid"].as_u64(), Some(std::process::id() as u64), "GUI 模式下 API 与界面同进程");

    // 根路径仍为 JSON 说明（无网页控制台）
    let root = raw_http(env.port, "GET", "/", None).expect("GET /");
    assert_eq!(root.status, 200);
    assert!(root.header("content-type").unwrap_or("").contains("application/json"));
    assert_eq!(root.json()["interface"], "native-desktop");

    // GUI 模式（存在 GuiSignals）：/api/gui/show 返回 200 并置位一次性 show 信号
    let show = raw_http(env.port, "POST", "/api/gui/show", Some("{}")).expect("POST /api/gui/show");
    assert_eq!(show.status, 200, "GUI 模式下 /api/gui/show 应返回 200：{}", show.text());
    assert_eq!(show.json()["ok"], true);
    assert!(signals.take_show(), "show 请求应置位 show 信号");
    assert!(!signals.take_show(), "show 信号应是一次性的");

    // Host 校验：非回环 Host 被拒绝，正确 Host 放行
    let host = format!("127.0.0.1:{}", env.port);
    let evil_host = raw_http_custom(env.port, "GET", "/api/health", None, "evil.example", None, None);
    assert_eq!(evil_host.status, 403, "非回环 Host 应被拒绝：{}", evil_host.text());
    let good_host = raw_http_custom(env.port, "GET", "/api/health", None, &host, None, None);
    assert_eq!(good_host.status, 200);

    // Origin / Sec-Fetch-Site 校验：跨站写请求被拒绝且不改变状态
    let local_origin = format!("http://127.0.0.1:{}", env.port);
    let cross_origin = raw_http_custom(env.port, "POST", "/api/power", Some(r#"{"on":false}"#), &host, Some("https://evil.example"), None);
    assert_eq!(cross_origin.status, 403, "跨站 Origin 写请求应被拒绝：{}", cross_origin.text());
    let cross_site = raw_http_custom(env.port, "POST", "/api/power", Some(r#"{"on":false}"#), &host, None, Some("cross-site"));
    assert_eq!(cross_site.status, 403, "Sec-Fetch-Site: cross-site 写请求应被拒绝：{}", cross_site.text());
    let status = raw_http(env.port, "GET", "/api/status", None).expect("GET /api/status").json();
    assert_eq!(status["on"], true, "被拒绝的跨站请求不应改变灯光状态");

    // CLI 风格（正确 Host、无 Origin/Sec-Fetch-Site）与本机同源写请求都不应被误伤
    let cli_power = raw_http(env.port, "POST", "/api/power", Some(r#"{"on":false}"#)).expect("CLI 风格 POST /api/power");
    assert_eq!(cli_power.status, 200, "CLI 风格写请求不应被 Host/Origin 校验误伤：{}", cli_power.text());
    assert_eq!(cli_power.json()["on"], false);
    assert_eq!(cli_power.json()["mode"], "manual");
    let same_origin = raw_http_custom(env.port, "POST", "/api/power", Some(r#"{"on":true}"#), &host, Some(&local_origin), Some("same-origin"));
    assert_eq!(same_origin.status, 200, "本机同源写请求应被允许：{}", same_origin.text());
    assert_eq!(same_origin.json()["mode"], "auto");
    assert_eq!(same_origin.json()["on"], true);

    // /api/shutdown：置位 quit 信号并通知 server，即使没有 GUI 事件循环消费信号，后台线程也应自行干净退出
    let resp = raw_http(env.port, "POST", "/api/shutdown", Some("{}")).expect("POST /api/shutdown");
    assert_eq!(resp.status, 200, "POST /api/shutdown 应返回 200：{}", resp.text());
    assert_eq!(resp.json()["ok"], true);
    assert!(signals.quit_requested(), "/api/shutdown 应置位 quit 信号");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !handle.is_finished() {
        assert!(Instant::now() < deadline, "GUI 模式后台线程应在 /api/shutdown 后 5 秒内退出");
        sleep(Duration::from_millis(20));
    }
    handle.join().expect("GUI 模式后台线程不应 panic");
    // 线程退出后监听端口已释放
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match raw_http(env.port, "GET", "/api/health", None) {
            Err(_) => break,
            Ok(resp) => {
                assert!(Instant::now() < deadline, "后台线程退出后端口仍响应 /api/health（HTTP {}）", resp.status);
                sleep(Duration::from_millis(30));
            }
        }
    }
    // 日志记录了 GUI 模式的退出指令
    let log = env.read_log();
    assert!(log.contains("收到退出指令"), "GUI 模式日志应记录退出指令：\n{log}");
}

