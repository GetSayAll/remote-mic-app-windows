use crate::{AudioEndpoint, AudioPhase, AudioSnapshot, PlatformError};
use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicU64, AtomicU8, Ordering},
    mpsc::{self, Receiver, Sender, SyncSender},
    Arc, Mutex, MutexGuard,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use wasapi::{
    AudioClient, AudioClock, AudioRenderClient, DeviceEnumerator, Direction, SampleType,
    StreamMode, WaveFormat,
};

const SOURCE_SAMPLE_RATE: usize = 16_000;
/// 渲染输出声道数：BLE 语音是单声道，写到端点时左右同声复制为双声道。
///
/// issue #643：旧实现请求 1 声道且不给通道掩码，wasapi 0.24 默认生成
/// `(1 << 1) - 1 = 0x1`（前左），共享模式引擎因此只把语音映射到立体声端点的
/// 左声道，`CABLE Output` 右声道恒为 0；只取右声道或做 (L+R)/2 的下游会收不到
/// 或掉 6 dB。
const RENDER_CHANNELS: usize = 2;
/// WAVEFORMATEXTENSIBLE 通道掩码：SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT。
const RENDER_CHANNEL_MASK: u32 = 0x3;
const PREBUFFER_SAMPLES: usize = 480;
const MAX_QUEUE_SAMPLES: usize = SOURCE_SAMPLE_RATE * 2;
/// 停流排空前追加 160ms 静音（对齐 Remote Buddy held-dictation 的 160ms 尾静音）：
/// 输入法在按住键抬起前收到完整尾音和短暂静音，减少“说完立刻松手”时截尾或改走剪贴板。
const VOICE_STOP_TRAILING_SILENCE_SAMPLES: usize = SOURCE_SAMPLE_RATE * 160 / 1000;
const MESSAGE_QUEUE_CAPACITY: usize = 256;
const POLL_INTERVAL: Duration = Duration::from_millis(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(3);
const SESSION_MUTE_WATCH_INTERVAL: Duration = Duration::from_millis(100);
const PUMP_PROGRESS_INTERVAL: Duration = Duration::from_secs(1);
static AUDIO_ATTEMPT_SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// 0x8889000A = AUDCLNT_E_DEVICE_IN_USE。
const WASAPI_DEVICE_IN_USE: i32 = 0x8889_000A_u32 as i32;

/// 0x88890004 = AUDCLNT_E_DEVICE_INVALIDATED。
///
/// WTS 会话断开/重连会关闭音频会话，旧 `IAudioClient` 从此失效；微软文档要求
/// 释放旧客户端并在同一端点上重新 Activate，而不是继续复用或重试旧对象。
const WASAPI_DEVICE_INVALIDATED: i32 = 0x8889_0004_u32 as i32;

/// 端点初始化重试档位（毫秒；0 = 首次尝试，其后为失败后的等待）。
///
/// 为什么需要（2026-10-02 现场，VB-CABLE 16 Ch 端点）：选择「CABLE In 16 Ch
/// (2- VB-Audio Virtual Cable)」时 `Initialize` 两次返回 0x8889000A，界面直接
/// 报错、用户只能改选别的设备；同一参数在独立探针里（先读一次混音格式再
/// Initialize）可稳定成功，两个渲染端点回环到 CABLE Output 均有信号（探针
/// `examples/cable_loopback_probe.rs`）。判定为瞬态占用：先读混音格式预热
/// 音频引擎，再按档重试。总预算 3.05s，显著小于 IPC 请求超时（10s）。
const OPEN_RETRY_DELAYS_MS: [u64; 5] = [0, 150, 400, 900, 1600];

/// 兜底端点的重试档位：短促两档即可（用户已经等过一次完整重试，兜底要快）。
const OPEN_FALLBACK_RETRY_DELAYS_MS: [u64; 2] = [0, 200];

/// 语音键按下时的失效恢复：只做一次快速尝试，避免拖慢起播。
///
/// 会话重连后端点一般已经可打开；若这次仍失败，下一次按键会再试，用户不必重选设备。
const OPEN_RECOVERY_FAST_DELAYS_MS: [u64; 1] = [0];
const OPEN_RECOVERY_FAST_FALLBACK_DELAYS_MS: [u64; 1] = [0];

/// 断连原因标记：0 表示未收到 `OnSessionDisconnected`。
const DISCONNECT_REASON_NONE: u8 = 0;

fn is_endpoint_in_use(error: &wasapi::WasapiError) -> bool {
    matches!(error, wasapi::WasapiError::Windows(inner) if inner.code().0 == WASAPI_DEVICE_IN_USE)
}

fn is_device_invalidated(error: &wasapi::WasapiError) -> bool {
    matches!(error, wasapi::WasapiError::Windows(inner) if inner.code().0 == WASAPI_DEVICE_INVALIDATED)
}

/// WASAPI 错误分类：只有 `AUDCLNT_E_DEVICE_INVALIDATED` 需要重建客户端，
/// 其它失败继续保持原有的 `Audio(_)` 形状，避免把真实错误掩盖成“可恢复”。
fn wasapi_audio_error(operation: &'static str, error: wasapi::WasapiError) -> PlatformError {
    if is_device_invalidated(&error) {
        PlatformError::AudioDeviceInvalidated
    } else {
        audio_error(operation, error)
    }
}

fn windows_audio_error(operation: &'static str, error: windows::core::Error) -> PlatformError {
    if error.code().0 == WASAPI_DEVICE_INVALIDATED {
        PlatformError::AudioDeviceInvalidated
    } else {
        audio_error(operation, error)
    }
}

fn disconnect_reason_code(reason: wasapi::DisconnectReason) -> u8 {
    use wasapi::DisconnectReason;
    match reason {
        DisconnectReason::DeviceRemoval => 1,
        DisconnectReason::ServerShutdown => 2,
        DisconnectReason::FormatChanged => 3,
        DisconnectReason::SessionLogoff => 4,
        DisconnectReason::SessionDisconnected => 5,
        DisconnectReason::ExclusiveModeOverride => 6,
        DisconnectReason::Unknown => 7,
    }
}

/// 断开原因只落了稳定英文 token；不记录端点名称、ID 或用户身份。
fn disconnect_reason_name(code: u8) -> &'static str {
    match code {
        1 => "device_removal",
        2 => "server_shutdown",
        3 => "format_changed",
        4 => "session_logoff",
        5 => "session_disconnected",
        6 => "exclusive_mode_override",
        7 => "unknown",
        _ => "none",
    }
}

/// 端点友好名括号里的设备描述（去掉 Windows 的同名消歧编号，如 `2- `）。
///
/// `CABLE In 16 Ch (2- VB-Audio Virtual Cable)` → `vb-audio virtual cable`；
/// 没有括号时返回 `None`（不猜）。
fn device_description(name: &str) -> Option<String> {
    let start = name.find('(')?;
    let end = name.rfind(')')?;
    if end <= start + 1 {
        return None;
    }
    let inner = name[start + 1..end].trim();
    let without_index = match inner.find("- ") {
        Some(index) if inner[..index].trim().chars().all(|c| c.is_ascii_digit()) => {
            inner[index + 2..].trim()
        }
        _ => inner,
    };
    if without_index.is_empty() {
        None
    } else {
        Some(without_index.to_lowercase())
    }
}

/// 同一台虚拟声卡设备上的其它 CABLE 候选（取括号里的设备描述相同者）。
///
/// 现场（2026-10-02）：`CABLE In 16 Ch (… VB-Audio Virtual Cable)` 初始化被占用时，
/// 同设备的 `扬声器 (… VB-Audio Virtual Cable)` 能正常推流，且两个端点回环到
/// `CABLE Output` 都有信号（`examples/cable_loopback_probe.rs`）——允许自动兜底，
/// 避免把用户堵在错误提示上。跨设备的候选绝不兜底（A/B 声卡的录音端不是输入法
/// 监听的 `CABLE Output`，静默换设备会让整条语音链断掉）。
fn same_device_virtual_cable_candidates(
    failed: &AudioEndpoint,
    endpoints: &[AudioEndpoint],
) -> Vec<AudioEndpoint> {
    let Some(device) = device_description(&failed.name) else {
        return Vec::new();
    };
    endpoints
        .iter()
        .filter(|endpoint| endpoint.id != failed.id)
        .filter(|endpoint| endpoint.is_virtual_cable_candidate)
        .filter(|endpoint| device_description(&endpoint.name).is_some_and(|other| other == device))
        .cloned()
        .collect()
}

pub struct AudioRuntime {
    sender: SyncSender<AudioMessage>,
    state: Arc<Mutex<AudioSnapshot>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl AudioRuntime {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::sync_channel(MESSAGE_QUEUE_CAPACITY);
        let state = Arc::new(Mutex::new(AudioSnapshot::default()));
        let worker_state = Arc::clone(&state);
        let worker = thread::Builder::new()
            .name("sayall-wasapi".to_owned())
            .spawn(move || worker_loop(receiver, worker_state));

        match worker {
            Ok(worker) => Self {
                sender,
                state,
                worker: Mutex::new(Some(worker)),
            },
            Err(error) => {
                *lock(&state) = failed_snapshot(format!("无法启动 WASAPI 工作线程：{error}"));
                Self {
                    sender,
                    state,
                    worker: Mutex::new(None),
                }
            }
        }
    }

    pub fn snapshot(&self) -> AudioSnapshot {
        lock(&self.state).clone()
    }

    pub fn failure(&self) -> Option<String> {
        let snapshot = lock(&self.state);
        if snapshot.phase == AudioPhase::Failed {
            Some(
                snapshot
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "WASAPI 音频流失败".to_owned()),
            )
        } else {
            None
        }
    }

    pub fn list_endpoints(&self) -> Result<Vec<AudioEndpoint>, PlatformError> {
        self.request(REQUEST_TIMEOUT, |reply| AudioMessage::ListEndpoints {
            reply,
        })
    }

    pub fn select_endpoint(&self, endpoint_id: String) -> Result<AudioSnapshot, PlatformError> {
        self.request(REQUEST_TIMEOUT, |reply| AudioMessage::SelectEndpoint {
            endpoint_id,
            reply,
        })
    }

    pub fn restore_endpoint(
        &self,
        endpoint_id: String,
        expected_name: String,
    ) -> Result<AudioSnapshot, PlatformError> {
        self.request(REQUEST_TIMEOUT, |reply| AudioMessage::RestoreEndpoint {
            endpoint_id,
            expected_name,
            reply,
        })
    }

    pub fn begin_session(&self, generation: u64) -> Result<AudioSnapshot, PlatformError> {
        self.request(REQUEST_TIMEOUT, |reply| AudioMessage::BeginSession {
            generation,
            reply,
        })
    }

    pub fn enqueue_samples(&self, generation: u64, samples: Vec<i16>) -> Result<(), PlatformError> {
        match self.sender.try_send(AudioMessage::Samples {
            generation,
            samples,
        }) {
            Ok(()) => Ok(()),
            // 2026-12-10 第二次现场：worker 被系统争用压住时，32 深的消息队列会**先于**
            // PCM 队列满（PCM 全程 32000 没超），原来的做法是返回 AudioQueueOverflow
            // 中止整段。这里只丢这一帧（15 ms），会话继续。
            Err(mpsc::TrySendError::Full(AudioMessage::Samples { samples, .. })) => {
                log_frame_drop(samples.len() as u64);
                Ok(())
            }
            Err(mpsc::TrySendError::Full(_)) => Ok(()),
            Err(mpsc::TrySendError::Disconnected(_)) => Err(PlatformError::AudioWorkerUnavailable),
        }
    }

    pub fn finish_session(&self, generation: u64) -> Result<AudioSnapshot, PlatformError> {
        self.request(DRAIN_TIMEOUT, |reply| AudioMessage::FinishSession {
            generation,
            reply,
        })
    }

    pub fn interrupt_session(&self) -> Result<AudioSnapshot, PlatformError> {
        self.request(REQUEST_TIMEOUT, |reply| AudioMessage::Interrupt { reply })
    }

    fn request<T>(
        &self,
        timeout: Duration,
        make_message: impl FnOnce(Sender<Result<T, PlatformError>>) -> AudioMessage,
    ) -> Result<T, PlatformError> {
        let (reply, response) = mpsc::channel();
        self.sender
            .send(make_message(reply))
            .map_err(|_| PlatformError::AudioWorkerUnavailable)?;
        response
            .recv_timeout(timeout)
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => PlatformError::AudioOperationTimedOut,
                mpsc::RecvTimeoutError::Disconnected => PlatformError::AudioWorkerUnavailable,
            })?
    }
}

impl Drop for AudioRuntime {
    fn drop(&mut self) {
        let _ = self.sender.send(AudioMessage::Shutdown);
        if let Some(worker) = lock(&self.worker).take() {
            let _ = worker.join();
        }
    }
}

enum AudioMessage {
    ListEndpoints {
        reply: Sender<Result<Vec<AudioEndpoint>, PlatformError>>,
    },
    SelectEndpoint {
        endpoint_id: String,
        reply: Sender<Result<AudioSnapshot, PlatformError>>,
    },
    RestoreEndpoint {
        endpoint_id: String,
        expected_name: String,
        reply: Sender<Result<AudioSnapshot, PlatformError>>,
    },
    BeginSession {
        generation: u64,
        reply: Sender<Result<AudioSnapshot, PlatformError>>,
    },
    Samples {
        generation: u64,
        samples: Vec<i16>,
    },
    FinishSession {
        generation: u64,
        reply: Sender<Result<AudioSnapshot, PlatformError>>,
    },
    Interrupt {
        reply: Sender<Result<AudioSnapshot, PlatformError>>,
    },
    Shutdown,
}

fn worker_loop(receiver: Receiver<AudioMessage>, state: Arc<Mutex<AudioSnapshot>>) {
    crate::ble::gatt_note(format!(
        "audio_worker phase=started backend=wasapi direction=render sample_rate=16000 channels={RENDER_CHANNELS} sample_format=s16"
    ));
    if let Err(error) = wasapi::initialize_mta().ok() {
        *lock(&state) = failed_snapshot(format!("WASAPI COM 初始化失败：{error}"));
        crate::ble::gatt_note(
            "audio_worker phase=completed terminal_result=failed error_domain=com error_code=initialize_mta_failed reason=wasapi_apartment_unavailable retryable=false".to_owned(),
        );
        return;
    }
    crate::ble::gatt_note("audio_worker phase=ready result=passed com_apartment=mta".to_owned());
    let _apartment = WasapiApartment;
    let mut sink: Option<AudioSink> = None;
    let mut queue = VecDeque::<i16>::new();
    let mut pending_drain: Option<(u64, Sender<Result<AudioSnapshot, PlatformError>>)> = None;

    loop {
        let is_active = sink.as_ref().is_some_and(AudioSink::is_active) || pending_drain.is_some();
        let message = if is_active {
            match receiver.recv_timeout(POLL_INTERVAL) {
                Ok(message) => Some(message),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match receiver.recv() {
                Ok(message) => Some(message),
                Err(_) => break,
            }
        };

        if let Some(message) = message {
            match message {
                AudioMessage::ListEndpoints { reply } => {
                    let started = Instant::now();
                    crate::ble::gatt_note("audio_endpoint action=list phase=requested".to_owned());
                    let result = list_endpoints();
                    match &result {
                        Ok(endpoints) => {
                            let cable_count = endpoints
                                .iter()
                                .filter(|endpoint| endpoint.is_virtual_cable_candidate)
                                .count();
                            let bluetooth_count = endpoints
                                .iter()
                                .filter(|endpoint| endpoint_kind(&endpoint.id, &endpoint.name) == "bluetooth")
                                .count();
                            let inactive_counts = render_endpoint_inactive_counts().ok();
                            let (disabled_count, unplugged_count, not_present_count) =
                                inactive_counts.unwrap_or((0, 0, 0));
                            crate::ble::gatt_note(format!(
                                "audio_endpoint action=list phase=completed terminal_result=passed active_count={} active_virtual_cable_count={cable_count} active_bluetooth_count={bluetooth_count} active_other_count={} inactive_state_observed={} disabled_count={disabled_count} unplugged_count={unplugged_count} not_present_count={not_present_count} elapsed_ms={}",
                                endpoints.len(),
                                endpoints.len().saturating_sub(cable_count + bluetooth_count),
                                inactive_counts.is_some(),
                                started.elapsed().as_millis()
                            ));
                        }
                        Err(_) => crate::ble::gatt_note(format!(
                            "audio_endpoint action=list phase=completed terminal_result=failed error_domain=wasapi error_code=enumeration_failed reason=render_endpoint_enumeration_failed retryable=true elapsed_ms={}",
                            started.elapsed().as_millis()
                        )),
                    }
                    let _ = reply.send(result);
                }
                AudioMessage::SelectEndpoint { endpoint_id, reply } => {
                    let started = Instant::now();
                    let attempt_id = AUDIO_ATTEMPT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
                    crate::ble::gatt_note(format!(
                        "audio_endpoint attempt_id={attempt_id} action=select phase=requested source=user"
                    ));
                    if pending_drain.is_some()
                        || matches!(
                            lock(&state).phase,
                            AudioPhase::Streaming | AudioPhase::Draining
                        )
                    {
                        crate::ble::gatt_note(format!(
                            "audio_endpoint attempt_id={attempt_id} action=select phase=completed terminal_result=failed error_domain=state error_code=audio_busy reason=active_voice_session retryable=true elapsed_ms={}",
                            started.elapsed().as_millis()
                        ));
                        let _ = reply.send(Err(PlatformError::AudioBusy));
                        continue;
                    }
                    sink = None;
                    queue.clear();
                    let (opened, fell_back) =
                        open_with_sibling_fallback(&endpoint_id, attempt_id, "select");
                    match opened {
                        Ok(opened) => {
                            let kind = endpoint_kind(&endpoint_id, &opened.name);
                            let snapshot =
                                ready_snapshot(opened.endpoint_id.clone(), opened.name.clone());
                            sink = Some(opened);
                            *lock(&state) = snapshot.clone();
                            if fell_back {
                                crate::ble::gatt_note(format!(
                                    "audio_endpoint attempt_id={attempt_id} action=select phase=completed terminal_result=passed reason=fallback_sibling endpoint_kind={kind} elapsed_ms={}",
                                    started.elapsed().as_millis()
                                ));
                            }
                            crate::ble::gatt_note(format!(
                                "audio_endpoint attempt_id={attempt_id} action=select phase=completed terminal_result=passed endpoint_kind={kind} format_autoconvert=true sample_rate=16000 channels={RENDER_CHANNELS} elapsed_ms={}",
                                started.elapsed().as_millis()
                            ));
                            let _ = reply.send(Ok(snapshot));
                        }
                        Err(error) => {
                            *lock(&state) = failed_snapshot(error.to_string());
                            crate::ble::gatt_note(format!(
                                "audio_endpoint attempt_id={attempt_id} action=select phase=completed terminal_result=failed error_domain=wasapi error_code=open_failed reason=endpoint_format_or_state_unavailable retryable=true elapsed_ms={}",
                                started.elapsed().as_millis()
                            ));
                            let _ = reply.send(Err(error));
                        }
                    }
                }
                AudioMessage::RestoreEndpoint {
                    endpoint_id,
                    expected_name,
                    reply,
                } => {
                    if pending_drain.is_some()
                        || matches!(
                            lock(&state).phase,
                            AudioPhase::Streaming | AudioPhase::Draining
                        )
                    {
                        let _ = reply.send(Err(PlatformError::AudioBusy));
                        continue;
                    }
                    sink = None;
                    queue.clear();
                    let snapshot = restore_endpoint(&mut sink, &state, endpoint_id, expected_name);
                    let _ = reply.send(Ok(snapshot));
                }
                AudioMessage::BeginSession { generation, reply } => {
                    let started = Instant::now();
                    crate::ble::gatt_note(format!(
                        "audio_session generation={generation} action=begin phase=requested"
                    ));
                    let result = begin_session(&mut sink, &mut queue, &state, generation);
                    if let Err(error) = &result {
                        if is_audio_pipeline_failure(error) {
                            fail_audio(
                                &mut sink,
                                &mut queue,
                                &state,
                                error.clone(),
                                &mut pending_drain,
                            );
                        }
                    }
                    crate::ble::gatt_note(match &result {
                        Ok(snapshot) => format!(
                            "audio_session generation={generation} action=begin phase=completed terminal_result=passed queued_samples={} elapsed_ms={}",
                            snapshot.queued_samples,
                            started.elapsed().as_millis()
                        ),
                        Err(error) => format!(
                            "audio_session generation={generation} action=begin phase=completed terminal_result=failed error_domain=audio error_code={} reason=begin_rejected retryable=true elapsed_ms={}",
                            audio_error_code(error),
                            started.elapsed().as_millis()
                        ),
                    });
                    let _ = reply.send(result);
                }
                AudioMessage::Samples {
                    generation,
                    samples,
                } => match enqueue_samples(&mut queue, &state, generation, samples) {
                    Ok(()) | Err(PlatformError::AudioSessionMismatch) => {}
                    Err(error) => {
                        fail_audio(&mut sink, &mut queue, &state, error, &mut pending_drain);
                    }
                },
                AudioMessage::FinishSession { generation, reply } => {
                    crate::ble::gatt_note(format!(
                        "audio_session generation={generation} action=finish phase=requested queued_samples={} submitted_samples={}",
                        queue.len(),
                        lock(&state).submitted_samples
                    ));
                    let snapshot = lock(&state).clone();
                    if snapshot.phase != AudioPhase::Streaming || snapshot.generation != generation
                    {
                        let _ = reply.send(Err(PlatformError::AudioSessionMismatch));
                        crate::ble::gatt_note(format!(
                            "audio_session generation={generation} action=finish phase=completed terminal_result=failed error_domain=state error_code=session_mismatch reason=stale_or_duplicate_finish retryable=false"
                        ));
                        continue;
                    }
                    lock(&state).phase = AudioPhase::Draining;
                    let trailing = VOICE_STOP_TRAILING_SILENCE_SAMPLES
                        .min(MAX_QUEUE_SAMPLES.saturating_sub(queue.len()));
                    if trailing > 0 {
                        queue.extend(std::iter::repeat(0).take(trailing));
                    }
                    pending_drain = Some((generation, reply));
                }
                AudioMessage::Interrupt { reply } => {
                    // Read both fields under one guard. MutexGuard temporaries in the
                    // format! arguments live until the statement ends, so locking the
                    // same non-reentrant mutex twice there deadlocks the audio worker.
                    let (generation, submitted_samples) = {
                        let snapshot = lock(&state);
                        (snapshot.generation, snapshot.submitted_samples)
                    };
                    let started = Instant::now();
                    crate::ble::gatt_note(format!(
                        "audio_session generation={} action=interrupt phase=requested queued_samples={} submitted_samples={}",
                        generation,
                        queue.len(),
                        submitted_samples
                    ));
                    if let Some((_, pending_reply)) = pending_drain.take() {
                        let _ = pending_reply.send(Err(PlatformError::AudioSessionInterrupted));
                    }
                    let result = interrupt(&mut sink, &mut queue, &state);
                    if let Err(error) = &result {
                        if is_audio_pipeline_failure(error) {
                            fail_audio(
                                &mut sink,
                                &mut queue,
                                &state,
                                error.clone(),
                                &mut pending_drain,
                            );
                        }
                    }
                    crate::ble::gatt_note(match &result {
                        Ok(snapshot) => format!(
                            "audio_session generation={generation} action=interrupt phase=completed terminal_result=passed next_phase={} elapsed_ms={}",
                            audio_phase_name(snapshot.phase),
                            started.elapsed().as_millis()
                        ),
                        Err(error) => format!(
                            "audio_session generation={generation} action=interrupt phase=completed terminal_result=failed error_domain=audio error_code={} reason=reset_failed retryable=true elapsed_ms={}",
                            audio_error_code(error),
                            started.elapsed().as_millis()
                        ),
                    });
                    let _ = reply.send(result);
                }
                AudioMessage::Shutdown => {
                    crate::ble::gatt_note(
                        "audio_worker phase=stopping reason=app_shutdown".to_owned(),
                    );
                    if let Some((_, pending_reply)) = pending_drain.take() {
                        let _ = pending_reply.send(Err(PlatformError::AudioWorkerUnavailable));
                    }
                    let _ = interrupt(&mut sink, &mut queue, &state);
                    break;
                }
            }
        }

        if let Some(active_sink) = sink.as_mut() {
            let draining = pending_drain.is_some();
            match active_sink.pump(&mut queue, draining) {
                Ok(submitted) => {
                    let mut snapshot = lock(&state);
                    snapshot.queued_samples = queue.len() as u64;
                    snapshot.submitted_samples =
                        snapshot.submitted_samples.saturating_add(submitted as u64);
                }
                Err(error) => {
                    fail_audio(&mut sink, &mut queue, &state, error, &mut pending_drain);
                    continue;
                }
            }
        }

        if let Some((generation, reply)) = pending_drain.take() {
            let drained = match sink.as_ref() {
                Some(active_sink) => active_sink.is_drained(&queue),
                None => Ok(true),
            };
            match drained {
                Ok(true) => {
                    let result = finish_drain(&mut sink, &mut queue, &state, generation);
                    if let Err(error) = &result {
                        if is_audio_pipeline_failure(error) {
                            fail_audio(
                                &mut sink,
                                &mut queue,
                                &state,
                                error.clone(),
                                &mut pending_drain,
                            );
                        }
                    }
                    crate::ble::gatt_note(match &result {
                        Ok(snapshot) => format!(
                            "audio_session generation={generation} action=finish phase=completed terminal_result=passed submitted_samples={} queued_samples={}",
                            snapshot.submitted_samples, snapshot.queued_samples
                        ),
                        Err(error) => format!(
                            "audio_session generation={generation} action=finish phase=completed terminal_result=failed error_domain=audio error_code={} reason=drain_or_reset_failed retryable=true",
                            audio_error_code(error)
                        ),
                    });
                    let _ = reply.send(result);
                }
                Ok(false) => pending_drain = Some((generation, reply)),
                Err(error) => {
                    // `is_drained` 已经返回带分类的 PlatformError；再包一层会丢掉
                    // device_invalidated 等 error_code，日志就无法据此判读。
                    let _ = reply.send(Err(error.clone()));
                    fail_audio(&mut sink, &mut queue, &state, error, &mut pending_drain);
                }
            }
        }
    }
    crate::ble::gatt_note("audio_worker phase=completed terminal_result=passed".to_owned());
}

fn endpoint_kind(endpoint_id: &str, name: &str) -> &'static str {
    if crate::is_virtual_cable_output_name(name) {
        return "virtual_cable";
    }
    let normalized_name = name.to_ascii_lowercase();
    let normalized_id = endpoint_id.to_ascii_lowercase();
    if normalized_id.contains("bthenum")
        || normalized_id.contains("bluetooth")
        || normalized_name.contains("bluetooth")
        || normalized_name.contains("蓝牙")
    {
        "bluetooth"
    } else {
        "other"
    }
}

/// 需要释放 sink 并结束当前方案的音频失败。
///
/// `AudioDeviceInvalidated` 也必须走这条收尾路径：`finish_drain` 在 reset 时收到它
/// 会提前返回，如果不清理就会停留在 `Draining`，下一次 begin 被 `AudioBusy` 永久拒绝。
fn is_audio_pipeline_failure(error: &PlatformError) -> bool {
    matches!(
        error,
        PlatformError::Audio(_) | PlatformError::AudioDeviceInvalidated
    )
}

fn audio_error_code(error: &PlatformError) -> &'static str {
    match error {
        PlatformError::AudioEndpointNotSelected => "endpoint_not_selected",
        PlatformError::AudioBusy => "audio_busy",
        PlatformError::AudioQueueOverflow => "queue_overflow",
        PlatformError::AudioWorkerUnavailable => "worker_unavailable",
        PlatformError::AudioOperationTimedOut => "operation_timed_out",
        PlatformError::AudioSessionMismatch => "session_mismatch",
        PlatformError::AudioSessionInterrupted => "session_interrupted",
        PlatformError::AudioDeviceInvalidated => "device_invalidated",
        PlatformError::Audio(_) => "wasapi_failure",
        _ => "platform_failure",
    }
}

fn audio_phase_name(phase: AudioPhase) -> &'static str {
    match phase {
        AudioPhase::Unconfigured => "unconfigured",
        AudioPhase::Ready => "ready",
        AudioPhase::Streaming => "streaming",
        AudioPhase::Draining => "draining",
        AudioPhase::Failed => "failed",
        AudioPhase::Unsupported => "unsupported",
    }
}

fn list_endpoints() -> Result<Vec<AudioEndpoint>, PlatformError> {
    let enumerator =
        DeviceEnumerator::new().map_err(|error| wasapi_audio_error("创建端点枚举器", error))?;
    let collection = enumerator
        .get_device_collection(&Direction::Render)
        .map_err(|error| audio_error("枚举输出端点", error))?;
    let mut endpoints = Vec::new();
    for device in &collection {
        let device = device.map_err(|error| audio_error("读取输出端点", error))?;
        let id = device
            .get_id()
            .map_err(|error| audio_error("读取输出端点标识", error))?;
        let name = device
            .get_friendlyname()
            .map_err(|error| audio_error("读取输出端点名称", error))?;
        endpoints.push(AudioEndpoint {
            id,
            is_virtual_cable_candidate: crate::is_virtual_cable_output_name(&name),
            name,
        });
    }
    endpoints.sort_by(|left, right| {
        right
            .is_virtual_cable_candidate
            .cmp(&left.is_virtual_cable_candidate)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
    });
    Ok(endpoints)
}

/// 默认录音设备的探测结果缓存（2026-10-27）。
///
/// 为什么缓存：探测要 CoCreateInstance + 打开端点属性，毫秒级；它挂在**语音键按下**
/// 这条延迟敏感的路径上，不能每次按键都跑一遍。30 s 足够——用户在设置里换设备之后，
/// 最多隔一次按键就能在日志里看到变化。
static CAPTURE_PROBE_CACHE: std::sync::Mutex<Option<(Instant, String, bool)>> =
    std::sync::Mutex::new(None);

/// 系统默认**录音**设备的名字，以及它是不是 CABLE Output（2026-10-27）。
///
/// 为什么需要：用户把输入法的麦克风从「自动检测」改成 `CABLE Output` 之后准确率
/// 立刻正常——「自动检测」跟的是系统默认录音设备，而默认设备可能还是内置麦克风阵列
/// 或「立体声混音」。那种情况下按键链路、报告层合成、录音时长全都正常，
/// 只有识别结果不对（录到的是环境声/系统声），日志里此前**没有任何证据**。
///
/// 返回 `None` 表示枚举失败（不改任何行为，只少一行日志）。
pub fn capture_input_diagnosis() -> Option<(String, bool)> {
    const CACHE_TTL: Duration = Duration::from_secs(30);
    let mut cache = CAPTURE_PROBE_CACHE.lock().ok()?;
    if let Some((probed_at, name, is_cable)) = cache.as_ref() {
        if probed_at.elapsed() < CACHE_TTL {
            return Some((name.clone(), *is_cable));
        }
    }
    let probe = probe_default_capture();
    *cache = probe
        .as_ref()
        .map(|(name, is_cable)| (Instant::now(), name.clone(), *is_cable));
    probe
}

fn probe_default_capture() -> Option<(String, bool)> {
    let enumerator = DeviceEnumerator::new().ok()?;
    let device = enumerator.get_default_device(&Direction::Capture).ok()?;
    let name = device.get_friendlyname().ok()?;
    let is_cable_output = is_cable_capture_name(&name);
    Some((name, is_cable_output))
}

/// 录音端点名是否就是虚拟线的输出端（`CABLE Output`，16 通道驱动同名前缀）。
fn is_cable_capture_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("cable") && lower.contains("output")
}

fn render_endpoint_inactive_counts() -> windows::core::Result<(u32, u32, u32)> {
    use windows::Win32::Media::Audio::{
        eRender, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_DISABLED,
        DEVICE_STATE_NOTPRESENT, DEVICE_STATE_UNPLUGGED,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?;
    let count = |state| -> windows::core::Result<u32> {
        let collection = unsafe { enumerator.EnumAudioEndpoints(eRender, state) }?;
        unsafe { collection.GetCount() }
    };
    Ok((
        count(DEVICE_STATE_DISABLED)?,
        count(DEVICE_STATE_UNPLUGGED)?,
        count(DEVICE_STATE_NOTPRESENT)?,
    ))
}

/// 兜底候选：目标端点必须仍在端点列表里（否则无从判断"同设备"，不猜）。
fn sibling_fallback_candidates(
    endpoint_id: &str,
    endpoints: &[AudioEndpoint],
) -> Vec<AudioEndpoint> {
    match endpoints.iter().find(|endpoint| endpoint.id == endpoint_id) {
        Some(requested) => same_device_virtual_cable_candidates(requested, endpoints),
        None => Vec::new(),
    }
}

/// 打开端点；失败时按「同设备其它 CABLE 端点」兜底，返回 `(结果, 是否用了兜底)`。
///
/// **两条路径共用**（用户点选 / 启动恢复）。2026-10-08 的现场就是"各写一份、只修一条"：
/// 0x8889000A 的兜底 2026-10-02 只加在用户点选路径，启动恢复路径于是把
/// 「恢复上次选择的输出端点失败」直接甩给用户（重试 5 档全 0x8889000A，耗时 3.1 s）。
/// 抽成一个函数，以后不会再漂移。
///
/// 兜底只在「同设备」范围内换（`same_device_virtual_cable_candidates`）：跨设备静默换会让
/// 输入法监听的 `CABLE Output` 收不到声音。
fn open_with_sibling_fallback(
    endpoint_id: &str,
    attempt_id: u64,
    log_action: &str,
) -> (Result<AudioSink, PlatformError>, bool) {
    open_with_sibling_fallback_with_delays(
        endpoint_id,
        attempt_id,
        log_action,
        &OPEN_RETRY_DELAYS_MS,
        &OPEN_FALLBACK_RETRY_DELAYS_MS,
    )
}

fn open_with_sibling_fallback_with_delays(
    endpoint_id: &str,
    attempt_id: u64,
    log_action: &str,
    retry_delays_ms: &[u64],
    fallback_delays_ms: &[u64],
) -> (Result<AudioSink, PlatformError>, bool) {
    let opened = AudioSink::open(endpoint_id, attempt_id, retry_delays_ms);
    if opened.is_ok() {
        return (opened, false);
    }
    let endpoints = list_endpoints().unwrap_or_default();
    for candidate in sibling_fallback_candidates(endpoint_id, &endpoints) {
        crate::ble::gatt_note(format!(
            "audio_endpoint attempt_id={attempt_id} action={log_action} phase=fallback result=attempted endpoint_kind={}",
            endpoint_kind(&candidate.id, &candidate.name)
        ));
        if let Ok(sink) = AudioSink::open(&candidate.id, attempt_id, fallback_delays_ms) {
            return (Ok(sink), true);
        }
    }
    (opened, false)
}

fn restore_endpoint(
    sink: &mut Option<AudioSink>,
    state: &Arc<Mutex<AudioSnapshot>>,
    endpoint_id: String,
    expected_name: String,
) -> AudioSnapshot {
    let started = Instant::now();
    let attempt_id = AUDIO_ATTEMPT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    crate::ble::gatt_note(format!(
        "audio_endpoint attempt_id={attempt_id} action=restore phase=requested source=persisted_settings"
    ));
    let endpoints = match list_endpoints() {
        Ok(endpoints) => endpoints,
        Err(error) => {
            let snapshot = configured_failure_snapshot(
                endpoint_id,
                expected_name,
                format!("无法验证上次选择的输出端点：{error}"),
            );
            *lock(state) = snapshot.clone();
            crate::ble::gatt_note(format!(
                "audio_endpoint attempt_id={attempt_id} action=restore phase=completed terminal_result=failed error_domain=wasapi error_code=enumeration_failed reason=cannot_validate_persisted_endpoint retryable=true elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            return snapshot;
        }
    };
    if let Err(error) = validate_restored_endpoint(&endpoints, &endpoint_id, &expected_name) {
        let snapshot = configured_failure_snapshot(endpoint_id, expected_name, error);
        *lock(state) = snapshot.clone();
        crate::ble::gatt_note(format!(
            "audio_endpoint attempt_id={attempt_id} action=restore phase=completed terminal_result=failed error_domain=settings error_code=endpoint_identity_mismatch reason=persisted_endpoint_missing_or_changed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ));
        return snapshot;
    }

    let (opened, fell_back) = open_with_sibling_fallback(&endpoint_id, attempt_id, "restore");
    match opened {
        Ok(opened) => {
            let kind = endpoint_kind(&opened.endpoint_id, &opened.name);
            let snapshot = ready_snapshot(opened.endpoint_id.clone(), opened.name.clone());
            *sink = Some(opened);
            *lock(state) = snapshot.clone();
            if fell_back {
                crate::ble::gatt_note(format!(
                    "audio_endpoint attempt_id={attempt_id} action=restore phase=completed terminal_result=passed reason=fallback_sibling endpoint_kind={kind} elapsed_ms={}",
                    started.elapsed().as_millis()
                ));
            }
            crate::ble::gatt_note(format!(
                "audio_endpoint attempt_id={attempt_id} action=restore phase=completed terminal_result=passed endpoint_kind={kind} elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            snapshot
        }
        Err(error) => {
            let snapshot = configured_failure_snapshot(
                endpoint_id,
                expected_name,
                format!("恢复上次选择的输出端点失败：{error}"),
            );
            *lock(state) = snapshot.clone();
            crate::ble::gatt_note(format!(
                "audio_endpoint attempt_id={attempt_id} action=restore phase=completed terminal_result=failed error_domain=wasapi error_code=open_failed reason=persisted_endpoint_unavailable retryable=true elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            snapshot
        }
    }
}

fn validate_restored_endpoint(
    endpoints: &[AudioEndpoint],
    endpoint_id: &str,
    expected_name: &str,
) -> Result<(), String> {
    let Some(endpoint) = endpoints.iter().find(|endpoint| endpoint.id == endpoint_id) else {
        return Err("上次选择的输出端点当前不可用，请重新选择".to_owned());
    };
    if endpoint.name != expected_name {
        return Err(format!(
            "上次选择的输出端点名称已变为“{}”；为避免输出到错误设备，请重新选择",
            endpoint.name
        ));
    }
    Ok(())
}

fn ready_snapshot(endpoint_id: String, endpoint_name: String) -> AudioSnapshot {
    AudioSnapshot {
        phase: AudioPhase::Ready,
        selected_endpoint_id: Some(endpoint_id),
        selected_endpoint_name: Some(endpoint_name),
        queued_samples: 0,
        submitted_samples: 0,
        generation: 0,
        last_error: None,
    }
}

fn configured_failure_snapshot(
    endpoint_id: String,
    endpoint_name: String,
    error: String,
) -> AudioSnapshot {
    AudioSnapshot {
        phase: AudioPhase::Failed,
        selected_endpoint_id: Some(endpoint_id),
        selected_endpoint_name: Some(endpoint_name),
        last_error: Some(error),
        ..AudioSnapshot::default()
    }
}

/// 语音键按下时需要重建客户端的两种情形。
///
/// `MissingSink`：上一次流失败后 `fail_audio` 已释放客户端，但用户选择仍在内存里。
/// `InvalidatedSink`：收到了 `OnSessionDisconnected`，旧客户端已不可复用。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BeginRecovery {
    MissingSink,
    InvalidatedSink,
}

fn begin_recovery(has_sink: bool, invalidated: bool) -> Option<BeginRecovery> {
    if !has_sink {
        Some(BeginRecovery::MissingSink)
    } else if invalidated {
        Some(BeginRecovery::InvalidatedSink)
    } else {
        None
    }
}

fn selected_endpoint(state: &Arc<Mutex<AudioSnapshot>>) -> Option<(String, String)> {
    let snapshot = lock(state);
    match (
        snapshot.selected_endpoint_id.clone(),
        snapshot.selected_endpoint_name.clone(),
    ) {
        (Some(id), Some(name)) => Some((id, name)),
        _ => None,
    }
}

/// 按微软的 invalid-device 恢复步骤：释放旧客户端，校验端点身份，再在同一端点上重开。
///
/// 只重开用户当初选择的 id + name；端点消失或改名时失败关闭，交给用户重新选择。
/// 日志不含端点 ID、名称或设备身份。
fn reopen_selected_endpoint(
    sink: &mut Option<AudioSink>,
    state: &Arc<Mutex<AudioSnapshot>>,
    trigger: &'static str,
    disconnect_reason: Option<&'static str>,
) -> Result<(), PlatformError> {
    let (endpoint_id, expected_name) =
        selected_endpoint(state).ok_or(PlatformError::AudioEndpointNotSelected)?;
    let attempt_id = AUDIO_ATTEMPT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let started = Instant::now();
    let reason = disconnect_reason.unwrap_or("none");

    // 先释放旧 IAudioClient：失效后继续持有它只会让后续调用重复报错。
    *sink = None;
    crate::ble::gatt_note(format!(
        "audio_endpoint attempt_id={attempt_id} action=recover phase=requested trigger={trigger} disconnect_reason={reason}"
    ));

    let endpoints = match list_endpoints() {
        Ok(endpoints) => endpoints,
        Err(error) => {
            *lock(state) = configured_failure_snapshot(
                endpoint_id,
                expected_name,
                format!("无法验证上次选择的输出端点：{error}"),
            );
            crate::ble::gatt_note(format!(
                "audio_endpoint attempt_id={attempt_id} action=recover phase=completed terminal_result=failed trigger={trigger} error_domain=wasapi error_code=enumeration_failed reason=cannot_validate_selected_endpoint retryable=true elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            return Err(error);
        }
    };
    if let Err(error) = validate_restored_endpoint(&endpoints, &endpoint_id, &expected_name) {
        *lock(state) = configured_failure_snapshot(endpoint_id, expected_name, error.clone());
        crate::ble::gatt_note(format!(
            "audio_endpoint attempt_id={attempt_id} action=recover phase=completed terminal_result=failed trigger={trigger} error_domain=settings error_code=endpoint_identity_mismatch reason=selected_endpoint_missing_or_changed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ));
        return Err(PlatformError::Audio(error));
    }

    let (opened, fell_back) = open_with_sibling_fallback_with_delays(
        &endpoint_id,
        attempt_id,
        "recover",
        &OPEN_RECOVERY_FAST_DELAYS_MS,
        &OPEN_RECOVERY_FAST_FALLBACK_DELAYS_MS,
    );
    match opened {
        Ok(opened) => {
            let kind = endpoint_kind(&opened.endpoint_id, &opened.name);
            let snapshot = ready_snapshot(opened.endpoint_id.clone(), opened.name.clone());
            *sink = Some(opened);
            *lock(state) = snapshot;
            crate::ble::gatt_note(format!(
                "audio_endpoint attempt_id={attempt_id} action=recover phase=completed terminal_result=passed trigger={trigger} disconnect_reason={reason} endpoint_kind={kind} fell_back={fell_back} elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            Ok(())
        }
        Err(error) => {
            *lock(state) = configured_failure_snapshot(
                endpoint_id,
                expected_name,
                format!("重新连接所选输出端点失败：{error}"),
            );
            crate::ble::gatt_note(format!(
                "audio_endpoint attempt_id={attempt_id} action=recover phase=completed terminal_result=failed trigger={trigger} disconnect_reason={reason} error_domain=wasapi error_code={} reason=selected_endpoint_unavailable retryable=true elapsed_ms={}",
                audio_error_code(&error),
                started.elapsed().as_millis()
            ));
            Err(error)
        }
    }
}

fn begin_session(
    sink: &mut Option<AudioSink>,
    queue: &mut VecDeque<i16>,
    state: &Arc<Mutex<AudioSnapshot>>,
    generation: u64,
) -> Result<AudioSnapshot, PlatformError> {
    if matches!(
        lock(state).phase,
        AudioPhase::Streaming | AudioPhase::Draining
    ) {
        return Err(PlatformError::AudioBusy);
    }

    let disconnect_reason = sink.as_ref().and_then(AudioSink::invalidated_reason);
    if let Some(recovery) = begin_recovery(sink.is_some(), disconnect_reason.is_some()) {
        let trigger = match recovery {
            BeginRecovery::MissingSink => "begin_sink_missing",
            BeginRecovery::InvalidatedSink => "begin_device_invalidated",
        };
        reopen_selected_endpoint(sink, state, trigger, disconnect_reason)?;
    }

    match try_begin_session(sink, queue, state, generation) {
        Err(PlatformError::AudioDeviceInvalidated) => {
            // 事件订阅失败或断开发生在订阅之前：释放旧客户端再试一次。
            reopen_selected_endpoint(sink, state, "begin_retry", None)?;
            try_begin_session(sink, queue, state, generation)
        }
        other => other,
    }
}

fn try_begin_session(
    sink: &mut Option<AudioSink>,
    queue: &mut VecDeque<i16>,
    state: &Arc<Mutex<AudioSnapshot>>,
    generation: u64,
) -> Result<AudioSnapshot, PlatformError> {
    let Some(active_sink) = sink.as_mut() else {
        return Err(PlatformError::AudioEndpointNotSelected);
    };
    active_sink.ensure_unmuted("begin_session")?;
    active_sink
        .reset()
        .map_err(|error| wasapi_audio_error("重置 WASAPI 会话", error))?;
    queue.clear();
    let mut snapshot = lock(state);
    snapshot.phase = AudioPhase::Streaming;
    snapshot.queued_samples = 0;
    snapshot.submitted_samples = 0;
    snapshot.generation = generation;
    snapshot.last_error = None;
    Ok(snapshot.clone())
}

fn enqueue_samples(
    queue: &mut VecDeque<i16>,
    state: &Arc<Mutex<AudioSnapshot>>,
    generation: u64,
    samples: Vec<i16>,
) -> Result<(), PlatformError> {
    {
        let snapshot = lock(state);
        if snapshot.phase != AudioPhase::Streaming || snapshot.generation != generation {
            return Err(PlatformError::AudioSessionMismatch);
        }
    }
    // 2026-12-10 现场：端点时钟被系统争用拖慢（实测 11.9k/s vs 输入 15.4k/s）时，2 s 队列
    // 必然填满。原来的做法是 `AudioQueueOverflow` 中止整段，用户从头到尾一句话全丢；
    // 现在改为丢最旧、保留最近 2 s，会话继续——牺牲开头，保住后面还在说的话。
    let mut samples = samples;
    if samples.len() > MAX_QUEUE_SAMPLES {
        let skipped = samples.len() - MAX_QUEUE_SAMPLES;
        samples.drain(..skipped);
        log_queue_drop(skipped as u64);
    }
    let total = queue.len().saturating_add(samples.len());
    if total > MAX_QUEUE_SAMPLES {
        let drop_count = total - MAX_QUEUE_SAMPLES;
        let dropped = queue.drain(..drop_count).count();
        log_queue_drop(dropped as u64);
    }
    queue.extend(samples);
    lock(state).queued_samples = queue.len() as u64;
    Ok(())
}

/// 丢样本日志的节流器：同一类事件每秒最多一条，累积计数不丢。
struct DropLog {
    pending: AtomicU64,
    last_ms: AtomicU64,
}

impl DropLog {
    const fn new() -> Self {
        Self {
            pending: AtomicU64::new(0),
            last_ms: AtomicU64::new(0),
        }
    }

    fn record(&self, drop_count: u64, build: impl FnOnce(u64) -> String) {
        self.pending.fetch_add(drop_count, Ordering::Relaxed);
        static LOG_BASE: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        let now_ms = LOG_BASE.get_or_init(Instant::now).elapsed().as_millis() as u64;
        let last = self.last_ms.load(Ordering::Relaxed);
        if now_ms.saturating_sub(last) < 1000 {
            return;
        }
        if self
            .last_ms
            .compare_exchange(last, now_ms, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        let dropped = self.pending.swap(0, Ordering::Relaxed);
        crate::ble::gatt_note(build(dropped));
    }
}

static QUEUE_DROP_LOG: DropLog = DropLog::new();
static FRAME_DROP_LOG: DropLog = DropLog::new();

/// 丢最旧（PCM 队列满）。
fn log_queue_drop(drop_count: u64) {
    QUEUE_DROP_LOG.record(drop_count, |dropped| {
        format!(
            "audio_queue_dropped dropped_samples={dropped} kept_samples={MAX_QUEUE_SAMPLES} drop_policy=oldest reason=endpoint_slow"
        )
    });
}

/// 丢整帧（消息队列满，worker 被系统争用压住）。
fn log_frame_drop(drop_count: u64) {
    FRAME_DROP_LOG.record(drop_count, |dropped| {
        format!("audio_frame_dropped dropped_samples={dropped} reason=worker_busy retryable=true")
    });
}

fn finish_drain(
    sink: &mut Option<AudioSink>,
    queue: &mut VecDeque<i16>,
    state: &Arc<Mutex<AudioSnapshot>>,
    generation: u64,
) -> Result<AudioSnapshot, PlatformError> {
    let Some(active_sink) = sink.as_mut() else {
        return Err(PlatformError::AudioEndpointNotSelected);
    };
    active_sink
        .reset()
        .map_err(|error| wasapi_audio_error("结束 WASAPI 会话", error))?;
    queue.clear();
    let mut snapshot = lock(state);
    if snapshot.generation != generation {
        return Err(PlatformError::AudioSessionMismatch);
    }
    snapshot.phase = AudioPhase::Ready;
    snapshot.queued_samples = 0;
    snapshot.last_error = None;
    Ok(snapshot.clone())
}

fn interrupt(
    sink: &mut Option<AudioSink>,
    queue: &mut VecDeque<i16>,
    state: &Arc<Mutex<AudioSnapshot>>,
) -> Result<AudioSnapshot, PlatformError> {
    queue.clear();
    if let Some(active_sink) = sink.as_mut() {
        active_sink
            .reset()
            .map_err(|error| wasapi_audio_error("中断 WASAPI 会话", error))?;
    }
    let mut snapshot = lock(state);
    snapshot.phase = if sink.is_some() {
        snapshot.last_error = None;
        AudioPhase::Ready
    } else if snapshot.selected_endpoint_id.is_some() {
        AudioPhase::Failed
    } else {
        AudioPhase::Unconfigured
    };
    snapshot.queued_samples = 0;
    snapshot.generation = 0;
    Ok(snapshot.clone())
}

fn fail_audio(
    sink: &mut Option<AudioSink>,
    queue: &mut VecDeque<i16>,
    state: &Arc<Mutex<AudioSnapshot>>,
    error: PlatformError,
    pending_drain: &mut Option<(u64, Sender<Result<AudioSnapshot, PlatformError>>)>,
) {
    let snapshot_before = lock(state).clone();
    if matches!(
        snapshot_before.phase,
        AudioPhase::Streaming | AudioPhase::Draining
    ) {
        crate::ble::gatt_note(format!(
            "audio_session generation={} action=stream phase=completed terminal_result=failed error_domain=audio error_code={} reason=wasapi_pipeline_failed retryable=true queued_samples={} submitted_samples={}",
            snapshot_before.generation,
            audio_error_code(&error),
            queue.len(),
            snapshot_before.submitted_samples
        ));
    } else {
        crate::ble::gatt_note(format!(
            "audio_pipeline event=failure phase=observed error_domain=audio error_code={} reason=pre_stream_failure retryable=true",
            audio_error_code(&error)
        ));
    }
    if let Some((_, reply)) = pending_drain.take() {
        let _ = reply.send(Err(error.clone()));
    }
    queue.clear();
    sink.take();
    let mut snapshot = lock(state);
    snapshot.phase = AudioPhase::Failed;
    snapshot.queued_samples = 0;
    snapshot.last_error = Some(error.to_string());
}

struct AudioSink {
    endpoint_id: String,
    name: String,
    client: AudioClient,
    render_client: AudioRenderClient,
    session_volumes: Vec<windows::Win32::Media::Audio::ISimpleAudioVolume>,
    is_virtual_cable: bool,
    /// 与所选 CABLE 渲染端同设备的录音端（`CABLE Output`）静音检查句柄；
    /// 打开 sink 时解析一次，后续检查点复用，避免每次 100ms 监视都重新枚举。
    capture_targets: Vec<CableCaptureMuteTarget>,
    capture_targets_skipped: usize,
    started: bool,
    last_session_mute_check: Instant,
    /// `pump` 调用与“端点无可写空间”的次数；只在 1s 进度日志里聚合输出。
    pump_calls: u64,
    zero_space_polls: u64,
    last_pump_progress: Instant,
    /// `OnSessionDisconnected` 写入的原因码；0 = 未断开。
    disconnected_reason: Arc<AtomicU8>,
    /// 端点播放游标。`GetPosition` 的单位对 PCM 是**字节率**（16 kHz 双声道 s16 = 64000/s），
    /// 换算成样本要除以 block align。2026-12-10 现场用它证明「端点时钟掉速」而非我们写不进去。
    ///
    /// **只作诊断**：拿不到 `IAudioClock`（个别驱动/端点不支持）时保持 `None`，
    /// 日志写 `position_hz=unknown`，绝不因此让端点打不开——原本能用的机器必须照旧能用。
    clock: Option<AudioClock>,
    /// 上次进度行时的游标（样本）与其对应时刻，用于算每秒推进量。
    last_position_samples: u64,
    /// 持有订阅注册；drop 时自动 `UnregisterAudioSessionNotification`。
    _session_events: Option<wasapi::EventRegistration>,
}

fn register_session_events(
    control: wasapi::AudioSessionControl,
    attempt_id: u64,
    disconnected_reason: Arc<AtomicU8>,
) -> Option<wasapi::EventRegistration> {
    let mut callbacks = wasapi::EventCallbacks::new();
    callbacks.set_disconnected_callback(move |reason| {
        let code = disconnect_reason_code(reason);
        disconnected_reason.store(code, Ordering::SeqCst);
        crate::ble::gatt_note(format!(
            "audio_session attempt_id={attempt_id} event=disconnected reason={} retryable=true",
            disconnect_reason_name(code)
        ));
    });
    match control.register_session_notification(callbacks) {
        Ok(registration) => {
            crate::ble::gatt_note(format!(
                "audio_session attempt_id={attempt_id} event=disconnect_subscribe result=passed"
            ));
            Some(registration)
        }
        Err(_) => {
            crate::ble::gatt_note(format!(
                "audio_session attempt_id={attempt_id} event=disconnect_subscribe result=failed error_domain=wasapi retryable=true"
            ));
            None
        }
    }
}

/// 渲染格式：16 kHz / 16-bit 单声道 PCM 的左右同声双声道版本（掩码 FL|FR）。
///
/// 共享模式 + autoconvert 下引擎只做 16 kHz → 端点混音采样率的重采样；声道数与
/// 掩码按立体声声明，不再依赖引擎对单声道（前左）声道的映射。
fn render_format() -> WaveFormat {
    WaveFormat::new(
        16,
        16,
        &SampleType::Int,
        SOURCE_SAMPLE_RATE,
        RENDER_CHANNELS,
        Some(RENDER_CHANNEL_MASK),
    )
}

/// 把单声道 16-bit 小端 PCM 展开成左右同声的双声道交织字节（每帧 L、R 相同）。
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

impl AudioSink {
    fn open(
        endpoint_id: &str,
        attempt_id: u64,
        retry_delays_ms: &[u64],
    ) -> Result<Self, PlatformError> {
        let enumerator =
            DeviceEnumerator::new().map_err(|error| wasapi_audio_error("创建端点枚举器", error))?;
        let device = enumerator
            .get_device(endpoint_id)
            .map_err(|error| wasapi_audio_error("打开所选输出端点", error))?;
        let name = device
            .get_friendlyname()
            .map_err(|error| wasapi_audio_error("读取所选端点名称", error))?;
        let is_virtual_cable = crate::is_virtual_cable_output_name(&name);
        crate::ble::gatt_note(format!(
            "audio_endpoint attempt_id={attempt_id} action=open phase=properties_read result=passed endpoint_kind={} virtual_cable={is_virtual_cable}",
            endpoint_kind(endpoint_id, &name)
        ));
        ensure_cable_endpoint_unmuted(endpoint_id, is_virtual_cable, "open")?;
        let mut opened: Option<(AudioClient, i64)> = None;
        for (index, delay_ms) in retry_delays_ms.iter().enumerate() {
            if *delay_ms > 0 {
                thread::sleep(Duration::from_millis(*delay_ms));
            }
            let mut candidate = device
                .get_iaudioclient()
                .map_err(|error| wasapi_audio_error("创建 WASAPI 客户端", error))?;
            // 预热：读一次设备混音格式会把端点音频引擎拉起来；现场实证冷引擎
            // 直接 Initialize 会拿到 0x8889000A，读过之后同一参数即可成功。
            let _ = candidate.get_mixformat();
            let (default_period, _) = candidate
                .get_device_period()
                .map_err(|error| wasapi_audio_error("读取 WASAPI 设备周期", error))?;
            let format = render_format();
            match candidate.initialize_client(
                &format,
                &Direction::Render,
                &StreamMode::PollingShared {
                    autoconvert: true,
                    buffer_duration_hns: default_period,
                },
            ) {
                Ok(()) => {
                    crate::ble::gatt_note(format!(
                        "audio_endpoint attempt_id={attempt_id} action=open phase=client_initialized result=passed share_mode=shared autoconvert=true requested_sample_rate=16000 requested_channels={RENDER_CHANNELS} buffer_period_hns={default_period} open_attempt={}",
                        index + 1
                    ));
                    opened = Some((candidate, default_period));
                    break;
                }
                Err(error) if is_endpoint_in_use(&error) => {
                    let next = retry_delays_ms.get(index + 1).copied();
                    crate::ble::gatt_note(format!(
                        "audio_endpoint attempt_id={attempt_id} action=open phase=retry attempt={} hresult=0x{:08X} reason=endpoint_in_use next_delay_ms={}",
                        index + 1,
                        WASAPI_DEVICE_IN_USE as u32,
                        next.map_or(0, |value| value)
                    ));
                    if next.is_none() {
                        return Err(PlatformError::Audio(format!(
                            "初始化 16 kHz WASAPI 输出失败（{name}，设备被占用 0x{:08X}）：{error}",
                            WASAPI_DEVICE_IN_USE as u32
                        )));
                    }
                }
                Err(error) => {
                    return Err(PlatformError::Audio(format!(
                        "初始化 16 kHz WASAPI 输出失败（{name}）：{error}"
                    )));
                }
            }
        }
        let (client, _) = opened.ok_or_else(|| {
            PlatformError::Audio(format!(
                "初始化 16 kHz WASAPI 输出失败（{name}，重试后仍未取得音频客户端）"
            ))
        })?;
        // 会话控制用于两件事：CABLE 的 ducking 选择，以及 OnSessionDisconnected 诊断。
        // 非 CABLE 端点拿不到控制对象时不影响打开；事件订阅只是尽力而为。
        let session_control = match client.get_audiosessioncontrol() {
            Ok(control) => Some(control),
            Err(error) => {
                if is_virtual_cable {
                    return Err(wasapi_audio_error("访问 CABLE Input 的音频会话控制", error));
                }
                None
            }
        };
        if is_virtual_cable {
            let control = session_control.as_ref().ok_or_else(|| {
                PlatformError::Audio("无法访问 CABLE Input 的音频会话控制".to_owned())
            })?;
            control
                .set_ducking_preference(true)
                .map_err(|error| wasapi_audio_error("关闭 SayAll 会话的系统通信自动静音", error))?;
            crate::ble::gatt_note(
                "session_ducking_optout checkpoint=open result=ok enabled=true".to_owned(),
            );
        }
        let render_client = client
            .get_audiorenderclient()
            .map_err(|error| wasapi_audio_error("创建 WASAPI 渲染客户端", error))?;
        // 诊断用播放时钟：拿不到就降级成 unknown，不能让一个只读探针把端点打开搞失败。
        let clock = match client.get_audioclock() {
            Ok(clock) => Some(clock),
            Err(error) => {
                let hresult = match &error {
                    wasapi::WasapiError::Windows(inner) => inner.code().0 as u32,
                    _ => 0,
                };
                crate::ble::gatt_note(format!(
                    "audio_clock phase=unavailable reason=get_service_failed hresult=0x{hresult:08X} retryable=false"
                ));
                None
            }
        };
        let disconnected_reason = Arc::new(AtomicU8::new(DISCONNECT_REASON_NONE));
        let session_events = match session_control {
            Some(control) => {
                register_session_events(control, attempt_id, Arc::clone(&disconnected_reason))
            }
            None => {
                crate::ble::gatt_note(format!(
                    "audio_session attempt_id={attempt_id} event=disconnect_subscribe result=skipped reason=session_control_unavailable"
                ));
                None
            }
        };
        let mut sink = Self {
            endpoint_id: endpoint_id.to_owned(),
            name,
            client,
            render_client,
            session_volumes: Vec::new(),
            is_virtual_cable,
            capture_targets: Vec::new(),
            capture_targets_skipped: 0,
            started: false,
            last_session_mute_check: Instant::now(),
            pump_calls: 0,
            zero_space_polls: 0,
            last_pump_progress: Instant::now(),
            disconnected_reason,
            clock,
            last_position_samples: 0,
            _session_events: session_events,
        };
        sink.resolve_capture_targets("open", true);
        sink.ensure_capture_unmuted("open", true)?;
        sink.ensure_session_unmuted("open", true)?;
        Ok(sink)
    }

    fn invalidated_reason(&self) -> Option<&'static str> {
        let code = self.disconnected_reason.load(Ordering::SeqCst);
        (code != DISCONNECT_REASON_NONE).then(|| disconnect_reason_name(code))
    }

    /// 端点播放游标换算成样本数（PCM 位置单位是字节率，要除以 block align）。
    fn position_samples(&self) -> Option<u64> {
        self.clock
            .as_ref()?
            .get_position()
            .ok()
            .map(|pair| pair.0 / (RENDER_CHANNELS as u64 * 2))
    }

    fn ensure_unmuted(&mut self, checkpoint: &'static str) -> Result<(), PlatformError> {
        ensure_cable_endpoint_unmuted(&self.endpoint_id, self.is_virtual_cable, checkpoint)?;
        if self.is_virtual_cable && self.capture_targets.is_empty() {
            self.resolve_capture_targets(checkpoint, false);
        }
        self.ensure_capture_unmuted(checkpoint, true)?;
        self.ensure_session_unmuted(checkpoint, true)
    }

    fn resolve_capture_targets(&mut self, checkpoint: &'static str, announce_missing: bool) {
        if !self.is_virtual_cable {
            return;
        }
        match resolve_cable_capture_mute_targets(&self.name) {
            Ok((targets, skipped)) => {
                self.capture_targets = targets;
                self.capture_targets_skipped = skipped;
                if announce_missing && self.capture_targets.is_empty() {
                    crate::ble::gatt_note(format!(
                        "capture_endpoint_unmute checkpoint={checkpoint} result=skipped reason=capture_endpoint_not_found skipped={skipped}"
                    ));
                }
            }
            Err(error) => {
                self.capture_targets.clear();
                self.capture_targets_skipped = 0;
                if announce_missing {
                    crate::ble::gatt_note(format!(
                        "capture_endpoint_unmute checkpoint={checkpoint} result=skipped reason=enumeration_failed error_code={}",
                        audio_error_code(&error)
                    ));
                }
            }
        }
    }

    /// 与 Mac 端 `VirtualAudioDeviceLevelPolicy` 对齐：录音端（`CABLE Output`）明确
    /// 静音就解除并读回确认；未知/不可读不阻断；已知静音却无法解除时返回错误，
    /// 让语音会话失败，而不是继续制造"状态正常但输入法录到静音"的假象。
    /// 只解除静音，不修改音量标量。
    fn ensure_capture_unmuted(
        &mut self,
        checkpoint: &'static str,
        log_already_ok: bool,
    ) -> Result<(), PlatformError> {
        if !self.is_virtual_cable || self.capture_targets.is_empty() {
            return Ok(());
        }
        let started = Instant::now();
        let mut muted_before = 0_usize;
        let mut muted_after = 0_usize;
        let mut unreadable = 0_usize;
        let mut write_failed = false;
        let mut minimum_level = 1.0_f32;
        for target in &self.capture_targets {
            let Ok(mute) = (unsafe { target.volume.GetMute() }) else {
                unreadable += 1;
                continue;
            };
            let was_muted = mute.as_bool();
            if let Ok(level) = unsafe { target.volume.GetMasterVolumeLevelScalar() } {
                minimum_level = minimum_level.min(level);
            }
            if !capture_mute_requires_unmute(Some(was_muted)) {
                continue;
            }
            muted_before += 1;
            if unsafe { target.volume.SetMute(false, std::ptr::null()) }.is_err() {
                write_failed = true;
                muted_after += 1;
                continue;
            }
            match unsafe { target.volume.GetMute() } {
                Ok(value) if value.as_bool() => muted_after += 1,
                Ok(_) => {}
                Err(_) => unreadable += 1,
            }
        }
        if !capture_mute_repair_is_ready(write_failed, muted_after) {
            crate::ble::gatt_note(format!(
                "capture_endpoint_unmute checkpoint={checkpoint} result=failed reason=capture_unmute_failed endpoints={} skipped={} muted_before={muted_before} muted_after={muted_after} unreadable={unreadable} write_failed={write_failed} min_level={minimum_level:.3} elapsed_ms={}",
                self.capture_targets.len(),
                self.capture_targets_skipped,
                started.elapsed().as_millis()
            ));
            let message = if write_failed {
                "CABLE Output 解除静音失败".to_owned()
            } else {
                format!("CABLE Output 解除静音后仍有 {muted_after} 个端点处于静音")
            };
            return Err(PlatformError::Audio(message));
        }
        if muted_before > 0 || log_already_ok {
            let result = if muted_before > 0 {
                "unmuted"
            } else if unreadable == self.capture_targets.len() {
                "unknown"
            } else {
                "already_ok"
            };
            crate::ble::gatt_note(format!(
                "capture_endpoint_unmute checkpoint={checkpoint} result={result} endpoints={} skipped={} muted_before={muted_before} muted_after={muted_after} unreadable={unreadable} min_level={minimum_level:.3} elapsed_ms={}",
                self.capture_targets.len(),
                self.capture_targets_skipped,
                started.elapsed().as_millis()
            ));
        }
        Ok(())
    }

    fn ensure_session_unmuted(
        &mut self,
        checkpoint: &'static str,
        log_already_ok: bool,
    ) -> Result<(), PlatformError> {
        if !self.is_virtual_cable {
            return Ok(());
        }
        let started = Instant::now();
        self.last_session_mute_check = started;
        if self.session_volumes.is_empty() {
            self.session_volumes = process_audio_session_volumes(&self.endpoint_id)
                .map_err(|error| windows_audio_error("查找 SayAll 音频会话", error))?;
        }
        if self.session_volumes.is_empty() {
            crate::ble::gatt_note(format!(
                "session_unmute checkpoint={checkpoint} result=not_found elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            return Ok(());
        }

        let mut muted_before = 0_usize;
        let mut muted_after = 0_usize;
        let mut minimum_level = 1.0_f32;
        for volume in &self.session_volumes {
            let was_muted = unsafe { volume.GetMute() }
                .map_err(|error| windows_audio_error("读取 SayAll 会话静音状态", error))?
                .as_bool();
            minimum_level = minimum_level.min(
                unsafe { volume.GetMasterVolume() }
                    .map_err(|error| windows_audio_error("读取 SayAll 会话音量", error))?,
            );
            if was_muted {
                muted_before += 1;
                unsafe { volume.SetMute(false, std::ptr::null()) }
                    .map_err(|error| windows_audio_error("解除 SayAll 会话静音", error))?;
            }
            if unsafe { volume.GetMute() }
                .map_err(|error| windows_audio_error("确认 SayAll 会话静音状态", error))?
                .as_bool()
            {
                muted_after += 1;
            }
        }
        if muted_after > 0 {
            return Err(PlatformError::Audio(format!(
                "SayAll 音频会话解除静音后仍有 {muted_after} 个会话处于静音"
            )));
        }
        if muted_before > 0 || log_already_ok {
            let result = if muted_before > 0 {
                "unmuted"
            } else {
                "already_ok"
            };
            crate::ble::gatt_note(format!(
                "session_unmute checkpoint={checkpoint} result={result} sessions={} muted_before={muted_before} muted_after={muted_after} min_level={minimum_level:.3} elapsed_ms={}",
                self.session_volumes.len(),
                started.elapsed().as_millis()
            ));
        }
        Ok(())
    }

    fn is_active(&self) -> bool {
        self.started
    }

    fn pump(&mut self, queue: &mut VecDeque<i16>, draining: bool) -> Result<usize, PlatformError> {
        // 事件回调已经知道客户端失效时，立即按真实原因收尾；不要等 PCM 队列涨到 2 秒
        // 才以 queue_overflow 报错，否则日志会把“端点失效”误读成“队列太小”。
        if let Some(reason) = self.invalidated_reason() {
            crate::ble::gatt_note(format!(
                "audio_pump event=invalidated reason={reason} queued_samples={} pump_calls={} zero_space_polls={}",
                queue.len(),
                self.pump_calls,
                self.zero_space_polls
            ));
            return Err(PlatformError::AudioDeviceInvalidated);
        }
        if self.started && self.last_session_mute_check.elapsed() >= SESSION_MUTE_WATCH_INTERVAL {
            self.ensure_capture_unmuted("stream_watch", false)?;
            self.ensure_session_unmuted("stream_watch", false)?;
        }
        if !self.started && queue.len() < PREBUFFER_SAMPLES && !draining {
            return Ok(0);
        }
        let available = self
            .client
            .get_available_space_in_frames()
            .map_err(|error| wasapi_audio_error("读取 WASAPI 可写空间", error))?
            as usize;
        self.pump_calls = self.pump_calls.saturating_add(1);
        if available == 0 {
            self.zero_space_polls = self.zero_space_polls.saturating_add(1);
        }
        if self.last_pump_progress.elapsed() >= PUMP_PROGRESS_INTERVAL {
            let interval = self.last_pump_progress.elapsed();
            self.last_pump_progress = Instant::now();
            // 端点推进速率：它与 `queued_samples` 一起才能把「端点慢」和「我们喂不进」分开。
            let (position_hz, position_ms) = match self.position_samples() {
                Some(position) => {
                    let delta = position.saturating_sub(self.last_position_samples);
                    self.last_position_samples = position;
                    let hz = delta as f64 / interval.as_secs_f64().max(0.001);
                    (
                        format!("{hz:.0}"),
                        (position * 1000 / SOURCE_SAMPLE_RATE as u64).to_string(),
                    )
                }
                None => ("unknown".to_owned(), "unknown".to_owned()),
            };
            crate::ble::gatt_note(format!(
                "audio_pump phase=progress available_frames={available} queued_samples={} pump_calls={} zero_space_polls={} stream_started={} draining={draining} position_hz={position_hz} position_ms={position_ms}",
                queue.len(),
                self.pump_calls,
                self.zero_space_polls,
                self.started
            ));
        }
        let frames = available.min(queue.len());
        if frames == 0 {
            return Ok(0);
        }
        let drained: Vec<i16> = queue.drain(..frames).collect();
        let bytes = interleave_dual_mono(&drained);
        self.render_client
            .write_to_device(frames, &bytes, None)
            .map_err(|error| wasapi_audio_error("写入 WASAPI 音频", error))?;
        if !self.started {
            self.client
                .start_stream()
                .map_err(|error| wasapi_audio_error("启动 WASAPI 音频流", error))?;
            self.started = true;
            crate::ble::gatt_note(format!(
                "audio_stream phase=started result=passed endpoint_kind={} prebuffer_samples={PREBUFFER_SAMPLES} first_write_frames={frames}",
                endpoint_kind(&self.endpoint_id, &self.name)
            ));
            self.ensure_capture_unmuted("after_start", true)?;
            self.ensure_session_unmuted("after_start", true)?;
        }
        Ok(frames)
    }

    fn is_drained(&self, queue: &VecDeque<i16>) -> Result<bool, PlatformError> {
        if !queue.is_empty() {
            return Ok(false);
        }
        if !self.started {
            return Ok(true);
        }
        self.client
            .get_current_padding()
            .map(|padding| padding == 0)
            .map_err(|error| wasapi_audio_error("读取 WASAPI 当前填充量", error))
    }

    fn reset(&mut self) -> Result<(), wasapi::WasapiError> {
        if self.started {
            self.client.stop_stream()?;
        }
        self.client.reset_stream()?;
        self.started = false;
        self.pump_calls = 0;
        self.zero_space_polls = 0;
        // 以当前游标为新基线：`Reset` 不保证把位置清零，否则新会话第一行会出现假尖峰。
        let baseline = self.position_samples().unwrap_or(0);
        self.last_position_samples = baseline;
        self.last_pump_progress = Instant::now();
        Ok(())
    }
}

fn process_audio_session_volumes(
    endpoint_id: &str,
) -> windows::core::Result<Vec<windows::Win32::Media::Audio::ISimpleAudioVolume>> {
    use windows::core::Interface;
    use windows::Win32::Media::Audio::{
        IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume,
        MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?;
    let device = unsafe { enumerator.GetDevice(&windows::core::HSTRING::from(endpoint_id)) }?;
    let manager: IAudioSessionManager2 = unsafe { device.Activate(CLSCTX_ALL, None) }?;
    let sessions = unsafe { manager.GetSessionEnumerator() }?;
    let count = unsafe { sessions.GetCount() }?;
    let process_id = std::process::id();
    let mut volumes = Vec::new();
    for index in 0..count {
        let Ok(control) = (unsafe { sessions.GetSession(index) }) else {
            continue;
        };
        let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
            continue;
        };
        if unsafe { control2.GetProcessId() }.ok() != Some(process_id) {
            continue;
        }
        if let Ok(volume) = control.cast::<ISimpleAudioVolume>() {
            volumes.push(volume);
        }
    }
    Ok(volumes)
}

impl Drop for AudioSink {
    fn drop(&mut self) {
        let _ = self.reset();
    }
}

#[derive(Debug, Clone, Copy)]
struct EndpointMuteStatus {
    was_muted: bool,
    is_muted: bool,
    level: f32,
}

fn ensure_cable_endpoint_unmuted(
    endpoint_id: &str,
    is_virtual_cable: bool,
    checkpoint: &'static str,
) -> Result<(), PlatformError> {
    if !is_virtual_cable {
        crate::ble::gatt_note(format!(
            "endpoint_unmute checkpoint={checkpoint} result=skipped reason=non_cable"
        ));
        return Ok(());
    }

    let started = Instant::now();
    match ensure_endpoint_unmuted(endpoint_id) {
        Ok(status) => {
            let result = if status.was_muted {
                "unmuted"
            } else {
                "already_ok"
            };
            crate::ble::gatt_note(format!(
                "endpoint_unmute checkpoint={checkpoint} result={result} was_muted={} is_muted={} level={:.3} elapsed_ms={}",
                status.was_muted,
                status.is_muted,
                status.level,
                started.elapsed().as_millis()
            ));
            Ok(())
        }
        Err(error) => {
            let platform_error = windows_audio_error("检查并恢复 CABLE Input 静音状态", error);
            crate::ble::gatt_note(format!(
                "endpoint_unmute checkpoint={checkpoint} result=failed error_domain=wasapi error_code=endpoint_volume_failed classified_code={} reason=mute_state_unavailable retryable=true elapsed_ms={}",
                audio_error_code(&platform_error),
                started.elapsed().as_millis()
            ));
            Err(platform_error)
        }
    }
}

fn endpoint_volume(
    endpoint_id: &str,
) -> windows::core::Result<windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume> {
    use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?;
    let device = unsafe { enumerator.GetDevice(&windows::core::HSTRING::from(endpoint_id)) }?;
    unsafe { device.Activate(CLSCTX_ALL, None) }
}

/// 单个 `CABLE Output` 录音端的静音修复句柄。
struct CableCaptureMuteTarget {
    volume: windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume,
}

/// 录音端是否需要解除静音：只有明确读到静音才动手；属性不可读（未知）不阻断。
fn capture_mute_requires_unmute(was_muted: Option<bool>) -> bool {
    matches!(was_muted, Some(true))
}

/// 录音端解除静音是否达标：写入失败或读回仍有静音都算未就绪（fail-closed）。
fn capture_mute_repair_is_ready(write_failed: bool, muted_after: usize) -> bool {
    !write_failed && muted_after == 0
}

/// 录音端点是否属于所选 CABLE 虚拟声卡的输出端。
///
/// 名字带括号描述时要求描述一致，避免误碰其它虚拟声卡（如 VB-CABLE A/B）或
/// 物理录音设备；任一侧没有括号描述时退回宽松名字匹配。
fn capture_endpoint_matches_selected_cable(selected_render_name: &str, capture_name: &str) -> bool {
    if !is_cable_capture_name(capture_name) {
        return false;
    }
    match (
        device_description(selected_render_name),
        device_description(capture_name),
    ) {
        (Some(render_device), Some(capture_device)) => render_device == capture_device,
        _ => true,
    }
}

fn list_cable_capture_endpoint_ids(
    selected_render_name: &str,
) -> Result<Vec<String>, PlatformError> {
    let enumerator =
        DeviceEnumerator::new().map_err(|error| wasapi_audio_error("创建录音端点枚举器", error))?;
    let collection = enumerator
        .get_device_collection(&Direction::Capture)
        .map_err(|error| audio_error("枚举录音端点", error))?;
    let mut ids = Vec::new();
    for device in &collection {
        let device = device.map_err(|error| audio_error("读取录音端点", error))?;
        let name = device
            .get_friendlyname()
            .map_err(|error| audio_error("读取录音端点名称", error))?;
        if capture_endpoint_matches_selected_cable(selected_render_name, &name) {
            let id = device
                .get_id()
                .map_err(|error| audio_error("读取录音端点标识", error))?;
            ids.push(id);
        }
    }
    Ok(ids)
}

fn resolve_cable_capture_mute_targets(
    selected_render_name: &str,
) -> Result<(Vec<CableCaptureMuteTarget>, usize), PlatformError> {
    let ids = list_cable_capture_endpoint_ids(selected_render_name)?;
    let mut targets = Vec::new();
    let mut skipped = 0_usize;
    for id in ids {
        match endpoint_volume(&id) {
            Ok(volume) => targets.push(CableCaptureMuteTarget { volume }),
            Err(_) => skipped += 1,
        }
    }
    Ok((targets, skipped))
}

/// CABLE Input 是内部传输端点：若端点主静音被外部改写，则在开流和每次语音
/// 会话开始前恢复。只解除静音，不改用户设置的音量标量；设置后必须读回确认。
fn ensure_endpoint_unmuted(endpoint_id: &str) -> windows::core::Result<EndpointMuteStatus> {
    use windows::Win32::Foundation::E_FAIL;

    let volume = endpoint_volume(endpoint_id)?;
    let was_muted = unsafe { volume.GetMute()?.as_bool() };
    let level = unsafe { volume.GetMasterVolumeLevelScalar()? };
    if was_muted {
        unsafe { volume.SetMute(false, std::ptr::null()) }?;
    }
    let is_muted = unsafe { volume.GetMute()?.as_bool() };
    if is_muted {
        return Err(windows::core::Error::new(
            E_FAIL,
            "CABLE Input 解除静音后读回仍为静音",
        ));
    }
    Ok(EndpointMuteStatus {
        was_muted,
        is_muted,
        level,
    })
}

fn audio_error(operation: &'static str, error: impl std::fmt::Display) -> PlatformError {
    PlatformError::Audio(format!("{operation}失败：{error}"))
}

fn failed_snapshot(error: String) -> AudioSnapshot {
    AudioSnapshot {
        phase: AudioPhase::Failed,
        last_error: Some(error),
        ..AudioSnapshot::default()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct WasapiApartment;

impl Drop for WasapiApartment {
    fn drop(&mut self) {
        wasapi::deinitialize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// issue #643：BLE 语音是单声道，渲染客户端必须请求带左右声道掩码的立体声格式；
    /// 旧实现请求 1 声道，wasapi 0.24 默认生成前左掩码 0x1，右声道恒为无声。
    #[test]
    fn render_format_requests_front_left_and_right_stereo() {
        let format = render_format();
        assert_eq!(format.get_nchannels(), 2);
        assert_eq!(format.get_dwchannelmask(), 0x3);
        assert_eq!(format.get_samplespersec(), 16_000);
        assert_eq!(format.get_bitspersample(), 16);
        assert_eq!(format.get_blockalign(), 4);
    }

    /// 左右同声：每个单声道样本按小端 16-bit 原样写入 L、R 两个声道。
    #[test]
    fn dual_mono_interleaves_every_sample_into_both_channels() {
        let bytes = interleave_dual_mono(&[0x0102, -2, i16::MAX, i16::MIN]);
        assert_eq!(bytes.len(), 16);
        assert_eq!(
            bytes,
            vec![
                0x02, 0x01, 0x02, 0x01, 0xFE, 0xFF, 0xFE, 0xFF, 0xFF, 0x7F, 0xFF, 0x7F, 0x00, 0x80,
                0x00, 0x80,
            ]
        );
        assert!(interleave_dual_mono(&[]).is_empty());
    }

    /// 录音端点名的判定（2026-10-27）：`voice_capture_input` 靠它区分"默认设备是不是
    /// 虚拟线的输出端"。判错方向都会误导——把内置麦克风当成 CABLE Output 就永远不会
    /// 报警，反过来会把正常的 CABLE 端点报成异常。
    #[test]
    fn cable_capture_name_recognises_only_the_virtual_output() {
        assert!(is_cable_capture_name(
            "CABLE Output (VB-Audio Virtual Cable)"
        ));
        assert!(is_cable_capture_name("CABLE Output"));
        // 16 通道驱动在录音端的名字仍是 CABLE Output，但大小写/后缀可能变。
        assert!(is_cable_capture_name(
            "cable output (2- vb-audio virtual cable)"
        ));
        // 阳性对照：内置麦克风、立体声混音、以及"只有 cable 没有 output"的渲染端都不是。
        assert!(!is_cable_capture_name("麦克风阵列 (Realtek(R) Audio)"));
        assert!(!is_cable_capture_name("立体声混音 (Realtek(R) Audio)"));
        assert!(!is_cable_capture_name(
            "CABLE In 16 Ch (VB-Audio Virtual Cable)"
        ));
        assert!(!is_cable_capture_name(""));
    }

    /// 录音端点匹配：只匹配与所选渲染端同一台 CABLE 虚拟声卡的输出端
    /// （`CABLE Output`）。名字带括号描述时要求描述一致，避免误碰其它虚拟声卡
    /// （如 VB-CABLE A/B）或物理录音设备；任一侧没有描述时退回宽松名字匹配。
    #[test]
    fn capture_endpoint_matching_requires_same_cable_device_and_output_name() {
        assert!(capture_endpoint_matches_selected_cable(
            "CABLE Input (VB-Audio Virtual Cable)",
            "CABLE Output (VB-Audio Virtual Cable)"
        ));
        // 16 通道驱动：录音端名字仍带同名描述与重复编号。
        assert!(capture_endpoint_matches_selected_cable(
            "CABLE In 16 Ch (2- VB-Audio Virtual Cable)",
            "CABLE Output (2- VB-Audio Virtual Cable)"
        ));
        assert!(capture_endpoint_matches_selected_cable(
            "CABLE Input",
            "CABLE Output"
        ));
        // 阳性对照：VB-CABLE A 与物理录音设备都不匹配。
        assert!(!capture_endpoint_matches_selected_cable(
            "CABLE Input (VB-Audio Virtual Cable)",
            "CABLE-A Output (VB-Audio Cable A)"
        ));
        assert!(!capture_endpoint_matches_selected_cable(
            "CABLE Input (VB-Audio Virtual Cable)",
            "麦克风阵列 (Realtek(R) Audio)"
        ));
        assert!(!capture_endpoint_matches_selected_cable(
            "CABLE Input (VB-Audio Virtual Cable)",
            "立体声混音 (Realtek(R) Audio)"
        ));
        assert!(!capture_endpoint_matches_selected_cable(
            "CABLE Input (VB-Audio Virtual Cable)",
            ""
        ));
    }

    /// 录音端静音策略（对齐 Mac `VirtualAudioDeviceLevelPolicy`）：
    /// 只有明确读到静音才修复，属性不可读（未知）不阻断；写入失败或读回仍静音
    /// 都算未就绪，必须让会话失败而不是制造"状态正常但没声音"的假象。
    #[test]
    fn capture_mute_repair_policy_treats_unknown_as_non_blocking() {
        assert!(capture_mute_requires_unmute(Some(true)));
        assert!(!capture_mute_requires_unmute(Some(false)));
        assert!(!capture_mute_requires_unmute(None));

        assert!(capture_mute_repair_is_ready(false, 0));
        assert!(!capture_mute_repair_is_ready(true, 0));
        assert!(!capture_mute_repair_is_ready(false, 1));
        assert!(!capture_mute_repair_is_ready(true, 1));
    }

    /// 同一 CABLE 端点的硬件用例互斥：它们会临时改写端点/会话静音并在 Drop 中恢复。
    #[cfg(windows)]
    static CABLE_ENDPOINT_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[cfg(windows)]
    struct RestoreEndpointMute {
        endpoint_id: String,
        muted: bool,
    }

    #[cfg(windows)]
    impl Drop for RestoreEndpointMute {
        fn drop(&mut self) {
            if let Ok(volume) = endpoint_volume(&self.endpoint_id) {
                let _ = unsafe { volume.SetMute(self.muted, std::ptr::null()) };
            }
        }
    }

    #[cfg(windows)]
    struct RestoreProcessSessionMutes {
        volumes: Vec<(windows::Win32::Media::Audio::ISimpleAudioVolume, bool)>,
    }

    #[cfg(windows)]
    impl Drop for RestoreProcessSessionMutes {
        fn drop(&mut self) {
            for (volume, muted) in &self.volumes {
                let _ = unsafe { volume.SetMute(*muted, std::ptr::null()) };
            }
        }
    }

    #[cfg(windows)]
    fn endpoint_muted(endpoint_id: &str) -> windows::core::Result<bool> {
        let volume = endpoint_volume(endpoint_id)?;
        unsafe { volume.GetMute().map(|value| value.as_bool()) }
    }

    #[cfg(windows)]
    fn endpoint_level(endpoint_id: &str) -> windows::core::Result<f32> {
        let volume = endpoint_volume(endpoint_id)?;
        unsafe { volume.GetMasterVolumeLevelScalar() }
    }

    #[cfg(windows)]
    fn set_endpoint_muted(endpoint_id: &str, muted: bool) -> windows::core::Result<()> {
        let volume = endpoint_volume(endpoint_id)?;
        unsafe { volume.SetMute(muted, std::ptr::null()) }
    }

    #[cfg(windows)]
    fn set_process_sessions_muted(endpoint_id: &str, muted: bool) -> windows::core::Result<usize> {
        let volumes = process_audio_session_volumes(endpoint_id)?;
        for volume in &volumes {
            unsafe { volume.SetMute(muted, std::ptr::null()) }?;
        }
        Ok(volumes.len())
    }

    #[cfg(windows)]
    fn process_sessions_are_unmuted(endpoint_id: &str) -> windows::core::Result<bool> {
        let volumes = process_audio_session_volumes(endpoint_id)?;
        Ok(!volumes.is_empty()
            && volumes
                .iter()
                .all(|volume| unsafe { volume.GetMute() }.is_ok_and(|muted| !muted.as_bool())))
    }

    fn streaming_state(generation: u64) -> Arc<Mutex<AudioSnapshot>> {
        Arc::new(Mutex::new(AudioSnapshot {
            phase: AudioPhase::Streaming,
            generation,
            ..AudioSnapshot::default()
        }))
    }

    #[test]
    fn pcm_queue_accepts_only_the_current_generation() {
        let state = streaming_state(7);
        let mut queue = VecDeque::new();
        enqueue_samples(&mut queue, &state, 7, vec![1, 2, 3]).unwrap();
        assert_eq!(queue.into_iter().collect::<Vec<_>>(), vec![1, 2, 3]);

        let mut stale_queue = VecDeque::new();
        assert_eq!(
            enqueue_samples(&mut stale_queue, &state, 6, vec![4]),
            Err(PlatformError::AudioSessionMismatch)
        );
        assert!(stale_queue.is_empty());
    }

    #[test]
    fn pcm_queue_drops_the_oldest_when_the_endpoint_falls_behind() {
        // 2026-12-10：端点掉速时不再 `AudioQueueOverflow` 中止整段，改为丢最旧、留最近 2 s。
        let state = streaming_state(1);
        let mut queue: VecDeque<i16> = (0..MAX_QUEUE_SAMPLES as i16).collect();
        enqueue_samples(&mut queue, &state, 1, vec![1, 2, 3]).unwrap();
        assert_eq!(queue.len(), MAX_QUEUE_SAMPLES);
        assert_eq!(queue.front().copied(), Some(3));
        assert_eq!(queue.get(MAX_QUEUE_SAMPLES - 3).copied(), Some(1));
        assert_eq!(queue.get(MAX_QUEUE_SAMPLES - 2).copied(), Some(2));
        assert_eq!(queue.back().copied(), Some(3));

        // 单批就超过上限时只保留最新的一截，队列不会撑破上限。
        let mut batch_queue = VecDeque::new();
        let oversized: Vec<i16> = (0..(MAX_QUEUE_SAMPLES + 10) as i16).collect();
        enqueue_samples(&mut batch_queue, &state, 1, oversized).unwrap();
        assert_eq!(batch_queue.len(), MAX_QUEUE_SAMPLES);
        assert_eq!(batch_queue.front().copied(), Some(10));
    }

    #[test]
    fn persisted_endpoint_requires_the_same_stable_id_and_name() {
        let endpoints = vec![AudioEndpoint {
            id: "endpoint-1".to_owned(),
            name: "CABLE Input".to_owned(),
            is_virtual_cable_candidate: true,
        }];

        assert_eq!(
            validate_restored_endpoint(&endpoints, "endpoint-1", "CABLE Input"),
            Ok(())
        );
        assert!(
            validate_restored_endpoint(&endpoints, "missing", "CABLE Input")
                .unwrap_err()
                .contains("当前不可用")
        );
        assert!(
            validate_restored_endpoint(&endpoints, "endpoint-1", "Old Name")
                .unwrap_err()
                .contains("名称已变")
        );
    }

    #[test]
    fn endpoint_logging_classifies_bluetooth_without_returning_identity() {
        assert_eq!(
            endpoint_kind("{0.0.0.00000000}.bthenum-device", "Headphones"),
            "bluetooth"
        );
        assert_eq!(endpoint_kind("opaque-id", "Bluetooth Headset"), "bluetooth");
        assert_eq!(endpoint_kind("opaque-id", "蓝牙耳机"), "bluetooth");
        assert_eq!(
            endpoint_kind("opaque-id", "CABLE Input (VB-Audio Virtual Cable)"),
            "virtual_cable"
        );
        assert_eq!(endpoint_kind("opaque-id", "Speakers"), "other");
    }

    #[cfg(windows)]
    #[test]
    fn interrupt_logging_does_not_deadlock_the_audio_worker() {
        use std::mem::ManuallyDrop;

        let mut runtime = ManuallyDrop::new(AudioRuntime::new());
        let result = runtime.request(Duration::from_secs(2), |reply| AudioMessage::Interrupt {
            reply,
        });

        // Deliberately leak a deadlocked worker on failure so the test can report
        // the timeout instead of hanging again while AudioRuntime::drop joins it.
        if result == Err(PlatformError::AudioOperationTimedOut) {
            panic!("interrupt logging deadlocked the audio worker");
        }

        unsafe { ManuallyDrop::drop(&mut runtime) };
        assert_eq!(
            result.expect("interrupt request should complete").phase,
            AudioPhase::Unconfigured
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires SAYALL_TEST_CABLE_ENDPOINT_ID and mutates that endpoint's mute state"]
    fn cable_endpoint_unmutes_on_open_and_each_session() {
        let _endpoint_guard = CABLE_ENDPOINT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let endpoint_id = std::env::var("SAYALL_TEST_CABLE_ENDPOINT_ID")
            .expect("set SAYALL_TEST_CABLE_ENDPOINT_ID to the CABLE Input render endpoint");
        wasapi::initialize_mta()
            .ok()
            .expect("initialize test COM apartment");
        let _apartment = WasapiApartment;
        let original_mute = endpoint_muted(&endpoint_id).expect("read initial endpoint mute");
        let _restore = RestoreEndpointMute {
            endpoint_id: endpoint_id.clone(),
            muted: original_mute,
        };

        let runtime = AudioRuntime::new();
        let endpoint = runtime
            .list_endpoints()
            .expect("list render endpoints")
            .into_iter()
            .find(|endpoint| endpoint.id == endpoint_id)
            .expect("configured endpoint must be active");
        assert!(
            endpoint.is_virtual_cable_candidate,
            "test endpoint must be a recognized virtual CABLE render endpoint"
        );

        set_endpoint_muted(&endpoint_id, true).expect("mute endpoint before open");
        runtime
            .select_endpoint(endpoint_id.clone())
            .expect("opening CABLE endpoint should self-heal mute");
        assert!(!endpoint_muted(&endpoint_id).expect("read mute after open"));
        let session_volumes = process_audio_session_volumes(&endpoint_id)
            .expect("enumerate the initialized SayAll test session");
        let _restore_sessions = RestoreProcessSessionMutes {
            volumes: session_volumes
                .iter()
                .map(|volume| {
                    (
                        volume.clone(),
                        unsafe { volume.GetMute() }
                            .expect("read original SayAll test session mute")
                            .as_bool(),
                    )
                })
                .collect(),
        };

        assert!(
            set_process_sessions_muted(&endpoint_id, true)
                .expect("mute SayAll session before begin")
                > 0,
            "the initialized render session should be enumerable"
        );

        set_endpoint_muted(&endpoint_id, true).expect("mute endpoint after it is already open");
        runtime
            .begin_session(1)
            .expect("beginning a session should self-heal endpoint and session mute");
        assert!(!endpoint_muted(&endpoint_id).expect("read mute after begin_session"));
        assert!(
            process_sessions_are_unmuted(&endpoint_id).expect("read session mute after begin"),
            "begin_session should unmute the SayAll session"
        );

        set_process_sessions_muted(&endpoint_id, true)
            .expect("mute SayAll session before stream start");
        runtime
            .enqueue_samples(1, vec![0; PREBUFFER_SAMPLES])
            .expect("enqueue enough samples to start the stream");
        std::thread::sleep(Duration::from_millis(50));
        assert!(
            process_sessions_are_unmuted(&endpoint_id)
                .expect("read session mute after stream start"),
            "starting the stream should unmute the SayAll session again"
        );

        set_process_sessions_muted(&endpoint_id, true)
            .expect("mute SayAll session while streaming");
        std::thread::sleep(SESSION_MUTE_WATCH_INTERVAL + Duration::from_millis(50));
        assert!(
            process_sessions_are_unmuted(&endpoint_id)
                .expect("read session mute after stream watch"),
            "the stream watch should recover a later session mute"
        );
        runtime
            .interrupt_session()
            .expect("clean up test audio session");
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires SAYALL_TEST_CABLE_ENDPOINT_ID and mutates CABLE Output mute state"]
    fn cable_capture_endpoint_unmutes_on_open_each_session_and_stream_watch() {
        let _endpoint_guard = CABLE_ENDPOINT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let endpoint_id = std::env::var("SAYALL_TEST_CABLE_ENDPOINT_ID")
            .expect("set SAYALL_TEST_CABLE_ENDPOINT_ID to the CABLE Input render endpoint");
        wasapi::initialize_mta()
            .ok()
            .expect("initialize test COM apartment");
        let _apartment = WasapiApartment;
        let runtime = AudioRuntime::new();
        let render_endpoint = runtime
            .list_endpoints()
            .expect("list render endpoints")
            .into_iter()
            .find(|endpoint| endpoint.id == endpoint_id)
            .expect("configured endpoint must be active");
        assert!(
            render_endpoint.is_virtual_cable_candidate,
            "test endpoint must be a recognized virtual CABLE render endpoint"
        );
        let capture_ids = list_cable_capture_endpoint_ids(&render_endpoint.name)
            .expect("enumerate CABLE Output capture endpoints");
        assert!(
            !capture_ids.is_empty(),
            "a CABLE Output capture endpoint must exist for the selected virtual cable"
        );

        let mut original_states = Vec::new();
        for id in &capture_ids {
            original_states.push((
                id.clone(),
                endpoint_muted(id).expect("read initial capture mute"),
                endpoint_level(id).expect("read initial capture level"),
            ));
        }
        let _restore: Vec<_> = original_states
            .iter()
            .map(|(id, muted, _)| RestoreEndpointMute {
                endpoint_id: id.clone(),
                muted: *muted,
            })
            .collect();
        let mute_all = || {
            for id in &capture_ids {
                set_endpoint_muted(id, true).expect("mute CABLE Output endpoint");
            }
        };
        let assert_all_unmuted = |scene: &str| {
            for id in &capture_ids {
                assert!(
                    !endpoint_muted(id).expect("read CABLE Output mute"),
                    "CABLE Output should be unmuted after {scene}"
                );
            }
        };

        mute_all();
        runtime
            .select_endpoint(endpoint_id.clone())
            .expect("opening CABLE endpoint should self-heal CABLE Output mute");
        assert_all_unmuted("open");

        mute_all();
        runtime
            .begin_session(1)
            .expect("beginning a session should self-heal CABLE Output mute");
        assert_all_unmuted("begin_session");

        mute_all();
        runtime
            .enqueue_samples(1, vec![0; PREBUFFER_SAMPLES])
            .expect("enqueue enough samples to start the stream");
        std::thread::sleep(Duration::from_millis(50));
        assert_all_unmuted("stream start");

        mute_all();
        std::thread::sleep(SESSION_MUTE_WATCH_INTERVAL + Duration::from_millis(50));
        assert_all_unmuted("stream watch");

        for (id, _, original_level) in &original_states {
            let level = endpoint_level(id).expect("read capture level after repair");
            assert!(
                (level - original_level).abs() < f32::EPSILON,
                "CABLE Output volume scalar must not be modified by mute repair"
            );
        }
        runtime
            .interrupt_session()
            .expect("clean up test audio session");
    }

    #[cfg(windows)]
    fn wasapi_error(hresult: u32) -> wasapi::WasapiError {
        wasapi::WasapiError::Windows(windows::core::Error::from_hresult(windows::core::HRESULT(
            hresult as i32,
        )))
    }

    #[test]
    #[cfg(windows)]
    fn only_endpoint_in_use_triggers_the_open_retry() {
        // 现场（2026-10-02）VB-CABLE 16 Ch 端点返回的就是这个码；其它 WASAPI
        // 失败（如格式不支持）必须立即失败，重试只会拖慢报错。
        assert!(is_endpoint_in_use(&wasapi_error(0x8889_000A)));
        assert!(!is_endpoint_in_use(&wasapi_error(0x8889_0008)));
        assert!(!is_endpoint_in_use(&wasapi_error(0x8889_0004)));
        assert!(!is_endpoint_in_use(&wasapi::WasapiError::UnsupportedFormat));
    }

    #[test]
    fn open_retry_schedule_starts_immediate_and_stays_within_request_budget() {
        assert_eq!(OPEN_RETRY_DELAYS_MS[0], 0, "首次尝试不应先等待");
        assert!(
            OPEN_RETRY_DELAYS_MS
                .windows(2)
                .all(|pair| pair[1] > pair[0]),
            "重试间隔必须递增：{OPEN_RETRY_DELAYS_MS:?}"
        );
        let total: u64 = OPEN_RETRY_DELAYS_MS.iter().sum();
        assert!(
            total <= 4_000,
            "重试总预算必须显著小于 IPC 请求超时（10s），实际 {total}ms"
        );
    }

    #[cfg(windows)]
    #[test]
    fn sibling_fallback_needs_the_requested_endpoint_in_the_list() {
        // 目标端点不在列表里（换过设备 / 驱动重装）时不猜兜底，直接报原错误。
        // 这条判据由「用户点选」与「启动恢复」两条路径共用（2026-10-08：恢复路径漏用兜底
        // 导致 0x8889000A 直接把错误甩给用户）。
        let endpoints = vec![AudioEndpoint {
            id: "cable-speaker".to_owned(),
            name: "扬声器 (2- VB-Audio Virtual Cable)".to_owned(),
            is_virtual_cable_candidate: true,
        }];
        assert!(sibling_fallback_candidates("cable-16ch", &endpoints).is_empty());
        assert!(
            sibling_fallback_candidates("cable-speaker", &endpoints).is_empty(),
            "目标端点自己不算兜底候选"
        );
    }

    #[cfg(windows)]
    #[test]
    fn same_device_fallback_only_accepts_the_sibling_description() {
        let failed = AudioEndpoint {
            id: "cable-16ch".to_owned(),
            name: "CABLE In 16 Ch (2- VB-Audio Virtual Cable)".to_owned(),
            is_virtual_cable_candidate: true,
        };
        let endpoints = vec![
            failed.clone(),
            AudioEndpoint {
                id: "cable-speaker".to_owned(),
                name: "扬声器 (2- VB-Audio Virtual Cable)".to_owned(),
                is_virtual_cable_candidate: true,
            },
            AudioEndpoint {
                id: "cable-a".to_owned(),
                name: "CABLE-A Input (VB-Audio Cable A)".to_owned(),
                is_virtual_cable_candidate: true,
            },
            AudioEndpoint {
                id: "realtek".to_owned(),
                name: "扬声器 (Realtek(R) Audio)".to_owned(),
                is_virtual_cable_candidate: false,
            },
        ];
        let candidates = same_device_virtual_cable_candidates(&failed, &endpoints);
        assert_eq!(
            candidates
                .iter()
                .map(|endpoint| endpoint.id.as_str())
                .collect::<Vec<_>>(),
            vec!["cable-speaker"],
            "只允许同一台虚拟声卡设备的其它 CABLE 端点兜底"
        );

        let without_parenthesis = AudioEndpoint {
            id: "unknown".to_owned(),
            name: "CABLE Input".to_owned(),
            is_virtual_cable_candidate: true,
        };
        assert!(same_device_virtual_cable_candidates(&without_parenthesis, &endpoints).is_empty());
    }

    // ---- 2026-10-21 issue #276：会话重连后 WASAPI 客户端失效，不能把用户永久卡在
    // `endpoint_not_selected`。以下用例先钉住判定与错误分类，真实设备重开见 ignored 用例。

    #[test]
    fn begin_recovery_only_covers_missing_or_invalidated_sinks() {
        assert_eq!(
            begin_recovery(false, false),
            Some(BeginRecovery::MissingSink)
        );
        assert_eq!(
            begin_recovery(true, true),
            Some(BeginRecovery::InvalidatedSink)
        );
        assert_eq!(begin_recovery(true, false), None);
    }

    #[test]
    fn selected_endpoint_survives_a_failed_stream() {
        // fail_audio 只清队列与 sink，不清用户选择；恢复必须还能拿到同一个 id + name。
        let state = Arc::new(Mutex::new(AudioSnapshot {
            phase: AudioPhase::Failed,
            selected_endpoint_id: Some("endpoint-id".to_owned()),
            selected_endpoint_name: Some("CABLE Input".to_owned()),
            last_error: Some("WASAPI failed".to_owned()),
            ..AudioSnapshot::default()
        }));

        assert_eq!(
            selected_endpoint(&state),
            Some(("endpoint-id".to_owned(), "CABLE Input".to_owned()))
        );
    }

    #[test]
    fn begin_without_a_selection_keeps_the_existing_rejection() {
        let state = Arc::new(Mutex::new(AudioSnapshot::default()));
        let mut sink = None;
        let mut queue = VecDeque::new();

        assert_eq!(
            begin_session(&mut sink, &mut queue, &state, 1),
            Err(PlatformError::AudioEndpointNotSelected)
        );
    }

    #[test]
    fn device_invalidated_has_a_dedicated_error_code() {
        assert_eq!(
            audio_error_code(&PlatformError::AudioDeviceInvalidated),
            "device_invalidated"
        );
    }

    #[test]
    fn both_audio_error_shapes_trigger_pipeline_cleanup() {
        // finish_drain 的 reset 可能返回任一形状；漏掉 AudioDeviceInvalidated 会把
        // phase 留在 Draining，之后 begin 永远 AudioBusy。
        assert!(is_audio_pipeline_failure(&PlatformError::Audio(
            "failed".to_owned()
        )));
        assert!(is_audio_pipeline_failure(
            &PlatformError::AudioDeviceInvalidated
        ));
        assert!(!is_audio_pipeline_failure(&PlatformError::AudioBusy));
    }

    #[test]
    fn invalidated_failure_leaves_no_draining_or_streaming_state() {
        // issue #276 的永久卡死形态：Draining 阶段 reset 返回 0x88890004。
        // fail_audio 必须释放 sink、清队列、回 Failed，下一次 begin 才不会被 AudioBusy 拒绝。
        let state = Arc::new(Mutex::new(AudioSnapshot {
            phase: AudioPhase::Draining,
            selected_endpoint_id: Some("endpoint-id".to_owned()),
            selected_endpoint_name: Some("CABLE Input".to_owned()),
            generation: 7,
            ..AudioSnapshot::default()
        }));
        let mut sink = None;
        let mut queue = VecDeque::from(vec![1, 2, 3]);
        let (reply, response) = mpsc::channel();
        let mut pending_drain = Some((7, reply));

        fail_audio(
            &mut sink,
            &mut queue,
            &state,
            PlatformError::AudioDeviceInvalidated,
            &mut pending_drain,
        );

        let snapshot = lock(&state).clone();
        assert_eq!(snapshot.phase, AudioPhase::Failed);
        assert!(!matches!(
            snapshot.phase,
            AudioPhase::Streaming | AudioPhase::Draining
        ));
        assert!(queue.is_empty());
        assert!(pending_drain.is_none());
        assert!(matches!(
            response.recv().expect("pending drain reply"),
            Err(PlatformError::AudioDeviceInvalidated)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn device_invalidated_hresult_is_classified_without_masking_other_errors() {
        // 0x88890004 = AUDCLNT_E_DEVICE_INVALIDATED；0x8889000A = AUDCLNT_E_DEVICE_IN_USE，
        // 后者仍走打开重试，不能被误判为“需要重建客户端”。
        assert!(is_device_invalidated(&wasapi_error(0x8889_0004)));
        assert!(!is_device_invalidated(&wasapi_error(0x8889_000A)));
        assert_eq!(
            wasapi_audio_error("读取 WASAPI 可写空间", wasapi_error(0x8889_0004)),
            PlatformError::AudioDeviceInvalidated
        );
        assert!(matches!(
            wasapi_audio_error("读取 WASAPI 可写空间", wasapi_error(0x8889_000A)),
            PlatformError::Audio(_)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn windows_device_invalidated_is_classified_too() {
        // 会话静音检查走 windows::core::Error 而不是 wasapi::WasapiError；
        // 同一个 HRESULT 必须得到同一个分类。
        let error =
            windows::core::Error::from_hresult(windows::core::HRESULT(0x8889_0004_u32 as i32));
        assert_eq!(
            windows_audio_error("读取会话静音状态", error),
            PlatformError::AudioDeviceInvalidated
        );
    }

    #[cfg(windows)]
    #[test]
    fn disconnect_reasons_have_stable_log_tokens() {
        for (reason, token) in [
            (wasapi::DisconnectReason::DeviceRemoval, "device_removal"),
            (wasapi::DisconnectReason::ServerShutdown, "server_shutdown"),
            (wasapi::DisconnectReason::FormatChanged, "format_changed"),
            (wasapi::DisconnectReason::SessionLogoff, "session_logoff"),
            (
                wasapi::DisconnectReason::SessionDisconnected,
                "session_disconnected",
            ),
            (
                wasapi::DisconnectReason::ExclusiveModeOverride,
                "exclusive_mode_override",
            ),
            (wasapi::DisconnectReason::Unknown, "unknown"),
        ] {
            assert_eq!(
                disconnect_reason_name(disconnect_reason_code(reason)),
                token
            );
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires SAYALL_TEST_CABLE_ENDPOINT_ID and mutates that endpoint's mute state"]
    fn invalidated_sink_is_replaced_before_begin() {
        // 现场 2026-10-20：WTS 会话重连后旧 IAudioClient 被作废（0x88890004），
        // 但端点仍可被新客户端打开。这里把 sink 标记为已断开，验证 begin 会重开同一端点。
        let _endpoint_guard = CABLE_ENDPOINT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let endpoint_id = std::env::var("SAYALL_TEST_CABLE_ENDPOINT_ID")
            .expect("set SAYALL_TEST_CABLE_ENDPOINT_ID to the CABLE Input render endpoint");
        wasapi::initialize_mta()
            .ok()
            .expect("initialize test COM apartment");
        let _apartment = WasapiApartment;
        let original_mute = endpoint_muted(&endpoint_id).expect("read initial endpoint mute");
        let _restore = RestoreEndpointMute {
            endpoint_id: endpoint_id.clone(),
            muted: original_mute,
        };

        let endpoint = list_endpoints()
            .expect("list render endpoints")
            .into_iter()
            .find(|endpoint| endpoint.id == endpoint_id)
            .expect("configured endpoint must be active");
        let state = Arc::new(Mutex::new(ready_snapshot(
            endpoint.id.clone(),
            endpoint.name.clone(),
        )));
        let mut sink = Some(AudioSink::open(&endpoint_id, 0, &[0]).expect("open test endpoint"));
        sink.as_ref()
            .expect("opened sink")
            .disconnected_reason
            .store(
                disconnect_reason_code(wasapi::DisconnectReason::SessionDisconnected),
                Ordering::SeqCst,
            );

        let mut queue = VecDeque::new();
        let snapshot = begin_session(&mut sink, &mut queue, &state, 1)
            .expect("an invalidated sink should be replaced automatically");

        assert_eq!(snapshot.phase, AudioPhase::Streaming);
        assert!(sink.is_some(), "recovery must leave a usable sink");
        let _ = interrupt(&mut sink, &mut queue, &state);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires SAYALL_TEST_CABLE_ENDPOINT_ID and mutates that endpoint's mute state"]
    fn invalidated_sink_pump_fails_before_prebuffer() {
        // 队列溢出前应先看到真实的 invalidated 原因，而不是等 PCM 队列涨到 2 秒。
        // 旧的 pump 在 !started 且队列为空时直接返回 Ok(0)，会把这个原因拖到 overflow。
        let _endpoint_guard = CABLE_ENDPOINT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let endpoint_id = std::env::var("SAYALL_TEST_CABLE_ENDPOINT_ID")
            .expect("set SAYALL_TEST_CABLE_ENDPOINT_ID to the CABLE Input render endpoint");
        wasapi::initialize_mta()
            .ok()
            .expect("initialize test COM apartment");
        let _apartment = WasapiApartment;
        let original_mute = endpoint_muted(&endpoint_id).expect("read initial endpoint mute");
        let _restore = RestoreEndpointMute {
            endpoint_id: endpoint_id.clone(),
            muted: original_mute,
        };

        let mut sink = AudioSink::open(&endpoint_id, 0, &[0]).expect("open test endpoint");
        sink.disconnected_reason.store(
            disconnect_reason_code(wasapi::DisconnectReason::SessionDisconnected),
            Ordering::SeqCst,
        );
        let mut queue = VecDeque::new();

        let error = sink
            .pump(&mut queue, false)
            .expect_err("invalidated sink must fail before waiting for prebuffer");

        assert_eq!(error, PlatformError::AudioDeviceInvalidated);
        let _ = sink.reset();
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires SAYALL_TEST_CABLE_ENDPOINT_ID and mutates that endpoint's mute state"]
    fn missing_sink_is_reopened_from_the_saved_selection() {
        // 现场 19:05:35：pump 失败后 fail_audio 把 sink take 走，phase=Failed、
        // 选择仍在；下一次 begin 不能直接返回 endpoint_not_selected。
        let _endpoint_guard = CABLE_ENDPOINT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let endpoint_id = std::env::var("SAYALL_TEST_CABLE_ENDPOINT_ID")
            .expect("set SAYALL_TEST_CABLE_ENDPOINT_ID to the CABLE Input render endpoint");
        wasapi::initialize_mta()
            .ok()
            .expect("initialize test COM apartment");
        let _apartment = WasapiApartment;
        let original_mute = endpoint_muted(&endpoint_id).expect("read initial endpoint mute");
        let _restore = RestoreEndpointMute {
            endpoint_id: endpoint_id.clone(),
            muted: original_mute,
        };

        let endpoint = list_endpoints()
            .expect("list render endpoints")
            .into_iter()
            .find(|endpoint| endpoint.id == endpoint_id)
            .expect("configured endpoint must be active");
        let state = Arc::new(Mutex::new(configured_failure_snapshot(
            endpoint.id.clone(),
            endpoint.name.clone(),
            "WASAPI failed: 0x88890004".to_owned(),
        )));
        let mut sink = None;
        let mut queue = VecDeque::new();

        let snapshot = begin_session(&mut sink, &mut queue, &state, 1)
            .expect("a saved selection should reopen the endpoint");

        assert_eq!(snapshot.phase, AudioPhase::Streaming);
        assert!(sink.is_some(), "recovery must leave a usable sink");
        let _ = interrupt(&mut sink, &mut queue, &state);
    }
}
