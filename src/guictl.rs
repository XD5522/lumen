//! 原生桌面界面与本地 API 之间的轻量信号。
//!
//! CLI（或第二个 `lumen` 进程）调用 `/api/gui/show` 时置位 `show`；
//! 调用 `/api/shutdown` 或界面退出时置位 `quit`。GUI 的事件循环轮询这两个标志。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Default)]
pub struct GuiSignals {
    show: Arc<AtomicBool>,
    quit: Arc<AtomicBool>,
}

impl GuiSignals {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn request_show(&self) {
        self.show.store(true, Ordering::SeqCst);
    }

    /// 读取并清除“显示窗口”请求。
    pub fn take_show(&self) -> bool {
        self.show.swap(false, Ordering::SeqCst)
    }

    pub fn request_quit(&self) {
        self.quit.store(true, Ordering::SeqCst);
    }

    pub fn quit_requested(&self) -> bool {
        self.quit.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_is_one_shot_and_quit_sticks() {
        let s = GuiSignals::new();
        assert!(!s.take_show());
        s.request_show();
        assert!(s.take_show());
        assert!(!s.take_show());
        assert!(!s.quit_requested());
        s.request_quit();
        assert!(s.quit_requested());
        let clone = s.clone();
        assert!(clone.quit_requested());
    }
}
