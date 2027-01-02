use crate::send_input::{
    needs_language_switch_guard, plan_guarded_key_up, plan_key_down, plan_key_up, send_click_with,
    send_key_edges_spaced_with, send_key_tap_guarded_with, send_key_tap_with, send_wheel_with,
    KeyChord, KeyCode, MouseClickKind, MoveDirection, PlannedKeyEvent, ScrollDirection,
    SendInputError, SendInputSnapshot, HOLD_CHORD_EVENT_GAP,
};
use crate::PlatformError;
use std::cell::Cell;
use std::mem::size_of;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{GetLastError, SetLastError, POINT, WIN32_ERROR};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::HiDpi::{
    GetThreadDpiAwarenessContext, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEINPUT, VIRTUAL_KEY,
    VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{GetPhysicalCursorPos, SetPhysicalCursorPos};

#[derive(Debug)]
pub struct SendInputRuntime {
    snapshot: Mutex<SendInputSnapshot>,
}

thread_local! {
    /// 最近一次 `SendInput` 调用后的 `GetLastError`（`None` = 本次注入还没调用）。
    ///
    /// 2026-11-26：现场需要区分"事件提交失败"与"提交成功但目标侧收不到"，
    /// 而 `SendInput` 的返回值只说提交了几个事件、不说明被谁拦下。错误码
    /// 按指纹保留：UIPI 拦截常见 `5`（拒绝访问）、`87`（参数无效）、`0`（无错误）。
    static LAST_SEND_INPUT_ERROR: Cell<Option<u32>> = const { Cell::new(None) };
}

/// 只读 OS 键态（`GetAsyncKeyState`，不改变状态）。
///
/// 供授权前修饰键自检与各类防粘键读回使用；调用方必须在语义上确定"这个键
/// 是我们可能按下的"--物理按住与注入残留在该 API 上不可区分。
pub fn key_down(key: KeyCode) -> bool {
    unsafe { GetAsyncKeyState(i32::from(key.virtual_key())) < 0 }
}

/// 报告层合成的右 Alt 是否仍在 OS 中保持按下（2026-10-23 语音条卡住现场）。
///
/// 只读 `GetAsyncKeyState`，不改变键态。语音会话结束后用它判定遥控器的 HID
/// 释放报告是否丢失；调用方只在报告层合成门禁为真时使用，避免误伤物理按键。
pub fn right_alt_down() -> bool {
    key_down(KeyCode::RightAlt)
}

/// 左 Alt 是否仍在系统键态里（应用切换器会话释放后的读回判据）。
///
/// 只读 `GetAsyncKeyState`，不改变键态。用 `VK_LMENU` 而不是通用 `VK_MENU`：
/// 语音键可能按住右 Alt，不能把两者混在一起判断。
pub fn left_alt_down() -> bool {
    key_down(KeyCode::LeftAlt)
}

impl SendInputRuntime {
    pub fn new() -> Self {
        Self {
            snapshot: Mutex::new(SendInputSnapshot {
                available: true,
                ..SendInputSnapshot::default()
            }),
        }
    }

    pub fn snapshot(&self) -> SendInputSnapshot {
        lock(&self.snapshot).clone()
    }

    pub fn scroll(
        &self,
        direction: ScrollDirection,
        steps: u16,
    ) -> Result<SendInputSnapshot, PlatformError> {
        let started = Instant::now();
        crate::ble::gatt_note(format!(
            "mouse_wheel phase=requested direction={direction:?} steps={steps} delta={}",
            direction.wheel_delta() * i32::from(steps)
        ));
        let result = send_wheel_with(direction, steps, |delta| {
            let input = build_wheel_input(delta);
            Ok(unsafe { SendInput(&[input], size_of::<INPUT>() as i32) } as usize)
        });
        crate::ble::gatt_note(match &result {
            Ok(sent) => format!(
                "mouse_wheel phase=completed terminal_result=submitted direction={direction:?} events={sent} target_result=unknown elapsed_ms={}",
                started.elapsed().as_millis()
            ),
            Err(_) => format!(
                "mouse_wheel phase=completed terminal_result=failed direction={direction:?} error_domain=send_input error_code=wheel_rejected retryable=true elapsed_ms={}",
                started.elapsed().as_millis()
            ),
        });
        self.record(result, "SendInput mouse wheel")
    }

    pub fn mouse_click(&self, kind: MouseClickKind) -> Result<SendInputSnapshot, PlatformError> {
        let started = Instant::now();
        crate::ble::gatt_note(format!("mouse_click phase=requested kind={kind:?}"));
        let key = match kind {
            MouseClickKind::Right => VK_RBUTTON,
            MouseClickKind::Middle => VK_MBUTTON,
            _ => VK_LBUTTON,
        };
        let result = if unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0 {
            Err(SendInputError::Backend(
                "mouse button already held; click skipped".to_owned(),
            ))
        } else {
            send_click_with(kind, |edges| {
                let inputs: Vec<_> = edges
                    .iter()
                    .map(|&up| build_mouse_button_input(kind, up))
                    .collect();
                let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) } as usize;
                crate::ble::gatt_note(format!(
                    "mouse_click phase=submit requested={} submitted={sent} release_only={}",
                    inputs.len(),
                    edges == [true]
                ));
                Ok(sent)
            })
        };
        crate::ble::gatt_note(format!("mouse_click phase=completed kind={kind:?} terminal_result={} target_result=unknown elapsed_ms={}", if result.is_ok() { "submitted" } else { "failed" }, started.elapsed().as_millis()));
        self.record(result, "SendInput mouse click")
    }

    pub fn mouse_move(
        &self,
        direction: MoveDirection,
        distance: u16,
    ) -> Result<SendInputSnapshot, PlatformError> {
        let started = Instant::now();
        crate::ble::gatt_note(format!(
            "mouse_move phase=requested direction={direction:?} distance={distance}"
        ));
        let result = (|| {
            let (dx, dy) = direction.offset(distance)?;
            with_physical_cursor_context(|| {
                let mut point = POINT::default();
                unsafe { GetPhysicalCursorPos(&mut point) }
                    .map_err(|e| SendInputError::Backend(e.to_string()))?;
                unsafe {
                    SetPhysicalCursorPos(point.x.saturating_add(dx), point.y.saturating_add(dy))
                }
                .map_err(|e| SendInputError::Backend(e.to_string()))?;
                let mut after = POINT::default();
                if unsafe { GetPhysicalCursorPos(&mut after) }.is_ok() {
                    crate::ble::gatt_note(format!(
                        "mouse_move phase=observed moved_x={} moved_y={}",
                        i64::from(after.x) - i64::from(point.x),
                        i64::from(after.y) - i64::from(point.y)
                    ));
                }
                Ok(1)
            })
        })();
        crate::ble::gatt_note(format!(
            "mouse_move phase=completed direction={direction:?} terminal_result={} elapsed_ms={}",
            if result.is_ok() {
                "submitted"
            } else {
                "failed"
            },
            started.elapsed().as_millis()
        ));
        self.record(result, "SetPhysicalCursorPos")
    }

    /// 连续移动的一帧：按物理像素增量移动光标，返回实际位移。
    ///
    /// 与 [`Self::mouse_move`] 共用 DPI 上下文与物理坐标口径，但**不逐帧写日志**
    /// —— 连续移动的日志由 `button_mapping` 按会话聚合；这里只在失败时通过
    /// [`Self::record`] 留下快照错误。
    pub fn mouse_move_by(&self, dx: i32, dy: i32) -> Result<(i32, i32), PlatformError> {
        if dx == 0 && dy == 0 {
            return Ok((0, 0));
        }
        let result: Result<(i32, i32), SendInputError> = with_physical_cursor_context(|| {
            let mut point = POINT::default();
            unsafe { GetPhysicalCursorPos(&mut point) }
                .map_err(|e| SendInputError::Backend(e.to_string()))?;
            unsafe { SetPhysicalCursorPos(point.x.saturating_add(dx), point.y.saturating_add(dy)) }
                .map_err(|e| SendInputError::Backend(e.to_string()))?;
            let mut after = POINT::default();
            let observed = if unsafe { GetPhysicalCursorPos(&mut after) }.is_ok() {
                (
                    (i64::from(after.x) - i64::from(point.x)) as i32,
                    (i64::from(after.y) - i64::from(point.y)) as i32,
                )
            } else {
                (dx, dy)
            };
            Ok(observed)
        });
        match result {
            Ok(observed) => {
                self.record(Ok(1), "SetPhysicalCursorPos")?;
                Ok(observed)
            }
            Err(error) => match self.record(Err(error), "SetPhysicalCursorPos") {
                Ok(_) => unreachable!("record(Err) returned Ok"),
                Err(platform_error) => Err(platform_error),
            },
        }
    }

    /// 把物理光标移到指定点并左键单击一次（「按记录位置聚焦」用）。
    ///
    /// 坐标基于物理像素（Per-Monitor V2 下的窗口矩形口径），与本文件其它鼠标
    /// 操作共用同一条 DPI 上下文切换路径。
    pub fn move_cursor_and_click(
        &self,
        x: i32,
        y: i32,
    ) -> Result<SendInputSnapshot, PlatformError> {
        let started = Instant::now();
        crate::ble::gatt_note(format!(
            "mouse_click_at phase=requested method=physical_cursor x={x} y={y}"
        ));
        let result = (|| {
            let previous = unsafe { GetThreadDpiAwarenessContext() };
            if previous.0.is_null() {
                return Err(SendInputError::Backend(
                    "cannot read thread DPI awareness context".into(),
                ));
            }
            let switched =
                unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
            if switched.0.is_null() {
                return Err(SendInputError::Backend(
                    "cannot establish physical cursor coordinate context".into(),
                ));
            }
            struct DpiGuard(DPI_AWARENESS_CONTEXT);
            impl Drop for DpiGuard {
                fn drop(&mut self) {
                    unsafe {
                        SetThreadDpiAwarenessContext(self.0);
                    }
                }
            }
            let _dpi = DpiGuard(previous);
            unsafe { SetPhysicalCursorPos(x, y) }
                .map_err(|e| SendInputError::Backend(e.to_string()))?;
            // 悬停事件先行：部分应用（Qt/自绘 UI）只在收到鼠标移动后才更新命中测试。
            std::thread::sleep(std::time::Duration::from_millis(60));
            send_click_with(MouseClickKind::Left, |edges| {
                let inputs: Vec<_> = edges
                    .iter()
                    .map(|&up| build_mouse_button_input(MouseClickKind::Left, up))
                    .collect();
                let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) } as usize;
                Ok(sent)
            })
        })();
        crate::ble::gatt_note(format!(
            "mouse_click_at phase=completed terminal_result={} target_result=unknown elapsed_ms={}",
            if result.is_ok() {
                "submitted"
            } else {
                "failed"
            },
            started.elapsed().as_millis()
        ));
        self.record(result, "SendInput mouse click at point")
    }

    pub fn tap(&self, chord: KeyChord) -> Result<SendInputSnapshot, PlatformError> {
        if chord.is_lock_workstation() {
            let started = Instant::now();
            crate::ble::gatt_note(
                "shortcut_execute action=lock_workstation phase=requested method=win32_api"
                    .to_owned(),
            );
            crate::lock_open_with_guard::prepare_for_lock();
            let result = unsafe { LockWorkStation() }
                .map(|_| 0_usize)
                .map_err(|error| SendInputError::Backend(error.to_string()));
            crate::ble::gatt_note(match &result {
                Ok(_) => format!(
                    "shortcut_execute action=lock_workstation phase=completed terminal_result=passed api_request_started=true elapsed_ms={}",
                    started.elapsed().as_millis()
                ),
                Err(_) => format!(
                    "shortcut_execute action=lock_workstation phase=completed terminal_result=failed error_domain=win32 error_code=lock_workstation_failed reason=api_rejected retryable=true elapsed_ms={}",
                    started.elapsed().as_millis()
                ),
            });
            return self.record(result, "LockWorkStation");
        }
        let started = Instant::now();
        LAST_SEND_INPUT_ERROR.with(|cell| cell.set(None));
        // 2026-12-14 现场：点按的 UP 若没有真正落到系统键态，修饰键粘住后所有
        // 物理按键都会变成组合键。注入前取基线，注入后异步校验补发（不回加延迟）。
        let (modifier_epoch, modifier_baseline) =
            crate::modifier_insurance::begin_injection_and_capture(&chord);
        let guarded = needs_language_switch_guard(&chord);
        let result = if guarded {
            send_key_tap_guarded_with(
                &chord,
                real_send_input_batch,
                send_neutral_language_guard_tap,
            )
        } else {
            send_key_tap_with(&chord, real_send_input_batch)
        };
        let win32_error = LAST_SEND_INPUT_ERROR.with(Cell::get).unwrap_or(0);
        let expected = chord.keys.len().saturating_mul(2) + usize::from(guarded) * 2;
        // 2026-11-27：完整提交不落盘——每次映射键一次同步打开/写入会占用注入路径。
        // 只有拒收/部分提交才记一行；完整提交是否被目标收到由 `map_inject echo_delta` 判。
        if !matches!(&result, Ok(sent) if *sent == expected) {
            crate::ble::gatt_note(crate::send_input::tap_injection_note(
                &chord,
                expected,
                &result,
                win32_error,
                started.elapsed().as_millis(),
            ));
        }
        crate::modifier_insurance::insure_released_async(
            modifier_baseline,
            modifier_epoch,
            "mapping_chord",
        );
        self.record(result, "SendInput")
    }

    /// Submit the key-down edges of a chord (voice-key hold-to-talk press).
    /// One SendInput call per edge with HOLD_CHORD_EVENT_GAP spacing: voice
    /// rejects zero-gap batched Ctrl+Win chords (evidence/p, 2026-09-04).
    pub fn press(&self, chord: &KeyChord) -> Result<SendInputSnapshot, PlatformError> {
        let events =
            plan_key_down(chord).map_err(|error| PlatformError::SendInput(error.to_string()))?;
        // 按住型生命周期开始：开启新代次，释放后的解粘保险据此让位新按住。
        crate::modifier_insurance::begin_hold(chord);
        let result =
            send_key_edges_spaced_with(&events, HOLD_CHORD_EVENT_GAP, real_send_input_batch);
        if result.is_err() {
            // 按下失败（可能部分注入）：清掉按住态，并把这次失败当作一次
            // "释放后"的保险目标——部分送达的修饰键不能粘住。
            if let Some(epoch) = crate::modifier_insurance::end_hold() {
                crate::modifier_insurance::insure_hold_released_async(chord, epoch, "hold_chord");
            }
        }
        self.record(result, "SendInput key-down")
    }

    /// Submit the key-up edges of a chord in reverse order (voice-key release),
    /// with the same per-event spacing as `press` for symmetric edge timing.
    pub fn release(&self, chord: &KeyChord) -> Result<SendInputSnapshot, PlatformError> {
        // 按住型生命周期结束：只有成对的按住才做释放后校验，仍粘住的修饰键
        // 补发 UP（2026-12-14：语音快捷键/应用切换器的 UP 丢失同样会让键盘
        // 变组合键）。
        let hold_epoch = crate::modifier_insurance::end_hold();
        let result = if needs_language_switch_guard(chord) {
            release_chord_with_language_guard(chord)
        } else {
            let events =
                plan_key_up(chord).map_err(|error| PlatformError::SendInput(error.to_string()))?;
            send_key_edges_spaced_with(&events, HOLD_CHORD_EVENT_GAP, real_send_input_batch)
        };
        if let Some(epoch) = hold_epoch {
            crate::modifier_insurance::insure_hold_released_async(chord, epoch, "hold_chord");
        }
        self.record(result, "SendInput key-up")
    }

    /// 补发单个原生键的 UP 沿（清除按键映射注入前的系统按下态），不触碰
    /// 按住型保险状态。
    pub fn release_key_only(&self, key: KeyCode) -> Result<SendInputSnapshot, PlatformError> {
        let chord = KeyChord { keys: vec![key] };
        let events =
            plan_key_up(&chord).map_err(|error| PlatformError::SendInput(error.to_string()))?;
        let result =
            send_key_edges_spaced_with(&events, HOLD_CHORD_EVENT_GAP, real_send_input_batch);
        self.record(result, "SendInput key-up")
    }

    /// 注入单个 F5 释放沿，清理可能粘在 OS 键态的 F5（2026-09-05 21:08
    /// 实证链路：断连重连场景首个遥控器 F5 D 在武装前泄漏进 OS，若其
    /// UP 沿丢失，OS 认为 F5 持续按下，后续语音和弦全部被语音输入工具按
    /// "三键同按"拒绝）。配对规则保证该 UP 仅在确有泄漏时放行到 OS：
    /// 干净场景（本应用抑制器已吞下全部 F5 DOWN）下它同样被吞，无副作用。
    pub fn release_stuck_f5(&self) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
            KEYEVENTF_KEYUP, VIRTUAL_KEY,
        };
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0x74),
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(KEYEVENTF_KEYUP.0),
                    time: 0,
                    dwExtraInfo: crate::send_input::SAYALL_INJECTED_EXTRA_INFO,
                },
            },
        };
        unsafe {
            let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
        }
    }

    fn record(
        &self,
        result: Result<usize, crate::send_input::SendInputError>,
        operation: &'static str,
    ) -> Result<SendInputSnapshot, PlatformError> {
        let mut snapshot = lock(&self.snapshot);
        match result {
            Ok(events) => {
                snapshot.submitted_batches += 1;
                snapshot.submitted_events += events as u64;
                snapshot.last_error = None;
                Ok(snapshot.clone())
            }
            Err(error) => {
                snapshot.last_error = Some(format!("{operation}：{error}"));
                Err(PlatformError::SendInput(error.to_string()))
            }
        }
    }
}

impl Default for SendInputRuntime {
    fn default() -> Self {
        Self::new()
    }
}

const IME_SWITCH_GUARD_KEY: u16 = 0xFC;
const IME_SWITCH_GUARD_GAP: Duration = Duration::from_millis(20);

fn send_neutral_key_edge(up: bool) -> Result<usize, String> {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(IME_SWITCH_GUARD_KEY),
                wScan: 0,
                dwFlags: if up {
                    KEYBD_EVENT_FLAGS(KEYEVENTF_KEYUP.0)
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: crate::send_input::SAYALL_INJECTED_EXTRA_INFO,
            },
        },
    };
    let sent = unsafe { SendInput(&[input], size_of::<INPUT>() as i32) } as usize;
    if sent == 1 {
        Ok(1)
    } else {
        Err("neutral key rejected".to_owned())
    }
}

fn send_neutral_language_guard_tap() -> Result<usize, String> {
    let down = send_neutral_key_edge(false)?;
    std::thread::sleep(IME_SWITCH_GUARD_GAP);
    let up = send_neutral_key_edge(true)?;
    std::thread::sleep(IME_SWITCH_GUARD_GAP);
    Ok(down + up)
}

fn release_chord_with_language_guard(chord: &KeyChord) -> Result<usize, SendInputError> {
    let plan = plan_guarded_key_up(chord)?;
    let mut first_error: Option<SendInputError> = None;
    let mut sent = 0usize;
    if !plan.main_keys.is_empty() {
        match send_key_edges_spaced_with(
            &plan.main_keys,
            HOLD_CHORD_EVENT_GAP,
            real_send_input_batch,
        ) {
            Ok(count) => {
                sent += count;
                std::thread::sleep(IME_SWITCH_GUARD_GAP);
            }
            Err(error) => first_error = Some(error),
        }
    }
    if first_error.is_none() {
        match send_neutral_language_guard_tap() {
            Ok(count) => sent += count,
            Err(error) => first_error = Some(SendInputError::Backend(error)),
        }
    }
    if !plan.modifier_keys.is_empty() {
        match send_key_edges_spaced_with(
            &plan.modifier_keys,
            HOLD_CHORD_EVENT_GAP,
            real_send_input_batch,
        ) {
            Ok(count) => sent += count,
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(sent),
    }
}

/// 在 Per-Monitor V2 物理坐标上下文里执行一次光标操作，结束后恢复线程上下文。
///
/// 先前上下文必须用 `GetThreadDpiAwarenessContext` 读取：它与“是否未设置过”
/// 无关，永远返回有效句柄；而 `SetThreadDpiAwarenessContext` 的返回值只在失败
/// 时为 NULL，把它当“先前值”会在该线程从未显式设置过上下文时误判失败。
fn with_physical_cursor_context<T>(
    action: impl FnOnce() -> Result<T, SendInputError>,
) -> Result<T, SendInputError> {
    let previous = unsafe { GetThreadDpiAwarenessContext() };
    if previous.0.is_null() {
        return Err(SendInputError::Backend(
            "cannot read thread DPI awareness context".into(),
        ));
    }
    let switched =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if switched.0.is_null() {
        return Err(SendInputError::Backend(
            "cannot establish physical cursor coordinate context".into(),
        ));
    }
    struct DpiGuard(DPI_AWARENESS_CONTEXT);
    impl Drop for DpiGuard {
        fn drop(&mut self) {
            unsafe {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
    let _dpi = DpiGuard(previous);
    action()
}

fn real_send_input_batch(events: &[PlannedKeyEvent]) -> Result<usize, String> {
    let inputs: Vec<_> = events.iter().copied().map(build_input).collect();
    unsafe { SetLastError(WIN32_ERROR(0)) };
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) } as usize;
    let error = unsafe { GetLastError().0 };
    LAST_SEND_INPUT_ERROR.with(|cell| cell.set(Some(error)));
    Ok(sent)
}

fn build_mouse_button_input(kind: MouseClickKind, up: bool) -> INPUT {
    let flags = match (kind, up) {
        (MouseClickKind::Right, false) => MOUSEEVENTF_RIGHTDOWN,
        (MouseClickKind::Right, true) => MOUSEEVENTF_RIGHTUP,
        (MouseClickKind::Middle, false) => MOUSEEVENTF_MIDDLEDOWN,
        (MouseClickKind::Middle, true) => MOUSEEVENTF_MIDDLEUP,
        (_, false) => MOUSEEVENTF_LEFTDOWN,
        (_, true) => MOUSEEVENTF_LEFTUP,
    };
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

fn build_wheel_input(delta: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                mouseData: delta as u32,
                dwFlags: MOUSEEVENTF_WHEEL,
                ..Default::default()
            },
        },
    }
}

fn build_input(event: PlannedKeyEvent) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS::default();
    let (virtual_key, scan_code) =
        if let Some((scan_code, extended)) = event.key.physical_scan_code() {
            flags |= KEYEVENTF_SCANCODE;
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            (VIRTUAL_KEY(0), scan_code)
        } else {
            if event.key.is_extended() {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            (VIRTUAL_KEY(event.key.virtual_key()), 0)
        };
    if event.is_key_up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: virtual_key,
                wScan: scan_code,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: crate::send_input::SAYALL_INJECTED_EXTRA_INFO,
            },
        },
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::send_input::KeyCode;

    #[test]
    fn click_flags_do_not_move_the_pointer_or_send_wheel_events() {
        for (kind, down, up) in [
            (
                MouseClickKind::Left,
                MOUSEEVENTF_LEFTDOWN,
                MOUSEEVENTF_LEFTUP,
            ),
            (
                MouseClickKind::DoubleLeft,
                MOUSEEVENTF_LEFTDOWN,
                MOUSEEVENTF_LEFTUP,
            ),
            (
                MouseClickKind::Right,
                MOUSEEVENTF_RIGHTDOWN,
                MOUSEEVENTF_RIGHTUP,
            ),
            (
                MouseClickKind::Middle,
                MOUSEEVENTF_MIDDLEDOWN,
                MOUSEEVENTF_MIDDLEUP,
            ),
        ] {
            for (released, expected) in [(false, down), (true, up)] {
                let input = build_mouse_button_input(kind, released);
                assert_eq!(input.r#type, INPUT_MOUSE);
                let mouse = unsafe { input.Anonymous.mi };
                assert_eq!(mouse.dwFlags, expected);
                assert_eq!(
                    (
                        mouse.dx,
                        mouse.dy,
                        mouse.mouseData,
                        mouse.time,
                        mouse.dwExtraInfo
                    ),
                    (0, 0, 0, 0, 0)
                );
            }
        }
    }

    #[test]
    fn wheel_input_is_one_signed_notch_without_moving_or_clicking() {
        for direction in [ScrollDirection::Up, ScrollDirection::Down] {
            let input = build_wheel_input(direction.wheel_delta());
            assert_eq!(input.r#type, INPUT_MOUSE);
            let mouse = unsafe { input.Anonymous.mi };
            assert_eq!(mouse.mouseData as i32, direction.wheel_delta());
            assert_eq!(mouse.dwFlags, MOUSEEVENTF_WHEEL);
            assert_eq!(
                (mouse.dx, mouse.dy, mouse.time, mouse.dwExtraInfo),
                (0, 0, 0, 0)
            );
        }
    }

    #[test]
    fn right_control_uses_extended_physical_scan_code() {
        let input = build_input(PlannedKeyEvent {
            key: KeyCode::RightControl,
            is_key_up: true,
        });
        let keyboard = unsafe { input.Anonymous.ki };
        assert_eq!(keyboard.wVk.0, 0);
        assert_eq!(keyboard.wScan, 0x1D);
        assert!(keyboard.dwFlags.contains(KEYEVENTF_SCANCODE));
        assert!(keyboard.dwFlags.contains(KEYEVENTF_EXTENDEDKEY));
        assert!(keyboard.dwFlags.contains(KEYEVENTF_KEYUP));
    }

    #[test]
    fn right_alt_down_uses_extended_scan_code_without_key_up_flag() {
        let input = build_input(PlannedKeyEvent {
            key: KeyCode::RightAlt,
            is_key_up: false,
        });
        let keyboard = unsafe { input.Anonymous.ki };
        assert_eq!(keyboard.wVk.0, 0);
        assert_eq!(keyboard.wScan, 0x38);
        assert!(keyboard.dwFlags.contains(KEYEVENTF_SCANCODE));
        assert!(keyboard.dwFlags.contains(KEYEVENTF_EXTENDEDKEY));
        assert!(!keyboard.dwFlags.contains(KEYEVENTF_KEYUP));
    }
}
