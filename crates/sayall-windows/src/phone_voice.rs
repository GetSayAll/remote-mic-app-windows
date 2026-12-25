//! 手机遥控的语音会话：把「按下 / 释放」做成平台层可复用的两个入口。
//!
//! 1. **按下注入**：`press` / `release` 严格配对。失败必须回报，不能假装成功。
//! 2. **音频会话**：`begin_session` / `finish_session` 用同一个代次；代次不配对会让收尾
//!    落到上一段上。
//!
//! 刻意**不做**的（手机遥控与遥控器的差别）：
//!
//! - 不武装 F5 抑制器、不解粘 F5：手机不会像遥控器那样额外上报一个 F5。
//! - 不走报告层合成：那条路依赖遥控器设备在 `WUDFHost` 里被改写，手机没有对应设备。
//!
//! 日志：沿用 `voice_attempt` / `chord_press` / `audio_begin` 的字段名，并加
//! `source=phone` 区分来源——一次拉日志就能看出是哪条链路出的问题。
//!
//! Typeless 是例外：它只认「按一下开始、再按一下结束」，不能按住一个和弦。
//! 手机路径在 `voiceStart` 之后才送音频，本机侧在第一次点按成功前不会读取
//! 音频消息（TCP 顺序保留），因此不需要额外的 pre-roll；松开时先排空 CABLE，
//! 再发第二次点按。断连/中断必须补第二次点按，避免 Typeless 留在录音状态。

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sayall_core::settings::VoiceInputTool;
use sayall_core::transcripts::TranscriptSource;

use crate::audio::AudioRuntime;
use crate::ble::gatt_note;
use crate::send_input::{KeyChord, KeyCode};
use crate::send_input_windows::SendInputRuntime;
use crate::transcript_capture::{self, TranscriptCaptureRuntime};
use crate::typeless_tap::{
    TypelessTap, TypelessTapStage, TypelessTapStep, TYPELESS_MIN_TAP_GAP, TYPELESS_TAP_HOLD,
};

/// 一次语音会话里已经取得的资源。释放时必须成对，所以由调用方持有。
#[derive(Debug, Default)]
pub struct PhoneVoiceSession {
    /// 已按下的触发方式；`None` 表示没有按下（例如用户没配快捷键）。
    held: Option<HeldTrigger>,
    /// 音频代次；`None` 表示音频会话没开起来。
    audio_generation: Option<u64>,
    /// Typeless 会话：两次独立 Right Alt 点按之间由它保存时序状态。
    typeless: Option<TypelessTap>,
    /// 这一段语音的编号，由调用方给（手机遥控用语音启动的请求编号）。
    session_id: u64,
    /// 自动切换输入法的恢复代次（0 = 未切换/无需恢复）。
    ime_epoch: u64,
}

/// 语音键的按下方式。释放时必须按同一种方式成对放开。
#[derive(Debug)]
enum HeldTrigger {
    /// 通过 `SendInput` 注入的「按住说话」和弦（含释放后的 Alt 菜单取消键）。
    Chord {
        chord: KeyChord,
        cancel_key: Option<KeyCode>,
    },
    /// 通过设备层虚拟键盘发出的按键：取消键在按下时按工具与和弦计算。
    VirtualHid {
        hold: Box<dyn VirtualHidHold>,
        cancel_key: Option<KeyCode>,
    },
}

impl PhoneVoiceSession {
    /// 是否已经按下了触发键（收尾时据此决定要不要释放）。
    ///
    /// Typeless 没有「按住」状态，但第一次点按成功后它确实在录音；`release`
    /// 仍必须补第二次点按，所以这里把它算作持有。
    pub fn is_holding(&self) -> bool {
        self.held.is_some() || self.typeless.is_some()
    }

    /// 是否已经开了音频会话。
    pub fn has_audio(&self) -> bool {
        self.audio_generation.is_some()
    }

    /// 音频代次。没有在途音频会话时为 None，此时不该再往渲染端塞样本。
    pub fn audio_generation(&self) -> Option<u64> {
        self.audio_generation
    }

    /// 这一段语音的编号（日志与音频代次共用）。
    pub fn session_id(&self) -> u64 {
        self.session_id
    }
}

/// 手机语音在「回眸」里的捕获会话。
///
/// 与 [`PhoneVoiceSession`] 分开：语音会话管按键与音频输出，本结构只在用户开启
/// 「记录回眸」时存在，负责在注入前取基线、结束后结算文字，并按需保存原始录音。
#[derive(Debug)]
pub struct PhoneTranscriptSession {
    runtime: Arc<TranscriptCaptureRuntime>,
    session_id: String,
    started_at_ms: i64,
}

impl PhoneTranscriptSession {
    pub fn session_id(&self) -> &str {
        &self.session_id
    }
}

/// 语音会话的起停失败。只带稳定码与一句可读说明，文案由上层决定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneVoiceError {
    pub code: &'static str,
    pub detail: String,
}

impl PhoneVoiceError {
    fn new(code: &'static str, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
}

pub mod voice_code {
    /// 注入「按住说话」快捷键失败。
    pub const INJECTION_FAILED: &str = "voice_injection_failed";
    /// 音频会话没开起来。
    pub const AUDIO_UNAVAILABLE: &str = "voice_output_unavailable";
    /// 自动切换输入法未完成：未发送语音键。
    pub const IME_SWITCH_BLOCKED: &str = "voice_ime_switch_blocked";
}

/// 设备层虚拟 HID 触发器（手机：右 Alt；实体遥控器：左/右 Alt）。
pub trait VirtualHidTrigger: Send + Sync + std::fmt::Debug {
    fn available(&self) -> bool;
    /// Each press owns a separate connection. Closing it releases only this hold.
    fn press(&self) -> Result<Box<dyn VirtualHidHold>, String>;
    /// 实体遥控器语音：按 `usage`（仅 0x00E2 左 Alt / 0x00E6 右 Alt）
    /// 按下设备级 Alt。默认实现
    /// 沿用右 Alt，保证手机之外的既有实现无需改动；broker 实现必须显式
    /// 覆盖，未知 usage 一律拒绝而不是静默换成右 Alt。
    fn press_alt(&self, usage: u16) -> Result<Box<dyn VirtualHidHold>, String> {
        let _ = usage;
        self.press()
    }
}

pub trait VirtualHidHold: Send + Sync + std::fmt::Debug {
    fn release(self: Box<Self>) -> Result<(), String>;
}

/// 按下：切输入法 → 注入和弦 → 开音频会话。
///
/// Typeless 走单独路径：先开音频会话，再发第一次 Right Alt 点按；失败时关闭
/// 音频会话且不补第二次点按。其余工具保持「按住说话」。
///
/// 任何一步失败都会**先把已取得的资源释放掉**再返回错误，调用方不需要做补偿。
pub fn press(
    send_input: &SendInputRuntime,
    audio: &AudioRuntime,
    hotkey: Option<KeyChord>,
    tool: Option<VoiceInputTool>,
    virtual_hid: Option<Arc<dyn VirtualHidTrigger>>,
    session_id: u64,
    generation: u64,
) -> Result<PhoneVoiceSession, PhoneVoiceError> {
    let mut session = PhoneVoiceSession {
        session_id,
        ..PhoneVoiceSession::default()
    };

    let needs_virtual_hid = matches!(tool, Some(VoiceInputTool::Other))
        && supports_device_shortcut(hotkey.as_ref(), virtual_hid.as_deref());
    // Typeless 只认「按一下开始、再按一下结束」，不能沿用按住和弦。
    // 手机语音在 voiceStart 之后立即到达；本机侧在 start_voice_output 返回
    // 之前不会读取这些消息，TCP 顺序会把它们保留到第一次点按成功之后，
    // 因此不需要额外的 pre-roll。先开音频会话：开不起来就不要再点 Typeless，
    // 否则会出现「开始录音但没有音频」的半截会话。
    if matches!(tool, Some(VoiceInputTool::Typeless)) {
        if let Err(error) = audio.begin_session(generation) {
            gatt_note(format!(
                "audio_begin result=err source=phone session={session_id} error_domain=audio error_code=begin_failed reason=wasapi_rejected retryable=true"
            ));
            return Err(PhoneVoiceError::new(
                voice_code::AUDIO_UNAVAILABLE,
                error.to_string(),
            ));
        }
        session.audio_generation = Some(generation);
        gatt_note(format!(
            "typeless_tap action=session_start source=phone session={session_id} generation={generation}"
        ));
        let typeless_chord = hotkey
            .clone()
            .unwrap_or_else(|| TypelessTapStage::Start.chord());
        match start_typeless(send_input, generation, session_id, typeless_chord) {
            Ok(tap) => {
                session.typeless = Some(tap);
                return Ok(session);
            }
            Err(error) => {
                let _ = audio.interrupt_session();
                session.audio_generation = None;
                return Err(PhoneVoiceError::new(voice_code::INJECTION_FAILED, error));
            }
        }
    }

    // 自动切换输入法（对齐 Mac）：与实体遥控器一样，其他工具先切输入法并确认选中
    // 再注入；未选目标/目标不可用/切换未确认时阻断本次语音键。
    session.ime_epoch = if matches!(tool, Some(VoiceInputTool::Other)) && hotkey.is_some() {
        match crate::ime_switch::begin_voice_session() {
            Ok(epoch) => epoch,
            Err(reason) => {
                return Err(PhoneVoiceError::new(
                    voice_code::IME_SWITCH_BLOCKED,
                    crate::ime_switch::switch_block_user_message(reason),
                ));
            }
        }
    } else {
        0
    };

    // 触发语音键。自定义单 Alt 可走设备层虚拟 HID；其他工具自定义组合键与
    // 管理员窗口前台的 SendInput 不可靠/被 UIPI 丢弃，改走服务虚拟键盘。
    if needs_virtual_hid {
        let trigger = virtual_hid.expect("no virtual HID checked above");
        let hold = match press_virtual_hid(trigger.as_ref(), session_id) {
            Ok(hold) => hold,
            Err(error) => {
                crate::ime_switch::finish_voice_session_now(session.ime_epoch);
                return Err(error);
            }
        };
        session.held = Some(HeldTrigger::VirtualHid {
            hold,
            // 单侧 Alt 的输入法会消费触发键，WebView2 未进入 Alt 菜单模式；
            // 释放后补点另一侧 Alt 会打断 IME 提交（与实体遥控器 broker_alt 同理）。
            cancel_key: None,
        });
    } else {
        match hotkey {
            Some(chord) => {
                let target =
                    crate::input_target::probe_captured(crate::input_target::capture_target());
                let gate_alive = crate::key_gate::is_gate_thread_alive();
                let service_ready = crate::service_inject::available();
                let service_planned =
                    crate::ble::voice_hold_via_service(Some(&chord), target.integrity, gate_alive);
                let probe_candidate = !service_planned
                    && crate::ble::voice_capture_probe_needed(
                        tool,
                        Some(&chord),
                        target.integrity,
                        gate_alive,
                        service_ready,
                    );
                let remembered_unresponsive = probe_candidate
                    && crate::ime_capture_probe::is_remembered_unresponsive(
                        &crate::ble::chord_token(&chord),
                    );
                let service_planned = service_planned || remembered_unresponsive;
                let probe_needed = probe_candidate && !remembered_unresponsive;
                if remembered_unresponsive {
                    gatt_note(format!(
                        "voice_ime_probe source=phone session={session_id} outcome=remembered_unresponsive action=service_hold"
                    ));
                }
                let mut held = None;
                let mut send_input_error = None;
                if service_planned {
                    match crate::service_inject::hold_chord(&chord) {
                        Ok(hold) => {
                            gatt_note(format!(
                                "chord_press result=ok source=phone session={session_id} path=service_hold note=device_level_key"
                            ));
                            held = Some(HeldTrigger::VirtualHid {
                                hold: Box::new(hold),
                                cancel_key: crate::ble::voice_hold_cancel_key(tool, &chord),
                            });
                        }
                        Err(reason) => gatt_note(format!(
                            "chord_press result=fallback source=phone session={session_id} path=service_hold reason={reason} fallback=send_input"
                        )),
                    }
                }
                if held.is_none() {
                    let probe_baseline = if probe_needed {
                        crate::ime_capture_probe::active_external_capture_sessions()
                    } else {
                        None
                    };
                    match send_input.press(&chord) {
                        Ok(_) => {
                            let mut accepted = true;
                            let mut probe_elapsed_ms = 0u128;
                            if probe_needed {
                                let started = Instant::now();
                                match probe_baseline.as_deref() {
                                    Some(baseline) => match crate::ime_capture_probe::wait_for_new_active_capture(
                                        baseline,
                                        crate::ble::IME_CAPTURE_PROBE_TIMEOUT,
                                    ) {
                                        Some(result) => {
                                            accepted = result;
                                            probe_elapsed_ms = started.elapsed().as_millis();
                                        }
                                        None => gatt_note(format!(
                                            "voice_ime_probe source=phone session={session_id} outcome=unavailable"
                                        )),
                                    },
                                    None => gatt_note(format!(
                                        "voice_ime_probe source=phone session={session_id} outcome=baseline_unavailable"
                                    )),
                                }
                            }
                            if accepted {
                                gatt_note(format!(
                                    "chord_press result=ok source=phone session={session_id} gap_ms={}",
                                    crate::send_input::HOLD_CHORD_EVENT_GAP.as_millis(),
                                ));
                                if probe_needed {
                                    gatt_note(format!(
                                        "voice_ime_probe source=phone session={session_id} outcome=accepted elapsed_ms={probe_elapsed_ms}"
                                    ));
                                    crate::ime_capture_probe::remember_responsive(
                                        &crate::ble::chord_token(&chord),
                                    );
                                }
                                let cancel_key = crate::ble::voice_hold_cancel_key(tool, &chord);
                                held = Some(HeldTrigger::Chord { chord, cancel_key });
                            } else {
                                gatt_note(format!(
                                    "voice_ime_probe source=phone session={session_id} outcome=unresponsive elapsed_ms={probe_elapsed_ms} action=service_fallback"
                                ));
                                crate::ime_capture_probe::remember_unresponsive(
                                    &crate::ble::chord_token(&chord),
                                );
                                match send_input.release(&chord) {
                                    Ok(_) => gatt_note(format!(
                                        "chord_release result=ok source=phone session={session_id} reason=ime_probe_fallback"
                                    )),
                                    Err(error) => gatt_note(format!(
                                        "chord_release result=err source=phone session={session_id} reason=ime_probe_fallback error={error}"
                                    )),
                                }
                                match crate::service_inject::hold_chord(&chord) {
                                    Ok(hold) => {
                                        gatt_note(format!(
                                            "chord_press result=ok source=phone session={session_id} path=service_hold note=ime_probe_fallback"
                                        ));
                                        held = Some(HeldTrigger::VirtualHid {
                                            hold: Box::new(hold),
                                            cancel_key: crate::ble::voice_hold_cancel_key(
                                                tool, &chord,
                                            ),
                                        });
                                    }
                                    Err(reason) => {
                                        gatt_note(format!(
                                            "chord_press result=fallback source=phone session={session_id} path=service_hold reason={reason} fallback=send_input"
                                        ));
                                        match send_input.press(&chord) {
                                            Ok(_) => {
                                                gatt_note(format!(
                                                    "chord_press result=ok source=phone session={session_id} gap_ms={}",
                                                    crate::send_input::HOLD_CHORD_EVENT_GAP.as_millis(),
                                                ));
                                                let cancel_key =
                                                    crate::ble::voice_hold_cancel_key(tool, &chord);
                                                held =
                                                    Some(HeldTrigger::Chord { chord, cancel_key });
                                            }
                                            Err(error) => send_input_error = Some(error),
                                        }
                                    }
                                }
                            }
                        }
                        Err(error) => send_input_error = Some(error),
                    }
                }
                if let Some(error) = send_input_error {
                    gatt_note(format!(
                        "chord_press result=err source=phone session={session_id} error_domain=send_input error_code=press_failed reason=injection_failed retryable=true"
                    ));
                    crate::ime_switch::finish_voice_session_now(session.ime_epoch);
                    return Err(PhoneVoiceError::new(
                        voice_code::INJECTION_FAILED,
                        format!("按住说话快捷键注入失败：{error}"),
                    ));
                }
                if let Some(trigger) = held {
                    session.held = Some(trigger);
                }
            }
            None => {
                gatt_note(format!(
                    "chord_press result=skipped source=phone session={session_id} reason=no_hotkey"
                ));
            }
        }
    }

    // 3) 音频会话。失败时先放开和弦，否则会留下一个按住的键。
    if let Err(error) = audio.begin_session(generation) {
        gatt_note(format!(
            "audio_begin result=err source=phone session={session_id} error_domain=audio error_code=begin_failed reason=wasapi_rejected retryable=true"
        ));
        let ime_epoch = session.ime_epoch;
        release(send_input, audio, &mut session);
        crate::ime_switch::finish_voice_session_now(ime_epoch);
        return Err(PhoneVoiceError::new(
            voice_code::AUDIO_UNAVAILABLE,
            error.to_string(),
        ));
    }
    session.audio_generation = Some(generation);
    Ok(session)
}

fn supports_device_shortcut(
    hotkey: Option<&KeyChord>,
    trigger: Option<&dyn VirtualHidTrigger>,
) -> bool {
    hotkey.is_some_and(|chord| chord.keys == [crate::send_input::KeyCode::RightAlt])
        && trigger.is_some_and(|trigger| trigger.available())
}

fn release_hid(hold: Box<dyn VirtualHidHold>) {
    match hold.release() {
        Ok(()) => {
            gatt_note("chord_release result=submitted source=phone trigger=virtual_hid".into())
        }
        Err(reason) => gatt_note(format!(
            "chord_release result=err source=phone trigger=virtual_hid reason={reason}"
        )),
    }
}

/// 设备层按下右 Alt。失败返回稳定错误码，文案由上层决定。
fn press_virtual_hid(
    trigger: &dyn VirtualHidTrigger,
    session_id: u64,
) -> Result<Box<dyn VirtualHidHold>, PhoneVoiceError> {
    let hold = trigger.press().map_err(|error| {
        gatt_note(format!("chord_press result=err source=phone session={session_id} trigger=virtual_hid reason={error}"));
        PhoneVoiceError::new(voice_code::INJECTION_FAILED, "本机语音暂时无法按下右 Alt，请重试。")
    })?;
    gatt_note(format!(
        "chord_press result=submitted source=phone session={session_id} trigger=virtual_hid"
    ));
    Ok(hold)
}

/// 开始 Typeless 会话：发第一次点按（默认 Right Alt，可配置常用快捷键）。
///
/// 手机路径的音频在 `voiceStart` 之后才到；这里同步完成点按后再让调用方
/// 报告启动成功，音频消息随后才会被读取，因此不需要 pre-roll。
fn start_typeless(
    send_input: &SendInputRuntime,
    generation: u64,
    session_id: u64,
    chord: KeyChord,
) -> Result<TypelessTap, String> {
    let injector_chord = chord.clone();
    start_typeless_with_chord(generation, session_id, chord, |stage, id| {
        send_typeless_tap(send_input, stage, id, &injector_chord)
    })
}

fn start_typeless_with(
    generation: u64,
    session_id: u64,
    tap_injector: impl Fn(TypelessTapStage, u64) -> Result<(), String>,
) -> Result<TypelessTap, String> {
    start_typeless_with_chord(
        generation,
        session_id,
        TypelessTapStage::Start.chord(),
        tap_injector,
    )
}

fn start_typeless_with_chord(
    generation: u64,
    session_id: u64,
    chord: KeyChord,
    tap_injector: impl Fn(TypelessTapStage, u64) -> Result<(), String>,
) -> Result<TypelessTap, String> {
    let mut tap = TypelessTap::new();
    let steps = tap.begin_immediate_with_chord(generation, Instant::now(), chord);
    debug_assert_eq!(steps, vec![TypelessTapStep::StartTap]);
    tap_injector(TypelessTapStage::Start, session_id)?;
    let follow_up = tap.on_start_tap_succeeded(Instant::now());
    debug_assert!(
        follow_up.is_empty(),
        "手机路径没有 pre-roll，第一次点按成功后不应有待执行步骤"
    );
    Ok(tap)
}

/// 注入一次 Typeless 点按（按下、保持、抬起）。
///
/// 与遥控器路径的 `ble::send_typeless_tap` 保持同一时序；日志加
/// `source=phone`，不混入遥控器的 generation 字段。
fn send_typeless_tap(
    send_input: &SendInputRuntime,
    stage: TypelessTapStage,
    session_id: u64,
    chord: &KeyChord,
) -> Result<(), String> {
    let keys_label = if *chord == TypelessTapStage::Start.chord() {
        stage.keys_label().to_owned()
    } else {
        crate::ble::chord_token(chord)
    };
    let still_down = |chord: &KeyChord| {
        chord
            .keys
            .iter()
            .any(|key| crate::send_input_windows::key_down(*key))
    };
    match crate::service_inject::elevated_tap_chord(chord, TYPELESS_TAP_HOLD.as_millis() as u16) {
        Some(Ok(())) => {
            let still_down = still_down(chord);
            gatt_note(format!(
                "typeless_tap action={}_tap source=phone session={session_id} keys={keys_label} hold_ms={} result=passed route=service_hold still_down={still_down}",
                stage.label(),
                TYPELESS_TAP_HOLD.as_millis(),
            ));
            return Ok(());
        }
        Some(Err(reason)) => {
            gatt_note(format!(
                "typeless_tap action={}_tap source=phone session={session_id} keys={keys_label} route=service_err reason={reason} fallback=send_input",
                stage.label(),
            ));
        }
        None => {}
    }
    let result = (|| {
        send_input
            .press(chord)
            .map_err(|error| format!("按下 {keys_label} 失败：{error}"))?;
        std::thread::sleep(TYPELESS_TAP_HOLD);
        send_input
            .release(chord)
            .map_err(|error| format!("抬起 {keys_label} 失败：{error}"))
    })();
    if result.is_err() {
        // 与遥控器路径同款兜底：抬起失败时再补一次，避免修饰键粘住。
        std::thread::sleep(Duration::from_millis(20));
        let _ = send_input.release(chord);
    }
    let still_down = still_down(chord);
    gatt_note(format!(
        "typeless_tap action={}_tap source=phone session={session_id} keys={keys_label} hold_ms={} result={} still_down={still_down}",
        stage.label(),
        TYPELESS_TAP_HOLD.as_millis(),
        if result.is_ok() { "passed" } else { "failed" }
    ));
    result.map(|_| ())
}

/// 松开：先排空 CABLE 尾音，再发第二次点按（使用本会话快捷键）。
fn finish_typeless(
    send_input: &SendInputRuntime,
    audio: &AudioRuntime,
    tap: &mut TypelessTap,
    session_id: u64,
    generation: Option<u64>,
) {
    let chord = tap.chord();
    finish_typeless_with(
        tap,
        session_id,
        generation,
        |generation| {
            audio
                .finish_session(generation)
                .map(|_| ())
                .map_err(|error| error.to_string())
        },
        |stage, id| send_typeless_tap(send_input, stage, id, &chord),
    );
}

fn finish_typeless_with(
    tap: &mut TypelessTap,
    session_id: u64,
    generation: Option<u64>,
    drain: impl Fn(u64) -> Result<(), String>,
    tap_injector: impl Fn(TypelessTapStage, u64) -> Result<(), String>,
) {
    if !tap.has_started_tap() {
        return;
    }
    gatt_note(format!(
        "typeless_tap action=remote_release source=phone session={session_id}"
    ));
    if let Some(generation) = generation {
        match drain(generation) {
            Ok(_) => gatt_note(format!(
                "typeless_tap action=drain source=phone session={session_id} generation={generation} result=passed"
            )),
            Err(error) => gatt_note(format!(
                "typeless_tap action=drain source=phone session={session_id} generation={generation} result=failed error_domain=audio error_code=finish_failed retryable=true detail={error}"
            )),
        }
    }
    // 状态机原本要在 Drain 步骤后才会进入 Stopping；这里已经实际排空，
    // 直接消费掉 Drain 步骤，避免重复等待。
    let _ = tap.on_stream_stopped();
    let _ = tap.on_drain_finished();
    wait_typeless_stop_gap(tap);
    if let Err(error) = tap_injector(TypelessTapStage::Stop, session_id) {
        gatt_note(format!(
            "typeless_tap action=stop_tap source=phone session={session_id} result=failed detail={}",
            error.replace(' ', "_")
        ));
    }
    tap.on_stop_tap_finished();
}

/// 中断：音频直接掐断，但仍要补第二次点按，避免 Typeless 留在录音状态。
fn abort_typeless(send_input: &SendInputRuntime, tap: &mut TypelessTap, session_id: u64) {
    let steps = tap.abort();
    if steps.is_empty() {
        return;
    }
    gatt_note(format!(
        "typeless_tap action=abort source=phone session={session_id}"
    ));
    wait_typeless_stop_gap(tap);
    let chord = tap.chord();
    if let Err(error) = send_typeless_tap(send_input, TypelessTapStage::Stop, session_id, &chord) {
        gatt_note(format!(
            "typeless_tap action=abort_stop_tap source=phone session={session_id} result=failed detail={}",
            error.replace(' ', "_")
        ));
    }
    tap.on_stop_tap_finished();
}

fn wait_typeless_stop_gap(tap: &TypelessTap) {
    if let Some(not_before) = tap.stop_tap_not_before() {
        let now = Instant::now();
        if not_before > now {
            std::thread::sleep(not_before - now);
        }
    }
}

/// 释放：先放开和弦，再收尾音频。两步各自独立，任一步失败都不影响另一步。
///
/// 普通和弦先松键。虚拟键盘正常松手先排空音频再松键，断连走 interrupt 立即松键。
pub fn release(
    send_input: &SendInputRuntime,
    audio: &AudioRuntime,
    session: &mut PhoneVoiceSession,
) {
    if let Some(mut tap) = session.typeless.take() {
        let generation = session.audio_generation.take();
        finish_typeless(send_input, audio, &mut tap, session.session_id, generation);
        crate::ime_switch::finish_voice_session(session.ime_epoch);
        session.ime_epoch = 0;
        return;
    }
    match session.held.take() {
        Some(HeldTrigger::Chord { chord, cancel_key }) => {
            match send_input.release(&chord) {
                Ok(_) => crate::ble::cancel_own_webview_alt_menu_mode(
                    send_input,
                    cancel_key,
                    crate::ime::foreground_is_self(),
                    "send_input",
                ),
                Err(error) => gatt_note(format!(
                    "chord_release result=err source=phone error_domain=send_input error_code=release_failed retryable=true detail={error}"
                )),
            }
        }
        Some(HeldTrigger::VirtualHid { hold, cancel_key }) => {
            if let Some(generation) = session.audio_generation.take() {
                if audio.finish_session(generation).is_err() {
                    gatt_note("audio_finish result=err source=phone trigger=virtual_hid".into());
                }
            }
            release_hid(hold);
            crate::ble::cancel_own_webview_alt_menu_mode(
                send_input,
                cancel_key,
                crate::ime::foreground_is_self(),
                "virtual_hid",
            );
        }
        None => {}
    }
    if let Some(generation) = session.audio_generation.take() {
        if let Err(error) = audio.finish_session(generation) {
            gatt_note(format!(
                "audio_finish result=err source=phone error_domain=audio error_code=finish_failed retryable=true detail={error}"
            ));
        }
    }
    crate::ime_switch::finish_voice_session(session.ime_epoch);
    session.ime_epoch = 0;
}

/// 立即中断：与 [`release`] 的区别是音频直接掐断，不放尾音。会话出错或退出时用。
pub fn interrupt(
    send_input: &SendInputRuntime,
    audio: &AudioRuntime,
    session: &mut PhoneVoiceSession,
) {
    if let Some(mut tap) = session.typeless.take() {
        let _ = audio.interrupt_session();
        session.audio_generation = None;
        abort_typeless(send_input, &mut tap, session.session_id);
        crate::ime_switch::finish_voice_session_now(session.ime_epoch);
        session.ime_epoch = 0;
        return;
    }
    match session.held.take() {
        Some(HeldTrigger::Chord { chord, cancel_key }) => {
            match send_input.release(&chord) {
                Ok(_) => crate::ble::cancel_own_webview_alt_menu_mode(
                    send_input,
                    cancel_key,
                    crate::ime::foreground_is_self(),
                    "send_input",
                ),
                Err(error) => gatt_note(format!(
                    "chord_release result=err source=phone reason=interrupt error_domain=send_input error_code=release_failed retryable=true detail={error}"
                )),
            }
        }
        Some(HeldTrigger::VirtualHid { hold, cancel_key }) => {
            release_hid(hold);
            crate::ble::cancel_own_webview_alt_menu_mode(
                send_input,
                cancel_key,
                crate::ime::foreground_is_self(),
                "virtual_hid",
            );
        }
        None => {}
    }
    if session.audio_generation.take().is_some() {
        let _ = audio.interrupt_session();
    }
    crate::ime_switch::finish_voice_session_now(session.ime_epoch);
    session.ime_epoch = 0;
}

/// 平台层交给手机遥控的一组句柄。
///
/// 这些句柄都是 `WindowsPlatform` 已经持有的同一份实例——不是拷贝。快捷键与输入工具
/// 特意共享 `Mutex` 句柄：用户中途改设置，下一次按下就取到新值，不需要重连手机
/// （此前这里存的是构造时的快照，导致切换输入工具后手机仍按旧工具注入）。
///
/// `virtual_hid` 由 SayAllService 的中继宿主提供；服务不可用时为 `None`。
/// `transcript` 与实体遥控器共用回眸捕获运行时：手机语音也必须出现在回眸里。
#[derive(Clone)]
pub struct PhoneVoiceAccess {
    pub send_input: Arc<SendInputRuntime>,
    pub audio: Arc<AudioRuntime>,
    pub hotkey: Arc<Mutex<Option<KeyChord>>>,
    pub tool: Arc<Mutex<Option<VoiceInputTool>>>,
    pub virtual_hid: Option<Arc<dyn VirtualHidTrigger>>,
    pub transcript: Option<Arc<TranscriptCaptureRuntime>>,
}

impl PhoneVoiceAccess {
    /// 按下那一刻的「按住说话快捷键」。
    pub fn hotkey_now(&self) -> Option<KeyChord> {
        lock(&self.hotkey).clone()
    }

    /// 按下那一刻的输入工具。
    pub fn tool_now(&self) -> Option<VoiceInputTool> {
        *lock(&self.tool)
    }

    /// 在注入语音键**之前**取基线；回眸关闭或没有捕获运行时时返回 `None`。
    pub fn begin_transcript(&self) -> Option<PhoneTranscriptSession> {
        let runtime = self.transcript.as_ref()?;
        if !runtime.is_enabled() {
            return None;
        }
        let started_at_ms = transcript_capture::now_ms();
        runtime.begin_pending_with_source(started_at_ms, TranscriptSource::PhoneRemote);
        Some(PhoneTranscriptSession {
            runtime: Arc::clone(runtime),
            session_id: transcript_capture::new_session_id(),
            started_at_ms,
        })
    }

    /// 注入成功后绑定会话号，并按需开始保存原始录音。
    pub fn bind_transcript(&self, session: &PhoneTranscriptSession) {
        session.runtime.bind_session(session.session_id.clone());
        if !session.runtime.is_audio_recording_enabled() {
            return;
        }
        #[cfg(windows)]
        let application = crate::transcript_capture_windows::foreground_application_identity();
        #[cfg(not(windows))]
        let application = None;
        session.runtime.start_audio_recording(
            &session.session_id,
            session.started_at_ms,
            application,
        );
    }

    /// 手机音频只在这个会话持有语音输出时进入原始录音；文字捕获不依赖它。
    pub fn append_transcript_audio(&self, samples: &[i16]) {
        if let Some(runtime) = self.transcript.as_ref() {
            runtime.append_audio(samples);
        }
    }

    /// 手机松手：文字进入稳定窗口，原始录音收尾。
    pub fn finish_transcript(&self, session: &PhoneTranscriptSession) {
        let ended_at_ms = transcript_capture::now_ms();
        session.runtime.finish_session(ended_at_ms);
        session.runtime.finish_audio(ended_at_ms);
    }
}

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl std::fmt::Debug for PhoneVoiceAccess {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PhoneVoiceAccess")
            .field("hotkey_configured", &self.hotkey_now().is_some())
            .field("tool_configured", &self.tool_now().is_some())
            .field("virtual_hid_available", &self.virtual_hid.is_some())
            .field("transcript_available", &self.transcript.is_some())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::send_input::KeyCode;
    use crate::transcript_capture::{
        CaptureSnapshot, CaptureText, CaptureTimings, CapturedTranscript, SnapshotError,
        SnapshotProvider,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{channel, Receiver};
    use std::time::Duration;

    #[derive(Debug, Default)]
    struct FakeVirtualHid {
        presses: AtomicUsize,
        releases: Arc<AtomicUsize>,
    }

    impl VirtualHidTrigger for FakeVirtualHid {
        fn available(&self) -> bool {
            true
        }

        fn press(&self) -> Result<Box<dyn VirtualHidHold>, String> {
            self.presses.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(FakeHold(self.releases.clone())))
        }
    }

    #[derive(Debug)]
    struct FakeHold(Arc<AtomicUsize>);

    impl VirtualHidHold for FakeHold {
        fn release(self: Box<Self>) -> Result<(), String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn device_shortcut_requires_exact_right_alt_and_a_ready_broker() {
        let hid = FakeVirtualHid::default();
        let right = KeyChord {
            keys: vec![KeyCode::RightAlt],
        };
        let left = KeyChord {
            keys: vec![KeyCode::LeftAlt],
        };
        assert!(supports_device_shortcut(Some(&right), Some(&hid)));
        assert!(!supports_device_shortcut(Some(&left), Some(&hid)));
        assert!(!supports_device_shortcut(None, Some(&hid)));
        assert!(!supports_device_shortcut(Some(&right), None));
    }

    struct TranscriptProvider {
        baseline: String,
        current: String,
    }

    impl SnapshotProvider for TranscriptProvider {
        fn snapshot(&self) -> Result<CaptureSnapshot, SnapshotError> {
            Ok(CaptureSnapshot {
                focus_id: "pid:edit:ta".to_owned(),
                application_key: "chrome-0123456789abcdef".to_owned(),
                application_name: "Chrome".to_owned(),
                text: self.baseline.clone(),
                selection_text: None,
                icon_png: None,
            })
        }

        fn read(&self, focus_id: &str) -> Result<CaptureText, SnapshotError> {
            Ok(CaptureText {
                focus_id: focus_id.to_owned(),
                text: self.current.clone(),
                selection_text: None,
                safe: true,
            })
        }
    }

    fn transcript_runtime(
        baseline: &str,
        current: &str,
    ) -> (Arc<TranscriptCaptureRuntime>, Receiver<CapturedTranscript>) {
        let (sink, receiver) = channel();
        let runtime = Arc::new(TranscriptCaptureRuntime::new(
            Arc::new(TranscriptProvider {
                baseline: baseline.to_owned(),
                current: current.to_owned(),
            }),
            CaptureTimings {
                initial_snapshot_timeout: Duration::from_millis(200),
                poll_interval: Duration::from_millis(10),
                stable_duration: Duration::from_millis(60),
                total_timeout: Duration::from_millis(600),
                uia_timeout: Duration::from_millis(100),
            },
        ));
        runtime.set_sink(Arc::new(move |capture| {
            let _ = sink.send(capture);
        }));
        runtime.set_allowed_applications(vec![sayall_core::AllowedTranscriptApplication {
            identity_hash: "0123456789abcdef".to_owned(),
            name: "Chrome".to_owned(),
            application_key: "chrome-0123456789abcdef".to_owned(),
            identity_hashes: vec!["0123456789abcdef".to_owned()],
            aumid: None,
        }]);
        runtime.set_enabled(true);
        (runtime, receiver)
    }

    /// 回归：手机遥控拿到的是共享句柄，不是构造时的快照。用户切换输入工具后，
    #[test]
    fn access_reflects_settings_changed_after_construction() {
        let hotkey = Arc::new(Mutex::new(None));
        let tool = Arc::new(Mutex::new(Some(VoiceInputTool::Other)));
        let access = PhoneVoiceAccess {
            send_input: Arc::new(SendInputRuntime::new()),
            audio: Arc::new(AudioRuntime::new()),
            hotkey: Arc::clone(&hotkey),
            tool: Arc::clone(&tool),
            virtual_hid: None,
            transcript: None,
        };

        assert_eq!(access.tool_now(), Some(VoiceInputTool::Other));
        assert_eq!(access.hotkey_now(), None);

        *lock(&tool) = Some(VoiceInputTool::Vokie);
        *lock(&hotkey) = Some(KeyChord {
            keys: vec![KeyCode::LeftControl, KeyCode::LeftWindows],
        });

        assert_eq!(access.tool_now(), Some(VoiceInputTool::Vokie));
        assert_eq!(
            access.hotkey_now(),
            Some(KeyChord {
                keys: vec![KeyCode::LeftControl, KeyCode::LeftWindows],
            })
        );
    }

    #[test]
    fn typeless_phone_session_holds_until_stop_tap() {
        let mut tap = TypelessTap::new();
        let now = Instant::now();
        assert_eq!(
            tap.begin_immediate(3, now),
            vec![TypelessTapStep::StartTap],
            "手机路径必须立即发第一次点按"
        );
        assert!(tap.on_start_tap_succeeded(now).is_empty());

        let mut session = PhoneVoiceSession {
            typeless: Some(tap),
            audio_generation: Some(3),
            session_id: 3,
            ..PhoneVoiceSession::default()
        };
        assert!(session.is_holding(), "Typeless 录音中必须算作持有");
        assert!(session.has_audio());

        let mut tap = session.typeless.take().expect("Typeless 状态");
        assert_eq!(
            tap.on_stream_stopped(),
            vec![TypelessTapStep::Drain { generation: 3 }],
            "松手先排空 CABLE"
        );
        assert_eq!(
            tap.on_drain_finished(),
            vec![TypelessTapStep::StopTap],
            "排空后才发第二次点按"
        );
        assert!(
            tap.stop_tap_not_before().is_some(),
            "两次点按之间必须留出最小间隔"
        );
    }

    /// 手机路径按下时只发一次 StartTap，不按厂家按住和弦。
    #[test]
    fn phone_typeless_start_injects_one_start_tap() {
        let calls = std::cell::RefCell::new(Vec::new());
        let tap = start_typeless_with(7, 7, |stage, session_id| {
            calls
                .borrow_mut()
                .push(format!("tap:{}:{session_id}", stage.label()));
            Ok(())
        })
        .expect("起点按成功");

        assert_eq!(calls.into_inner(), vec!["tap:start:7"]);
        assert!(tap.has_started_tap());
    }

    #[test]
    fn phone_typeless_session_remembers_configured_chord() {
        let custom = KeyChord {
            keys: vec![KeyCode::LeftAlt],
        };
        let tap =
            start_typeless_with_chord(11, 11, custom.clone(), |_, _| Ok(())).expect("起点按成功");
        assert_eq!(tap.chord(), custom);
    }

    #[test]
    fn phone_typeless_start_failure_propagates() {
        let error = start_typeless_with(8, 8, |_, _| Err("inject failed".to_owned()))
            .expect_err("起点按失败必须返回错误");
        assert_eq!(error, "inject failed");
    }

    /// 松开必须先排空，再发 StopTap；排空失败也不能把 Typeless 留在录音状态。
    #[test]
    fn phone_typeless_finish_drains_before_stop_tap_and_survives_drain_failure() {
        let mut tap = start_typeless_with(9, 9, |_, _| Ok(())).expect("起点按成功");
        let calls = std::cell::RefCell::new(Vec::new());
        finish_typeless_with(
            &mut tap,
            9,
            Some(9),
            |generation| {
                calls.borrow_mut().push(format!("drain:{generation}"));
                Err("drain failed".to_owned())
            },
            |stage, session_id| {
                calls
                    .borrow_mut()
                    .push(format!("tap:{}:{session_id}", stage.label()));
                Ok(())
            },
        );

        assert_eq!(calls.into_inner(), vec!["drain:9", "tap:stop:9"]);
        assert_eq!(
            tap.phase(),
            crate::typeless_tap::TypelessTapPhase::Idle,
            "StopTap 后状态必须回到 Idle"
        );
    }

    /// 第一次点按尚未成功时，释放不得补发第二次点按（Typeless 根本没开始）。
    #[test]
    fn release_of_unstarted_typeless_session_does_not_inject() {
        let send_input = SendInputRuntime::new();
        let audio = AudioRuntime::new();
        let mut tap = TypelessTap::new();
        let _ = tap.begin_immediate(4, Instant::now());
        let mut session = PhoneVoiceSession {
            typeless: Some(tap),
            session_id: 4,
            ..PhoneVoiceSession::default()
        };

        release(&send_input, &audio, &mut session);

        assert!(!session.is_holding());
    }

    /// 手机语音与实体遥控器共用回眸捕获，但来源必须标成手机通道。
    #[test]
    fn phone_voice_writes_a_phone_remote_transcript() {
        let (transcript, captured) = transcript_runtime("", "手机语音");
        let access = PhoneVoiceAccess {
            send_input: Arc::new(SendInputRuntime::new()),
            audio: Arc::new(AudioRuntime::new()),
            hotkey: Arc::new(Mutex::new(None)),
            tool: Arc::new(Mutex::new(Some(VoiceInputTool::Vokie))),
            virtual_hid: None,
            transcript: Some(transcript),
        };

        let session = access.begin_transcript().expect("回眸捕获已开启");
        assert!(!session.session_id().is_empty());
        access.bind_transcript(&session);
        access.finish_transcript(&session);

        let record = captured
            .recv_timeout(Duration::from_secs(2))
            .expect("手机语音应形成回眸记录");
        assert_eq!(record.text, "手机语音");
        assert_eq!(record.source, TranscriptSource::PhoneRemote);
        assert_eq!(record.application_name, "Chrome");
    }

    /// 有虚拟 HID 时按下走设备层，释放必须成对。
    #[test]
    fn virtual_hid_press_and_release_are_paired() {
        let send_input = SendInputRuntime::new();
        let audio = AudioRuntime::new();
        let hid = Arc::new(FakeVirtualHid::default());

        let hold = press_virtual_hid(hid.as_ref(), 1).expect("虚拟 HID 按下应成功");
        assert_eq!(hid.presses.load(Ordering::SeqCst), 1);

        let mut session = PhoneVoiceSession {
            held: Some(HeldTrigger::VirtualHid {
                hold,
                cancel_key: None,
            }),
            ..PhoneVoiceSession::default()
        };
        assert!(session.is_holding());
        release(&send_input, &audio, &mut session);
        assert_eq!(hid.releases.load(Ordering::SeqCst), 1);
        assert!(!session.is_holding());
    }
}
