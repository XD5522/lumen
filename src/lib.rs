//! Lumen 机箱灯光管家的核心库。
//!
//! 模块划分：
//! - [`config`]：配置、路径和原子写入
//! - [`schedule`]：纯函数定时引擎（可独立测试）
//! - [`backend`]：灯光后端（OpenRGB SDK / Mock）
//! - [`core`]：守护进程运行时状态机
//! - [`server`]：仅供本机 CLI / 桌面界面后台线程使用的本地 HTTP API
//! - [`client`]：CLI 使用的本地 HTTP 客户端
//! - [`guictl`]：桌面窗口与本地 API 之间的显示/退出信号
//! - [`service`]：Windows 登录自启（计划任务 / HKCU Run 回退）

pub mod backend;
pub mod client;
pub mod config;
pub mod core;
pub mod guictl;
pub mod schedule;
pub mod server;
pub mod service;
pub mod winutil;
