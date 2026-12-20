//! iPhone 触控板指针注入与光标光圈（2026-12-08，`pointerEventsV1`）。
//!
//! iOS 端已经把手指位移乘过 1.8；本模块只消费相对位移，不再放大。移动使用
//! `SendInput` 的相对事件（`MOUSEEVENTF_MOVE`），不使用 `SetCursorPos`：相对事件
//! 不依赖多显示器坐标与 DPI 换算，且与用户当前鼠标设置保持一致。
//!
//! 三条硬边界：
//!
//! - 左键按下/抬起严格成对。断连、停止、锁屏、睡眠、显示变化和退出都必须释放；
//!   释放失败保留 `needs_release`，下一次事件先补释放，绝不继续拖动。
//! - 指针状态按会话 generation 隔离。旧会话的迟到事件不能移动当前光标。
//! - 光圈是独立的置顶、透明、点击穿透窗口；不抢焦点、不进任务栏。渲染按
//!   Per-Monitor DPI 计算，视觉规格与 Mac 的 `SiriRemoteCursorFeedbackController`
//!   相同：基准直径 36pt、外环 7pt/0.22、内环 2pt/0.9、速度 2–70 → 1.0–2.2
//!   （smoothstep）。
//!
//! 纯状态机与光圈几何在任意平台可单测；Windows 注入与分层窗口只在 `cfg(windows)`
//! 下编译。

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// 单次事件允许的位移上限。真实手指位移远小于此值；超出视为异常输入。
pub const MAX_DELTA: f64 = 4096.0;

/// 协议滚动像素换算成系统滚轮刻度的基准：40 像素折合一行（120 单位）。
pub const SCROLL_PIXELS_PER_LINE: f64 = 40.0;
/// Windows 标准滚轮刻度。
pub const WHEEL_DELTA_UNITS: f64 = 120.0;

/// 光圈基准直径（Mac 规格为 36pt）。
pub const BASE_DIAMETER_POINTS: f32 = 36.0;
/// 1pt = 1/72 英寸；Windows 逻辑单位 1/96 英寸。
pub const POINTS_TO_DIP: f32 = 96.0 / 72.0;
/// 36pt 换算到 Windows DIP。
pub const BASE_DIAMETER_DIP: f32 = BASE_DIAMETER_POINTS * POINTS_TO_DIP;
/// 外环宽度（7pt）。
pub const OUTER_RING_DIP: f32 = 7.0 * POINTS_TO_DIP;
/// 内环宽度（2pt）。
pub const INNER_RING_DIP: f32 = 2.0 * POINTS_TO_DIP;
/// 外环透明度（Mac 规格）。
pub const OUTER_RING_ALPHA: f32 = 0.22;
/// 内环透明度（Mac 规格）。
pub const INNER_RING_ALPHA: f32 = 0.9;
/// 光圈周围的透明留白。
pub const HALO_PADDING_DIP: f32 = 3.0;
/// 未按下时停止移动后的收起延迟。
pub const HIDE_DELAY: Duration = Duration::from_millis(240);
/// 光圈中心相对光标热点的偏移（DIP）：Mac 以光标箭头主体中心为圆心。
pub const CURSOR_BODY_OFFSET_DIP: (f32, f32) = (9.0, 12.0);
/// 系统强调色读取失败时的默认值（Windows 11 默认蓝）。
pub const DEFAULT_ACCENT: (u8, u8, u8) = (0x00, 0x78, 0xD4);

/// 速度反馈的输入下限。
pub const MIN_FEEDBACK_SPEED: f64 = 2.0;
/// 速度反馈的输入上限。
pub const MAX_FEEDBACK_SPEED: f64 = 72.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerButton {
    Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerPhase {
    Press,
    Release,
}

/// 指针事件：相对移动、左键与滚动。滚动由协议像素换算成系统滚轮刻度。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerEvent {
    Move {
        dx: f64,
        dy: f64,
    },
    Button {
        button: PointerButton,
        phase: PointerPhase,
    },
    Scroll {
        dx: f64,
        dy: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerOutcome {
    /// 事件已提交给系统。
    Applied,
    /// 旧 generation、非法数值或重复的无效事件；不改变系统状态。
    Ignored,
    /// 注入失败；调用方可以据此记录一次失败。
    Unavailable,
}

/// 系统注入能力。真实实现是 `SendInput`；测试用记录型替身。
pub trait PointerSink {
    fn move_by(&self, dx: i32, dy: i32) -> bool;
    fn left_button(&self, down: bool) -> bool;
    /// `dx` / `dy` 是系统滚轮单位（120 的整数倍），正值为向上或向右。
    fn scroll(&self, dx: i32, dy: i32) -> bool;
}

/// 指针会话状态机。时间与系统副作用都由调用方注入，便于跨平台单测。
#[derive(Debug, Default)]
pub struct PointerStateMachine {
    next_generation: u64,
    active_generation: u64,
    pressed: bool,
    needs_release: bool,
    residual_x: f64,
    residual_y: f64,
    scroll_residual_x: f64,
    scroll_residual_y: f64,
}

impl PointerStateMachine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active_generation(&self) -> u64 {
        self.active_generation
    }

    pub fn is_pressed(&self) -> bool {
        self.pressed
    }

    pub fn needs_release(&self) -> bool {
        self.needs_release
    }

    /// 开始新一代会话。上一代若仍按住，先补一次释放；释放失败时保留
    /// `needs_release`，新会话的第一个事件会再次尝试。
    pub fn begin(&mut self, sink: &dyn PointerSink) -> u64 {
        if self.active_generation != 0 || self.pressed || self.needs_release {
            let _ = self.release(sink);
        }
        self.active_generation = 0;
        self.residual_x = 0.0;
        self.residual_y = 0.0;
        self.scroll_residual_x = 0.0;
        self.scroll_residual_y = 0.0;
        self.next_generation = self.next_generation.wrapping_add(1).max(1);
        self.active_generation = self.next_generation;
        self.active_generation
    }

    pub fn handle(
        &mut self,
        generation: u64,
        event: PointerEvent,
        sink: &dyn PointerSink,
    ) -> PointerOutcome {
        if generation == 0 || generation != self.active_generation {
            return PointerOutcome::Ignored;
        }
        // 上一轮的抬起没有提交成功：先补抬起，再处理新事件。
        if self.needs_release && !self.release(sink) {
            return PointerOutcome::Unavailable;
        }
        match event {
            PointerEvent::Move { dx, dy } => self.move_by(dx, dy, sink),
            PointerEvent::Scroll { dx, dy } => self.scroll_by(dx, dy, sink),
            PointerEvent::Button { button, phase } => match (button, phase) {
                (PointerButton::Left, PointerPhase::Press) => self.press(sink),
                (PointerButton::Left, PointerPhase::Release) => {
                    if self.pressed || self.needs_release {
                        if self.release(sink) {
                            PointerOutcome::Applied
                        } else {
                            PointerOutcome::Unavailable
                        }
                    } else {
                        PointerOutcome::Applied
                    }
                }
            },
        }
    }

    /// 会话结束。generation 不匹配时直接忽略，避免旧连接释放新会话。
    pub fn end(&mut self, generation: u64, sink: &dyn PointerSink) -> PointerOutcome {
        if generation == 0 || generation != self.active_generation {
            return PointerOutcome::Ignored;
        }
        self.active_generation = 0;
        self.residual_x = 0.0;
        self.residual_y = 0.0;
        self.scroll_residual_x = 0.0;
        self.scroll_residual_y = 0.0;
        if self.release(sink) {
            PointerOutcome::Applied
        } else {
            PointerOutcome::Unavailable
        }
    }

    /// 只释放残留的按下，不结束会话：锁屏/睡眠/显示变化恢复后，同一 phone
    /// 会话仍可继续驱动指针。
    pub fn release_pressed(&mut self, sink: &dyn PointerSink) -> bool {
        self.release(sink)
    }

    /// 系统级收尾（停止监听、退出）。释放后主动作废旧会话，任何在途事件
    /// 都会被丢弃。
    pub fn release_all(&mut self, sink: &dyn PointerSink) -> bool {
        self.active_generation = 0;
        self.residual_x = 0.0;
        self.residual_y = 0.0;
        self.scroll_residual_x = 0.0;
        self.scroll_residual_y = 0.0;
        self.release(sink)
    }

    fn move_by(&mut self, dx: f64, dy: f64, sink: &dyn PointerSink) -> PointerOutcome {
        if !dx.is_finite() || !dy.is_finite() || dx.abs() > MAX_DELTA || dy.abs() > MAX_DELTA {
            return PointerOutcome::Ignored;
        }
        self.residual_x += dx;
        self.residual_y += dy;
        let step_x = self.residual_x.trunc();
        let step_y = self.residual_y.trunc();
        self.residual_x -= step_x;
        self.residual_y -= step_y;
        let step_x = step_x as i32;
        let step_y = step_y as i32;
        if step_x == 0 && step_y == 0 {
            // 亚像素位移留在余量里，但反馈仍算已应用：光圈要跟手。
            return PointerOutcome::Applied;
        }
        if sink.move_by(step_x, step_y) {
            PointerOutcome::Applied
        } else {
            PointerOutcome::Unavailable
        }
    }

    fn scroll_by(&mut self, dx: f64, dy: f64, sink: &dyn PointerSink) -> PointerOutcome {
        if !dx.is_finite() || !dy.is_finite() || dx.abs() > MAX_DELTA || dy.abs() > MAX_DELTA {
            return PointerOutcome::Ignored;
        }
        let scale = WHEEL_DELTA_UNITS / SCROLL_PIXELS_PER_LINE;
        self.scroll_residual_x += dx * scale;
        self.scroll_residual_y += dy * scale;
        let steps_x = (self.scroll_residual_x / WHEEL_DELTA_UNITS).trunc();
        let steps_y = (self.scroll_residual_y / WHEEL_DELTA_UNITS).trunc();
        self.scroll_residual_x -= steps_x * WHEEL_DELTA_UNITS;
        self.scroll_residual_y -= steps_y * WHEEL_DELTA_UNITS;
        let wheel_x = (steps_x * WHEEL_DELTA_UNITS) as i32;
        let wheel_y = (steps_y * WHEEL_DELTA_UNITS) as i32;
        if wheel_x == 0 && wheel_y == 0 {
            // 不足一行的滚动留在余量里，下一次事件继续累计。
            return PointerOutcome::Applied;
        }
        if sink.scroll(wheel_x, wheel_y) {
            PointerOutcome::Applied
        } else {
            PointerOutcome::Unavailable
        }
    }

    fn press(&mut self, sink: &dyn PointerSink) -> PointerOutcome {
        if self.pressed {
            return PointerOutcome::Applied;
        }
        if sink.left_button(true) {
            self.pressed = true;
            self.needs_release = false;
            PointerOutcome::Applied
        } else {
            // 单事件按下没有提交成功：系统里没有按下的键，不能再补一次抬起。
            self.pressed = false;
            self.needs_release = false;
            PointerOutcome::Unavailable
        }
    }

    fn release(&mut self, sink: &dyn PointerSink) -> bool {
        if !self.pressed && !self.needs_release {
            return true;
        }
        if sink.left_button(false) {
            self.pressed = false;
            self.needs_release = false;
            true
        } else {
            // 抬起没有提交成功时不能假装已经松开；下一次事件先补释放。
            self.pressed = true;
            self.needs_release = true;
            false
        }
    }
}

/// 把一次移动的欧氏距离映射成光圈速度；与 Mac `showPhonePointer` 相同。
pub fn feedback_speed(dx: f64, dy: f64) -> f64 {
    dx.hypot(dy).clamp(MIN_FEEDBACK_SPEED, MAX_FEEDBACK_SPEED)
}

/// 速度 2–70 映射到 1.0–2.2，smoothstep；超过 70 饱和在 2.2。
pub fn indicator_scale(speed: f64) -> f32 {
    let normalized = ((speed - 2.0) / 70.0).clamp(0.0, 1.0);
    let smooth = normalized * normalized * (3.0 - 2.0 * normalized);
    1.0 + smooth as f32 * 1.2
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HaloSpec {
    /// 分层窗口的物理像素边长。
    pub size: u32,
    /// 圆环直径（物理像素）。
    pub ring_diameter: f32,
    /// 外环线宽（物理像素）。
    pub outer_width: f32,
    /// 内环线宽（物理像素）。
    pub inner_width: f32,
    /// 圆环中心相对光标热点的物理像素偏移。
    pub center_offset: (i32, i32),
}

/// 按目标显示器 DPI 与速度缩放计算光圈几何。
pub fn halo_spec(dpi: u32, scale: f32) -> HaloSpec {
    let dpi = dpi.max(48) as f32;
    let dpi_scale = dpi / 96.0;
    let scale = scale.clamp(1.0, 2.2);
    let ring_diameter = BASE_DIAMETER_DIP * scale * dpi_scale;
    let outer_width = OUTER_RING_DIP * dpi_scale;
    let inner_width = INNER_RING_DIP * dpi_scale;
    let padding = HALO_PADDING_DIP * dpi_scale * 2.0;
    let size = (ring_diameter + outer_width + padding).ceil().max(1.0) as u32;
    HaloSpec {
        size,
        ring_diameter,
        outer_width,
        inner_width,
        center_offset: (
            (CURSOR_BODY_OFFSET_DIP.0 * dpi_scale).round() as i32,
            (CURSOR_BODY_OFFSET_DIP.1 * dpi_scale).round() as i32,
        ),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HaloBitmap {
    pub width: u32,
    pub height: u32,
    /// 自上而下的 premultiplied BGRA，直接交给 `UpdateLayeredWindow`。
    pub pixels: Vec<u8>,
}

/// 渲染双环光圈。所有像素预先乘 alpha；圆环之外保持全透明。
pub fn render_halo(spec: HaloSpec, accent: (u8, u8, u8)) -> HaloBitmap {
    let width = spec.size;
    let height = spec.size;
    let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
    let center = (width as f32 / 2.0, height as f32 / 2.0);
    let radius = spec.ring_diameter / 2.0;
    let outer_half = spec.outer_width / 2.0;
    let inner_half = spec.inner_width / 2.0;
    for y in 0..height {
        for x in 0..width {
            let dx = x as f32 + 0.5 - center.0;
            let dy = y as f32 + 0.5 - center.1;
            let distance = (dx * dx + dy * dy).sqrt();
            let outer = OUTER_RING_ALPHA * coverage(distance, radius, outer_half);
            let inner = INNER_RING_ALPHA * coverage(distance, radius, inner_half);
            let alpha = outer + inner * (1.0 - outer);
            if alpha <= 0.0 {
                continue;
            }
            let alpha = alpha.min(1.0);
            let offset = ((y as usize) * (width as usize) + (x as usize)) * 4;
            pixels[offset] = (f32::from(accent.2) * alpha).round() as u8;
            pixels[offset + 1] = (f32::from(accent.1) * alpha).round() as u8;
            pixels[offset + 2] = (f32::from(accent.0) * alpha).round() as u8;
            pixels[offset + 3] = (alpha * 255.0).round() as u8;
        }
    }
    HaloBitmap {
        width,
        height,
        pixels,
    }
}

fn coverage(distance: f32, radius: f32, half_width: f32) -> f32 {
    let edge = (distance - radius).abs();
    (half_width + 0.5 - edge).clamp(0.0, 1.0)
}

fn pack_accent(color: (u8, u8, u8)) -> u32 {
    (u32::from(color.0) << 16) | (u32::from(color.1) << 8) | u32::from(color.2)
}

fn unpack_accent(value: u32) -> (u8, u8, u8) {
    (
        ((value >> 16) & 0xff) as u8,
        ((value >> 8) & 0xff) as u8,
        (value & 0xff) as u8,
    )
}

/// 公开给私有构建的指针运行时。注入、光圈和系统生命周期都在这里收口。
pub struct PhonePointerRuntime {
    state: Mutex<PointerStateMachine>,
    sink: PlatformSink,
    overlay: HaloOverlay,
    accent: AtomicU32,
    failure_logged: AtomicBool,
}

impl PhonePointerRuntime {
    pub fn new() -> Arc<Self> {
        let runtime = Arc::new(Self {
            state: Mutex::new(PointerStateMachine::new()),
            sink: PlatformSink::new(),
            overlay: HaloOverlay::new(),
            accent: AtomicU32::new(pack_accent(DEFAULT_ACCENT)),
            failure_logged: AtomicBool::new(false),
        });
        {
            let weak = Arc::downgrade(&runtime);
            runtime.overlay.set_system_release(Arc::new(move |reason| {
                if let Some(runtime) = weak.upgrade() {
                    runtime.release_pressed(reason);
                }
            }));
        }
        runtime
    }

    pub fn set_accent_color(&self, r: u8, g: u8, b: u8) {
        self.accent.store(pack_accent((r, g, b)), Ordering::SeqCst);
    }

    pub fn accent_color(&self) -> (u8, u8, u8) {
        unpack_accent(self.accent.load(Ordering::SeqCst))
    }

    pub fn begin_session(&self) -> u64 {
        let generation = {
            let mut state = lock(&self.state);
            state.begin(&self.sink)
        };
        self.failure_logged.store(false, Ordering::SeqCst);
        self.overlay.hide("session_start");
        note(format!(
            "phone_pointer action=session phase=started terminal_result=ok generation={generation}"
        ));
        generation
    }

    pub fn handle(&self, generation: u64, event: PointerEvent) -> PointerOutcome {
        let (outcome, pressed) = {
            let mut state = lock(&self.state);
            let outcome = state.handle(generation, event, &self.sink);
            (outcome, state.is_pressed())
        };
        match outcome {
            PointerOutcome::Applied => match event {
                PointerEvent::Move { dx, dy } => {
                    self.overlay.show(
                        indicator_scale(feedback_speed(dx, dy)),
                        pressed,
                        self.accent_color(),
                    );
                }
                PointerEvent::Button {
                    phase: PointerPhase::Press,
                    ..
                } => self.overlay.show(1.0, true, self.accent_color()),
                PointerEvent::Button {
                    phase: PointerPhase::Release,
                    ..
                } => self.overlay.hide("pointer_release"),
                PointerEvent::Scroll { .. } => {}
            },
            PointerOutcome::Unavailable => {
                self.overlay.hide("pointer_unavailable");
                self.log_failure_once("inject_failed");
            }
            PointerOutcome::Ignored => {}
        }
        outcome
    }

    pub fn end_session(&self, generation: u64, reason: &'static str) {
        let outcome = {
            let mut state = lock(&self.state);
            state.end(generation, &self.sink)
        };
        if outcome == PointerOutcome::Ignored {
            // 旧连接的收尾不能隐藏或释放新会话的光标与左键。
            note(format!(
                "phone_pointer action=session phase=completed terminal_result=stale generation={generation} reason={reason}"
            ));
            return;
        }
        self.overlay.hide(reason);
        note(format!(
            "phone_pointer action=session phase=completed terminal_result={} generation={generation} reason={reason}",
            if outcome == PointerOutcome::Unavailable {
                "release_pending"
            } else {
                "ok"
            }
        ));
    }

    /// 锁屏、睡眠、显示变化：只释放按住状态，保留当前 generation。
    pub fn release_pressed(&self, reason: &'static str) {
        let released = {
            let mut state = lock(&self.state);
            state.release_pressed(&self.sink)
        };
        self.overlay.hide(reason);
        if !released {
            self.log_failure_once("release_pending");
        }
        note(format!(
            "phone_pointer action=release reason={reason} terminal_result={}",
            if released { "ok" } else { "pending" }
        ));
    }

    /// 停止监听或关闭通道：释放并作废当前 generation。
    pub fn reset_session(&self, reason: &'static str) {
        let released = {
            let mut state = lock(&self.state);
            state.release_all(&self.sink)
        };
        self.overlay.hide(reason);
        if !released {
            self.log_failure_once("release_pending");
        }
        note(format!(
            "phone_pointer action=release reason={reason} terminal_result={}",
            if released { "ok" } else { "pending" }
        ));
    }

    pub fn shutdown(&self) {
        self.reset_session("app_exit");
        self.overlay.shutdown();
    }

    fn log_failure_once(&self, reason: &str) {
        if self.failure_logged.swap(true, Ordering::SeqCst) {
            return;
        }
        note(format!(
            "phone_pointer action=inject phase=completed terminal_result=failed reason={reason} retryable=true"
        ));
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn note(line: String) {
    crate::gatt_note(line);
}

// ---------------------------------------------------------------------------
// 平台实现
// ---------------------------------------------------------------------------

#[cfg(not(windows))]
struct UnsupportedPointerSink;

#[cfg(not(windows))]
impl UnsupportedPointerSink {
    fn new() -> Self {
        Self
    }
}

#[cfg(not(windows))]
impl PointerSink for UnsupportedPointerSink {
    fn move_by(&self, _dx: i32, _dy: i32) -> bool {
        false
    }

    fn left_button(&self, _down: bool) -> bool {
        false
    }

    fn scroll(&self, _dx: i32, _dy: i32) -> bool {
        false
    }
}

#[cfg(not(windows))]
type PlatformSink = UnsupportedPointerSink;

#[cfg(not(windows))]
#[derive(Default)]
struct HaloOverlay;

#[cfg(not(windows))]
impl HaloOverlay {
    fn new() -> Self {
        Self
    }

    fn set_system_release(&self, _callback: Arc<dyn Fn(&'static str) + Send + Sync>) {}

    fn show(&self, _scale: f32, _pressed: bool, _accent: (u8, u8, u8)) {}

    fn hide(&self, _reason: &'static str) {}

    fn shutdown(&self) {}
}

#[cfg(windows)]
mod windows_impl {
    use super::{halo_spec, lock, note, render_halo, PointerSink, HIDE_DELAY};
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
    use std::sync::{Arc, Mutex};
    use std::thread::{self, JoinHandle};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, SetLastError, COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT,
        SIZE, WAIT_OBJECT_0, WAIT_TIMEOUT, WIN32_ERROR, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, MonitorFromPoint,
        SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, HMONITOR, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::Power::{
        PowerRegisterSuspendResumeNotification, PowerUnregisterSuspendResumeNotification,
        HPOWERNOTIFY,
    };
    use windows::Win32::System::RemoteDesktop::{
        WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
    };
    use windows::Win32::System::Threading::{CreateEventW, SetEvent, INFINITE};
    use windows::Win32::UI::HiDpi::GetDpiForMonitor;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN,
        MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_WHEEL, MOUSEINPUT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetWindowLongPtrW,
        KillTimer, MsgWaitForMultipleObjects, PeekMessageW, PostQuitMessage, RegisterClassExW,
        SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
        UpdateLayeredWindow, DEVICE_NOTIFY_WINDOW_HANDLE, GWLP_USERDATA, MSG, PBT_APMSUSPEND,
        PM_REMOVE, QS_ALLINPUT, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WINDOW_EX_STYLE,
        WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ENDSESSION, WM_NCDESTROY, WM_POWERBROADCAST, WM_QUIT,
        WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WTS_SESSION_LOCK,
        WTS_SESSION_LOGOFF,
    };

    const CLASS_NAME: PCWSTR = w!("SayAllPhonePointerHalo");
    const HIDE_TIMER: usize = 1;

    /// `SendInput` 相对移动与左键注入。
    pub(super) struct SendInputPointerSink;

    impl SendInputPointerSink {
        pub(super) fn new() -> Self {
            Self
        }

        fn submit(&self, input: INPUT, operation: &'static str) -> bool {
            unsafe {
                SetLastError(WIN32_ERROR(0));
                let sent = SendInput(&[input], size_of::<INPUT>() as i32);
                let error = GetLastError().0;
                if sent == 1 {
                    return true;
                }
                note(format!(
                    "phone_pointer action={operation} phase=completed terminal_result=failed error_domain=send_input error_code={} retryable=true uipi={}",
                    if error == 0 { "short_submit" } else { "win32_error" },
                    if error == 5 { "blocked" } else { "unknown" }
                ));
                false
            }
        }
    }

    impl PointerSink for SendInputPointerSink {
        fn move_by(&self, dx: i32, dy: i32) -> bool {
            if dx == 0 && dy == 0 {
                return true;
            }
            self.submit(
                INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx,
                            dy,
                            dwFlags: MOUSEEVENTF_MOVE,
                            ..Default::default()
                        },
                    },
                },
                "move",
            )
        }

        fn left_button(&self, down: bool) -> bool {
            self.submit(
                INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dwFlags: if down {
                                MOUSEEVENTF_LEFTDOWN
                            } else {
                                MOUSEEVENTF_LEFTUP
                            },
                            ..Default::default()
                        },
                    },
                },
                if down {
                    "button_press"
                } else {
                    "button_release"
                },
            )
        }

        fn scroll(&self, dx: i32, dy: i32) -> bool {
            let mut succeeded = true;
            if dy != 0 {
                succeeded &= self.submit(
                    INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                mouseData: dy as u32,
                                dwFlags: MOUSEEVENTF_WHEEL,
                                ..Default::default()
                            },
                        },
                    },
                    "scroll_vertical",
                );
            }
            if dx != 0 {
                succeeded &= self.submit(
                    INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                mouseData: dx as u32,
                                dwFlags: MOUSEEVENTF_HWHEEL,
                                ..Default::default()
                            },
                        },
                    },
                    "scroll_horizontal",
                );
            }
            succeeded
        }
    }

    enum OverlayCommand {
        Show {
            scale: f32,
            pressed: bool,
            accent: (u8, u8, u8),
        },
        Hide,
        Shutdown,
    }

    type SystemRelease = Arc<dyn Fn(&'static str) + Send + Sync>;

    struct OverlaySender {
        commands: Sender<OverlayCommand>,
        wake: usize,
    }

    fn wake_handle(wake: usize) -> HANDLE {
        HANDLE(wake as *mut c_void)
    }

    pub(super) struct HaloOverlay {
        sender: Mutex<Option<OverlaySender>>,
        thread: Mutex<Option<JoinHandle<()>>>,
        release: Mutex<Option<SystemRelease>>,
        start: Mutex<()>,
        failed: AtomicBool,
        stopping: AtomicBool,
    }

    impl Drop for HaloOverlay {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    impl HaloOverlay {
        pub(super) fn new() -> Self {
            Self {
                sender: Mutex::new(None),
                thread: Mutex::new(None),
                release: Mutex::new(None),
                start: Mutex::new(()),
                failed: AtomicBool::new(false),
                stopping: AtomicBool::new(false),
            }
        }

        pub(super) fn set_system_release(&self, callback: Arc<dyn Fn(&'static str) + Send + Sync>) {
            *lock(&self.release) = Some(callback);
        }

        pub(super) fn show(&self, scale: f32, pressed: bool, accent: (u8, u8, u8)) {
            self.send(OverlayCommand::Show {
                scale,
                pressed,
                accent,
            });
        }

        pub(super) fn hide(&self, _reason: &'static str) {
            // 从未显示过就不创建光圈线程：普通会话结束不应留下空窗口或后台线程。
            self.send_existing(OverlayCommand::Hide);
        }

        pub(super) fn shutdown(&self) {
            self.stopping.store(true, Ordering::SeqCst);
            let sender = lock(&self.sender).take();
            if let Some(sender) = sender.as_ref() {
                let _ = sender.commands.send(OverlayCommand::Shutdown);
                unsafe {
                    let _ = SetEvent(wake_handle(sender.wake));
                }
            }
            if let Some(thread) = lock(&self.thread).take() {
                let _ = thread.join();
            }
            if let Some(sender) = sender.as_ref() {
                // 事件句柄由宿主持有，必须等线程退出后再关闭，避免迟到 SetEvent 命中复用句柄。
                unsafe {
                    let _ = CloseHandle(wake_handle(sender.wake));
                }
            }
        }

        fn send(&self, command: OverlayCommand) {
            self.ensure_started();
            self.send_existing(command);
        }

        fn send_existing(&self, command: OverlayCommand) {
            let sender = lock(&self.sender);
            if let Some(sender) = sender.as_ref() {
                if sender.commands.send(command).is_ok() {
                    unsafe {
                        let _ = SetEvent(wake_handle(sender.wake));
                    }
                } else {
                    self.failed.store(true, Ordering::SeqCst);
                }
            }
        }

        fn ensure_started(&self) {
            let _start = lock(&self.start);
            if self.failed.load(Ordering::SeqCst) || self.stopping.load(Ordering::SeqCst) {
                return;
            }
            {
                let sender = lock(&self.sender);
                if sender.is_some() {
                    return;
                }
            }
            let release = lock(&self.release).clone();
            let Some(release) = release else {
                return;
            };
            let wake = match unsafe { CreateEventW(None, false, false, None) } {
                Ok(event) => event.0 as usize,
                Err(error) => {
                    self.failed.store(true, Ordering::SeqCst);
                    note(format!(
                        "phone_pointer action=halo_create phase=completed terminal_result=failed error_domain=windows error_code=event_failed retryable=false detail={error}"
                    ));
                    return;
                }
            };
            let (commands, receiver) = mpsc::channel();
            let thread = match thread::Builder::new()
                .name("sayall-pointer-halo".to_owned())
                .spawn(move || run_overlay(receiver, wake, release))
            {
                Ok(thread) => thread,
                Err(error) => {
                    self.failed.store(true, Ordering::SeqCst);
                    unsafe {
                        let _ = CloseHandle(wake_handle(wake));
                    }
                    note(format!(
                        "phone_pointer action=halo_create phase=completed terminal_result=failed error_domain=thread error_code=spawn_failed retryable=false detail={error}"
                    ));
                    return;
                }
            };
            if self.stopping.load(Ordering::SeqCst) {
                let _ = commands.send(OverlayCommand::Shutdown);
                unsafe {
                    let _ = SetEvent(wake_handle(wake));
                }
                let _ = thread.join();
                unsafe {
                    let _ = CloseHandle(wake_handle(wake));
                }
                return;
            }
            *lock(&self.sender) = Some(OverlaySender { commands, wake });
            *lock(&self.thread) = Some(thread);
        }
    }

    struct Painter {
        dc: HDC,
        bitmap: HBITMAP,
        bits: *mut u8,
        width: i32,
        height: i32,
    }

    impl Painter {
        fn empty() -> Self {
            Self {
                dc: HDC::default(),
                bitmap: HBITMAP::default(),
                bits: std::ptr::null_mut(),
                width: 0,
                height: 0,
            }
        }

        fn ensure_size(&mut self, size: u32) -> bool {
            let size = size.max(1) as i32;
            if self.width == size && self.height == size && !self.bits.is_null() {
                return true;
            }
            self.release();
            let dc = unsafe { CreateCompatibleDC(None) };
            if dc.is_invalid() {
                return false;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size,
                    biHeight: -size,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = match unsafe {
                CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)
            } {
                Ok(bitmap) => bitmap,
                Err(_) => {
                    unsafe {
                        let _ = DeleteDC(dc);
                    }
                    return false;
                }
            };
            unsafe {
                SelectObject(dc, HGDIOBJ(bitmap.0));
            }
            self.dc = dc;
            self.bitmap = bitmap;
            self.bits = bits.cast::<u8>();
            self.width = size;
            self.height = size;
            true
        }

        fn pixels(&mut self) -> &mut [u8] {
            let len = (self.width as usize) * (self.height as usize) * 4;
            unsafe { std::slice::from_raw_parts_mut(self.bits, len) }
        }

        fn release(&mut self) {
            unsafe {
                // 先删 DC 解除位图选中状态，再删位图；反序会让 DeleteObject 失败并泄漏 GDI。
                if !self.dc.is_invalid() {
                    let _ = DeleteDC(self.dc);
                }
                if !self.bitmap.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
                }
            }
            self.bitmap = HBITMAP::default();
            self.dc = HDC::default();
            self.bits = std::ptr::null_mut();
            self.width = 0;
            self.height = 0;
        }
    }

    impl Drop for Painter {
        fn drop(&mut self) {
            self.release();
        }
    }

    struct OverlayContext {
        release: SystemRelease,
        painter: Painter,
        failure_logged: bool,
    }

    fn run_overlay(receiver: Receiver<OverlayCommand>, wake: usize, release: SystemRelease) {
        unsafe {
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(window_proc),
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            if RegisterClassExW(&class) == 0 {
                note(
                    "phone_pointer action=halo_create phase=completed terminal_result=failed error_domain=windows error_code=register_class_failed retryable=false"
                        .to_owned(),
                );
                return;
            }
            let hwnd = match CreateWindowExW(
                WINDOW_EX_STYLE(
                    WS_EX_LAYERED.0
                        | WS_EX_TRANSPARENT.0
                        | WS_EX_NOACTIVATE.0
                        | WS_EX_TOOLWINDOW.0
                        | WS_EX_TOPMOST.0,
                ),
                CLASS_NAME,
                w!(""),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            ) {
                Ok(hwnd) => hwnd,
                Err(_) => {
                    note(
                        "phone_pointer action=halo_create phase=completed terminal_result=failed error_domain=windows error_code=create_window_failed retryable=false"
                            .to_owned(),
                    );
                    return;
                }
            };
            let context = Box::new(OverlayContext {
                release,
                painter: Painter::empty(),
                failure_logged: false,
            });
            let context_ptr = Box::into_raw(context);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, context_ptr as isize);
            if WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION).is_err() {
                note(
                    "phone_pointer action=lock_watch phase=completed terminal_result=failed error_domain=windows error_code=register_failed retryable=false"
                        .to_owned(),
                );
            }
            let mut power_registration: *mut c_void = std::ptr::null_mut();
            let power_registered = PowerRegisterSuspendResumeNotification(
                DEVICE_NOTIFY_WINDOW_HANDLE,
                HANDLE(hwnd.0),
                &mut power_registration,
            )
            .0 == 0;
            if !power_registered {
                note(
                    "phone_pointer action=suspend_watch phase=completed terminal_result=failed error_domain=windows error_code=register_failed retryable=false"
                        .to_owned(),
                );
            }

            let mut message = MSG::default();
            'outer: loop {
                let wait = MsgWaitForMultipleObjects(
                    Some(&[wake_handle(wake)]),
                    false,
                    INFINITE,
                    QS_ALLINPUT,
                );
                if wait == WAIT_OBJECT_0 {
                    loop {
                        match receiver.try_recv() {
                            Ok(OverlayCommand::Show {
                                scale,
                                pressed,
                                accent,
                            }) => {
                                let shown = show_halo(hwnd, context_ptr, scale, pressed, accent);
                                if !shown {
                                    let context = &mut *context_ptr;
                                    if !context.failure_logged {
                                        context.failure_logged = true;
                                        note(
                                            "phone_pointer action=halo phase=completed terminal_result=failed error_domain=windows error_code=render_failed retryable=true"
                                                .to_owned(),
                                        );
                                    }
                                }
                                if shown && !pressed {
                                    let _ = SetTimer(
                                        Some(hwnd),
                                        HIDE_TIMER,
                                        HIDE_DELAY.as_millis() as u32,
                                        None,
                                    );
                                }
                            }
                            Ok(OverlayCommand::Hide) => hide_halo(hwnd, context_ptr),
                            Ok(OverlayCommand::Shutdown) => break 'outer,
                            Err(TryRecvError::Empty) => break,
                            Err(TryRecvError::Disconnected) => break 'outer,
                        }
                    }
                } else if wait == WAIT_TIMEOUT {
                    continue;
                } else if wait.0 == WAIT_OBJECT_0.0 + 1 {
                    while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).0 != 0 {
                        if message.message == WM_QUIT {
                            break 'outer;
                        }
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                } else {
                    break;
                }
            }
            let _ = KillTimer(Some(hwnd), HIDE_TIMER);
            let _ = WTSUnRegisterSessionNotification(hwnd);
            if power_registered {
                let _ = PowerUnregisterSuspendResumeNotification(HPOWERNOTIFY(
                    power_registration as isize,
                ));
            }
            let _ = DestroyWindow(hwnd);
        }
    }

    fn show_halo(
        hwnd: HWND,
        context_ptr: *mut OverlayContext,
        scale: f32,
        pressed: bool,
        accent: (u8, u8, u8),
    ) -> bool {
        let Some(context) = (unsafe { context_ptr.as_mut() }) else {
            return false;
        };
        let mut point = POINT::default();
        if unsafe { windows::Win32::UI::WindowsAndMessaging::GetPhysicalCursorPos(&mut point) }
            .is_err()
        {
            return false;
        }
        let dpi = monitor_dpi(point);
        let spec = halo_spec(dpi, scale);
        if !context.painter.ensure_size(spec.size) {
            return false;
        }
        let rendered = render_halo(spec, accent);
        let pixels = context.painter.pixels();
        if pixels.len() != rendered.pixels.len() {
            return false;
        }
        pixels.copy_from_slice(&rendered.pixels);
        let left = point.x + spec.center_offset.0 - spec.size as i32 / 2;
        let top = point.y + spec.center_offset.1 - spec.size as i32 / 2;
        let dst = POINT { x: left, y: top };
        let size = SIZE {
            cx: spec.size as i32,
            cy: spec.size as i32,
        };
        let src = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let updated = unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst),
                Some(&size),
                Some(context.painter.dc),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        };
        if updated.is_err() {
            return false;
        }
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(windows::Win32::UI::WindowsAndMessaging::HWND_TOPMOST),
                left,
                top,
                spec.size as i32,
                spec.size as i32,
                windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE,
            )
        };
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        if pressed {
            let _ = unsafe { KillTimer(Some(hwnd), HIDE_TIMER) };
        }
        context.failure_logged = false;
        true
    }

    fn hide_halo(hwnd: HWND, context_ptr: *mut OverlayContext) {
        if context_ptr.is_null() {
            return;
        }
        let _ = unsafe { KillTimer(Some(hwnd), HIDE_TIMER) };
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }

    fn monitor_dpi(point: POINT) -> u32 {
        let monitor: HMONITOR = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
        if monitor.is_invalid() {
            return 96;
        }
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        if unsafe {
            GetDpiForMonitor(
                monitor,
                windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI,
                &mut dpi_x,
                &mut dpi_y,
            )
        }
        .is_ok()
        {
            dpi_x.max(48)
        } else {
            96
        }
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let context_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut OverlayContext;
        match message {
            WM_WTSSESSION_CHANGE
                if wparam.0 == WTS_SESSION_LOCK as usize
                    || wparam.0 == WTS_SESSION_LOGOFF as usize =>
            {
                if let Some(context) = unsafe { context_ptr.as_ref() } {
                    (context.release)("session_lock");
                }
                hide_halo(hwnd, context_ptr);
            }
            WM_POWERBROADCAST if wparam.0 == PBT_APMSUSPEND as usize => {
                if let Some(context) = unsafe { context_ptr.as_ref() } {
                    (context.release)("system_suspend");
                }
                hide_halo(hwnd, context_ptr);
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                if let Some(context) = unsafe { context_ptr.as_ref() } {
                    (context.release)("display_changed");
                }
                hide_halo(hwnd, context_ptr);
            }
            WM_ENDSESSION if wparam.0 != 0 => {
                if let Some(context) = unsafe { context_ptr.as_ref() } {
                    (context.release)("session_end");
                }
            }
            WM_TIMER if wparam.0 == HIDE_TIMER => hide_halo(hwnd, context_ptr),
            WM_NCDESTROY => {
                if !context_ptr.is_null() {
                    let _ = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
                    drop(unsafe { Box::from_raw(context_ptr) });
                }
                unsafe { PostQuitMessage(0) };
            }
            _ => {}
        }
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }
}

#[cfg(windows)]
type PlatformSink = windows_impl::SendInputPointerSink;

#[cfg(windows)]
use windows_impl::HaloOverlay;

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct RecordingSink {
        moves: RefCell<Vec<(i32, i32)>>,
        buttons: RefCell<Vec<bool>>,
        scrolls: RefCell<Vec<(i32, i32)>>,
        fail_move: RefCell<bool>,
        fail_button: RefCell<bool>,
        fail_scroll: RefCell<bool>,
    }

    impl RecordingSink {
        fn moves(&self) -> Vec<(i32, i32)> {
            self.moves.borrow().clone()
        }

        fn buttons(&self) -> Vec<bool> {
            self.buttons.borrow().clone()
        }

        fn scrolls(&self) -> Vec<(i32, i32)> {
            self.scrolls.borrow().clone()
        }
    }

    impl PointerSink for RecordingSink {
        fn move_by(&self, dx: i32, dy: i32) -> bool {
            if *self.fail_move.borrow() {
                return false;
            }
            self.moves.borrow_mut().push((dx, dy));
            true
        }

        fn left_button(&self, down: bool) -> bool {
            if *self.fail_button.borrow() {
                return false;
            }
            self.buttons.borrow_mut().push(down);
            true
        }

        fn scroll(&self, dx: i32, dy: i32) -> bool {
            if *self.fail_scroll.borrow() {
                return false;
            }
            self.scrolls.borrow_mut().push((dx, dy));
            true
        }
    }

    #[test]
    fn scroll_accumulates_pixels_into_wheel_detents() {
        let mut state = PointerStateMachine::new();
        let sink = RecordingSink::default();
        let generation = state.begin(&sink);

        assert_eq!(
            state.handle(generation, PointerEvent::Scroll { dx: 0.0, dy: 20.0 }, &sink),
            PointerOutcome::Applied
        );
        assert!(sink.scrolls().is_empty());
        assert_eq!(
            state.handle(generation, PointerEvent::Scroll { dx: 0.0, dy: 20.0 }, &sink),
            PointerOutcome::Applied
        );
        assert_eq!(sink.scrolls(), vec![(0, 120)]);
        assert_eq!(
            state.handle(generation, PointerEvent::Scroll { dx: 0.0, dy: -40.0 }, &sink),
            PointerOutcome::Applied
        );
        assert_eq!(
            state.handle(generation, PointerEvent::Scroll { dx: 40.0, dy: 0.0 }, &sink),
            PointerOutcome::Applied
        );
        assert_eq!(sink.scrolls(), vec![(0, 120), (0, -120), (120, 0)]);
        assert_eq!(
            state.handle(generation, PointerEvent::Scroll { dx: f64::NAN, dy: 0.0 }, &sink),
            PointerOutcome::Ignored
        );

        *sink.fail_scroll.borrow_mut() = true;
        assert_eq!(
            state.handle(generation, PointerEvent::Scroll { dx: 0.0, dy: 40.0 }, &sink),
            PointerOutcome::Unavailable
        );
    }

    #[test]
    fn move_accumulates_subpixel_remainder() {
        let mut state = PointerStateMachine::new();
        let sink = RecordingSink::default();
        let generation = state.begin(&sink);

        assert_eq!(
            state.handle(generation, PointerEvent::Move { dx: 0.6, dy: -0.6 }, &sink),
            PointerOutcome::Applied
        );
        assert_eq!(sink.moves(), Vec::<(i32, i32)>::new());
        assert_eq!(
            state.handle(generation, PointerEvent::Move { dx: 0.6, dy: -0.6 }, &sink),
            PointerOutcome::Applied
        );
        assert_eq!(sink.moves(), vec![(1, -1)]);
    }

    #[test]
    fn press_move_release_is_paired_and_idempotent() {
        let mut state = PointerStateMachine::new();
        let sink = RecordingSink::default();
        let generation = state.begin(&sink);

        assert_eq!(
            state.handle(
                generation,
                PointerEvent::Button {
                    button: PointerButton::Left,
                    phase: PointerPhase::Press
                },
                &sink
            ),
            PointerOutcome::Applied
        );
        assert_eq!(
            state.handle(
                generation,
                PointerEvent::Button {
                    button: PointerButton::Left,
                    phase: PointerPhase::Press
                },
                &sink
            ),
            PointerOutcome::Applied
        );
        assert_eq!(sink.buttons(), vec![true]);
        assert!(state.is_pressed());

        assert_eq!(
            state.handle(generation, PointerEvent::Move { dx: 20.0, dy: 10.0 }, &sink),
            PointerOutcome::Applied
        );
        assert_eq!(sink.moves(), vec![(20, 10)]);

        assert_eq!(
            state.handle(
                generation,
                PointerEvent::Button {
                    button: PointerButton::Left,
                    phase: PointerPhase::Release
                },
                &sink
            ),
            PointerOutcome::Applied
        );
        assert_eq!(
            state.handle(
                generation,
                PointerEvent::Button {
                    button: PointerButton::Left,
                    phase: PointerPhase::Release
                },
                &sink
            ),
            PointerOutcome::Applied
        );
        assert_eq!(sink.buttons(), vec![true, false]);
        assert!(!state.is_pressed());
    }

    #[test]
    fn stale_generation_is_ignored() {
        let mut state = PointerStateMachine::new();
        let sink = RecordingSink::default();
        let first = state.begin(&sink);
        let second = state.begin(&sink);

        assert_ne!(first, second);
        assert_eq!(
            state.handle(first, PointerEvent::Move { dx: 10.0, dy: 0.0 }, &sink),
            PointerOutcome::Ignored
        );
        assert!(sink.moves().is_empty());
        assert_eq!(
            state.handle(second, PointerEvent::Move { dx: 10.0, dy: 0.0 }, &sink),
            PointerOutcome::Applied
        );
        assert_eq!(sink.moves(), vec![(10, 0)]);
    }

    #[test]
    fn invalid_deltas_are_rejected() {
        let mut state = PointerStateMachine::new();
        let sink = RecordingSink::default();
        let generation = state.begin(&sink);

        for (dx, dy) in [
            (f64::NAN, 1.0),
            (1.0, f64::INFINITY),
            (MAX_DELTA + 1.0, 0.0),
            (0.0, -MAX_DELTA - 1.0),
        ] {
            assert_eq!(
                state.handle(generation, PointerEvent::Move { dx, dy }, &sink),
                PointerOutcome::Ignored
            );
        }
        assert!(sink.moves().is_empty());
    }

    #[test]
    fn failed_release_is_retried_before_the_next_move() {
        let mut state = PointerStateMachine::new();
        let sink = RecordingSink::default();
        let generation = state.begin(&sink);
        state.handle(
            generation,
            PointerEvent::Button {
                button: PointerButton::Left,
                phase: PointerPhase::Press,
            },
            &sink,
        );

        *sink.fail_button.borrow_mut() = true;
        assert_eq!(
            state.handle(
                generation,
                PointerEvent::Button {
                    button: PointerButton::Left,
                    phase: PointerPhase::Release,
                },
                &sink
            ),
            PointerOutcome::Unavailable
        );
        assert!(state.needs_release());

        *sink.fail_button.borrow_mut() = false;
        assert_eq!(
            state.handle(generation, PointerEvent::Move { dx: 1.0, dy: 1.0 }, &sink),
            PointerOutcome::Applied
        );
        assert_eq!(sink.buttons(), vec![true, false]);
        assert_eq!(sink.moves(), vec![(1, 1)]);
        assert!(!state.needs_release());
    }

    #[test]
    fn failed_press_does_not_leave_a_release_pending() {
        let mut state = PointerStateMachine::new();
        let sink = RecordingSink::default();
        let generation = state.begin(&sink);
        *sink.fail_button.borrow_mut() = true;
        assert_eq!(
            state.handle(
                generation,
                PointerEvent::Button {
                    button: PointerButton::Left,
                    phase: PointerPhase::Press,
                },
                &sink
            ),
            PointerOutcome::Unavailable
        );
        assert!(!state.needs_release());
        *sink.fail_button.borrow_mut() = false;
        assert!(state.release_pressed(&sink));
        assert!(sink.buttons().is_empty());
    }

    #[test]
    fn release_pressed_keeps_the_session_alive() {
        let mut state = PointerStateMachine::new();
        let sink = RecordingSink::default();
        let generation = state.begin(&sink);
        state.handle(
            generation,
            PointerEvent::Button {
                button: PointerButton::Left,
                phase: PointerPhase::Press,
            },
            &sink,
        );

        assert!(state.release_pressed(&sink));
        assert!(!state.is_pressed());
        assert_eq!(state.active_generation(), generation);
        assert_eq!(
            state.handle(generation, PointerEvent::Move { dx: 5.0, dy: 0.0 }, &sink),
            PointerOutcome::Applied
        );
        assert_eq!(sink.moves(), vec![(5, 0)]);
    }

    #[test]
    fn release_all_releases_pressed_button_once_and_invalidates_session() {
        let mut state = PointerStateMachine::new();
        let sink = RecordingSink::default();
        let generation = state.begin(&sink);
        state.handle(
            generation,
            PointerEvent::Button {
                button: PointerButton::Left,
                phase: PointerPhase::Press,
            },
            &sink,
        );

        assert!(state.release_all(&sink));
        assert!(state.release_all(&sink));
        assert_eq!(sink.buttons(), vec![true, false]);
        assert_eq!(
            state.handle(generation, PointerEvent::Move { dx: 1.0, dy: 1.0 }, &sink),
            PointerOutcome::Ignored
        );
        assert!(sink.moves().is_empty());
    }

    #[test]
    fn end_from_an_old_generation_cannot_release_the_new_session() {
        let mut state = PointerStateMachine::new();
        let sink = RecordingSink::default();
        let first = state.begin(&sink);
        let second = state.begin(&sink);
        state.handle(
            second,
            PointerEvent::Button {
                button: PointerButton::Left,
                phase: PointerPhase::Press,
            },
            &sink,
        );

        assert_eq!(state.end(first, &sink), PointerOutcome::Ignored);
        assert!(state.is_pressed());
        assert_eq!(state.end(second, &sink), PointerOutcome::Applied);
        assert!(!state.is_pressed());
    }

    #[test]
    fn indicator_scale_matches_mac_smoothstep_spec() {
        assert!((indicator_scale(0.0) - 1.0).abs() < f32::EPSILON);
        assert!((indicator_scale(2.0) - 1.0).abs() < f32::EPSILON);
        assert!((indicator_scale(72.0) - 2.2).abs() < 0.0001);
        let medium = indicator_scale(30.0);
        assert!(medium > 1.0 && medium < 2.2);
        assert!(indicator_scale(30.0) < indicator_scale(60.0));
    }

    #[test]
    fn feedback_speed_is_bounded() {
        assert_eq!(feedback_speed(0.0, 0.0), 2.0);
        assert_eq!(feedback_speed(300.0, 400.0), 72.0);
        assert!((feedback_speed(3.0, 4.0) - 5.0).abs() < f64::EPSILON);
    }

    #[test]
    fn halo_spec_scales_with_dpi_and_speed() {
        let base = halo_spec(96, 1.0);
        assert!((base.ring_diameter - 48.0).abs() < 0.01);
        assert!((base.outer_width - 9.333).abs() < 0.01);
        assert!((base.inner_width - 2.667).abs() < 0.01);
        assert_eq!(base.size, 64);
        assert_eq!(base.center_offset, (9, 12));

        let hidpi = halo_spec(144, 1.0);
        assert!((hidpi.ring_diameter - 72.0).abs() < 0.01);
        assert_eq!(hidpi.center_offset, (14, 18));

        let fast = halo_spec(96, 2.2);
        assert!(fast.size > base.size);
        assert!((fast.ring_diameter - 105.6).abs() < 0.01);
    }

    #[test]
    fn halo_bitmap_is_transparent_outside_the_rings() {
        let bitmap = render_halo(halo_spec(96, 1.0), (0, 120, 212));
        assert_eq!(
            bitmap.pixels.len(),
            (bitmap.width * bitmap.height * 4) as usize
        );
        // 四个角都在圆环外，必须完全透明。
        for (x, y) in [
            (0usize, 0usize),
            (bitmap.width as usize - 1, 0),
            (0, bitmap.height as usize - 1),
            (bitmap.width as usize - 1, bitmap.height as usize - 1),
        ] {
            let offset = (y * bitmap.width as usize + x) * 4;
            assert_eq!(bitmap.pixels[offset + 3], 0);
        }
        // 圆心同样透明：这是双环，不是实心圆。
        let center = (bitmap.width as usize / 2, bitmap.height as usize / 2);
        let offset = (center.1 * bitmap.width as usize + center.0) * 4;
        assert_eq!(bitmap.pixels[offset + 3], 0);
        // 圆环位置必须有不透明像素。
        assert!(bitmap.pixels.chunks_exact(4).any(|pixel| pixel[3] > 0));
    }
}
