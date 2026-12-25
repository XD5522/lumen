//! Windows 进程启动辅助。

/// 在派生子进程前，取消当前进程标准句柄的可继承性。
///
/// Rust 的 `Command` 在 Windows 上为 `Stdio::null()` 打开可继承的 NUL 句柄时，会让子进程继承调用方可继承句柄。
/// 如果 `lumen` 本身在管道中被调用（例如脚本 `lumen open | ...` 或 `Command::output()`），
/// 后台守护进程就会意外继承调用方的 stdout/stderr 管道，导致调用方永远等不到 EOF。
/// 这里把当前进程的 STD_INPUT/OUTPUT/ERROR 标记为不可继承，后台子进程使用自己的 NUL 句柄，不再泄漏管道。
/// 在非 Windows 平台为空操作。
#[cfg(windows)]
pub fn detach_stdio_inheritance() {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(n_std_handle: u32) -> *mut c_void;
        fn SetHandleInformation(h_object: *mut c_void, dw_mask: u32, dw_flags: u32) -> i32;
    }

    const STD_INPUT_HANDLE: u32 = (-10i32) as u32;
    const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
    const STD_ERROR_HANDLE: u32 = (-12i32) as u32;
    const HANDLE_FLAG_INHERIT: u32 = 0x1;
    const INVALID_HANDLE_VALUE: isize = -1;

    // SAFETY: 三个常量是 Win32 文档定义的 STD_*_HANDLE；GetStdHandle 返回的句柄不需要关闭。
    // SetHandleInformation 只修改继承标志，不会关闭句柄；调用失败时忽略，不阻断主流程。
    unsafe {
        for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let handle = GetStdHandle(id);
            if !handle.is_null() && handle as isize != INVALID_HANDLE_VALUE {
                let _ = SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

#[cfg(not(windows))]
pub fn detach_stdio_inheritance() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detach_is_safe_to_call() {
        detach_stdio_inheritance();
        detach_stdio_inheritance();
    }
}

/// 双击 `lumen.exe` 或由登录启动项直接拉起 GUI 时，Windows 会为控制台子系统程序新建一个黑窗口。
/// 仅当当前进程独占这个控制台（说明不是从已有终端里运行）时将其隐藏；CLI 在终端里共享控制台时不会受影响。
#[cfg(windows)]
pub fn hide_console_if_exclusive() -> bool {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetConsoleWindow() -> *mut c_void;
        fn GetConsoleProcessList(process_list: *mut u32, process_count: u32) -> u32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn ShowWindow(hwnd: *mut c_void, cmd_show: i32) -> i32;
    }

    // SAFETY: 只在存在控制台窗口时查询其进程列表；缓冲足够记录 8 个 PID，独占控制台时隐藏窗口。
    unsafe {
        let hwnd = GetConsoleWindow();
        if hwnd.is_null() {
            return false;
        }
        let mut pids = [0u32; 8];
        let count = GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32);
        if count <= 1 {
            let _ = ShowWindow(hwnd, 0); // SW_HIDE
            return true;
        }
        false
    }
}

#[cfg(not(windows))]
pub fn hide_console_if_exclusive() -> bool {
    false
}
