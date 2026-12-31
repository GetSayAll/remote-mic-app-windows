use crate::{
    normalize_gain_db, process_pcm, AtvvCapabilities, AtvvControlEvent, AtvvError,
    FrameAccumulator, ImaAdpcmDecoder, VoiceSession, VoiceSessionError, VoiceSessionEvent,
    VoiceSessionState,
};
use thiserror::Error;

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
                self.accumulator.reset();
                self.pending_sync = None;
                self.decoder.reset(0, 0);
                self.a3_quiet_microphone = None;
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
            let applied_gain_db = if frame_size >= 240 {
                // 旧款 A3 是热麦（原始底噪约 -20 dBFS，带 33 Hz 嗡声），沿用
                // 用户增益即可；FW 26.0 新批次是低灵敏度干净流（底噪约
                // -50 dBFS），同一 12 dB 用户增益下电平过低，按首帧原始电平
                // 区分后补 +12 dB 并封顶 24 dB。
                let quiet = *self
                    .a3_quiet_microphone
                    .get_or_insert_with(|| a3_raw_frame_is_quiet(&decoded));
                if quiet {
                    (self.gain_db + 12.0).min(24.0)
                } else {
                    self.gain_db
                }
            } else {
                self.gain_db
            };
            samples.extend(process_pcm(&decoded, applied_gain_db));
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
        self.accumulator.reset();
        self.pending_sync = None;
        self.decoder.reset(0, 0);
        self.a3_quiet_microphone = None;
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

/// 原始 A3 帧电平阈值：旧款热麦首帧 rms 约 4000–7700（33 Hz 嗡声底噪），
/// FW 26.0 低灵敏度新批次首帧 rms 约 260（语音帧约 2800）。取中间值 1500。
const A3_QUIET_MICROPHONE_RMS_THRESHOLD: f64 = 1500.0;

fn a3_raw_frame_is_quiet(frame: &[i16]) -> bool {
    if frame.is_empty() {
        return false;
    }
    let energy: f64 = frame
        .iter()
        .map(|sample| {
            let value = f64::from(*sample);
            value * value
        })
        .sum();
    (energy / frame.len() as f64).sqrt() < A3_QUIET_MICROPHONE_RMS_THRESHOLD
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

    /// A3 FW 26.0 低灵敏度新批次：首帧原始电平很低（rms 约 35）时补
    /// +12 dB 并封顶 24 dB；旧款热麦帧保持原用户增益不变。
    #[test]
    fn a3_quiet_fw26_frames_boost_but_hot_microphone_keeps_user_gain() {
        fn decode(frame_size: u16, gain_db: f32, frame: &[u8]) -> Vec<i16> {
            let mut pipeline = AtvvVoicePipeline::default();
            let high = (frame_size >> 8) as u8;
            let low = frame_size as u8;
            let caps = [0x0B, 0x01, 0x00, 0x02, 0x03, high, low];
            pipeline.handle_control(&caps).unwrap();
            pipeline.handle_control(&[0x04, 0x03, 0x02, 0x01]).unwrap();
            pipeline.set_gain_db(gain_db);
            let PipelineOutput::Samples { samples, .. } = pipeline.handle_audio(frame).unwrap()
            else {
                panic!("expected samples");
            };
            samples
        }
        let quiet = [0x10, 0x00].repeat(120);
        let mut decoder = crate::ImaAdpcmDecoder::default();
        let raw = decoder.decode(&quiet);
        assert!(a3_raw_frame_is_quiet(&raw));
        let expected_boosted = process_pcm(&raw, 24.0);
        assert_ne!(expected_boosted, process_pcm(&raw, 12.0));
        assert_eq!(
            decode(240, 12.0, &quiet),
            expected_boosted,
            "FW 26.0 新批次 12 dB 用户增益应提升到 24 dB"
        );
        let hot = [0x11, 0x7F, 0x80, 0xFF].repeat(60);
        let mut decoder = crate::ImaAdpcmDecoder::default();
        let raw_hot = decoder.decode(&hot);
        assert!(!a3_raw_frame_is_quiet(&raw_hot));
        assert_eq!(
            decode(240, 12.0, &hot),
            process_pcm(&raw_hot, 12.0),
            "旧款热麦保持用户增益不变"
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
