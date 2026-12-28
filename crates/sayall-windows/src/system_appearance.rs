//! Windows 系统浅色/深色模式切换（按键动作「切换深色模式」与组合动作同名步骤）。
//!
//! 只读写当前用户（`HKCU`）的主题偏好，不需要管理员权限：
//! `Software\Microsoft\Windows\CurrentVersion\Themes\Personalize` 下的
//! `AppsUseLightTheme` 与 `SystemUsesLightTheme`（0 = 深色，1 = 浅色）。
//! 写入并读回确认后广播 `WM_SETTINGCHANGE("ImmersiveColorSet")`，与系统设置
//! 切换深浅色时相同，让资源管理器、任务栏和已打开的应用刷新外观。

/// 切换后的系统外观。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppearanceMode {
    Light,
    Dark,
}

impl AppearanceMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

/// 一次成功切换的结果（日志记录广播是否送达）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToggleDarkModeOutcome {
    pub mode: AppearanceMode,
    pub broadcast: bool,
}

/// 按键动作异步切换的完成回调。
pub type ToggleDarkModeCallback =
    Box<dyn FnOnce(Result<ToggleDarkModeOutcome, String>) + Send + 'static>;

trait ThemeStore {
    /// `AppsUseLightTheme`；值缺失按浅色（Windows 默认）处理。
    fn apps_use_light(&self) -> Result<bool, String>;
    /// 同时写入应用与 Windows 模式（两者保持一致）。
    fn write_theme(&self, dark: bool) -> Result<(), String>;
    /// 读回两个值确认写入生效。
    fn read_back(&self) -> Result<(bool, bool), String>;
}

fn toggle_dark_mode_with(
    store: &dyn ThemeStore,
    broadcast: impl FnOnce() -> bool,
) -> Result<ToggleDarkModeOutcome, String> {
    let currently_light = store.apps_use_light()?;
    let target_dark = currently_light;
    store.write_theme(target_dark)?;
    let (apps_use_light, system_uses_light) = store.read_back()?;
    let expected_light = !target_dark;
    if apps_use_light != expected_light || system_uses_light != expected_light {
        return Err("theme_readback_mismatch".to_owned());
    }
    let broadcast_ok = broadcast();
    Ok(ToggleDarkModeOutcome {
        mode: if target_dark {
            AppearanceMode::Dark
        } else {
            AppearanceMode::Light
        },
        broadcast: broadcast_ok,
    })
}

/// 在浅色与深色之间切换 Windows 系统外观；读回生效才算成功。
///
/// 全局串行：按键动作与组合动作步骤连续触发时按到达顺序逐个切换，不并发
/// 读改写同一组注册表值。
pub fn toggle_dark_mode() -> Result<ToggleDarkModeOutcome, String> {
    #[cfg(windows)]
    {
        static TOGGLE_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = TOGGLE_SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        toggle_dark_mode_with(&RegistryThemeStore, broadcast_immersive_color_set)
    }
    #[cfg(not(windows))]
    {
        Err("system_appearance_unavailable".to_owned())
    }
}

/// 带请求/完成结构化日志的切换入口（按键动作、按键「试一下」、组合动作
/// 步骤共用）；`source` 只接受调用点静态字面量，不写入用户数据。
pub fn toggle_dark_mode_logged(source: &'static str) -> Result<ToggleDarkModeOutcome, String> {
    #[cfg(windows)]
    let started = std::time::Instant::now();
    #[cfg(windows)]
    crate::ble::gatt_note(format!(
        "system_appearance action=toggle_dark_mode phase=requested source={source}"
    ));
    let result = toggle_dark_mode();
    #[cfg(windows)]
    match &result {
        Ok(outcome) => crate::ble::gatt_note(format!(
            "system_appearance action=toggle_dark_mode phase=completed result=toggled source={source} mode={} broadcast={} elapsed_ms={}",
            outcome.mode.as_str(),
            outcome.broadcast,
            started.elapsed().as_millis()
        )),
        Err(reason) => crate::ble::gatt_note(format!(
            "system_appearance action=toggle_dark_mode phase=completed result=failed source={source} reason={reason} elapsed_ms={}",
            started.elapsed().as_millis()
        )),
    }
    #[cfg(not(windows))]
    let _ = source;
    result
}

/// 按键动作入口：把一次切换交给后台串行队列，立即返回、不阻塞按键引擎线程
/// （对齐 Mac 在串行后台队列执行，不阻塞主线程；连续按键按顺序逐个切换）。
pub fn request_toggle_dark_mode(on_result: ToggleDarkModeCallback) -> Result<(), String> {
    #[cfg(windows)]
    {
        enqueue_toggle(on_result)
    }
    #[cfg(not(windows))]
    {
        let _ = on_result;
        Err("system_appearance_unavailable".to_owned())
    }
}

#[cfg(windows)]
type AppearanceQueue = std::sync::Mutex<Option<std::sync::mpsc::Sender<ToggleDarkModeCallback>>>;

#[cfg(windows)]
static APPEARANCE_QUEUE: std::sync::OnceLock<AppearanceQueue> = std::sync::OnceLock::new();

#[cfg(windows)]
fn appearance_sender() -> Result<std::sync::mpsc::Sender<ToggleDarkModeCallback>, String> {
    let queue = APPEARANCE_QUEUE.get_or_init(|| std::sync::Mutex::new(None));
    let mut guard = queue
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(sender) = guard.as_ref() {
        return Ok(sender.clone());
    }
    let (sender, receiver) = std::sync::mpsc::channel::<ToggleDarkModeCallback>();
    std::thread::Builder::new()
        .name("sayall-appearance".to_owned())
        .spawn(move || {
            for callback in receiver {
                let result = toggle_dark_mode_logged("button_action");
                callback(result);
            }
        })
        .map_err(|_| "appearance_worker_unavailable".to_owned())?;
    *guard = Some(sender.clone());
    Ok(sender)
}

#[cfg(windows)]
fn enqueue_toggle(mut callback: ToggleDarkModeCallback) -> Result<(), String> {
    for attempt in 0..2 {
        let sender = appearance_sender()?;
        match sender.send(callback) {
            Ok(()) => return Ok(()),
            Err(std::sync::mpsc::SendError(returned)) => {
                callback = returned;
                // 工作线程异常退出：清掉旧 sender 后重试一次。
                if let Some(queue) = APPEARANCE_QUEUE.get() {
                    *queue
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
                }
                if attempt == 1 {
                    return Err("appearance_worker_unavailable".to_owned());
                }
            }
        }
    }
    Err("appearance_worker_unavailable".to_owned())
}

#[cfg(windows)]
const PERSONALIZE_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
#[cfg(windows)]
const APPS_USE_LIGHT_THEME: &str = "AppsUseLightTheme";
#[cfg(windows)]
const SYSTEM_USES_LIGHT_THEME: &str = "SystemUsesLightTheme";

#[cfg(windows)]
struct RegistryThemeStore;

#[cfg(windows)]
impl ThemeStore for RegistryThemeStore {
    fn apps_use_light(&self) -> Result<bool, String> {
        Ok(read_personalize_dword(APPS_USE_LIGHT_THEME)?
            .map(|value| value != 0)
            .unwrap_or(true))
    }

    fn write_theme(&self, dark: bool) -> Result<(), String> {
        let value = u32::from(!dark);
        write_personalize_dword(APPS_USE_LIGHT_THEME, value)?;
        write_personalize_dword(SYSTEM_USES_LIGHT_THEME, value)?;
        Ok(())
    }

    fn read_back(&self) -> Result<(bool, bool), String> {
        let apps = read_personalize_dword(APPS_USE_LIGHT_THEME)?
            .map(|value| value != 0)
            .unwrap_or(true);
        let system = read_personalize_dword(SYSTEM_USES_LIGHT_THEME)?
            .map(|value| value != 0)
            .unwrap_or(true);
        Ok((apps, system))
    }
}

#[cfg(windows)]
fn read_personalize_dword(name: &str) -> Result<Option<u32>, String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

    let subkey: Vec<u16> = PERSONALIZE_SUBKEY.encode_utf16().chain(Some(0)).collect();
    let value_name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let mut data: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value_name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut data as *mut u32).cast()),
            Some(&mut size),
        )
    };
    if status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    if status.0 != 0 {
        return Err(format!("theme_read_failed:{}", status.0));
    }
    Ok(Some(data))
}

#[cfg(windows)]
fn write_personalize_dword(name: &str, value: u32) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD};

    let subkey: Vec<u16> = PERSONALIZE_SUBKEY.encode_utf16().chain(Some(0)).collect();
    let value_name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let bytes = value.to_le_bytes();
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value_name.as_ptr()),
            REG_DWORD.0,
            Some(bytes.as_ptr().cast()),
            bytes.len() as u32,
        )
    };
    if status.0 != 0 {
        return Err(format!("theme_write_failed:{}", status.0));
    }
    Ok(())
}

#[cfg(windows)]
fn broadcast_immersive_color_set() -> bool {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };

    let param: Vec<u16> = "ImmersiveColorSet\0".encode_utf16().collect();
    let mut result = 0usize;
    let ok = unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(param.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            3000,
            Some((&mut result) as *mut usize),
        )
    };
    ok.0 != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Fault {
        Read,
        Write,
        ReadBack,
        Mismatch,
    }

    struct FakeStore {
        apps_use_light: bool,
        fault: Option<Fault>,
        written: std::cell::Cell<Option<bool>>,
    }

    impl FakeStore {
        fn light() -> Self {
            Self {
                apps_use_light: true,
                fault: None,
                written: std::cell::Cell::new(None),
            }
        }
    }

    impl ThemeStore for FakeStore {
        fn apps_use_light(&self) -> Result<bool, String> {
            if self.fault == Some(Fault::Read) {
                return Err("theme_read_failed:5".to_owned());
            }
            Ok(self.apps_use_light)
        }

        fn write_theme(&self, dark: bool) -> Result<(), String> {
            if self.fault == Some(Fault::Write) {
                return Err("theme_write_failed:5".to_owned());
            }
            self.written.set(Some(dark));
            Ok(())
        }

        fn read_back(&self) -> Result<(bool, bool), String> {
            if self.fault == Some(Fault::ReadBack) {
                return Err("theme_read_failed:5".to_owned());
            }
            if self.fault == Some(Fault::Mismatch) {
                return Ok((true, true));
            }
            let dark = self.written.get().unwrap_or(false);
            Ok((!dark, !dark))
        }
    }

    #[test]
    fn toggles_light_to_dark_and_dark_to_light_then_broadcasts() {
        for (start_light, expected) in
            [(true, AppearanceMode::Dark), (false, AppearanceMode::Light)]
        {
            let store = FakeStore {
                apps_use_light: start_light,
                fault: None,
                written: std::cell::Cell::new(None),
            };
            let broadcasted = std::cell::Cell::new(false);
            let outcome = toggle_dark_mode_with(&store, || {
                broadcasted.set(true);
                true
            })
            .unwrap();
            assert_eq!(outcome.mode, expected);
            assert!(outcome.broadcast);
            assert_eq!(store.written.get(), Some(expected == AppearanceMode::Dark));
            assert!(broadcasted.get());
        }
    }

    #[test]
    fn read_write_and_readback_failures_do_not_report_success() {
        let mut store = FakeStore::light();
        store.fault = Some(Fault::Read);
        let broadcasted = std::cell::Cell::new(false);
        assert_eq!(
            toggle_dark_mode_with(&store, || {
                broadcasted.set(true);
                true
            }),
            Err("theme_read_failed:5".to_owned())
        );
        assert!(!broadcasted.get());

        let mut store = FakeStore::light();
        store.fault = Some(Fault::Write);
        assert_eq!(
            toggle_dark_mode_with(&store, || true),
            Err("theme_write_failed:5".to_owned())
        );

        let mut store = FakeStore::light();
        store.fault = Some(Fault::ReadBack);
        assert_eq!(
            toggle_dark_mode_with(&store, || true),
            Err("theme_read_failed:5".to_owned())
        );

        let mut store = FakeStore::light();
        store.fault = Some(Fault::Mismatch);
        let broadcasted = std::cell::Cell::new(false);
        assert_eq!(
            toggle_dark_mode_with(&store, || {
                broadcasted.set(true);
                true
            }),
            Err("theme_readback_mismatch".to_owned())
        );
        assert!(!broadcasted.get());
    }

    #[test]
    fn broadcast_failure_still_reports_registry_toggle_with_flag() {
        let store = FakeStore::light();
        let outcome = toggle_dark_mode_with(&store, || false).unwrap();
        assert_eq!(outcome.mode, AppearanceMode::Dark);
        assert!(!outcome.broadcast);
    }

    fn is_light(value: Option<u32>) -> bool {
        value.map(|value| value != 0).unwrap_or(true)
    }

    /// 真实注册表往返：会短暂切换本机深浅色，运行后恢复原值。
    #[test]
    #[ignore = "toggles the current user's real Windows theme and restores it"]
    #[cfg(windows)]
    fn toggles_real_registry_and_restores() {
        let before = read_personalize_dword(APPS_USE_LIGHT_THEME).unwrap();
        let first = toggle_dark_mode();
        let after_first = (
            read_personalize_dword(APPS_USE_LIGHT_THEME).unwrap(),
            read_personalize_dword(SYSTEM_USES_LIGHT_THEME).unwrap(),
        );
        let second = toggle_dark_mode();
        let after_second = read_personalize_dword(APPS_USE_LIGHT_THEME).unwrap();
        let first = first.expect("第一次切换应成功");
        let second = second.expect("第二次切换应成功");
        assert_eq!(
            is_light(after_second),
            is_light(before),
            "连续切换两次应恢复原来的浅色/深色语义"
        );
        assert!(first.broadcast, "第一次切换应广播 WM_SETTINGCHANGE");
        assert!(second.broadcast, "第二次切换应广播 WM_SETTINGCHANGE");
        eprintln!(
            "before={before:?} after_first={after_first:?} after_second={after_second:?} first={first:?} second={second:?}"
        );
        assert_ne!(
            is_light(before),
            is_light(after_first.0),
            "第一次切换后 AppsUseLightTheme 应取反"
        );
        assert_eq!(
            is_light(after_first.0),
            is_light(after_first.1),
            "切换后应用与 Windows 模式应一致"
        );
    }

    /// 真实注册表 + 后台串行队列往返：连续两次请求按顺序切换并恢复原值。
    #[test]
    #[ignore = "toggles the current user's real Windows theme and restores it"]
    #[cfg(windows)]
    fn queued_requests_toggle_in_order_and_restore() {
        let before_light = is_light(read_personalize_dword(APPS_USE_LIGHT_THEME).unwrap());
        let (sender, receiver) = std::sync::mpsc::channel();
        request_toggle_dark_mode(Box::new({
            let sender = sender.clone();
            move |result| {
                let _ = sender.send(result);
            }
        }))
        .expect("first request accepted");
        request_toggle_dark_mode(Box::new(move |result| {
            let _ = sender.send(result);
        }))
        .expect("second request accepted");
        let first = receiver
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("first callback");
        let second = receiver
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("second callback");
        let after_light = is_light(read_personalize_dword(APPS_USE_LIGHT_THEME).unwrap());
        assert_eq!(after_light, before_light, "连续两次排队切换应恢复原值");
        let first = first.expect("first toggle should succeed");
        let second = second.expect("second toggle should succeed");
        assert!(first.broadcast && second.broadcast);
        assert_eq!(first.mode == AppearanceMode::Dark, before_light);
        assert_eq!(second.mode == AppearanceMode::Dark, !before_light);
    }
}
