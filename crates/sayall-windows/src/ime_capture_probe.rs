//! 输入法响应探测：其他工具的自定义语音快捷键先走 SendInput（支持实时转写），
//! 通过观察是否有新的进程打开录音会话判断输入法是否真正响应；未响应时再回退
//! 到设备级虚拟 HID（兼容忽略注入事件的输入法）。只读取本机会话状态，不读取
//! 输入法私有配置或日志。

#[cfg(windows)]
mod windows_impl {
    use std::time::{Duration, Instant};
    use windows::core::Interface;
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::Audio::{
        eCapture, IAudioSessionControl, IAudioSessionControl2, IAudioSessionManager2,
        IMMDeviceCollection, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    fn with_com<T>(task: impl FnOnce() -> Option<T>) -> Option<T> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let initialized = hr.is_ok();
            if !initialized && hr != RPC_E_CHANGED_MODE {
                return None;
            }
            let result = task();
            if initialized {
                CoUninitialize();
            }
            result
        }
    }

    pub(super) fn has_new_active_pid(baseline: &[u32], current: &[u32]) -> bool {
        current.iter().any(|pid| !baseline.contains(pid))
    }

    fn active_external_capture_pids_inner() -> Option<Vec<u32>> {
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()? };
        let devices: IMMDeviceCollection = unsafe {
            enumerator
                .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
                .ok()?
        };
        let count = unsafe { devices.GetCount().ok()? };
        let own_pid = std::process::id();
        let mut pids = Vec::new();
        for device_index in 0..count {
            let Ok(device) = (unsafe { devices.Item(device_index) }) else {
                continue;
            };
            let Ok(manager) =
                (unsafe { device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) })
            else {
                continue;
            };
            let Ok(sessions) = (unsafe { manager.GetSessionEnumerator() }) else {
                continue;
            };
            let session_count = unsafe { sessions.GetCount().unwrap_or(0) };
            for session_index in 0..session_count {
                let Ok(control) = (unsafe { sessions.GetSession(session_index) }) else {
                    continue;
                };
                let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let pid = unsafe { control2.GetProcessId() }.unwrap_or(0);
                let state = unsafe { control.GetState() }
                    .map(|value| value.0)
                    .unwrap_or(-1);
                if pid != 0 && pid != own_pid && state == 1 {
                    pids.push(pid);
                }
            }
        }
        pids.sort_unstable();
        pids.dedup();
        Some(pids)
    }

    pub(super) fn active_external_capture_pids() -> Option<Vec<u32>> {
        with_com(active_external_capture_pids_inner)
    }

    pub(super) fn wait_for_new_active_capture(baseline: &[u32], timeout: Duration) -> Option<bool> {
        with_com(|| {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(current) = active_external_capture_pids_inner() {
                    if has_new_active_pid(baseline, &current) {
                        return Some(true);
                    }
                }
                if Instant::now() >= deadline {
                    return Some(false);
                }
                std::thread::sleep(Duration::from_millis(8));
            }
        })
    }
}

/// 记录按下语音快捷键前的活跃外部录音会话进程，供响应探测比较。
pub fn active_external_capture_pids() -> Option<Vec<u32>> {
    #[cfg(windows)]
    {
        windows_impl::active_external_capture_pids()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 在超时内等待新的外部进程打开录音会话；`Some(true)` 表示输入法已响应。
pub fn wait_for_new_active_capture(baseline: &[u32], timeout: std::time::Duration) -> Option<bool> {
    #[cfg(windows)]
    {
        windows_impl::wait_for_new_active_capture(baseline, timeout)
    }
    #[cfg(not(windows))]
    {
        let _ = (baseline, timeout);
        None
    }
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn new_active_capture_pid_is_detected_against_baseline() {
        assert!(!super::windows_impl::has_new_active_pid(&[1, 2], &[2, 1]));
        assert!(super::windows_impl::has_new_active_pid(&[1, 2], &[1, 2, 3]));
        assert!(!super::windows_impl::has_new_active_pid(&[], &[]));
    }
}
