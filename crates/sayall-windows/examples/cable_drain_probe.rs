// CABLE 渲染端「排空速率」探针：queue_overflow 到底是端点吃得慢、还是下游读得慢。
//
// 背景（2026-12-10 现场）：1.9.89 + 语音输入工具，会话 9.16 s 时 `error_code=queue_overflow`
// 中止。定量核算显示端点只接受了 11.9k 样本/秒，而输入是 15.4k/秒（缺口 ~23%）；
// 应用侧 `pump` 每次都把当时的可用空间写满，所以「写入量 = 端点接受量」。
// 现场字段无法区分两种成因，二者在应用侧同形：
//   A. VB-CABLE 驱动 / audio engine 自身按低于实时速率推进；
//   B. CABLE Output 的下游捕获端（输入法录音）读得慢，把虚拟线的 FIFO 堵住。
//
// 本探针用与 App 相同的渲染客户端参数（16 kHz/左右同声双声道 Int16、PollingShared +
// autoconvert、buffer_duration = 设备默认周期）向 CABLE 渲染端推 16 kHz 音频，
// 并以 `--capture` 控制录音端的读取速率，比较三臂：
//   --capture 0     只渲染（没有捕获客户端）
//   --capture 1     同时以实时速率读 CABLE Output
//   --capture 0.75  同时读，但只读实时的 75%（模拟输入法录音线程卡顿）
//   --cycles 5 --cycle-seconds 4 --idle-seconds 10
//                   复用同一个 AudioClient 先跑 5 轮 4 s 会话（轮间空闲 10 s），
//                   再测最后一段 —— 对齐 App「打开一次、多次 start/stop」的用法。
//   --cpu-load 4    起 4 个满载线程，验证 CPU 争用是否让端点时钟掉速。
//
// 判读：`written_hz` 与 `position_hz` 同步掉到 ~12k 且 `backlog` 单调涨 = 复现现场；
// 两臂都满速 = 本次条件不足以复现。哪一臂复现，成因就在那一侧。
//
// 用法：
//   cargo run --release -p sayall-windows --example cable_drain_probe
//   cargo run --release -p sayall-windows --example cable_drain_probe -- --capture 0.75 --seconds 20
//   cargo run --release -p sayall-windows --example cable_drain_probe -- --render "CABLE Input"
//
// 只读写 VB-Audio 端点，不碰设备身份、不落任何文件；音频是 1 kHz 正弦，音量 0.5。
use std::time::{Duration, Instant};
use wasapi::{
    AudioCaptureClient, AudioClient, AudioClock, AudioRenderClient, DeviceEnumerator, Direction,
    SampleType, StreamMode, WaveFormat,
};

const SAMPLE_RATE: usize = 16_000;
/// 与产品一致：issue #643 起渲染为左右同声双声道（FL|FR 掩码）。
const RENDER_CHANNELS: usize = 2;
const RENDER_CHANNEL_MASK: u32 = 0x3;
/// 模拟下游读取 CABLE Output 的录音端，只统计帧数，单声道即可。
const CAPTURE_CHANNELS: usize = 1;
const PREBUFFER_SAMPLES: usize = 480;
/// 与 `crates/sayall-windows/src/audio.rs` 的 `MAX_QUEUE_SAMPLES` 同口径（2 s）。
const MAX_BACKLOG: usize = SAMPLE_RATE * 2;
const TONE_HZ: f32 = 1_000.0;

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
    let mut endpoints = Vec::new();
    let Ok(collection) = enumerator.get_device_collection(direction) else {
        return endpoints;
    };
    for device in &collection {
        let Ok(device) = device else { continue };
        if let (Ok(id), Ok(name)) = (device.get_id(), device.get_friendlyname()) {
            endpoints.push(Endpoint { id, name });
        }
    }
    endpoints
}

struct OpenRender {
    client: AudioClient,
    render: AudioRenderClient,
    clock: AudioClock,
    buffer_frames: u32,
}

fn open_render(enumerator: &DeviceEnumerator, id: &str) -> Result<OpenRender, wasapi::WasapiError> {
    let device = enumerator.get_device(id)?;
    let mut client = device.get_iaudioclient()?;
    // 与 App 一致：先读一次混音格式把冷引擎拉起来，再取默认周期。
    let _ = client.get_mixformat();
    let (period, _) = client.get_device_period()?;
    let format = WaveFormat::new(
        16,
        16,
        &SampleType::Int,
        SAMPLE_RATE,
        RENDER_CHANNELS,
        Some(RENDER_CHANNEL_MASK),
    );
    client.initialize_client(
        &format,
        &Direction::Render,
        &StreamMode::PollingShared {
            autoconvert: true,
            buffer_duration_hns: period,
        },
    )?;
    let render = client.get_audiorenderclient()?;
    let clock = client.get_audioclock()?;
    let buffer_frames = client.get_buffer_size()?;
    Ok(OpenRender {
        client,
        render,
        clock,
        buffer_frames,
    })
}

struct OpenCapture {
    client: AudioClient,
    capture: AudioCaptureClient,
    buffer_frames: u32,
}

fn open_capture(
    enumerator: &DeviceEnumerator,
    id: &str,
) -> Result<OpenCapture, wasapi::WasapiError> {
    let device = enumerator.get_device(id)?;
    let mut client = device.get_iaudioclient()?;
    let _ = client.get_mixformat();
    let (period, _) = client.get_device_period()?;
    let format = WaveFormat::new(
        16,
        16,
        &SampleType::Int,
        SAMPLE_RATE,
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
    let buffer_frames = client.get_buffer_size()?;
    Ok(OpenCapture {
        client,
        capture,
        buffer_frames,
    })
}

fn tone_bytes(samples: usize, phase: &mut f64) -> Vec<u8> {
    let step = 2.0 * std::f64::consts::PI * TONE_HZ as f64 / SAMPLE_RATE as f64;
    let mut bytes = Vec::with_capacity(samples * RENDER_CHANNELS * 2);
    for _ in 0..samples {
        let value = phase.sin() * 0.5 * i16::MAX as f64;
        *phase += step;
        if *phase > std::f64::consts::TAU {
            *phase -= std::f64::consts::TAU;
        }
        let sample = (value as i16).to_le_bytes();
        for _ in 0..RENDER_CHANNELS {
            bytes.extend_from_slice(&sample);
        }
    }
    bytes
}

struct SegmentStats {
    elapsed: f64,
    written: u64,
    produced: u64,
    written_hz: f64,
    position_hz: f64,
    calls: u64,
    zero_space_polls: u64,
    capture_frames: u64,
    overflow: bool,
}

/// 跑一段推流：虚拟 16 kHz 输入 → 有界队列（2 s）→ CABLE 渲染端。
///
/// 启动时机对齐 App：攒够 `PREBUFFER_SAMPLES` 才写第一笔并 `start_stream`。
fn run_segment(
    opened: &mut OpenRender,
    capture: Option<&mut OpenCapture>,
    capture_rate: f64,
    seconds: f64,
    progress: bool,
) -> SegmentStats {
    let mut capture = capture;
    let clock_hz = opened.clock.get_frequency().unwrap_or(0);
    let position_start = opened.clock.get_position().map(|pair| pair.0).unwrap_or(0);
    let started = Instant::now();
    let mut last_tick = started;
    let mut last_report = started;
    let mut backlog: f64 = 0.0;
    let mut produced: u64 = 0;
    let mut written: u64 = 0;
    let mut written_last_report: u64 = 0;
    let mut last_position = position_start;
    let mut calls: u64 = 0;
    let mut zero_space_polls: u64 = 0;
    let mut stream_started = false;
    let mut capture_credit: f64 = 0.0;
    let mut capture_frames: u64 = 0;
    let mut phase = 0.0_f64;
    let mut packet = vec![0u8; 16 * 1024];
    let mut overflow = false;

    while started.elapsed().as_secs_f64() < seconds {
        std::thread::sleep(Duration::from_millis(2));
        let now = Instant::now();
        let elapsed = now.duration_since(last_tick).as_secs_f64();
        last_tick = now;

        // 虚拟输入：与遥控器同口径的 16 kHz 音频流。
        let arrived = elapsed * SAMPLE_RATE as f64;
        produced += arrived as u64;
        backlog += arrived;

        if backlog > MAX_BACKLOG as f64 {
            println!(
                "probe overflow elapsed_ms={} produced={produced} written={written} backlog={}",
                started.elapsed().as_millis(),
                backlog as u64
            );
            overflow = true;
            break;
        }

        let available = match opened.client.get_available_space_in_frames() {
            Ok(frames) => frames as usize,
            Err(error) => {
                println!(
                    "probe result=failed reason=available stage={}",
                    describe(&error)
                );
                break;
            }
        };
        calls += 1;
        if available == 0 {
            zero_space_polls += 1;
        }
        let frames = if !stream_started && backlog < PREBUFFER_SAMPLES as f64 {
            0
        } else {
            available.min(backlog as usize)
        };
        if frames > 0 {
            let bytes = tone_bytes(frames, &mut phase);
            match opened.render.write_to_device(frames, &bytes, None) {
                Ok(()) => {
                    backlog -= frames as f64;
                    written += frames as u64;
                    if !stream_started {
                        if let Err(error) = opened.client.start_stream() {
                            println!(
                                "probe result=failed reason=render_start stage={}",
                                describe(&error)
                            );
                            break;
                        }
                        stream_started = true;
                        println!("probe stream_started first_write_frames={frames}");
                    }
                }
                Err(error) => {
                    println!(
                        "probe result=failed reason=write stage={}",
                        describe(&error)
                    );
                    break;
                }
            }
        }

        if let Some(capture) = capture.as_mut() {
            capture_credit += elapsed * SAMPLE_RATE as f64 * capture_rate;
            loop {
                match capture.capture.get_next_packet_size() {
                    Ok(Some(frames)) if capture_credit >= frames as f64 => {
                        match capture.capture.read_from_device(&mut packet) {
                            Ok((read, _)) => {
                                capture_credit -= read as f64;
                                capture_frames += read as u64;
                            }
                            Err(_) => break,
                        }
                    }
                    _ => break,
                }
            }
        }

        if progress && now.duration_since(last_report).as_secs_f64() >= 1.0 {
            let position = opened.clock.get_position().map(|pair| pair.0).unwrap_or(0);
            let position_1s = if clock_hz > 0 {
                ((position.saturating_sub(last_position)) as f64 / clock_hz as f64
                    * SAMPLE_RATE as f64) as u64
            } else {
                0
            };
            last_position = position;
            println!(
                "probe t_ms={} available_frames={available} backlog={} written={written} written_1s={} position_1s={position_1s} pump_calls={calls} zero_space_polls={zero_space_polls} position={position} capture_frames={capture_frames}",
                started.elapsed().as_millis(),
                backlog as u64,
                written.saturating_sub(written_last_report),
            );
            written_last_report = written;
            last_report = now;
        }
    }

    let elapsed = started.elapsed().as_secs_f64();
    let position_end = opened
        .clock
        .get_position()
        .map(|pair| pair.0)
        .unwrap_or(last_position);
    let position_hz = if clock_hz > 0 && elapsed > 0.0 {
        (position_end.saturating_sub(position_start) as f64 / clock_hz as f64 * SAMPLE_RATE as f64)
            / elapsed
    } else {
        0.0
    };
    if stream_started {
        let _ = opened.client.stop_stream();
    }
    SegmentStats {
        elapsed,
        written,
        produced,
        written_hz: written as f64 / elapsed.max(0.001),
        position_hz,
        calls,
        zero_space_polls,
        capture_frames,
        overflow,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let value_of = |flag: &str| -> Option<String> {
        args.iter()
            .position(|argument| argument == flag)
            .and_then(|index| args.get(index + 1))
            .cloned()
    };
    let seconds: f64 = value_of("--seconds")
        .and_then(|value| value.parse().ok())
        .unwrap_or(20.0);
    let capture_rate: f64 = value_of("--capture")
        .and_then(|value| value.parse().ok())
        .unwrap_or(1.0);
    let render_filter = value_of("--render");
    let cpu_load: usize = value_of("--cpu-load")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    // 复用同一个 AudioClient 做 N 轮「开始→推流→停止→复位」，模拟 App 的
    // 会话复用（App 在 11:54 打开一次 client，session 19 是第 5 次复用）。
    let cycles: usize = value_of("--cycles")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let cycle_seconds: f64 = value_of("--cycle-seconds")
        .and_then(|value| value.parse().ok())
        .unwrap_or(4.0);
    let idle_seconds: f64 = value_of("--idle-seconds")
        .and_then(|value| value.parse().ok())
        .unwrap_or(10.0);

    if wasapi::initialize_mta().is_err() {
        println!("probe result=failed reason=mta_init");
        std::process::exit(1);
    }
    let enumerator = match DeviceEnumerator::new() {
        Ok(enumerator) => enumerator,
        Err(error) => {
            println!(
                "probe result=failed reason=enumerator stage={}",
                describe(&error)
            );
            std::process::exit(1);
        }
    };

    let renders = collect(&enumerator, &Direction::Render);
    let captures = collect(&enumerator, &Direction::Capture);
    let render = renders
        .iter()
        .filter(|endpoint| {
            let name = endpoint.name.to_lowercase();
            name.contains("vb-audio") || name.contains("cable")
        })
        .find(|endpoint| match &render_filter {
            Some(needle) => endpoint.name.contains(needle.as_str()),
            None => {
                let name = endpoint.name.to_lowercase();
                name.contains("cable in") || name.contains("cable input")
            }
        })
        .or_else(|| {
            renders.iter().find(|endpoint| {
                let name = endpoint.name.to_lowercase();
                name.contains("vb-audio") || name.contains("cable")
            })
        })
        .unwrap_or_else(|| {
            println!("probe result=failed reason=no_cable_render");
            std::process::exit(1);
        });
    let capture = captures.iter().find(|endpoint| {
        endpoint.name.to_lowercase().contains("cable output")
            || endpoint.name.to_lowercase().contains("vb-audio")
    });

    let mut opened = match open_render(&enumerator, &render.id) {
        Ok(opened) => opened,
        Err(error) => {
            println!(
                "probe result=failed reason=render_open stage={}",
                describe(&error)
            );
            std::process::exit(1);
        }
    };
    let mut capture_opened = match (capture_rate > 0.0, capture) {
        (true, Some(endpoint)) => match open_capture(&enumerator, &endpoint.id) {
            Ok(opened) => Some(opened),
            Err(error) => {
                println!(
                    "probe result=failed reason=capture_open stage={}",
                    describe(&error)
                );
                std::process::exit(1);
            }
        },
        _ => None,
    };

    let clock_hz = opened.clock.get_frequency().unwrap_or(0);
    println!(
        "probe arm capture_rate={capture_rate:.2} cpu_load={cpu_load} cycles={cycles} cycle_seconds={cycle_seconds:.0} idle_seconds={idle_seconds:.0} seconds={seconds:.0} render_buffer_frames={} capture_buffer_frames={} clock_hz={clock_hz}",
        opened.buffer_frames,
        capture_opened
            .as_ref()
            .map_or(0, |opened| opened.buffer_frames)
    );

    if let Some(capture) = capture_opened.as_mut() {
        if let Err(error) = capture.client.start_stream() {
            println!(
                "probe result=failed reason=capture_start stage={}",
                describe(&error)
            );
            return;
        }
    }

    // 可选 CPU 压力：验证「audiodg 被抢调度 → 虚拟端点时钟掉速」这一臂。
    let load_stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut load_handles = Vec::new();
    for index in 0..cpu_load {
        let stop = std::sync::Arc::clone(&load_stop);
        load_handles.push(std::thread::spawn(move || {
            let mut acc: u64 = index as u64 + 1;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                for _ in 0..4096 {
                    acc = acc
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                }
                std::hint::black_box(acc);
            }
        }));
    }

    let started = Instant::now();
    for cycle in 1..=cycles {
        let stats = run_segment(
            &mut opened,
            capture_opened.as_mut(),
            capture_rate,
            cycle_seconds,
            false,
        );
        println!(
            "probe warmup cycle={cycle} elapsed_ms={} written_hz={:.0} position_hz={:.0} drain_ratio={:.3} pump_calls={} zero_space_polls={} overflow={}",
            (stats.elapsed * 1000.0) as u64,
            stats.written_hz,
            stats.position_hz,
            stats.written as f64 / stats.produced.max(1) as f64,
            stats.calls,
            stats.zero_space_polls,
            stats.overflow
        );
        let _ = opened.client.reset_stream();
        if let Some(capture) = capture_opened.as_mut() {
            let _ = capture.client.stop_stream();
            let _ = capture.client.reset_stream();
            let _ = capture.client.start_stream();
        }
        std::thread::sleep(Duration::from_secs_f64(idle_seconds));
    }

    let stats = run_segment(
        &mut opened,
        capture_opened.as_mut(),
        capture_rate,
        seconds,
        true,
    );
    load_stop.store(true, std::sync::atomic::Ordering::Relaxed);
    for handle in load_handles {
        let _ = handle.join();
    }
    if let Some(capture) = capture_opened.as_mut() {
        let _ = capture.client.stop_stream();
    }
    println!(
        "probe result={} elapsed_ms={} produced={} written={} produced_hz={:.0} written_hz={:.0} position_hz={:.0} drain_ratio={:.3} pump_calls={} zero_space_polls={} capture_frames={}",
        if stats.overflow { "overflow" } else { "completed" },
        (stats.elapsed * 1000.0) as u64,
        stats.produced,
        stats.written,
        stats.produced as f64 / stats.elapsed.max(0.001),
        stats.written_hz,
        stats.position_hz,
        stats.written as f64 / stats.produced.max(1) as f64,
        stats.calls,
        stats.zero_space_polls,
        stats.capture_frames
    );
}
