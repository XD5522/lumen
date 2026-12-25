//! OpenRGB 服务托管：让 Lumen 在后台自行拉起并守护 OpenRGB Server，用户不需要再单独启动 OpenRGB。
//!
//! 设计原则：只在本机后端且显式开启 `manage_server` 时生效；只拉起经过确认路径的 OpenRGB 可执行文件；
//! 启动失败/子进程快速退出时按指数退避（5s → 10s → 20s → 40s → 60s 封顶）重试，绝不会高频重启进程。

use crate::config::{BackendConfig, BackendKind, default_server_args};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const INITIAL_BACKOFF_SECS: u64 = 5;
const MAX_BACKOFF_SECS: u64 = 60;
const STABLE_RUN: Duration = Duration::from_secs(30);

/// 第 n 次连续失败后的重试等待：5s, 10s, 20s, 40s, 60s, 60s…
fn backoff_delay(failures: u32) -> Duration {
    let shift = failures.saturating_sub(1).min(4);
    let secs = INITIAL_BACKOFF_SECS.saturating_mul(1u64 << shift).min(MAX_BACKOFF_SECS);
    Duration::from_secs(secs)
}

pub struct OpenRgbSupervisor {
    cfg: BackendConfig,
    child: Option<Child>,
    child_started_at: Option<Instant>,
    failures: u32,
    next_attempt: Option<Instant>,
    last_error: Option<String>,
}

impl OpenRgbSupervisor {
    pub fn new(cfg: BackendConfig) -> Self {
        Self { cfg, child: None, child_started_at: None, failures: 0, next_attempt: None, last_error: None }
    }

    pub fn enabled(&self) -> bool {
        self.cfg.kind == BackendKind::OpenRgb && self.cfg.manage_server && is_local_host(&self.cfg.host)
    }

    pub fn child_pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// 仅结束由 Lumen 自己拉起的 OpenRGB 子进程（不会触碰外部启动的 OpenRGB）。
    /// 用于热重载切换后端时清理旧后端，避免遗留孤儿进程；守护进程正常退出时不调用，以保留当前灯光状态。
    pub fn terminate_child(&mut self) -> bool {
        let Some(mut child) = self.child.take() else {
            return false;
        };
        let already_exited = child.try_wait().ok().flatten().is_some();
        if !already_exited {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.child_started_at = None;
        self.failures = 0;
        self.next_attempt = None;
        true
    }

    /// 在每次应用结束后调用：根据当前状态决定是否拉起 OpenRGB。
    /// 返回需要写入日志的消息（避免重复刷屏时返回 None）。
    pub fn maintain(&mut self, backend_ok: bool) -> Option<String> {
        if self.cfg.kind != BackendKind::OpenRgb || !self.cfg.manage_server {
            return None;
        }
        if !is_local_host(&self.cfg.host) {
            return self.note_error(format!(
                "backend.manage_server 仅支持本机 OpenRGB（host 为 127.0.0.1 / localhost / ::1），当前 host 为 {}；请改为手动管理远程服务。",
                self.cfg.host
            ));
        }

        let now = Instant::now();
        // 回收已经退出的子进程，并按运行时长决定是否重置退避。
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    self.child = None;
                    let ran_for = self.child_started_at.take().map(|t| now.duration_since(t)).unwrap_or_default();
                    if ran_for >= STABLE_RUN {
                        // 稳定运行过一段时间再退出：视为新故障，重置退避。
                        self.failures = 0;
                    }
                    self.failures = self.failures.saturating_add(1);
                    let delay = backoff_delay(self.failures);
                    self.next_attempt = Some(now + delay);
                    let exit_msg = format!(
                        "OpenRGB 托管进程已退出（{status}），{} 秒后重试（连续失败 {} 次）",
                        delay.as_secs(),
                        self.failures
                    );
                    if backend_ok {
                        // 端口上已有其它健康的 OpenRGB 服务：不需要再拉起，清空失败状态。
                        self.failures = 0;
                        self.next_attempt = None;
                        self.last_error = None;
                    }
                    return self.note_error(exit_msg);
                }
                Ok(None) => {
                    // 托管进程仍在运行：可能处于启动中，等待下一次连接重试。
                    return None;
                }
                Err(_) => {
                    self.child = None;
                    self.child_started_at = None;
                }
            }
        }

        if backend_ok {
            // 后端已恢复（无论是否由 Lumen 拉起）：清空失败状态，下一次故障从 5 秒退避重新开始。
            self.failures = 0;
            self.next_attempt = None;
            self.last_error = None;
            return None;
        }
        if self.next_attempt.is_some_and(|t| now < t) {
            return None;
        }

        let exe = match resolve_openrgb_executable(&self.cfg.executable) {
            Some(p) => p,
            None => {
                self.failures = self.failures.saturating_add(1);
                let delay = backoff_delay(self.failures);
                self.next_attempt = Some(now + delay);
                let msg = if self.cfg.executable.trim().is_empty() {
                    format!(
                        "OpenRGB 未响应，且未找到 OpenRGB.exe。请安装 OpenRGB，或执行 `lumen install --openrgb-path <OpenRGB.exe 的完整路径>` 重新配置；也可以先关闭 backend.manage_server 手动运行 OpenRGB。将在 {} 秒后重试（连续失败 {} 次）。",
                        delay.as_secs(),
                        self.failures
                    )
                } else {
                    format!(
                        "OpenRGB 未响应，且配置的 backend.executable 不存在：{}。请检查路径后重试（或运行 `lumen install --openrgb-path <正确路径>`）。将在 {} 秒后重试（连续失败 {} 次）。",
                        self.cfg.executable,
                        delay.as_secs(),
                        self.failures
                    )
                };
                return self.note_error(msg);
            }
        };

        let args = if self.cfg.server_args.is_empty() { default_server_args() } else { self.cfg.server_args.clone() };
        // 不让托管的 OpenRGB 继承 Lumen 守护进程的管道句柄。
        crate::winutil::detach_stdio_inheritance();
        let mut cmd = Command::new(&exe);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
        }
        match cmd.spawn() {
            Ok(child) => {
                let msg = format!(
                    "OpenRGB 未响应，已自动拉起托管进程（PID {}）：{} {}",
                    child.id(),
                    exe.display(),
                    args.join(" ")
                );
                self.child = Some(child);
                self.child_started_at = Some(now);
                self.failures = 0;
                self.next_attempt = None;
                self.last_error = None;
                Some(msg)
            }
            Err(e) => {
                self.failures = self.failures.saturating_add(1);
                let delay = backoff_delay(self.failures);
                self.next_attempt = Some(now + delay);
                self.note_error(format!(
                    "无法启动 OpenRGB（{}）：{e}。请检查文件路径与权限，或关闭 backend.manage_server 后手动运行 OpenRGB。将在 {} 秒后重试（连续失败 {} 次）。",
                    exe.display(),
                    delay.as_secs(),
                    self.failures
                ))
            }
        }
    }

    fn note_error(&mut self, msg: String) -> Option<String> {
        if self.last_error.as_deref() == Some(msg.as_str()) {
            None
        } else {
            self.last_error = Some(msg.clone());
            Some(msg)
        }
    }
}

/// 只有本机地址才由 Lumen 拉起进程。
pub fn is_local_host(host: &str) -> bool {
    let h = host.trim().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    matches!(h.as_str(), "127.0.0.1" | "localhost" | "::1")
}

/// 查找 OpenRGB 可执行文件：显式路径优先，其后是 PATH、当前程序同目录和常见安装位置。
pub fn resolve_openrgb_executable(configured: &str) -> Option<PathBuf> {
    let configured = configured.trim();
    if !configured.is_empty() {
        let p = PathBuf::from(configured);
        return p.is_file().then_some(p);
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in candidate_names() {
                let p = dir.join(name);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(if cfg!(windows) { "OpenRGB.exe" } else { "openrgb" }));
            candidates.push(dir.join("OpenRGB").join(if cfg!(windows) { "OpenRGB.exe" } else { "openrgb" }));
            candidates.push(dir.join("openrgb").join(if cfg!(windows) { "OpenRGB.exe" } else { "openrgb" }));
            if cfg!(windows) {
                candidates.push(dir.join("OpenRGB").join("OpenRGB.exe"));
            }
        }
    }
    #[cfg(windows)]
    {
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(var) {
                candidates.push(PathBuf::from(&base).join("OpenRGB").join("OpenRGB.exe"));
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(PathBuf::from(&local).join("Programs").join("OpenRGB").join("OpenRGB.exe"));
        }
        candidates.push(PathBuf::from(r"C:\OpenRGB\OpenRGB.exe"));
    }
    #[cfg(not(windows))]
    {
        candidates.push(PathBuf::from("/usr/bin/openrgb"));
        candidates.push(PathBuf::from("/usr/local/bin/openrgb"));
        candidates.push(PathBuf::from("/opt/openrgb/openrgb"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn candidate_names() -> &'static [&'static str] {
    if cfg!(windows) { &["OpenRGB.exe", "openrgb.exe"] } else { &["openrgb", "OpenRGB"] }
}

/// 供安装流程复用：检查路径是否看起来像可执行文件。
pub fn validate_openrgb_path(path: &Path) -> Result<PathBuf, String> {
    if !path.is_file() {
        return Err(format!("找不到文件：{}", path.display()));
    }
    Ok(path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_host_detection() {
        assert!(is_local_host("127.0.0.1"));
        assert!(is_local_host("localhost"));
        assert!(is_local_host("LOCALHOST"));
        assert!(is_local_host("::1"));
        assert!(is_local_host("[::1]"));
        assert!(!is_local_host("192.168.1.10"));
        assert!(!is_local_host("openrgb.lan"));
    }

    #[test]
    fn disabled_by_default_and_skips_remote_hosts() {
        let cfg = BackendConfig::default();
        let mut sup = OpenRgbSupervisor::new(cfg);
        assert!(!sup.enabled());
        assert!(sup.maintain(false).is_none());

        let cfg = BackendConfig { manage_server: true, ..Default::default() };
        let sup = OpenRgbSupervisor::new(cfg);
        assert!(sup.enabled());
        let cfg = BackendConfig { manage_server: true, host: "192.168.1.20".into(), ..Default::default() };
        let mut sup = OpenRgbSupervisor::new(cfg);
        assert!(!sup.enabled());
        let msg = sup.maintain(false).unwrap();
        assert!(msg.contains("仅支持本机 OpenRGB"));
        assert!(sup.maintain(false).is_none(), "same error should not spam logs");
    }

    #[test]
    fn explicit_missing_executable_is_reported_once_without_spawning() {
        let cfg = BackendConfig {
            manage_server: true,
            executable: "Z:\\definitely-not-a-real-path\\OpenRGB.exe".into(),
            ..Default::default()
        };
        let mut sup = OpenRgbSupervisor::new(cfg);
        let msg = sup.maintain(false).unwrap();
        assert!(msg.contains("backend.executable 不存在"));
        assert!(sup.maintain(false).is_none());
        assert!(sup.child_pid().is_none());
    }

    #[test]
    fn no_spawn_when_backend_is_healthy() {
        let cfg = BackendConfig { manage_server: true, ..Default::default() };
        let mut sup = OpenRgbSupervisor::new(cfg);
        assert!(sup.maintain(true).is_none());
        assert!(sup.child_pid().is_none());
    }

    #[test]
    fn backoff_doubles_and_caps_at_one_minute() {
        assert_eq!(backoff_delay(1), Duration::from_secs(5));
        assert_eq!(backoff_delay(2), Duration::from_secs(10));
        assert_eq!(backoff_delay(3), Duration::from_secs(20));
        assert_eq!(backoff_delay(4), Duration::from_secs(40));
        assert_eq!(backoff_delay(5), Duration::from_secs(60));
        assert_eq!(backoff_delay(50), Duration::from_secs(60));
    }

    #[test]
    fn repeated_missing_executable_failures_grow_the_backoff_and_are_not_logged_twice_at_same_level() {
        let cfg = BackendConfig {
            manage_server: true,
            executable: "Z:\\definitely-not-a-real-path\\OpenRGB.exe".into(),
            ..Default::default()
        };
        let mut sup = OpenRgbSupervisor::new(cfg);
        let first = sup.maintain(false).unwrap();
        assert!(first.contains("5 秒后重试"));
        assert!(sup.maintain(false).is_none(), "within backoff window nothing is retried or logged");
        // 模拟退避时间已到，下一次尝试仍失败：退避翻倍，并返回新的日志消息。
        sup.next_attempt = Some(Instant::now() - Duration::from_secs(1));
        let second = sup.maintain(false).unwrap();
        assert!(second.contains("10 秒后重试"));
        assert!(second.contains("连续失败 2 次"));
        assert!(sup.child_pid().is_none());
    }
}
