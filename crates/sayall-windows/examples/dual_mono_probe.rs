// issue #643 取证探针：验证「单声道语音写入 CABLE Input 后，CABLE Output 左右声道电平」。
//
// 用两组 16 kHz 渲染客户端参数各放一段 1 kHz 测试音，同时以 48 kHz / 16-bit / 双声道
// 从 CABLE Output 抓取，分别统计 L/R 的峰值与 RMS：
//   - mono-legacy：1 声道、不传掩码（wasapi 0.24 默认 0x1 前左，即修复前的产品格式）
//   - dual-mono：2 声道、掩码 0x3（FL|FR），L=R 同一样本（issue #643 修复后的产品格式）
// 预期：mono-legacy 只有左声道有信号、右声道≈0；dual-mono 左右声道电平一致。
//
// 用法：
//   cargo run --release -p sayall-windows --example dual_mono_probe
//   cargo run --release -p sayall-windows --example dual_mono_probe -- --render "CABLE In 16 Ch"
use std::time::{Duration, Instant};
use wasapi::{AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

const RENDER_SAMPLE_RATE: usize = 16_000;
const CAPTURE_SAMPLE_RATE: usize = 48_000;
const CAPTURE_CHANNELS: usize = 2;
const TONE_HZ: f32 = 1000.0;
const RENDER_MS: u64 = 900;
const CHUNK_MS: u64 = 10;

#[derive(Clone, Copy)]
enum RenderMode {
    MonoLegacy,
    DualMono,
}

impl RenderMode {
    const ALL: [Self; 2] = [Self::MonoLegacy, Self::DualMono];

    fn label(self) -> &'static str {
        match self {
            Self::MonoLegacy => "mono-legacy(channels=1,mask=default)",
            Self::DualMono => "dual-mono(channels=2,mask=0x3)",
        }
    }

    fn channels(self) -> usize {
        match self {
            Self::MonoLegacy => 1,
            Self::DualMono => 2,
        }
    }

    fn format(self) -> WaveFormat {
        match self {
            Self::MonoLegacy => {
                WaveFormat::new(16, 16, &SampleType::Int, RENDER_SAMPLE_RATE, 1, None)
            }
            Self::DualMono => {
                WaveFormat::new(16, 16, &SampleType::Int, RENDER_SAMPLE_RATE, 2, Some(0x3))
            }
        }
    }
}

fn describe(error: &wasapi::WasapiError) -> String {
    match error {
        wasapi::WasapiError::Windows(inner) => {
            format!("{error} hresult=0x{:08X}", inner.code().0 as u32)
        }
        other => format!("{other}"),
    }
}

struct Endpoint {
    id: String,
    name: String,
}

fn collect(enumerator: &DeviceEnumerator, direction: &Direction) -> Vec<Endpoint> {
    let collection = match enumerator.get_device_collection(direction) {
        Ok(collection) => collection,
        Err(error) => {
            println!("枚举 {:?} 端点失败：{}", direction, describe(&error));
            return Vec::new();
        }
    };
    let mut endpoints = Vec::new();
    for device in &collection {
        let device = match device {
            Ok(device) => device,
            Err(error) => {
                println!("读取端点失败：{}", describe(&error));
                continue;
            }
        };
        let (id, name) = match (device.get_id(), device.get_friendlyname()) {
            (Ok(id), Ok(name)) => (id, name),
            _ => continue,
        };
        endpoints.push(Endpoint { id, name });
    }
    endpoints
}

fn open_render(
    enumerator: &DeviceEnumerator,
    id: &str,
    mode: RenderMode,
) -> Result<(AudioClient, wasapi::AudioRenderClient), wasapi::WasapiError> {
    let device = enumerator.get_device(id)?;
    // 与产品一致：先读一次设备混音格式预热音频引擎，否则冷引擎 Initialize 会拿到 0x8889000A。
    let mut last_error = None;
    for delay_ms in [0u64, 150, 400, 900, 1600] {
        if delay_ms > 0 {
            std::thread::sleep(Duration::from_millis(delay_ms));
        }
        let mut client = device.get_iaudioclient()?;
        let _ = client.get_mixformat();
        let (period, _) = client.get_device_period()?;
        let format = mode.format();
        match client.initialize_client(
            &format,
            &Direction::Render,
            &StreamMode::PollingShared {
                autoconvert: true,
                buffer_duration_hns: period,
            },
        ) {
            Ok(()) => {
                let render = client.get_audiorenderclient()?;
                return Ok((client, render));
            }
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.expect("retry schedule always attempts at least once"))
}

fn open_capture(
    enumerator: &DeviceEnumerator,
    id: &str,
) -> Result<(AudioClient, wasapi::AudioCaptureClient), wasapi::WasapiError> {
    let device = enumerator.get_device(id)?;
    let mut client = device.get_iaudioclient()?;
    let (period, _) = client.get_device_period()?;
    let format = WaveFormat::new(
        16,
        16,
        &SampleType::Int,
        CAPTURE_SAMPLE_RATE,
        CAPTURE_CHANNELS,
        None,
    );
    client.initialize_client(
        &format,
        &Direction::Capture,
        &StreamMode::PollingShared {
            autoconvert: true,
            buffer_duration_hns: period,
        },
    )?;
    let capture = client.get_audiocaptureclient()?;
    Ok((client, capture))
}

fn tone_chunk(mode: RenderMode, chunk_index: usize, chunks: usize) -> Vec<u8> {
    let frames = RENDER_SAMPLE_RATE as u64 * CHUNK_MS / 1000;
    let channels = mode.channels();
    let mut bytes = Vec::with_capacity(frames as usize * channels * 2);
    let fade_chunks = 3.max(chunks / 20);
    let gain = if chunk_index < fade_chunks || chunk_index + fade_chunks >= chunks {
        0.4
    } else {
        0.7
    };
    for frame in 0..frames {
        let t = (chunk_index as f32 * frames as f32 + frame as f32) / RENDER_SAMPLE_RATE as f32;
        let value = (2.0 * std::f32::consts::PI * TONE_HZ * t).sin() * gain * i16::MAX as f32;
        let sample = (value as i16).to_le_bytes();
        for _ in 0..channels {
            bytes.extend_from_slice(&sample);
        }
    }
    bytes
}

#[derive(Default)]
struct StereoStats {
    frames: u64,
    peak_left: i32,
    peak_right: i32,
    sum_sq_left: f64,
    sum_sq_right: f64,
}

impl StereoStats {
    fn absorb(&mut self, bytes: &[u8]) {
        for frame in bytes.chunks_exact(4) {
            let left = i16::from_le_bytes([frame[0], frame[1]]) as f64;
            let right = i16::from_le_bytes([frame[2], frame[3]]) as f64;
            self.frames += 1;
            self.peak_left = self.peak_left.max(left.abs() as i32);
            self.peak_right = self.peak_right.max(right.abs() as i32);
            self.sum_sq_left += left * left;
            self.sum_sq_right += right * right;
        }
    }

    fn rms_left(&self) -> f64 {
        if self.frames == 0 {
            return 0.0;
        }
        (self.sum_sq_left / self.frames as f64).sqrt()
    }

    fn rms_right(&self) -> f64 {
        if self.frames == 0 {
            return 0.0;
        }
        (self.sum_sq_right / self.frames as f64).sqrt()
    }
}

fn probe_render(
    enumerator: &DeviceEnumerator,
    render_id: &str,
    render_name: &str,
    capture_id: &str,
    capture_name: &str,
    mode: RenderMode,
) {
    println!("--- render = {render_name} | mode = {} ---", mode.label());
    let (render_client, render) = match open_render(enumerator, render_id, mode) {
        Ok(pair) => pair,
        Err(error) => {
            println!("[dual-mono] 渲染端点打不开：{}", describe(&error));
            return;
        }
    };
    let (capture_client, capture) = match open_capture(enumerator, capture_id) {
        Ok(pair) => pair,
        Err(error) => {
            println!("[dual-mono] 录音端点打不开：{}", describe(&error));
            return;
        }
    };
    if let Err(error) = render_client.start_stream() {
        println!("[dual-mono] 渲染流启动失败：{}", describe(&error));
        return;
    }
    if let Err(error) = capture_client.start_stream() {
        println!("[dual-mono] 录音流启动失败：{}", describe(&error));
        let _ = render_client.stop_stream();
        return;
    }

    let chunks = (RENDER_MS / CHUNK_MS) as usize;
    let started = Instant::now();
    let mut render_chunk = 0usize;
    let mut stats = StereoStats::default();
    let mut packet_bytes = vec![0u8; 8192];
    let mut next_render = Instant::now();
    while started.elapsed() < Duration::from_millis(RENDER_MS + 300) {
        if render_chunk < chunks && Instant::now() >= next_render {
            let data = tone_chunk(mode, render_chunk, chunks);
            let bytes_per_frame = mode.channels() * 2;
            let frames = data.len() / bytes_per_frame;
            if let Ok(space) = render_client.get_available_space_in_frames() {
                if space as usize >= frames {
                    let _ = render.write_to_device(frames, &data, None);
                }
            }
            render_chunk += 1;
            next_render += Duration::from_millis(CHUNK_MS);
        }
        if let Ok(Some(frames)) = capture.get_next_packet_size() {
            if frames > 0 {
                if let Ok((read, _info)) = capture.read_from_device(&mut packet_bytes) {
                    let bytes = (read as usize) * CAPTURE_CHANNELS * 2;
                    stats.absorb(&packet_bytes[..bytes.min(packet_bytes.len())]);
                }
            }
        } else {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let _ = capture_client.stop_stream();
    let _ = render_client.stop_stream();
    let rms_left = stats.rms_left();
    let rms_right = stats.rms_right();
    let lr_gap_db = if rms_left > 1.0 && rms_right > 0.0 {
        format!("{:.2}", 20.0 * (rms_right / rms_left).log10())
    } else {
        "unknown".to_owned()
    };
    println!(
        "[dual-mono] render={render_name} -> capture={capture_name} mode={} peak_left={} peak_right={} rms_left={:.1} rms_right={:.1} rms_right_minus_left_db={lr_gap_db} frames={} rendered_ms={}",
        mode.label(),
        stats.peak_left,
        stats.peak_right,
        rms_left,
        rms_right,
        stats.frames,
        render_chunk as u64 * CHUNK_MS
    );
}

fn main() {
    let filter: Option<String> = std::env::args()
        .skip_while(|argument| argument != "--render")
        .nth(1);

    let mta = wasapi::initialize_mta();
    if mta.is_err() {
        println!("initialize_mta failed: hr=0x{:08X}", mta.0 as u32);
        std::process::exit(1);
    }
    let enumerator = match DeviceEnumerator::new() {
        Ok(enumerator) => enumerator,
        Err(error) => {
            println!("DeviceEnumerator::new failed: {}", describe(&error));
            std::process::exit(1);
        }
    };

    let renders = collect(&enumerator, &Direction::Render);
    let captures = collect(&enumerator, &Direction::Capture);
    println!("渲染端点：");
    for endpoint in &renders {
        println!("  {} | {}", endpoint.name, endpoint.id);
    }
    println!("录音端点：");
    for endpoint in &captures {
        println!("  {} | {}", endpoint.name, endpoint.id);
    }

    let capture = match captures
        .iter()
        .find(|endpoint| endpoint.name.to_lowercase().contains("cable output"))
    {
        Some(endpoint) => endpoint,
        None => {
            println!("未找到 CABLE Output 录音端点，结束");
            return;
        }
    };

    let candidates: Vec<&Endpoint> = renders
        .iter()
        .filter(|endpoint| {
            let name = endpoint.name.to_lowercase();
            name.contains("vb-audio") || name.contains("cable")
        })
        .filter(|endpoint| match &filter {
            Some(needle) => endpoint
                .name
                .to_lowercase()
                .contains(&needle.to_lowercase()),
            None => true,
        })
        .collect();
    if candidates.is_empty() {
        println!("没有可测的 CABLE Input 渲染端点，结束");
        return;
    }
    for endpoint in candidates {
        for mode in RenderMode::ALL {
            probe_render(
                &enumerator,
                &endpoint.id,
                &endpoint.name,
                &capture.id,
                &capture.name,
                mode,
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    println!("--- probe done ---");
}
