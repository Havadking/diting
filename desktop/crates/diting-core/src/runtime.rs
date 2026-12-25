//! 纯 Tokio 运行时桥接工具（替代旧 Tauri `tauri::async_runtime`）。
//!
//! 桌面端在进程入口创建一个常驻多线程 Tokio Runtime，并通过 `init_tokio_handle` 注入；
//! 单元测试中若未显式注入且当前线程已在 Tokio 上下文中，则自动使用 `Handle::current()`；
//! 若既未注入也不在 Tokio 上下文中，则懒创建一个内部多线程 Runtime 兜底。

use std::future::Future;
use std::sync::OnceLock;

use tokio::runtime::{Handle, Runtime};

static EXTERNAL_HANDLE: OnceLock<Handle> = OnceLock::new();
static FALLBACK_RUNTIME: OnceLock<Runtime> = OnceLock::new();

/// 注册外部 Tokio Runtime 句柄（通常在 GUI 启动时调用一次）。
pub fn init_tokio_handle(handle: Handle) {
    let _ = EXTERNAL_HANDLE.set(handle);
}

fn fallback_handle() -> Handle {
    FALLBACK_RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_name("diting-core-rt")
                .build()
                .expect("初始化 diting-core 兜底 Tokio Runtime 失败")
        })
        .handle()
        .clone()
}

/// 获取可用的 Tokio Runtime Handle。
pub fn tokio_handle() -> Handle {
    if let Ok(h) = Handle::try_current() {
        return h;
    }
    if let Some(h) = EXTERNAL_HANDLE.get() {
        return h.clone();
    }
    fallback_handle()
}

/// 在任意线程安全执行需要 Tokio 上下文的同步短闭包（例如 `tokio::spawn`）。
pub fn run_in_tokio<F, R>(f: F) -> R
where
    F: FnOnce() -> R + Send,
    R: Send,
{
    if Handle::try_current().is_ok() {
        f()
    } else {
        let handle = tokio_handle();
        let _guard = handle.enter();
        f()
    }
}

/// 在后台 Tokio Runtime 中派发异步任务。
pub fn spawn<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio_handle().spawn(future)
}
