//! 输入法响应探测：其他工具的自定义语音快捷键先走 SendInput（支持实时转写），
//! 通过观察是否有新的录音会话判断输入法是否真正响应；未响应时再回退到设备级
//! 虚拟 HID（兼容忽略注入事件的输入法）。只读取本机会话状态，不读取输入法私有
//! 配置或日志。

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// 一个活跃的外部录音会话标识：PID + 会话实例标识。
///
/// 只比较 PID 会在输入法复用已有活跃录音进程、另开录音会话时漏判（2026-12-25
/// issue #634）；实例标识（`GetSessionInstanceIdentifier`）在会话另开且被系统分配
/// 不同实例时能判为新响应。实例标识读取失败时按同一 PID 保守视为同一会话，避免
/// 瞬时读取失败被误判成“输入法已响应”。不实现 `Debug`：实例标识含可执行路径。
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CaptureSessionKey {
    pid: u32,
    instance: String,
}

fn has_new_active_capture_session(
    baseline: &[CaptureSessionKey],
    current: &[CaptureSessionKey],
) -> bool {
    current.iter().any(|session| {
        !baseline.iter().any(|existing| {
            existing.pid == session.pid
                && (existing.instance == session.instance
                    || existing.instance.is_empty()
                    || session.instance.is_empty())
        })
    })
}

/// 组合键的“输入法忽略 SendInput”结论记忆时长（进程内内存，不落盘）。
///
/// 到期后重新探测：用户切换输入法后不会长期停留在服务虚拟键盘路径（失去实时转写）。
pub const UNRESPONSIVE_MEMORY_TTL: Duration = Duration::from_secs(300);

#[derive(Debug, Default)]
struct UnresponsiveMemory {
    expires: HashMap<String, Instant>,
}

impl UnresponsiveMemory {
    fn remember(&mut self, token: &str, now: Instant, ttl: Duration) {
        self.expires.insert(token.to_owned(), now + ttl);
    }

    fn forget(&mut self, token: &str) {
        self.expires.remove(token);
    }

    fn is_remembered(&self, token: &str, now: Instant) -> bool {
        self.expires
            .get(token)
            .is_some_and(|expires| now < *expires)
    }
}

fn unresponsive_memory() -> MutexGuard<'static, UnresponsiveMemory> {
    static MEMORY: OnceLock<Mutex<UnresponsiveMemory>> = OnceLock::new();
    MEMORY
        .get_or_init(|| Mutex::new(UnresponsiveMemory::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 该组合键的输入法是否被记住为“忽略 SendInput”（上次等满探测预算仍未打开录音会话）。
pub fn is_remembered_unresponsive(token: &str) -> bool {
    unresponsive_memory().is_remembered(token, Instant::now())
}

/// 探测等满预算仍未响应：记住结论，后续同一组合键直接走服务虚拟键盘，不再每次干等预算。
pub fn remember_unresponsive(token: &str) {
    unresponsive_memory().remember(token, Instant::now(), UNRESPONSIVE_MEMORY_TTL);
}

/// 探测到输入法响应：清掉可能残留的旧结论。
pub fn remember_responsive(token: &str) {
    unresponsive_memory().forget(token);
}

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
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };

    use super::{has_new_active_capture_session, CaptureSessionKey};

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

    fn session_instance_identifier(control2: &IAudioSessionControl2) -> String {
        unsafe {
            let Ok(raw) = control2.GetSessionInstanceIdentifier() else {
                return String::new();
            };
            if raw.0.is_null() {
                return String::new();
            }
            let text = raw.to_string().unwrap_or_default();
            CoTaskMemFree(Some(raw.0 as _));
            text
        }
    }

    fn active_external_capture_sessions_inner() -> Option<Vec<CaptureSessionKey>> {
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()? };
        let devices: IMMDeviceCollection = unsafe {
            enumerator
                .EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
                .ok()?
        };
        let count = unsafe { devices.GetCount().ok()? };
        let own_pid = std::process::id();
        let mut found = Vec::new();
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
                    found.push(CaptureSessionKey {
                        pid,
                        instance: session_instance_identifier(&control2),
                    });
                }
            }
        }
        found.sort_unstable();
        found.dedup();
        Some(found)
    }

    pub(super) fn active_external_capture_sessions() -> Option<Vec<CaptureSessionKey>> {
        with_com(active_external_capture_sessions_inner)
    }

    pub(super) fn wait_for_new_active_capture(
        baseline: &[CaptureSessionKey],
        timeout: Duration,
    ) -> Option<bool> {
        with_com(|| {
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(current) = active_external_capture_sessions_inner() {
                    if has_new_active_capture_session(baseline, &current) {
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

/// 记录按下语音快捷键前的活跃外部录音会话，供响应探测比较。
pub fn active_external_capture_sessions() -> Option<Vec<CaptureSessionKey>> {
    #[cfg(windows)]
    {
        windows_impl::active_external_capture_sessions()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 在超时内等待新的外部录音会话；`Some(true)` 表示输入法已响应。
pub fn wait_for_new_active_capture(
    baseline: &[CaptureSessionKey],
    timeout: Duration,
) -> Option<bool> {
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
    use super::{
        has_new_active_capture_session, CaptureSessionKey, UnresponsiveMemory,
        UNRESPONSIVE_MEMORY_TTL,
    };
    use std::time::{Duration, Instant};

    fn key(pid: u32, instance: &str) -> CaptureSessionKey {
        CaptureSessionKey {
            pid,
            instance: instance.to_owned(),
        }
    }

    #[test]
    fn new_active_capture_session_detects_new_pid_or_instance() {
        assert!(!has_new_active_capture_session(&[], &[]));
        // 顺序无关、同集合不算新响应。
        assert!(!has_new_active_capture_session(
            &[key(1, "a"), key(2, "b")],
            &[key(2, "b"), key(1, "a")]
        ));
        // 新进程打开录音会话。
        assert!(has_new_active_capture_session(
            &[key(1, "a")],
            &[key(1, "a"), key(3, "c")]
        ));
        // 同一进程另开录音会话：会话实例标识变化就算新响应（issue #634）。
        assert!(has_new_active_capture_session(
            &[key(1, "a")],
            &[key(1, "b")]
        ));
        assert!(!has_new_active_capture_session(
            &[key(1, "a")],
            &[key(1, "a")]
        ));
        // 任一侧实例标识读取失败（空串）：同一 PID 保守按同一会话处理，避免误报新响应。
        assert!(!has_new_active_capture_session(
            &[key(1, "a")],
            &[key(1, "")]
        ));
        assert!(!has_new_active_capture_session(
            &[key(1, "")],
            &[key(1, "a")]
        ));
        // 两侧都读不到实例标识时仍可按 PID 发现新进程。
        assert!(has_new_active_capture_session(
            &[key(1, "")],
            &[key(1, ""), key(2, "")]
        ));
    }

    #[test]
    fn unresponsive_memory_expires_and_clears_per_chord() {
        let mut memory = UnresponsiveMemory::default();
        let now = Instant::now();
        let chord = "LeftControl+LeftWindows";
        assert!(!memory.is_remembered(chord, now));
        memory.remember(chord, now, UNRESPONSIVE_MEMORY_TTL);
        assert!(memory.is_remembered(chord, now));
        assert!(memory.is_remembered(
            chord,
            now + UNRESPONSIVE_MEMORY_TTL - Duration::from_millis(1)
        ));
        // 到期后重新探测（避免换了输入法仍长期停留在服务虚拟键盘路径）。
        assert!(!memory.is_remembered(chord, now + UNRESPONSIVE_MEMORY_TTL));
        assert!(!memory.is_remembered("RightAlt", now));
        memory.forget(chord);
        assert!(!memory.is_remembered(chord, now));
    }

    #[test]
    fn remembered_unresponsive_chord_clears_after_responsive() {
        let token = "probe-test-remembered-chord";
        assert!(!super::is_remembered_unresponsive(token));
        super::remember_unresponsive(token);
        assert!(super::is_remembered_unresponsive(token));
        super::remember_responsive(token);
        assert!(!super::is_remembered_unresponsive(token));
    }
}
