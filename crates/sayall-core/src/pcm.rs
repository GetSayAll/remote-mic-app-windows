/// 用户可设置增益的单一钳制口径（0–24 dB；非有限值 → 0 dB）。
///
/// 设置持久化（`sayall-core::AppSettings`）、解码管道
/// （`AtvvVoicePipeline::set_gain_db`）与平台推送共用它：同一取值从磁盘、
/// IPC 或运行期推送进入任何一层，语义都一致。注意 `process_pcm` 自身仍
/// 接受 -24–24 dB（对齐 Mac `PCMPostprocessor` 的内部范围），两者不冲突。
pub fn normalize_gain_db(gain_db: f32) -> f32 {
    if gain_db.is_finite() {
        gain_db.clamp(0.0, 24.0)
    } else {
        0.0
    }
}

/// 二阶 Butterworth 高通（Direct Form II Transposed）。
///
/// 用于清掉 Chromecast A3 原始流里叠加的 33.3 Hz 谐波低频嗡声（66.7 Hz 最强，
/// 帧率锁相）：真机录音里 0–200 Hz 占到约 93% 能量，高通 250 Hz 后语音频段
/// （300–3400 Hz）成为主体，识别不依赖提高音量。
#[derive(Debug, Clone)]
pub struct HighPassFilter {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl HighPassFilter {
    pub fn new(cutoff_hz: f32, sample_rate: f32) -> Self {
        let w0 = 2.0 * std::f64::consts::PI * f64::from(cutoff_hz) / f64::from(sample_rate);
        let (sin_w0, cos_w0) = w0.sin_cos();
        let alpha = sin_w0 / std::f64::consts::SQRT_2;
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 + cos_w0) / 2.0 / a0,
            b1: -(1.0 + cos_w0) / a0,
            b2: (1.0 + cos_w0) / 2.0 / a0,
            a1: -2.0 * cos_w0 / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    pub fn process(&mut self, samples: &[i16]) -> Vec<i16> {
        let mut out = Vec::with_capacity(samples.len());
        for &sample in samples {
            let x = f64::from(sample);
            let y = self.b0 * x + self.z1;
            self.z1 = self.b1 * x - self.a1 * y + self.z2;
            self.z2 = self.b2 * x - self.a2 * y;
            out.push(y.round().clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16);
        }
        out
    }
}

pub fn process_pcm(input: &[i16], gain_db: f32) -> Vec<i16> {
    if input.is_empty() {
        return Vec::new();
    }

    let mut filtered: Vec<i32> = input.iter().map(|sample| i32::from(*sample)).collect();
    if input.len() >= 3 {
        for index in 1..(input.len() - 1) {
            filtered[index] = (i32::from(input[index - 1])
                + 2 * i32::from(input[index])
                + i32::from(input[index + 1]))
                >> 2;
        }
    }

    let safe_gain_db = if gain_db.is_finite() {
        gain_db.clamp(-24.0, 24.0)
    } else {
        0.0
    };
    let gain = 10_f32.powf(safe_gain_db / 20.0);
    filtered
        .into_iter()
        .map(|sample| {
            ((sample as f32 * gain).round() as i32).clamp(i16::MIN as i32, i16::MAX as i32) as i16
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooths_and_applies_finite_gain() {
        assert_eq!(process_pcm(&[0, 100, 0], 0.0), vec![0, 50, 0]);
        assert_eq!(process_pcm(&[100], 6.0206), vec![200]);
    }

    #[test]
    fn clamps_invalid_gain_and_samples() {
        assert_eq!(process_pcm(&[100], f32::NAN), vec![100]);
        assert_eq!(process_pcm(&[i16::MAX], 24.0), vec![i16::MAX]);
    }

    #[test]
    fn normalizes_the_user_facing_gain_range() {
        assert_eq!(normalize_gain_db(f32::NAN), 0.0);
        assert_eq!(normalize_gain_db(f32::INFINITY), 0.0);
        assert_eq!(normalize_gain_db(-3.0), 0.0);
        assert_eq!(normalize_gain_db(30.0), 24.0);
        assert_eq!(normalize_gain_db(12.0), 12.0);
    }

    fn rms(samples: &[i16]) -> f64 {
        let sum: f64 = samples.iter().map(|s| f64::from(*s) * f64::from(*s)).sum();
        (sum / samples.len() as f64).sqrt()
    }

    fn sine(freq_hz: f32, samples: usize) -> Vec<i16> {
        (0..samples)
            .map(|i| {
                let phase = 2.0 * std::f64::consts::PI * f64::from(freq_hz) * i as f64 / 16_000.0;
                (phase.sin() * 4000.0).round() as i16
            })
            .collect()
    }

    #[test]
    fn high_pass_filter_removes_a3_buzz_but_keeps_speech_band() {
        let mut buzz_filter = HighPassFilter::new(250.0, 16_000.0);
        let input = sine(66.7, 16_000);
        let output = buzz_filter.process(&input);
        assert!(
            rms(&output[1600..]) < rms(&input[1600..]) * 0.08,
            "66.7 Hz 嗡声应被大幅衰减：in={} out={}",
            rms(&input[1600..]),
            rms(&output[1600..])
        );

        let mut speech_filter = HighPassFilter::new(250.0, 16_000.0);
        let input = sine(1_000.0, 16_000);
        let output = speech_filter.process(&input);
        let ratio = rms(&output[1600..]) / rms(&input[1600..]);
        assert!(
            (0.9..=1.1).contains(&ratio),
            "1 kHz 语音频段应基本原样保留：ratio={ratio}"
        );
    }

    #[test]
    fn high_pass_filter_decays_dc_offset() {
        let mut filter = HighPassFilter::new(250.0, 16_000.0);
        let input = vec![8000i16; 4800];
        let output = filter.process(&input);
        assert!(rms(&output[..48]) > 1000.0);
        assert!(rms(&output[2400..]) < 5.0);
    }
}
