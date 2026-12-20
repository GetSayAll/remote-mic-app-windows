//! Windows 全局快捷键注册（多电脑共享「快速切换目标」）。
//!
//! 默认组合为 `Ctrl+Alt+Shift+T`。注册在独立消息线程上，按下时回调宿主；
//! 注册失败返回错误，不替换或抢占已有快捷键。

use std::sync::Arc;

pub struct GlobalShortcutRegistration {
    stop: Option<Box<dyn FnOnce() + Send>>,
}

impl GlobalShortcutRegistration {
    pub fn shutdown(mut self) {
        if let Some(stop) = self.stop.take() {
            stop();
        }
    }
}

impl Drop for GlobalShortcutRegistration {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop();
        }
    }
}

#[cfg(windows)]
pub fn register_host_relay_quick_switch(
    on_press: Arc<dyn Fn() + Send + Sync>,
) -> Result<GlobalShortcutRegistration, String> {
    use std::sync::mpsc;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, VK_T,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMessageW, PostThreadMessageW, MSG, WM_HOTKEY, WM_QUIT,
    };

    const HOTKEY_ID: i32 = 1;
    const MOD_NOREPEAT: u32 = 0x4000;
    let modifiers = HOT_KEY_MODIFIERS(
        MOD_CONTROL.0 | MOD_ALT.0 | MOD_SHIFT.0 | MOD_NOREPEAT,
    );
    let (started_tx, started_rx) = mpsc::channel::<Result<u32, u32>>();
    let handle = std::thread::Builder::new()
        .name("sayall-host-relay-hotkey".to_owned())
        .spawn(move || {
            let thread_id = unsafe { GetCurrentThreadId() };
            if let Err(error) =
                unsafe { RegisterHotKey(None, HOTKEY_ID, modifiers, VK_T.0 as u32) }
            {
                let _ = started_tx.send(Err(error.code().0 as u32));
                return;
            }
            let _ = started_tx.send(Ok(thread_id));
            let mut message = MSG::default();
            loop {
                let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
                if result.0 <= 0 {
                    break;
                }
                if message.message == WM_HOTKEY && message.wParam.0 == HOTKEY_ID as usize {
                    on_press();
                }
            }
            let _ = unsafe { UnregisterHotKey(None, HOTKEY_ID) };
        })
        .map_err(|error| format!("hotkey_thread_failed: {error}"))?;
    match started_rx.recv() {
        Ok(Ok(thread_id)) => Ok(GlobalShortcutRegistration {
            stop: Some(Box::new(move || {
                let _ = unsafe { PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
                let _ = handle.join();
            })),
        }),
        Ok(Err(code)) => {
            let _ = handle.join();
            Err(format!("hotkey_register_failed: {code}"))
        }
        Err(error) => {
            let _ = handle.join();
            Err(format!("hotkey_start_failed: {error}"))
        }
    }
}

#[cfg(not(windows))]
pub fn register_host_relay_quick_switch(
    _on_press: Arc<dyn Fn() + Send + Sync>,
) -> Result<GlobalShortcutRegistration, String> {
    Err("hotkey_platform_unavailable".to_owned())
}
