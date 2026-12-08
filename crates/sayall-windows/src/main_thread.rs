//! 宿主主线程执行器。
//!
//! 某些系统 API 必须在**创建窗口的 STA 线程**上调用（OLE 剪贴板对象尤其如此：
//! 其它线程直接使用会触发 `ole32!CThreadCheck::VerifyThreadId` 的致命异常）。
//! 公开宿主在启动时注册一个把任务投递到主线程的执行器，需要 STA 的组件通过
//! [`run_on_main_thread_sync`] 同步取结果。

use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// 投递到主线程执行的任务。
pub type MainThreadTask = Box<dyn FnOnce() + Send + 'static>;

/// 宿主主线程执行器。
pub trait MainThreadExecutor: Send + Sync {
    /// 把任务投递到主线程；返回是否成功入队。
    fn run(&self, task: MainThreadTask) -> bool;
}

impl<F> MainThreadExecutor for F
where
    F: Fn(MainThreadTask) -> bool + Send + Sync,
{
    fn run(&self, task: MainThreadTask) -> bool {
        self(task)
    }
}

static EXECUTOR: OnceLock<Arc<dyn MainThreadExecutor>> = OnceLock::new();

/// 注册主线程执行器（应用启动时调用一次；重复注册忽略）。
pub fn set_main_thread_executor(executor: Arc<dyn MainThreadExecutor>) {
    let _ = EXECUTOR.set(executor);
}

/// 是否已注册主线程执行器。
pub fn main_thread_executor_available() -> bool {
    EXECUTOR.get().is_some()
}

/// 在宿主主线程执行并同步等待结果；未注册执行器、入队失败或超时返回 Err。
pub fn run_on_main_thread_sync<T, F>(task: F, timeout: Duration) -> Result<T, &'static str>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let executor = EXECUTOR.get().ok_or("executor_missing")?;
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    let queued = executor.run(Box::new(move || {
        // 接收端超时离开是正常路径：丢弃结果而不是 panic。
        let _ = sender.send(task());
    }));
    if !queued {
        return Err("executor_rejected");
    }
    receiver
        .recv_timeout(timeout)
        .map_err(|_| "main_thread_timeout")
}
