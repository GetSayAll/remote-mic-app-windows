use crate::{
    normalize_gain_db, process_pcm, AtvvCapabilities, AtvvControlEvent, AtvvError,
    FrameAccumulator, HighPassFilter, ImaAdpcmDecoder, VoiceSession, VoiceSessionError,
    VoiceSessionEvent, VoiceSessionState,
};
use std::io::Write;
use thiserror::Error;

/// Chromecast A3（240 字节帧）原始流叠加 33.3 Hz 谐波低频嗡声（66.7 Hz 最强），
/// 高通截止；语音主要能量在 300 Hz 以上，不受影响。
const A3_HIGH_PASS_CUTOFF_HZ: f32 = 250.0;
const A3_SAMPLE_RATE_HZ: f32 = 16_000.0;

#[derive(Debug, Clone, PartialEq)]
pub enum PipelineOutput {
    Ready(AtvvCapabilities),
    MicrophoneOpenRequested,
    MicrophoneOpenError {
        code: u16,
    },
    StreamStarted {
        interaction: Option<u8>,
        session_id: u8,
        generation: u64,
    },
    Samples {
        generation: u64,
        samples: Vec<i16>,
    },
    StreamStopped {
        reason: u8,
        session_id: u8,
        generation: u64,
        discarded_partial_bytes: usize,
    },
    DecoderSynchronized {
        predictor: i16,
        step_index: u8,
        discarded_partial_bytes: usize,
    },
    UnknownControl {
        opcode: u8,
    },
}

/// 诊断：设置 `SAYALL_A3_RAW_DUMP=<path>` 时，把 A3 每帧的 ADPCM 原始解码样本
/// （进入高通/模板/增益之前，S16LE，16 kHz）追加写入该文件，供离线复现与调参；
/// 未设置时零开销。
const A3_RAW_STREAM_MAGIC: &[u8; 16] = b"A3RAWSTREAM\0\0\0\0\0";

fn dump_a3_marker() {
    let Ok(path) = std::env::var("SAYALL_A3_RAW_DUMP") else {
        return;
    };
    if path.is_empty() {
        return;
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = file.write_all(A3_RAW_STREAM_MAGIC);
    }
}

fn dump_a3_raw(decoded: &[i16]) {
    let Ok(path) = std::env::var("SAYALL_A3_RAW_DUMP") else {
        return;
    };
    if path.is_empty() {
        return;
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    else {
        return;
    };
    for sample in decoded {
        let _ = file.write_all(&sample.to_le_bytes());
    }
}

#[derive(Debug, Clone)]
pub struct AtvvVoicePipeline {
    capabilities: Option<AtvvCapabilities>,
    session: VoiceSession,
    accumulator: FrameAccumulator,
    decoder: ImaAdpcmDecoder,
    pending_sync: Option<(i16, u8)>,
    gain_db: f32,
    /// A3 240 字节帧批次：首次原始帧判定为低灵敏度/干净流（FW 26.0）还是
    /// 旧款热麦（33 Hz 嗡声底噪），本流内沿用同一增益补偿。
    a3_quiet_microphone: Option<bool>,
    /// 本流已处理的 A3 帧数：首帧可能只是上电前的低电平帧，低灵敏度初判要在
    /// 后续帧继续核对（出现热麦电平立即切回旧款链路，避免 +12 dB 叠成满幅削波）。
    a3_frames_seen: u64,
    a3_high_pass: HighPassFilter,
    a3_mute_first_frame: bool,
    a3_frame_template: Vec<f64>,
    a3_frame_template_frames: u64,
}

impl Default for AtvvVoicePipeline {
    fn default() -> Self {
        Self {
            capabilities: None,
            session: VoiceSession::default(),
            accumulator: FrameAccumulator::default(),
            decoder: ImaAdpcmDecoder::default(),
            pending_sync: None,
            gain_db: 0.0,
            a3_quiet_microphone: None,
            a3_frames_seen: 0,
            a3_high_pass: HighPassFilter::new(A3_HIGH_PASS_CUTOFF_HZ, A3_SAMPLE_RATE_HZ),
            a3_mute_first_frame: false,
            a3_frame_template: Vec::new(),
            a3_frame_template_frames: 0,
        }
    }
}

impl AtvvVoicePipeline {
    pub fn capabilities(&self) -> Option<&AtvvCapabilities> {
        self.capabilities.as_ref()
    }

    pub fn state(&self) -> VoiceSessionState {
        self.session.state()
    }

    pub fn generation(&self) -> u64 {
        self.session.generation()
    }

    pub fn session_id(&self) -> Option<u8> {
        self.session.session_id()
    }

    pub fn set_gain_db(&mut self, gain_db: f32) {
        self.gain_db = normalize_gain_db(gain_db);
    }

    pub fn handle_control(&mut self, bytes: &[u8]) -> Result<PipelineOutput, PipelineError> {
        match AtvvControlEvent::parse(bytes)? {
            AtvvControlEvent::Capabilities(capabilities) => {
                if !capabilities.supports_sayall_audio() {
                    return Err(PipelineError::UnsupportedSampleRate(
                        capabilities.sample_rate,
                    ));
                }
                self.capabilities = Some(capabilities.clone());
                Ok(PipelineOutput::Ready(capabilities))
            }
            AtvvControlEvent::MicrophoneOpenRequested => {
                self.require_capabilities()?;
                Ok(PipelineOutput::MicrophoneOpenRequested)
            }
            AtvvControlEvent::MicrophoneOpenError { code } => {
                Ok(PipelineOutput::MicrophoneOpenError { code })
            }
            AtvvControlEvent::StreamStarted {
                interaction,
                codec,
                session_id,
            } => {
                let capabilities = self.require_capabilities_mut()?;
                if let Some(interaction) = interaction {
                    capabilities.interaction = interaction;
                }
                if let Some(codec) = codec {
                    capabilities.selected_codec = codec;
                    capabilities.sample_rate = if codec == 0x02 { 16_000 } else { 8_000 };
                }
                if !capabilities.supports_sayall_audio() {
                    return Err(PipelineError::UnsupportedSampleRate(
                        capabilities.sample_rate,
                    ));
                }
                let is_a3_frame = capabilities.frame_size >= 240;
                let a3_template_len = if is_a3_frame {
                    capabilities.frame_size * 2
                } else {
                    0
                };
                self.accumulator.reset();
                self.pending_sync = None;
                self.decoder.reset(0, 0);
                self.a3_quiet_microphone = None;
                self.a3_frames_seen = 0;
                self.a3_high_pass.reset();
                self.a3_mute_first_frame = is_a3_frame;
                self.reset_a3_frame_template(a3_template_len);
                if is_a3_frame {
                    dump_a3_marker();
                }
                self.session
                    .apply(VoiceSessionEvent::StreamStarted { session_id })?;
                Ok(PipelineOutput::StreamStarted {
                    interaction,
                    session_id,
                    generation: self.session.generation(),
                })
            }
            AtvvControlEvent::StreamStopped { reason } => {
                let session_id = self
                    .session
                    .session_id()
                    .ok_or(PipelineError::MissingSession)?;
                let discarded_partial_bytes = self.accumulator.pending().len();
                self.accumulator.reset();
                self.pending_sync = None;
                self.session
                    .apply(VoiceSessionEvent::StreamStopped { session_id })?;
                Ok(PipelineOutput::StreamStopped {
                    reason,
                    session_id,
                    generation: self.session.generation(),
                    discarded_partial_bytes,
                })
            }
            AtvvControlEvent::DecoderSync {
                predictor,
                step_index,
            } => {
                if self.session.state() != VoiceSessionState::Streaming {
                    return Err(PipelineError::SyncOutsideStream);
                }
                let discarded_partial_bytes = self.accumulator.pending().len();
                self.accumulator.reset();
                self.pending_sync = Some((predictor, step_index));
                Ok(PipelineOutput::DecoderSynchronized {
                    predictor,
                    step_index,
                    discarded_partial_bytes,
                })
            }
            AtvvControlEvent::Unknown { opcode } => Ok(PipelineOutput::UnknownControl { opcode }),
        }
    }

    pub fn handle_audio(&mut self, bytes: &[u8]) -> Result<PipelineOutput, PipelineError> {
        if self.session.state() != VoiceSessionState::Streaming {
            return Err(PipelineError::AudioOutsideStream);
        }
        let frame_size = self.require_capabilities()?.frame_size;
        let frames = self.accumulator.append(bytes, frame_size);
        let mut samples = Vec::with_capacity(frames.len() * frame_size * 2);
        for frame in frames {
            if let Some((predictor, step_index)) = self.pending_sync.take() {
                self.decoder
                    .reset(i32::from(predictor), i32::from(step_index));
            }
            let decoded = self.decoder.decode(&frame);
            if frame_size >= 240 {
                dump_a3_raw(&decoded);
                // 旧款 A3 是热麦（原始底噪约 -20 dBFS，带 33 Hz 嗡声），走首帧静音 +
                // 高通 + 帧模板；FW 26.0 新批次是低灵敏度干净流（底噪约 -50 dBFS），
                // 按原始电平区分后补 +12 dB（封顶 24 dB），不做嗡声处理。
                let mut quiet = *self
                    .a3_quiet_microphone
                    .get_or_insert_with(|| a3_raw_frame_is_quiet(&decoded));
                if quiet
                    && self.a3_frames_seen > 0
                    && a3_frame_rms(&decoded) >= A3_HOT_RECLASSIFY_RMS_THRESHOLD
                {
                    // 首帧低电平但后续帧是热麦：切回旧款链路，并把本帧作为模板预热帧
                    // 静音输出，避免热麦原始电平乘 24 dB 直接冲到满幅。
                    self.a3_quiet_microphone = Some(false);
                    self.a3_mute_first_frame = false;
                    self.a3_high_pass.reset();
                    let cleaned = self.a3_high_pass.process(&decoded);
                    self.reset_a3_frame_template(cleaned.len());
                    self.a3_frame_template =
                        cleaned.iter().map(|&sample| f64::from(sample)).collect();
                    self.a3_frame_template_frames = 1;
                    samples.resize(samples.len() + frame.len() * 2, 0);
                    self.a3_frames_seen += 1;
                    continue;
                }
                if quiet {
                    self.a3_mute_first_frame = false;
                    let applied_gain_db = (self.gain_db + 12.0).min(24.0);
                    samples.extend(process_pcm(&decoded, applied_gain_db));
                } else {
                    // A3（240 字节帧）与其它型号一样跨帧连续编码，解码状态不能重置；
                    // 真机抓包证明重置会让每个 30 ms 边界产生满幅台阶（15k→0），
                    // 语音被切成 33 Hz 锯齿。原流本身的两处特性在这里处理：
                    // 1) 新流首帧是麦克风上电冲击（原始峰值约为满幅一半，用户增益下
                    //    会整帧削波），先静音一帧，同时照常喂给高通以预热滤波状态；
                    // 2) 原始流全程叠着 33.3 Hz 谐波嗡声（66.7 Hz 最强）以及一个与帧
                    //    边界锁相的确定性脉冲串（真机录音里 100–4000 Hz 有 67–91%
                    //    能量落在这条 33.3 Hz 梳上）：250 Hz 高通只能压掉低频段，
                    //    因此再按帧周期（480 样本）维护运行平均模板并从后续帧减去，
                    //    只留随机的语音成分。
                    let cleaned = self.a3_high_pass.process(&decoded);
                    if self.a3_mute_first_frame {
                        self.a3_mute_first_frame = false;
                        samples.resize(samples.len() + frame.len() * 2, 0);
                    } else {
                        let conditioned = self.subtract_a3_frame_template(&cleaned);
                        samples.extend(process_pcm(&conditioned, self.gain_db));
                    }
                }
                self.a3_frames_seen += 1;
            } else {
                samples.extend(process_pcm(&decoded, self.gain_db));
            }
        }
        self.session.apply(VoiceSessionEvent::AudioAccepted {
            sample_count: samples.len(),
        })?;
        Ok(PipelineOutput::Samples {
            generation: self.session.generation(),
            samples,
        })
    }

    pub fn complete_drain(&mut self, generation: u64) -> Result<(), PipelineError> {
        self.session
            .apply(VoiceSessionEvent::DrainCompleted { generation })?;
        self.decoder.reset(0, 0);
        Ok(())
    }

    /// 在同一次识别会话内换流（Chromecast 点按锁存：物理流 → 宿主持续流 → 第二次点按的物理流）。
    ///
    /// 保持 generation 与 Streaming 状态不变，只重置解码器与半帧缓存，使音频/快捷键会话连续。
    pub fn switch_stream(&mut self, session_id: u8) -> Result<(), PipelineError> {
        if self.session.state() != VoiceSessionState::Streaming {
            return Err(PipelineError::StreamSwitchOutsideStream);
        }
        let a3_template_len = self
            .capabilities
            .as_ref()
            .filter(|capabilities| capabilities.frame_size >= 240)
            .map_or(0, |capabilities| capabilities.frame_size * 2);
        self.accumulator.reset();
        self.pending_sync = None;
        self.decoder.reset(0, 0);
        self.a3_quiet_microphone = None;
        self.a3_frames_seen = 0;
        self.reset_a3_frame_template(a3_template_len);
        self.session
            .apply(VoiceSessionEvent::StreamSwitched { session_id })?;
        Ok(())
    }

    pub fn interrupt(&mut self) {
        let _ = self.session.apply(VoiceSessionEvent::Interrupted);
        self.accumulator.reset();
        self.pending_sync = None;
        self.decoder.reset(0, 0);
        self.a3_quiet_microphone = None;
        self.a3_frames_seen = 0;
        self.a3_high_pass.reset();
        self.a3_mute_first_frame = false;
        self.reset_a3_frame_template(0);
    }

    fn reset_a3_frame_template(&mut self, len: usize) {
        self.a3_frame_template = vec![0.0; len];
        self.a3_frame_template_frames = 0;
    }

    /// 减去此前各帧的逐样本运行平均（帧周期 480 样本）。模板里语音成分随帧数
    /// 平均趋零，留下的就是与帧边界锁相的确定性伪影；当前帧不参与本次减法。
    fn subtract_a3_frame_template(&mut self, cleaned: &[i16]) -> Vec<i16> {
        if self.a3_frame_template.len() != cleaned.len() {
            self.reset_a3_frame_template(cleaned.len());
        }
        let mut out = Vec::with_capacity(cleaned.len());
        for (index, &sample) in cleaned.iter().enumerate() {
            let value = f64::from(sample) - self.a3_frame_template[index];
            out.push(
                value
                    .round()
                    .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16,
            );
        }
        self.a3_frame_template_frames = self.a3_frame_template_frames.saturating_add(1);
        let frames = self.a3_frame_template_frames as f64;
        for (index, &sample) in cleaned.iter().enumerate() {
            let template = &mut self.a3_frame_template[index];
            *template += (f64::from(sample) - *template) / frames;
        }
        out
    }

    fn require_capabilities(&self) -> Result<&AtvvCapabilities, PipelineError> {
        self.capabilities
            .as_ref()
            .ok_or(PipelineError::CapabilitiesNotConfirmed)
    }

    fn require_capabilities_mut(&mut self) -> Result<&mut AtvvCapabilities, PipelineError> {
        self.capabilities
            .as_mut()
            .ok_or(PipelineError::CapabilitiesNotConfirmed)
    }
}

/// 原始 A3 帧电平阈值：旧款热麦帧带 33 Hz 嗡声（典型 rms 3600–7900），
/// FW 26.0 低灵敏度新批次首帧 rms 约 260、语音帧通常 <1500。取中间值 2000。
const A3_QUIET_MICROPHONE_RMS_THRESHOLD: f64 = 2000.0;
/// 已初判低灵敏度的流里出现热麦电平（rms ≥3000）即改判旧款热麦：部分旧款
/// 按住流的首帧只是低电平预热帧，单看首帧会误判并叠加 +12 dB 导致满幅削波。
const A3_HOT_RECLASSIFY_RMS_THRESHOLD: f64 = 3000.0;

fn a3_frame_rms(frame: &[i16]) -> f64 {
    if frame.is_empty() {
        return 0.0;
    }
    let energy: f64 = frame
        .iter()
        .map(|sample| {
            let value = f64::from(*sample);
            value * value
        })
        .sum();
    (energy / frame.len() as f64).sqrt()
}

fn a3_raw_frame_is_quiet(frame: &[i16]) -> bool {
    a3_frame_rms(frame) < A3_QUIET_MICROPHONE_RMS_THRESHOLD
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum PipelineError {
    #[error(transparent)]
    Protocol(#[from] AtvvError),
    #[error(transparent)]
    Session(#[from] VoiceSessionError),
    #[error("ATVV capabilities are not confirmed")]
    CapabilitiesNotConfirmed,
    #[error("ATVV sample rate {0} Hz is unsupported")]
    UnsupportedSampleRate(u32),
    #[error("audio arrived outside an active ATVV stream")]
    AudioOutsideStream,
    #[error("decoder synchronization arrived outside an active stream")]
    SyncOutsideStream,
    #[error("ATVV stream switch arrived outside an active stream")]
    StreamSwitchOutsideStream,
    #[error("ATVV stream stop arrived without a session")]
    MissingSession,
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPS: [u8; 7] = [0x0B, 0x01, 0x00, 0x02, 0x03, 0, 4];

    #[test]
    fn runs_first_complete_voice_journey() {
        let mut pipeline = AtvvVoicePipeline::default();
        assert!(matches!(
            pipeline.handle_control(&CAPS).unwrap(),
            PipelineOutput::Ready(_)
        ));
        assert_eq!(
            pipeline.handle_control(&[0x04, 0x03, 0x02, 0x07]).unwrap(),
            PipelineOutput::StreamStarted {
                interaction: Some(0x03),
                session_id: 7,
                generation: 1,
            }
        );
        assert_eq!(
            pipeline.handle_audio(&[0x00, 0x7F]).unwrap(),
            PipelineOutput::Samples {
                generation: 1,
                samples: Vec::new(),
            }
        );
        let samples = pipeline.handle_audio(&[0x80, 0xFF]).unwrap();
        assert_eq!(
            samples,
            PipelineOutput::Samples {
                generation: 1,
                samples: vec![0, 2, 0, -13, -22, -34, -87, -184],
            }
        );
        assert_eq!(
            pipeline.handle_control(&[0x00]).unwrap(),
            PipelineOutput::StreamStopped {
                reason: 0,
                session_id: 7,
                generation: 1,
                discarded_partial_bytes: 0,
            }
        );
        assert_eq!(pipeline.state(), VoiceSessionState::Draining);
        pipeline.complete_drain(1).unwrap();
        assert_eq!(pipeline.state(), VoiceSessionState::Idle);
    }

    /// 增益（对齐 Mac `PCMPostprocessor` 的 dB 缩放）：6.02 dB ≈ ×2；
    /// 越界值按 0–24 dB 钳制，非有限值回落 0 dB。平台层在每批音频前
    /// `set_gain_db`，因此这里的输入就是"当前生效值"。
    #[test]
    fn applies_decibel_gain_to_decoded_frames() {
        fn decode_with_gain(gain_db: f32, bytes: &[u8]) -> Vec<i16> {
            let mut pipeline = AtvvVoicePipeline::default();
            pipeline.handle_control(&CAPS).unwrap();
            pipeline.handle_control(&[0x04, 0x03, 0x02, 0x01]).unwrap();
            pipeline.set_gain_db(gain_db);
            let PipelineOutput::Samples { samples, .. } = pipeline.handle_audio(bytes).unwrap()
            else {
                panic!("expected samples");
            };
            samples
        }

        let frame = [0x00, 0x7F, 0x80, 0xFF];
        assert_eq!(
            decode_with_gain(0.0, &frame),
            vec![0, 2, 0, -13, -22, -34, -87, -184]
        );
        assert_eq!(
            decode_with_gain(6.0206, &frame),
            vec![0, 4, 0, -26, -44, -68, -174, -368]
        );
        // 越界与非法值：按 supported range 钳制，而不是透传或清零整帧。
        assert_eq!(
            decode_with_gain(30.0, &frame),
            decode_with_gain(24.0, &frame)
        );
        assert_eq!(
            decode_with_gain(f32::NAN, &frame),
            decode_with_gain(0.0, &frame)
        );
    }

    #[test]
    fn a3_240_byte_frames_mute_startup_frame_then_apply_gain_to_high_passed_audio() {
        fn run(frame_size: u16, gain_db: f32, frames: &[Vec<u8>]) -> Vec<Vec<i16>> {
            let mut pipeline = AtvvVoicePipeline::default();
            let high = (frame_size >> 8) as u8;
            let low = frame_size as u8;
            let caps = [0x0B, 0x01, 0x00, 0x02, 0x03, high, low];
            pipeline.handle_control(&caps).unwrap();
            pipeline.handle_control(&[0x04, 0x03, 0x02, 0x01]).unwrap();
            pipeline.set_gain_db(gain_db);
            frames
                .iter()
                .map(|frame| {
                    let PipelineOutput::Samples { samples, .. } =
                        pipeline.handle_audio(frame).unwrap()
                    else {
                        panic!("expected samples");
                    };
                    samples
                })
                .collect()
        }
        let frame = [0x11, 0x7F, 0x80, 0xFF].repeat(60);
        let frames = vec![frame.clone(), frame.clone()];
        let outputs = run(240, 12.0, &frames);
        assert_eq!(outputs[0], vec![0i16; 480], "A3 新流首帧冲击应被静音");
        let mut decoder = crate::ImaAdpcmDecoder::default();
        let mut filter = crate::HighPassFilter::new(A3_HIGH_PASS_CUTOFF_HZ, A3_SAMPLE_RATE_HZ);
        let _ = filter.process(&decoder.decode(&frame));
        let expected_second = process_pcm(&filter.process(&decoder.decode(&frame)), 12.0);
        assert_eq!(
            outputs[1], expected_second,
            "A3 后续帧应与其它型号一样：连续解码 → 250 Hz 高通 → 用户增益，不得按帧长额外衰减"
        );
        assert_ne!(run(240, 12.0, &frames)[1], run(240, 0.0, &frames)[1]);
    }

    #[test]
    fn a3_240_byte_frames_subtract_learned_frame_template() {
        fn run(frames: &[Vec<u8>]) -> Vec<Vec<i16>> {
            let mut pipeline = AtvvVoicePipeline::default();
            let caps = [0x0B, 0x01, 0x00, 0x02, 0x03, 0x00, 0xF0];
            pipeline.handle_control(&caps).unwrap();
            pipeline.handle_control(&[0x04, 0x03, 0x02, 0x01]).unwrap();
            frames
                .iter()
                .map(|frame| {
                    let PipelineOutput::Samples { samples, .. } =
                        pipeline.handle_audio(frame).unwrap()
                    else {
                        panic!("expected samples");
                    };
                    samples
                })
                .collect()
        }
        let frame_a = [0x11, 0x7F, 0x80, 0xFF].repeat(60);
        let frame_b = [0x71, 0x0F, 0x88, 0xE1].repeat(60);
        let outputs = run(&[frame_a.clone(), frame_a.clone(), frame_b.clone()]);
        let mut decoder = crate::ImaAdpcmDecoder::default();
        let mut filter = crate::HighPassFilter::new(A3_HIGH_PASS_CUTOFF_HZ, A3_SAMPLE_RATE_HZ);
        let _ = filter.process(&decoder.decode(&frame_a));
        let cleaned_a = filter.process(&decoder.decode(&frame_a));
        let cleaned_b = filter.process(&decoder.decode(&frame_b));
        let expected_b: Vec<i16> = cleaned_b
            .iter()
            .zip(cleaned_a.iter())
            .map(|(&b, &a)| {
                (f64::from(b) - f64::from(a))
                    .round()
                    .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
            })
            .collect();
        assert_eq!(
            outputs[2],
            process_pcm(&expected_b, 0.0),
            "第三帧应减去此前帧的运行平均模板（这里等于第二帧的高通输出）"
        );
    }

    #[test]
    fn a3_240_byte_frames_keep_continuous_decoder_state_like_other_models() {
        fn decode_frames(frame_size: u16, frame: &[u8], count: usize) -> Vec<Vec<i16>> {
            let mut pipeline = AtvvVoicePipeline::default();
            let high = (frame_size >> 8) as u8;
            let low = frame_size as u8;
            let caps = [0x0B, 0x01, 0x00, 0x02, 0x03, high, low];
            pipeline.handle_control(&caps).unwrap();
            pipeline.handle_control(&[0x04, 0x03, 0x02, 0x01]).unwrap();
            (0..count)
                .map(|_| {
                    let PipelineOutput::Samples { samples, .. } =
                        pipeline.handle_audio(frame).unwrap()
                    else {
                        panic!("expected samples");
                    };
                    samples
                })
                .collect()
        }
        let a3_frame = [0x11, 0x7F, 0x80, 0xFF].repeat(60);
        let a3_outputs = decode_frames(240, &a3_frame, 3);
        let mut reset_decoder = crate::ImaAdpcmDecoder::default();
        let mut reset_filter =
            crate::HighPassFilter::new(A3_HIGH_PASS_CUTOFF_HZ, A3_SAMPLE_RATE_HZ);
        let reset_frame = process_pcm(&reset_filter.process(&reset_decoder.decode(&a3_frame)), 0.0);
        assert_ne!(
            a3_outputs[1], reset_frame,
            "A3 与其它型号一样跨帧连续编码：逐帧重置解码器会改变后续帧样本"
        );
        let rc_frame = [0x11, 0x7F, 0x80, 0xFF].repeat(30);
        let rc_outputs = decode_frames(120, &rc_frame, 2);
        assert_ne!(rc_outputs[0], rc_outputs[1]);
    }

    /// A3 FW 26.0 低灵敏度新批次：首帧原始电平很低（rms 约 35）时走干净流路径，
    /// 补 +12 dB 并封顶 24 dB（首帧不静音、不做嗡声处理）；旧款热麦仍静音首帧，
    /// 后续帧走高通 + 帧模板并保持用户增益（不额外 -12 dB）。
    #[test]
    fn a3_quiet_fw26_frames_boost_but_hot_microphone_keeps_user_gain() {
        fn decode_frames(frame_size: u16, gain_db: f32, frames: &[&[u8]]) -> Vec<Vec<i16>> {
            let mut pipeline = AtvvVoicePipeline::default();
            let high = (frame_size >> 8) as u8;
            let low = frame_size as u8;
            let caps = [0x0B, 0x01, 0x00, 0x02, 0x03, high, low];
            pipeline.handle_control(&caps).unwrap();
            pipeline.handle_control(&[0x04, 0x03, 0x02, 0x01]).unwrap();
            pipeline.set_gain_db(gain_db);
            frames
                .iter()
                .map(|frame| {
                    let PipelineOutput::Samples { samples, .. } =
                        pipeline.handle_audio(frame).unwrap()
                    else {
                        panic!("expected samples");
                    };
                    samples
                })
                .collect()
        }
        let quiet = [0x10, 0x00].repeat(120);
        let mut decoder = crate::ImaAdpcmDecoder::default();
        let raw = decoder.decode(&quiet);
        assert!(a3_raw_frame_is_quiet(&raw));
        let expected_boosted = process_pcm(&raw, 24.0);
        assert_ne!(expected_boosted, process_pcm(&raw, 12.0));
        assert_eq!(
            decode_frames(240, 12.0, &[&quiet])[0],
            expected_boosted,
            "FW 26.0 新批次 12 dB 用户增益应提升到 24 dB"
        );

        let hot = [0x11, 0x7F, 0x80, 0xFF].repeat(60);
        let mut decoder = crate::ImaAdpcmDecoder::default();
        let raw_hot_first = decoder.decode(&hot);
        assert!(!a3_raw_frame_is_quiet(&raw_hot_first));
        let raw_hot_second = decoder.decode(&hot);
        let outputs = decode_frames(240, 12.0, &[&hot, &hot]);
        assert_eq!(outputs[0], vec![0i16; 480], "热麦首帧冲击应被静音");
        let mut filter = crate::HighPassFilter::new(A3_HIGH_PASS_CUTOFF_HZ, A3_SAMPLE_RATE_HZ);
        let _ = filter.process(&raw_hot_first);
        assert_eq!(
            outputs[1],
            process_pcm(&filter.process(&raw_hot_second), 12.0),
            "旧款热麦保持用户增益不变"
        );
    }

    /// 旧款 A3 按住流的首帧可能只是低电平预热帧：不能仅凭首帧把整条流判成
    /// FW 26.0 低灵敏度批次（+12 dB 叠加到热麦会满幅削波），后续帧出现热麦
    /// 电平时应切回旧款链路。
    #[test]
    fn a3_low_first_frame_then_hot_frames_switches_to_hot_chain_without_clipping() {
        let mut pipeline = AtvvVoicePipeline::default();
        let caps = [0x0B, 0x01, 0x00, 0x02, 0x03, 0x00, 0xF0];
        pipeline.handle_control(&caps).unwrap();
        pipeline.handle_control(&[0x04, 0x03, 0x02, 0x01]).unwrap();
        pipeline.set_gain_db(12.0);
        let low = [0x10, 0x00].repeat(120);
        let hot = [0x11, 0x7F, 0x80, 0xFF].repeat(60);
        let mut outputs = Vec::new();
        for frame in [&low, &hot, &hot, &hot, &hot, &hot] {
            let PipelineOutput::Samples { samples, .. } = pipeline.handle_audio(frame).unwrap()
            else {
                panic!("expected samples");
            };
            outputs.push(samples);
        }
        assert!(
            outputs[0].iter().any(|sample| *sample != 0),
            "低首帧走干净路径"
        );
        assert!(
            outputs[1].iter().all(|sample| *sample == 0),
            "改判热麦的帧作为模板预热帧静音"
        );
        let peaks: Vec<i32> = outputs[2..]
            .iter()
            .map(|frame| {
                frame
                    .iter()
                    .map(|sample| i32::from(*sample).abs())
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        let clipped: usize = outputs[2..]
            .iter()
            .flatten()
            .filter(|sample| i32::from(**sample).abs() >= 32767)
            .count();
        let total: usize = outputs[2..].iter().map(Vec::len).sum();
        assert!(
            clipped * 20 < total,
            "切回热麦链路后不得持续满幅削波：peaks={peaks:?} clipped={clipped}/{total}"
        );
    }

    #[test]
    fn runs_rc001_short_voice_without_microphone_open() {
        let mut pipeline = AtvvVoicePipeline::default();
        assert!(matches!(
            pipeline.handle_control(&CAPS).unwrap(),
            PipelineOutput::Ready(_)
        ));
        assert!(matches!(
            pipeline.handle_control(&[0x04, 0x03, 0x02, 0x01]).unwrap(),
            PipelineOutput::StreamStarted {
                interaction: Some(0x03),
                session_id: 1,
                generation: 1,
            }
        ));
        assert!(matches!(
            pipeline.handle_audio(&[0x11; 4]).unwrap(),
            PipelineOutput::Samples { generation: 1, .. }
        ));
        assert!(matches!(
            pipeline.handle_control(&[0x00]).unwrap(),
            PipelineOutput::StreamStopped {
                reason: 0,
                session_id: 1,
                generation: 1,
                ..
            }
        ));
    }

    #[test]
    fn applies_sync_to_next_complete_frame() {
        let mut pipeline = AtvvVoicePipeline::default();
        pipeline.handle_control(&CAPS).unwrap();
        pipeline.handle_control(&[0x04, 0x03, 0x02, 0x01]).unwrap();
        pipeline.handle_audio(&[0x00, 0x00]).unwrap();
        assert_eq!(
            pipeline
                .handle_control(&[0x0A, 0, 0, 0, 0, 100, 10])
                .unwrap(),
            PipelineOutput::DecoderSynchronized {
                predictor: 100,
                step_index: 10,
                discarded_partial_bytes: 2,
            }
        );
        let output = pipeline.handle_audio(&[0, 0, 0, 0]).unwrap();
        let PipelineOutput::Samples { samples, .. } = output else {
            panic!("expected samples");
        };
        assert!(samples.iter().all(|sample| *sample >= 100));
    }

    #[test]
    fn rejects_audio_before_start_and_after_stop() {
        let mut pipeline = AtvvVoicePipeline::default();
        pipeline.handle_control(&CAPS).unwrap();
        assert_eq!(
            pipeline.handle_audio(&[0; 4]),
            Err(PipelineError::AudioOutsideStream)
        );
        pipeline.handle_control(&[0x04, 0x03, 0x02, 0x01]).unwrap();
        pipeline.handle_control(&[0x00]).unwrap();
        assert_eq!(
            pipeline.handle_audio(&[0; 4]),
            Err(PipelineError::AudioOutsideStream)
        );
    }

    #[test]
    fn rejects_eight_kilohertz_capabilities() {
        let mut pipeline = AtvvVoicePipeline::default();
        assert_eq!(
            pipeline.handle_control(&[0x0B, 0x01, 0, 0x01, 0x03, 0, 120]),
            Err(PipelineError::UnsupportedSampleRate(8_000))
        );
    }

    #[test]
    fn switching_stream_keeps_generation_and_discards_partial_frame() {
        let mut pipeline = AtvvVoicePipeline::default();
        pipeline.handle_control(&CAPS).unwrap();
        pipeline.handle_control(&[0x04, 0x03, 0x02, 0x07]).unwrap();
        let _ = pipeline.handle_audio(&[0x00, 0x7F]).unwrap();
        pipeline.switch_stream(0x08).unwrap();
        assert_eq!(pipeline.state(), VoiceSessionState::Streaming);
        assert_eq!(pipeline.generation(), 1);
        assert_eq!(pipeline.session_id(), Some(0x08));
        let decoded = pipeline.handle_audio(&[0x00, 0x7F, 0x80, 0xFF]).unwrap();
        assert_eq!(
            decoded,
            PipelineOutput::Samples {
                generation: 1,
                samples: vec![0, 2, 0, -13, -22, -34, -87, -184],
            }
        );
        assert_eq!(
            pipeline.handle_control(&[0x0C, 0x0F, 0x80]).unwrap(),
            PipelineOutput::MicrophoneOpenError { code: 0x0F80 }
        );
        assert_eq!(
            pipeline.handle_control(&[0x00, 0x02]).unwrap(),
            PipelineOutput::StreamStopped {
                reason: 2,
                session_id: 0x08,
                generation: 1,
                discarded_partial_bytes: 0,
            }
        );
    }
}
