//! 语音开始/结束提示音（issue #652）。
//!
//! 声音设计：代码合成两段短促正弦滑音，不携带音频文件——开始为上行
//! （D5 587 Hz → A5 880 Hz），结束为下行（A5 → D5），各 150 ms，首尾淡入淡出。
//! 参考同类开源实现的设计思路（见 `ATTRIBUTION.md`）：Whispering 的合成滑音、
//! VoiceInk 的平方音量曲线、Handy 的"就绪后才响/不阻塞语音"边界。
//!
//! 边界：
//! - 触发由 ATVV 语音会话事件驱动（`on_voice_stream_started` / `on_voice_stream_stopped`
//!   / `on_voice_session_interrupted`），只在"音频真的开始/结束"时响，迟到或重复事件
//!   由 [`CueMachine`] 配对吸收。
//! - 播放走独立工作线程 + 优先播最新一条（快按快放时结束音直接截断开始音），
//!   绝不阻塞 BLE 工作线程；任何失败只记日志并静默放弃，不影响语音主链路。
//! - 输出固定使用系统默认播放端点（与语音写入的 CABLE 端点分离）；若默认端点本身
//!   是虚拟声卡（CABLE Input 等），跳过播放——否则提示音会进 `CABLE Output` 被
//!   输入法转写进去。
//! - 每次提示音"开流 → 播放 → 关流"，播完即释放，不长期占用输出流。
//! - 蓝牙端点（枚举器 `BTHENUM`/`BTHHFENUM`）空闲时 A2DP 唤醒慢：播放前加 350ms
//!   静音预热 + 150ms 静音尾（2026-12-29 AirPods Pro 实测：无预热/仅 150ms 预热
//!   会被蓝牙唤醒吞掉流开头，250ms 起完整听到）；扬声器/有线耳机零预热零延迟。

use sayall_core::{normalize_voice_cue_volume, DEFAULT_VOICE_CUE_VOLUME};
use std::sync::Mutex;
#[cfg(windows)]
use std::time::Duration;

/// 提示音采样率：与语音渲染管线一致（16 kHz）。
pub const SAMPLE_RATE: u32 = 16_000;
/// 单段提示音时长（毫秒）。
pub const TONE_MS: u32 = 150;
const TONE_SAMPLES: usize = (SAMPLE_RATE as usize * TONE_MS as usize) / 1000;
/// 滑音前 100 ms 从起点滑到终点，其余保持终点频率。
const GLIDE_SECONDS: f32 = 0.10;
/// 淡入 10 ms，避免起始爆音。
const FADE_IN_SAMPLES: usize = 160;
/// 100% 音量时的峰值幅度（约 −12 dBFS；实际增益再乘 `volume²`）。
const PEAK_AMPLITUDE: f32 = 0.25;
const START_FROM_HZ: f32 = 587.0;
const START_TO_HZ: f32 = 880.0;
#[cfg(windows)]
const RENDER_CHANNELS: usize = 2;
/// WAVEFORMATEXTENSIBLE 通道掩码：SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT。
#[cfg(windows)]
const RENDER_CHANNEL_MASK: u32 = 0x3;
#[cfg(windows)]
const PLAYBACK_POLL_INTERVAL: Duration = Duration::from_millis(5);
/// 单条提示音从打开端点到播完的总预算（硬上限）；蓝牙输出冷唤醒可能到秒级
/// （Handy #703 同类现场），给足余量但不无限等待，到点停流并记失败。
#[cfg(windows)]
const PLAYBACK_BUDGET: Duration = Duration::from_millis(3_000);
/// 蓝牙耳机（A2DP/HFP）空闲时链路休眠/唤醒慢：2026-12-29 AirPods Pro 实测
/// （播报时间线探针）：无预热或仅 150ms 预热时流开头被吞（听不到或只听到后面的音），
/// 250ms 起两轮都完整听到；取 350ms 预热 + 150ms 静音尾，确保提示音落在链路活跃后、
/// 且不会在音刚写完就被关流截断。普通扬声器/有线耳机不加预热（保持即时）。
const BLUETOOTH_PREROLL_MS: u32 = 350;
const BLUETOOTH_TAIL_MS: u32 = 150;

fn gatt_note(message: String) {
    #[cfg(windows)]
    crate::ble::gatt_note(message);
    #[cfg(not(windows))]
    let _ = message;
}

/// 提示音类型：开始（上行）或结束（下行）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CueKind {
    Start,
    Stop,
}

impl CueKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
        }
    }
}

/// 语音会话 → 提示音的配对状态机。
///
/// 一次语音会话只响一对声音：`on_stream_started` 在空闲时给出开始音；重复的开始
/// 事件被忽略。`on_stream_stopped` 与 `on_session_interrupted` 都只在实际处于
/// 会话中时给出结束音，因此"松手后收尾失败再走中止""断连后再清理"等重复路径
/// 不会放第二遍结束音。
#[derive(Debug, Default)]
pub struct CueMachine {
    active: bool,
}

impl CueMachine {
    pub const fn new() -> Self {
        Self { active: false }
    }

    pub fn on_stream_started(&mut self) -> Option<CueKind> {
        if self.active {
            return None;
        }
        self.active = true;
        Some(CueKind::Start)
    }

    pub fn on_stream_stopped(&mut self) -> Option<CueKind> {
        self.finish()
    }

    pub fn on_session_interrupted(&mut self) -> Option<CueKind> {
        self.finish()
    }

    fn finish(&mut self) -> Option<CueKind> {
        if !self.active {
            return None;
        }
        self.active = false;
        Some(CueKind::Stop)
    }
}

/// 默认播放端点名是否属于虚拟声卡（提示音不能写进会被录音端捕获的通道）。
pub fn cue_output_is_virtual_cable(raw_name: &str) -> bool {
    if crate::is_virtual_cable_output_name(raw_name) {
        return true;
    }
    let normalized = raw_name.trim().to_lowercase();
    normalized.contains("vb-audio")
        || normalized.contains("virtual cable")
        || normalized.contains("cable in")
}

fn is_bluetooth_enumerator(enumerator_name: &str) -> bool {
    enumerator_name
        .trim()
        .to_ascii_uppercase()
        .starts_with("BTH")
}

/// 是否蓝牙音频端点：优先看 `PKEY_Device_EnumeratorName`（`BTHENUM` / `BTHHFENUM`），
/// 属性读不到（空）时回退到旧启发式（名称/ID 含 bluetooth / 蓝牙 / bthenum）。
fn is_bluetooth_endpoint(enumerator_name: &str, id: &str, name: &str) -> bool {
    if is_bluetooth_enumerator(enumerator_name) {
        return true;
    }
    if !enumerator_name.trim().is_empty() {
        return false;
    }
    let normalized_name = name.to_ascii_lowercase();
    let normalized_id = id.to_ascii_lowercase();
    normalized_id.contains("bthenum")
        || normalized_id.contains("bluetooth")
        || normalized_name.contains("bluetooth")
        || normalized_name.contains("蓝牙")
}

/// 蓝牙端点需要静音预热/尾部（毫秒）；其余端点返回 `(0, 0)`。
fn wakeup_padding_ms(enumerator_name: &str, id: &str, name: &str) -> (u32, u32) {
    if is_bluetooth_endpoint(enumerator_name, id, name) {
        (BLUETOOTH_PREROLL_MS, BLUETOOTH_TAIL_MS)
    } else {
        (0, 0)
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn output_kind(enumerator_name: &str, id: &str, name: &str) -> &'static str {
    if cue_output_is_virtual_cable(name) {
        return "virtual_cable";
    }
    if is_bluetooth_endpoint(enumerator_name, id, name) {
        "bluetooth"
    } else {
        "speakers"
    }
}

/// 按预热/尾部静音包裹提示音采样（单声道 16-bit）：蓝牙端点用静音预热唤醒 A2DP
/// 链路、尾部静音防止提示音刚写完就被关流截断；其余端点预热/尾部均为 0。
fn with_wakeup_padding(kind: CueKind, volume: f32, pre_roll_ms: u32, tail_ms: u32) -> Vec<i16> {
    let samples_for = |ms: u32| SAMPLE_RATE as usize * ms as usize / 1000;
    let tone = synthesize(kind, volume);
    let mut samples =
        Vec::with_capacity(samples_for(pre_roll_ms) + tone.len() + samples_for(tail_ms));
    samples.extend(std::iter::repeat(0i16).take(samples_for(pre_roll_ms)));
    samples.extend_from_slice(&tone);
    samples.extend(std::iter::repeat(0i16).take(samples_for(tail_ms)));
    samples
}

/// 合成单声道 16-bit 提示音采样；音量按平方曲线缩放到 `PEAK_AMPLITUDE`。
///
/// 纯函数：同参数输出确定，便于单测锁住方向、时长、幅度与首尾静音。
pub fn synthesize(kind: CueKind, volume: f32) -> Vec<i16> {
    let volume = normalize_voice_cue_volume(volume);
    let amplitude = PEAK_AMPLITUDE * volume * volume;
    let (from_hz, to_hz) = match kind {
        CueKind::Start => (START_FROM_HZ, START_TO_HZ),
        CueKind::Stop => (START_TO_HZ, START_FROM_HZ),
    };
    let mut phase = 0.0_f32;
    let mut samples = Vec::with_capacity(TONE_SAMPLES);
    // 以最后一个采样为淡出终点：末样本严格为 0，避免收尾爆音。
    let tone_span_seconds = (TONE_SAMPLES - 1) as f32 / SAMPLE_RATE as f32;
    for index in 0..TONE_SAMPLES {
        let seconds = index as f32 / SAMPLE_RATE as f32;
        let progress = (seconds / GLIDE_SECONDS).min(1.0);
        let hertz = from_hz * (to_hz / from_hz).powf(progress);
        phase = (phase + hertz / SAMPLE_RATE as f32).fract();
        let fade_in = (index as f32 / FADE_IN_SAMPLES as f32).min(1.0);
        let fade_out = (1.0 - seconds / tone_span_seconds).clamp(0.0, 1.0);
        let sample = amplitude * fade_in * fade_out * (phase * std::f32::consts::TAU).sin();
        samples.push(
            (sample * i16::MAX as f32)
                .round()
                .clamp(i16::MIN as f32, i16::MAX as f32) as i16,
        );
    }
    samples
}

/// 单声道采样展开为左右同声的双声道交织字节（与语音渲染同一掩码，见 issue #643）。
#[cfg(windows)]
fn interleave_dual_mono(samples: &[i16]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(samples.len() * RENDER_CHANNELS * 2);
    for sample in samples {
        let le = sample.to_le_bytes();
        for _ in 0..RENDER_CHANNELS {
            bytes.extend_from_slice(&le);
        }
    }
    bytes
}

#[derive(Debug, Clone, Copy)]
struct CueConfig {
    enabled: bool,
    volume: f32,
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq)]
struct CueCommand {
    kind: CueKind,
    volume: f32,
}

static CONFIG: Mutex<CueConfig> = Mutex::new(CueConfig {
    enabled: false,
    volume: DEFAULT_VOICE_CUE_VOLUME,
});
static MACHINE: Mutex<CueMachine> = Mutex::new(CueMachine::new());

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 设置变更时更新提示音配置（启动装载与界面保存都走这里）。
pub fn configure(enabled: bool, volume: f32) {
    *lock(&CONFIG) = CueConfig {
        enabled,
        volume: normalize_voice_cue_volume(volume),
    };
}

/// 语音流真正开始（`audio.begin_session` 成功）后调用。
pub fn on_voice_stream_started() {
    let cue = lock(&MACHINE).on_stream_started();
    dispatch(cue, "stream_started");
}

/// 收到遥控器 `STREAM_STOP`（松手）时调用。
pub fn on_voice_stream_stopped() {
    let cue = lock(&MACHINE).on_stream_stopped();
    dispatch(cue, "stream_stopped");
}

/// 语音会话被中止（断连/超时/收尾失败）时调用；只在会话进行中才会响结束音。
pub fn on_voice_session_interrupted() {
    let cue = lock(&MACHINE).on_session_interrupted();
    dispatch(cue, "session_interrupted");
}

fn dispatch(cue: Option<CueKind>, event: &'static str) {
    let Some(kind) = cue else {
        return;
    };
    let config = *lock(&CONFIG);
    if !config.enabled {
        gatt_note(format!(
            "voice_cue event={event} action=dispatch kind={} result=skipped reason=disabled",
            kind.label()
        ));
        return;
    }
    if config.volume <= 0.0 {
        gatt_note(format!(
            "voice_cue event={event} action=dispatch kind={} result=skipped reason=volume_zero",
            kind.label()
        ));
        return;
    }
    #[cfg(windows)]
    {
        if enqueue(CueCommand {
            kind,
            volume: config.volume,
        }) {
            gatt_note(format!(
                "voice_cue event={event} action=dispatch kind={} result=queued volume={:.2}",
                kind.label(),
                config.volume
            ));
        } else {
            gatt_note(format!(
                "voice_cue event={event} action=dispatch kind={} result=failed reason=worker_unavailable",
                kind.label()
            ));
        }
    }
    #[cfg(not(windows))]
    let _ = (event, config.volume);
}

#[cfg(windows)]
mod playback {
    use super::*;
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::OnceLock;
    use std::thread;
    use std::time::Instant;
    use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

    static WORKER: OnceLock<Option<Sender<CueCommand>>> = OnceLock::new();

    pub(super) fn enqueue(command: CueCommand) -> bool {
        let sender = WORKER.get_or_init(|| {
            let (sender, receiver) = mpsc::channel();
            match thread::Builder::new()
                .name("sayall-voice-cue".to_owned())
                .spawn(move || worker_loop(receiver))
            {
                Ok(_) => Some(sender),
                Err(_) => None,
            }
        });
        sender
            .as_ref()
            .is_some_and(|sender| sender.send(command).is_ok())
    }

    struct WasapiApartment;

    impl Drop for WasapiApartment {
        fn drop(&mut self) {
            wasapi::deinitialize();
        }
    }

    fn wasapi_code(error: &wasapi::WasapiError) -> String {
        match error {
            wasapi::WasapiError::Windows(inner) => format!("0x{:08X}", inner.code().0 as u32),
            _ => "unknown".to_owned(),
        }
    }

    /// 读取端点枚举器名（`PKEY_Device_EnumeratorName` = `{a45c254e-df1c-4efd-8020-67d146a850e0},24`）：
    /// 蓝牙 A2DP 端点为 `BTHENUM`、Hands-Free 为 `BTHHFENUM`；扬声器为 `HDAUDIO`/`INTELAUDIO` 等。
    /// 读不到返回 `None`（调用方回退旧名称启发式）。只读公开属性，不记录设备名。
    fn device_enumerator_name(device_id: &str) -> Option<String> {
        use windows::core::{GUID, HSTRING};
        use windows::Win32::Foundation::PROPERTYKEY;
        use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator};
        use windows::Win32::System::Com::StructuredStorage::{
            PropVariantClear, PropVariantToString, PROPVARIANT,
        };
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL, STGM_READ};
        use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
        if device_id.trim().is_empty() {
            return None;
        }
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = enumerator.GetDevice(&HSTRING::from(device_id)).ok()?;
            let store: IPropertyStore = device.OpenPropertyStore(STGM_READ).ok()?;
            let key = PROPERTYKEY {
                fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
                pid: 24,
            };
            let mut value: PROPVARIANT = store.GetValue(&key).ok()?;
            let mut buffer = [0u16; 128];
            let converted = PropVariantToString(&value, &mut buffer);
            let _ = PropVariantClear(&mut value);
            converted.ok()?;
            let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
            if len == 0 {
                return None;
            }
            Some(String::from_utf16_lossy(&buffer[..len]))
        }
    }

    fn worker_loop(receiver: Receiver<CueCommand>) {
        if wasapi::initialize_mta().is_err() {
            gatt_note(
                "voice_cue action=worker result=failed reason=initialize_mta_failed".to_owned(),
            );
            return;
        }
        let _apartment = WasapiApartment;
        let mut pending: Option<CueCommand> = None;
        loop {
            let Some(command) = next_command(&mut pending, &receiver) else {
                break;
            };
            if let PlayOutcome::Interrupted(next) = play_command(command, &receiver) {
                pending = Some(next);
            }
        }
    }

    /// 取下一条待播提示音：被打断交回的命令优先，其次取队列里的下一条。
    ///
    /// 2026-12-29 现场（issue #652 验收）：旧实现在这里把积压队列「只留最新」，
    /// 当一次 `STREAM_START` 紧随 `session_interrupted` 且 65ms 内又 `STREAM_STOP`
    /// 时，中间的开始音命令被吞掉（日志有 dispatch queued 却无对应 play）。
    /// 现在每条命令都会被执行——新音只打断「正在播放」的那一条，队列里的不会被丢弃。
    pub(super) fn next_command(
        pending: &mut Option<CueCommand>,
        receiver: &Receiver<CueCommand>,
    ) -> Option<CueCommand> {
        pending.take().or_else(|| receiver.recv().ok())
    }

    enum PlayOutcome {
        Finished,
        Interrupted(CueCommand),
    }

    /// 播放一条提示音；若播放中收到更新的提示音，停止当前音并返回给主循环。
    fn play_command(command: CueCommand, receiver: &Receiver<CueCommand>) -> PlayOutcome {
        let started = Instant::now();
        let kind = command.kind.label();
        let volume = command.volume;
        let device = match DeviceEnumerator::new()
            .and_then(|enumerator| enumerator.get_default_device(&Direction::Render))
        {
            Ok(device) => device,
            Err(error) => {
                gatt_note(format!(
                    "voice_cue action=play kind={kind} result=failed reason=default_output_unavailable error_code={} elapsed_ms={}",
                    wasapi_code(&error),
                    started.elapsed().as_millis()
                ));
                return PlayOutcome::Finished;
            }
        };
        let name = device.get_friendlyname().unwrap_or_default();
        let id = device.get_id().unwrap_or_default();
        let enumerator_name = device_enumerator_name(&id).unwrap_or_default();
        let output = output_kind(&enumerator_name, &id, &name);
        if cue_output_is_virtual_cable(&name) {
            gatt_note(format!(
                "voice_cue action=play kind={kind} result=skipped reason=default_output_virtual_cable output_kind={output} volume={volume:.2} elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            return PlayOutcome::Finished;
        }
        let (pre_roll_ms, tail_ms) = wakeup_padding_ms(&enumerator_name, &id, &name);
        let samples = with_wakeup_padding(command.kind, volume, pre_roll_ms, tail_ms);
        if samples.iter().all(|sample| *sample == 0) {
            gatt_note(format!(
                "voice_cue action=play kind={kind} result=skipped reason=volume_too_low volume={volume:.2} elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            return PlayOutcome::Finished;
        }
        let mut client = match device.get_iaudioclient() {
            Ok(client) => client,
            Err(error) => {
                gatt_note(format!(
                    "voice_cue action=play kind={kind} result=failed reason=client_unavailable error_code={} elapsed_ms={}",
                    wasapi_code(&error),
                    started.elapsed().as_millis()
                ));
                return PlayOutcome::Finished;
            }
        };
        // 预热：读一次设备混音格式会把端点音频引擎拉起来，避免冷引擎 Initialize
        // 直接拿到 0x8889000A（同语音渲染路径的现场经验）。
        let _ = client.get_mixformat();
        let default_period = match client.get_device_period() {
            Ok((period, _)) => period,
            Err(error) => {
                gatt_note(format!(
                    "voice_cue action=play kind={kind} result=failed reason=device_period_unavailable error_code={} elapsed_ms={}",
                    wasapi_code(&error),
                    started.elapsed().as_millis()
                ));
                return PlayOutcome::Finished;
            }
        };
        let format = WaveFormat::new(
            16,
            16,
            &SampleType::Int,
            SAMPLE_RATE as usize,
            RENDER_CHANNELS,
            Some(RENDER_CHANNEL_MASK),
        );
        if let Err(error) = client.initialize_client(
            &format,
            &Direction::Render,
            &StreamMode::PollingShared {
                autoconvert: true,
                buffer_duration_hns: default_period,
            },
        ) {
            gatt_note(format!(
                "voice_cue action=play kind={kind} result=failed reason=initialize_client_failed error_code={} elapsed_ms={}",
                wasapi_code(&error),
                started.elapsed().as_millis()
            ));
            return PlayOutcome::Finished;
        }
        let render_client = match client.get_audiorenderclient() {
            Ok(render_client) => render_client,
            Err(error) => {
                gatt_note(format!(
                    "voice_cue action=play kind={kind} result=failed reason=render_client_unavailable error_code={} elapsed_ms={}",
                    wasapi_code(&error),
                    started.elapsed().as_millis()
                ));
                return PlayOutcome::Finished;
            }
        };
        let deadline = started + PLAYBACK_BUDGET;
        let total_frames = samples.len();
        let mut written = 0_usize;
        let mut stream_started = false;
        let mut failure: Option<(&'static str, String)> = None;
        let outcome = loop {
            // 最新一条优先：播到一半来了新提示音，立刻停掉当前音。
            if let Ok(next) = receiver.try_recv() {
                gatt_note(format!(
                    "voice_cue action=play kind={kind} result=interrupted reason=superseded elapsed_ms={}",
                    started.elapsed().as_millis()
                ));
                break PlayOutcome::Interrupted(next);
            }
            if Instant::now() >= deadline {
                failure = Some((
                    if written < total_frames {
                        "playback_timeout"
                    } else {
                        "drain_timeout"
                    },
                    "timeout".to_owned(),
                ));
                break PlayOutcome::Finished;
            }
            if written < total_frames {
                match client.get_available_space_in_frames() {
                    Ok(available) if available > 0 => {
                        let frames = (available as usize).min(total_frames - written);
                        let bytes = interleave_dual_mono(&samples[written..written + frames]);
                        if let Err(error) = render_client.write_to_device(frames, &bytes, None) {
                            failure = Some(("write_failed", wasapi_code(&error)));
                            break PlayOutcome::Finished;
                        }
                        written += frames;
                        if !stream_started {
                            if let Err(error) = client.start_stream() {
                                failure = Some(("start_stream_failed", wasapi_code(&error)));
                                break PlayOutcome::Finished;
                            }
                            stream_started = true;
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        failure = Some(("available_space_failed", wasapi_code(&error)));
                        break PlayOutcome::Finished;
                    }
                }
            } else {
                match client.get_current_padding() {
                    Ok(0) => break PlayOutcome::Finished,
                    Ok(_) => {}
                    Err(error) => {
                        failure = Some(("padding_failed", wasapi_code(&error)));
                        break PlayOutcome::Finished;
                    }
                }
            }
            thread::sleep(PLAYBACK_POLL_INTERVAL);
        };
        if stream_started {
            let _ = client.stop_stream();
        }
        match failure {
            Some((reason, code)) => gatt_note(format!(
                "voice_cue action=play kind={kind} result=failed reason={reason} error_code={code} output_kind={output} elapsed_ms={}",
                started.elapsed().as_millis()
            )),
            None => {
                if matches!(outcome, PlayOutcome::Finished) {
                    gatt_note(format!(
                        "voice_cue action=play kind={kind} result=passed output_kind={output} volume={volume:.2} tone_ms={TONE_MS} preroll_ms={pre_roll_ms} tail_ms={tail_ms} elapsed_ms={}",
                        started.elapsed().as_millis()
                    ));
                }
            }
        }
        outcome
    }
}

#[cfg(windows)]
fn enqueue(command: CueCommand) -> bool {
    playback::enqueue(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(samples: &[i16]) -> i32 {
        samples
            .iter()
            .map(|sample| i32::from(*sample).abs())
            .max()
            .unwrap_or(0)
    }

    fn rising_zero_crossings(samples: &[i16]) -> usize {
        samples
            .windows(2)
            .filter(|pair| pair[0] <= 0 && pair[1] > 0)
            .count()
    }

    #[test]
    fn start_tone_rises_and_stop_tone_falls() {
        let start = synthesize(CueKind::Start, 1.0);
        let stop = synthesize(CueKind::Stop, 1.0);
        let half = start.len() / 2;
        assert!(rising_zero_crossings(&start[..half]) < rising_zero_crossings(&start[half..]));
        assert!(rising_zero_crossings(&stop[..half]) > rising_zero_crossings(&stop[half..]));
    }

    #[test]
    fn tones_are_short_bounded_and_fade_at_both_ends() {
        for kind in [CueKind::Start, CueKind::Stop] {
            let samples = synthesize(kind, 1.0);
            assert_eq!(samples.len(), TONE_SAMPLES);
            let peak = peak(&samples);
            let max_expected = (PEAK_AMPLITUDE * i16::MAX as f32).ceil() as i32;
            assert!(peak <= max_expected, "peak {peak} > {max_expected}");
            assert!(peak > max_expected / 2, "tone too quiet: {peak}");
            assert_eq!(samples[0], 0);
            assert_eq!(samples[samples.len() - 1], 0);
        }
    }

    #[test]
    fn volume_scales_with_squared_curve_and_normalizes_bad_values() {
        let full = peak(&synthesize(CueKind::Start, 1.0));
        let half = peak(&synthesize(CueKind::Start, 0.5));
        // 0.5² = 0.25：允许 ±1 个量化单位。
        assert!((half - full / 4).abs() <= 2, "half={half} full={full}");
        assert_eq!(peak(&synthesize(CueKind::Start, 0.0)), 0);
        let clamped = peak(&synthesize(CueKind::Start, 5.0));
        assert_eq!(clamped, full);
        let nan = peak(&synthesize(CueKind::Start, f32::NAN));
        let default = peak(&synthesize(CueKind::Start, DEFAULT_VOICE_CUE_VOLUME));
        assert_eq!(nan, default);
    }

    #[test]
    fn machine_emits_one_paired_start_stop_per_session() {
        let mut machine = CueMachine::new();
        assert_eq!(machine.on_stream_started(), Some(CueKind::Start));
        // 重复开始（例如重复通知）不重复响。
        assert_eq!(machine.on_stream_started(), None);
        assert_eq!(machine.on_stream_stopped(), Some(CueKind::Stop));
        // 收尾失败再走中止路径不重复响结束音。
        assert_eq!(machine.on_session_interrupted(), None);
        assert_eq!(machine.on_stream_stopped(), None);
        assert_eq!(machine.on_session_interrupted(), None);
    }

    #[test]
    fn machine_stop_without_start_stays_silent_and_interrupts_pair() {
        let mut machine = CueMachine::new();
        assert_eq!(machine.on_stream_stopped(), None);
        assert_eq!(machine.on_session_interrupted(), None);
        assert_eq!(machine.on_stream_started(), Some(CueKind::Start));
        assert_eq!(machine.on_session_interrupted(), Some(CueKind::Stop));
        // 上一轮结束后下一轮正常再来一对。
        assert_eq!(machine.on_stream_started(), Some(CueKind::Start));
        assert_eq!(machine.on_stream_stopped(), Some(CueKind::Stop));
    }

    #[test]
    fn virtual_cable_outputs_are_detected() {
        for name in [
            "CABLE Input (VB-Audio Virtual Cable)",
            "CABLE In 16 Ch (2- VB-Audio Virtual Cable)",
            "CABLE-A Input (VB-Audio Cable A)",
            "VB-Audio Virtual Cable",
        ] {
            assert!(cue_output_is_virtual_cable(name), "{name}");
        }
        for name in ["Speakers (Realtek Audio)", "Headphones (WH-1000XM5)", ""] {
            assert!(!cue_output_is_virtual_cable(name), "{name}");
        }
        assert_eq!(
            output_kind("HDAUDIO", "{0.0.0.00000000}.{x}", "Headphones (WH-1000XM5)"),
            "speakers"
        );
        assert_eq!(
            output_kind(
                "ROOT",
                "{0.0.0.00000000}.{x}",
                "CABLE Input (VB-Audio Virtual Cable)"
            ),
            "virtual_cable"
        );
    }

    #[test]
    fn bluetooth_endpoints_get_wakeup_padding_and_kind() {
        // AirPods Pro 实测（2026-12-29）：A2DP 枚举器 BTHENUM；Hands-Free 为 BTHHFENUM。
        assert!(is_bluetooth_enumerator("BTHENUM"));
        assert!(is_bluetooth_enumerator("BTHHFENUM"));
        assert!(is_bluetooth_enumerator("bthenum"));
        assert!(!is_bluetooth_enumerator("HDAUDIO"));
        assert!(!is_bluetooth_enumerator("INTELAUDIO"));

        assert_eq!(
            wakeup_padding_ms("BTHENUM", "{id}", "耳机 (AirPods Pro)"),
            (BLUETOOTH_PREROLL_MS, BLUETOOTH_TAIL_MS)
        );
        assert_eq!(
            wakeup_padding_ms("BTHHFENUM", "{id}", "Headset (AirPods)"),
            (BLUETOOTH_PREROLL_MS, BLUETOOTH_TAIL_MS)
        );
        // 普通扬声器/有线耳机（HDAUDIO/INTELAUDIO）保持零预热。
        assert_eq!(
            wakeup_padding_ms("HDAUDIO", "{id}", "Speakers (Realtek Audio)"),
            (0, 0)
        );
        assert_eq!(
            wakeup_padding_ms("INTELAUDIO", "{id}", "Headphones (WH-1000XM5)"),
            (0, 0)
        );
        // 枚举器属性读不到（空）时才回退到名称/ID 启发式。
        assert_eq!(
            wakeup_padding_ms("", "{id}", "Bluetooth Headset"),
            (BLUETOOTH_PREROLL_MS, BLUETOOTH_TAIL_MS)
        );
        assert_eq!(wakeup_padding_ms("", "{id}", "Speakers"), (0, 0));

        // 日志分类：AirPods 这类名字里不含 Bluetooth 的端点也算 bluetooth。
        assert_eq!(
            output_kind("BTHENUM", "{id}", "耳机 (AirPods Pro)"),
            "bluetooth"
        );
        assert_eq!(output_kind("BTHHFENUM", "{id}", "Headset"), "bluetooth");
        assert_eq!(
            output_kind("HDAUDIO", "{id}", "Headphones (WH-1000XM5)"),
            "speakers"
        );
    }

    #[test]
    fn wakeup_padding_wraps_tone_with_silence() {
        let silence = |ms: u32| SAMPLE_RATE as usize * ms as usize / 1000;
        let tone = synthesize(CueKind::Start, 1.0);
        let padded = with_wakeup_padding(CueKind::Start, 1.0, 350, 150);
        assert_eq!(padded.len(), silence(350) + tone.len() + silence(150));
        assert!(padded[..silence(350)].iter().all(|sample| *sample == 0));
        assert_eq!(
            &padded[silence(350)..silence(350) + tone.len()],
            tone.as_slice()
        );
        assert!(padded[silence(350) + tone.len()..]
            .iter()
            .all(|sample| *sample == 0));
        // 普通端点无预热/尾部时与裸提示音完全一致。
        assert_eq!(with_wakeup_padding(CueKind::Start, 1.0, 0, 0), tone);
    }

    #[cfg(windows)]
    #[test]
    fn dual_mono_interleaves_each_sample_into_both_channels() {
        let bytes = interleave_dual_mono(&[1, -1, 0x1234]);
        assert_eq!(bytes.len(), 3 * 4);
        assert_eq!(&bytes[0..4], &[0x01, 0x00, 0x01, 0x00]);
        assert_eq!(&bytes[4..8], &[0xFF, 0xFF, 0xFF, 0xFF]);
        assert_eq!(&bytes[8..12], &[0x34, 0x12, 0x34, 0x12]);
    }

    #[cfg(windows)]
    #[test]
    fn queued_cue_commands_are_never_dropped() {
        use playback::next_command;
        let (sender, receiver) = std::sync::mpsc::channel();
        let start = CueCommand {
            kind: CueKind::Start,
            volume: 1.0,
        };
        let stop = CueCommand {
            kind: CueKind::Stop,
            volume: 1.0,
        };
        for command in [start, stop, start] {
            sender.send(command).unwrap();
        }
        drop(sender);
        // 被打断交回的命令优先，随后按到达顺序逐条处理，三连发不丢任何一条。
        let mut pending = Some(stop);
        let mut kinds = Vec::new();
        while let Some(command) = next_command(&mut pending, &receiver) {
            kinds.push(command.kind);
        }
        assert_eq!(
            kinds,
            vec![CueKind::Stop, CueKind::Start, CueKind::Stop, CueKind::Start]
        );
    }
}
