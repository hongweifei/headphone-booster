use std::sync::Arc;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::error::{EngineError, Result};
use crate::pipeline::RenderPipeline;
use crate::platform::{OutputInfo, PlaybackShared, ReadySender};

/// cpal 错误码映射；0 表示非致命（抖动、实时优先级被拒等）。
pub(crate) fn fault_code(err: &cpal::Error) -> u32 {
    use cpal::ErrorKind;
    match err.kind() {
        ErrorKind::DeviceNotAvailable => 1,
        ErrorKind::DeviceChanged => 2,
        ErrorKind::DeviceBusy => 3,
        ErrorKind::PermissionDenied => 4,
        ErrorKind::StreamInvalidated => 5,
        ErrorKind::UnsupportedConfig | ErrorKind::UnsupportedOperation => 6,
        ErrorKind::HostUnavailable => 7,
        ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::ResourceExhausted => 0,
        _ => 99,
    }
}

/// 在专用线程中创建并持有 cpal 输出流（部分平台的 Stream 不是 Send）。
pub(crate) fn run(
    shared: PlaybackShared,
    requested: Option<String>,
    forbidden: &[&str],
    ready: ReadySender<OutputInfo>,
) {
    let faults = Arc::clone(&shared.faults);
    match build(shared, requested.as_deref(), forbidden) {
        Ok((info, stream)) => {
            if ready.send(Ok(info)).is_err() {
                return;
            }
            while !faults.stop_requested() {
                std::thread::sleep(Duration::from_millis(20));
            }
            drop(stream);
        }
        Err(err) => {
            let _ = ready.send(Err(err));
        }
    }
}

fn build(
    shared: PlaybackShared,
    requested: Option<&str>,
    forbidden: &[&str],
) -> Result<(OutputInfo, cpal::Stream)> {
    let host = cpal::default_host();
    let device = match requested {
        Some(name) => host
            .output_devices()
            .map_err(|e| EngineError::device(format!("无法枚举输出设备：{e}")))?
            .find(|device| {
                device
                    .description()
                    .map(|description| description.name() == name)
                    .unwrap_or(false)
            })
            .ok_or_else(|| EngineError::device(format!("未找到输出设备「{name}」")))?,
        None => host
            .default_output_device()
            .ok_or_else(|| EngineError::device("系统没有可用的默认输出设备"))?,
    };

    let label = device
        .description()
        .map(|description| description.name().to_string())
        .map_err(|e| EngineError::device(format!("无法读取输出设备信息：{e}")))?;
    if forbidden.iter().any(|name| label.contains(name)) {
        return Err(EngineError::device(format!(
            "「{label}」是虚拟音频设备，不能作为输出设备。请选择物理耳机或扬声器。"
        )));
    }

    let supported = device
        .default_output_config()
        .map_err(|e| EngineError::device(format!("无法读取「{label}」的输出格式：{e}")))?;
    let channels = supported.channels();
    let sample_rate = supported.sample_rate();
    if channels == 0 {
        return Err(EngineError::device(format!(
            "输出设备「{label}」声道数为 0"
        )));
    }

    let mut pipeline = RenderPipeline::new(
        shared.source_rate,
        sample_rate,
        channels as usize,
        Arc::clone(&shared.capture),
        Arc::clone(&shared.controls),
        Arc::clone(&shared.meters),
    );
    let fault_sink = Arc::clone(&shared.faults);

    let config = cpal::StreamConfig {
        channels,
        sample_rate,
        buffer_size: cpal::BufferSize::Default,
    };

    let stream = device
        .build_output_stream(
            config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                pipeline.render(data);
            },
            move |err: cpal::Error| {
                let code = fault_code(&err);
                if code != 0 {
                    fault_sink.report_playback_code(code);
                }
            },
            None,
        )
        .map_err(|e| EngineError::device(format!("创建「{label}」输出流失败：{e}")))?;
    stream
        .play()
        .map_err(|e| EngineError::device(format!("启动「{label}」输出流失败：{e}")))?;

    Ok((
        OutputInfo {
            sample_rate,
            channels,
            label,
        },
        stream,
    ))
}
