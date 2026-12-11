use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::thread::JoinHandle;

use libpulse_binding::def::BufferAttr;
use libpulse_binding::sample::{Format, Spec};
use libpulse_binding::stream::Direction;
use libpulse_simple_binding::Simple;

use crate::error::{EngineError, Result};
use crate::faults::Faults;
use crate::pipeline::RenderPipeline;
use crate::platform::{
    spawn_thread, CaptureInfo, OutputInfo, PlaybackShared, ReadySender, CAPTURE_THREAD_NAME,
    PLAYBACK_THREAD_NAME,
};
use crate::ring::SpscRing;
use crate::route::{read_route_state, remove_route_state, write_route_state, RouteState};
use crate::types::OutputDevice;

pub(crate) const BACKEND: &str = "PulseAudio";
const SINK_NAME: &str = "headphone-booster-sink";
const MONITOR_NAME: &str = "headphone-booster-sink.monitor";
const SAMPLE_RATE: u32 = 48_000;
const BLOCK_FRAMES: usize = 480;

pub(crate) fn list_output_devices() -> Result<Vec<OutputDevice>> {
    let text = pactl(&["list", "short", "sinks"])?;
    let mut result = Vec::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let _index = fields.next();
        let Some(name) = fields.next() else {
            continue;
        };
        if name == SINK_NAME || name.is_empty() {
            continue;
        }
        if result.iter().any(|d: &OutputDevice| d.name == name) {
            continue;
        }
        result.push(OutputDevice {
            id: name.to_string(),
            name: name.to_string(),
        });
    }
    Ok(result)
}

pub(crate) struct Route {
    previous_sink: String,
    module_id: Option<String>,
    state_dir: std::path::PathBuf,
}

impl Route {
    pub(crate) fn resolved_output(&self, requested: &Option<String>) -> Option<String> {
        requested
            .clone()
            .or_else(|| Some(self.previous_sink.clone()))
    }

    pub(crate) fn restore(self) -> Result<()> {
        let mut first_error = None;
        if let Err(err) = set_default_sink(&self.previous_sink) {
            first_error = Some(err);
        }
        if let Err(err) = unload_module(self.module_id.as_deref()) {
            first_error.get_or_insert(err);
        }
        if first_error.is_none() {
            remove_route_state(&self.state_dir)?;
        }
        match first_error {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }
}

pub(crate) fn prepare_route(state_dir: &Path) -> Result<Route> {
    let previous_sink = default_sink()?;
    // 清理可能遗留的旧模块，避免重复创建导致 pactl 报错。
    unload_module(None)?;

    let module_id = load_null_sink()?;
    let mut state = RouteState::new("linux", previous_sink.clone());
    state.sink_name = Some(SINK_NAME.to_string());
    state.module_id = Some(module_id.clone());
    if let Err(err) = write_route_state(state_dir, &state) {
        let _ = unload_module(Some(&module_id));
        return Err(err);
    }

    if let Err(err) = set_default_sink(SINK_NAME) {
        let _ = unload_module(Some(&module_id));
        let _ = remove_route_state(state_dir);
        return Err(err);
    }

    Ok(Route {
        previous_sink,
        module_id: Some(module_id),
        state_dir: state_dir.to_path_buf(),
    })
}

pub(crate) fn recover_stale_route(state_dir: &Path) -> Result<()> {
    let Some(state) = read_route_state(state_dir)? else {
        return Ok(());
    };
    if state.platform != "linux" {
        remove_route_state(state_dir)?;
        return Ok(());
    }

    set_default_sink(&state.default_output)?;
    unload_module(state.module_id.as_deref())?;
    remove_route_state(state_dir)
}

pub(crate) fn spawn_capture(
    faults: Arc<Faults>,
    ready: ReadySender<CaptureInfo>,
) -> JoinHandle<()> {
    spawn_thread(CAPTURE_THREAD_NAME, move || {
        run_capture(faults, ready);
    })
}

pub(crate) fn spawn_playback(
    shared: PlaybackShared,
    output: Option<String>,
    ready: ReadySender<OutputInfo>,
) -> JoinHandle<()> {
    spawn_thread(PLAYBACK_THREAD_NAME, move || {
        run_playback(shared, output, ready);
    })
}

fn run_capture(faults: Arc<Faults>, ready: ReadySender<CaptureInfo>) {
    let spec = Spec {
        format: Format::F32le,
        rate: SAMPLE_RATE,
        channels: 2,
    };
    let attr = BufferAttr {
        maxlength: u32::MAX,
        tlength: u32::MAX,
        prebuf: u32::MAX,
        minreq: u32::MAX,
        fragsize: (BLOCK_FRAMES * 2 * 4) as u32,
    };
    let simple = match Simple::new(
        None,
        "耳机外放",
        Direction::Record,
        Some(MONITOR_NAME),
        "系统声音采集",
        &spec,
        None,
        Some(&attr),
    ) {
        Ok(simple) => simple,
        Err(err) => {
            let _ = ready.send(Err(EngineError::backend(format!(
                "无法从 {MONITOR_NAME} 采集：{err}。请确认 PulseAudio/PipeWire 正在运行。"
            ))));
            return;
        }
    };

    let ring = Arc::new(SpscRing::new((SAMPLE_RATE as usize) / 2));
    if ready
        .send(Ok(CaptureInfo {
            ring: Arc::clone(&ring),
            sample_rate: SAMPLE_RATE,
            channels: 2,
            label: "系统声音（PulseAudio 空接收器）".to_string(),
        }))
        .is_err()
    {
        return;
    }

    let mut buffer = vec![0.0f32; BLOCK_FRAMES * 2];
    while !faults.stop_requested() {
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(
                buffer.as_mut_ptr().cast::<u8>(),
                buffer.len() * std::mem::size_of::<f32>(),
            )
        };
        if let Err(err) = simple.read(bytes) {
            faults.report_message(format!("PulseAudio 采集失败：{err}"));
            break;
        }
        ring.push_interleaved(&buffer);
    }
}

fn run_playback(shared: PlaybackShared, output: Option<String>, ready: ReadySender<OutputInfo>) {
    let Some(sink) = output else {
        let _ = ready.send(Err(EngineError::device(
            "未选择输出设备，且无法确定系统默认输出。",
        )));
        return;
    };
    if sink == SINK_NAME {
        let _ = ready.send(Err(EngineError::device(
            "不能把输出渲染到采集用的空接收器本身。",
        )));
        return;
    }

    let spec = Spec {
        format: Format::F32le,
        rate: SAMPLE_RATE,
        channels: 2,
    };
    let attr = BufferAttr {
        maxlength: u32::MAX,
        tlength: 9_600,
        prebuf: u32::MAX,
        minreq: u32::MAX,
        fragsize: u32::MAX,
    };
    let simple = match Simple::new(
        None,
        "耳机外放",
        Direction::Playback,
        Some(&sink),
        "系统声音回放",
        &spec,
        None,
        Some(&attr),
    ) {
        Ok(simple) => simple,
        Err(err) => {
            let _ = ready.send(Err(EngineError::device(format!(
                "无法打开输出设备「{sink}」：{err}"
            ))));
            return;
        }
    };

    let mut pipeline = RenderPipeline::new(
        shared.source_rate,
        SAMPLE_RATE,
        2,
        Arc::clone(&shared.capture),
        Arc::clone(&shared.controls),
        Arc::clone(&shared.meters),
    );

    if ready
        .send(Ok(OutputInfo {
            sample_rate: SAMPLE_RATE,
            channels: 2,
            label: sink.clone(),
        }))
        .is_err()
    {
        return;
    }

    let mut block = vec![0.0f32; BLOCK_FRAMES * 2];
    while !shared.faults.stop_requested() {
        pipeline.render(&mut block);
        let bytes = unsafe {
            std::slice::from_raw_parts(
                block.as_ptr().cast::<u8>(),
                block.len() * std::mem::size_of::<f32>(),
            )
        };
        if let Err(err) = simple.write(bytes) {
            shared
                .faults
                .report_message(format!("输出到「{sink}」失败：{err}"));
            break;
        }
    }
}

fn pactl(args: &[&str]) -> Result<String> {
    let output = Command::new("pactl").args(args).output().map_err(|e| {
        EngineError::backend(format!(
            "无法执行 pactl：{e}。请安装 PulseAudio 客户端工具。"
        ))
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(EngineError::backend(format!(
            "pactl {} 失败：{}",
            args.join(" "),
            stderr.trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn default_sink() -> Result<String> {
    if let Ok(output) = pactl(&["get-default-sink"]) {
        let name = output.trim();
        if !name.is_empty() {
            return Ok(name.to_string());
        }
    }
    let info = pactl(&["info"])?;
    for line in info.lines() {
        if let Some(name) = line.trim().strip_prefix("Default Sink:") {
            let name = name.trim();
            if !name.is_empty() {
                return Ok(name.to_string());
            }
        }
    }
    Err(EngineError::backend(
        "无法确定系统默认输出设备（pactl get-default-sink 无结果）。",
    ))
}

fn set_default_sink(name: &str) -> Result<()> {
    pactl(&["set-default-sink", name]).map(|_| ())
}

fn load_null_sink() -> Result<String> {
    let output = pactl(&[
        "load-module",
        "module-null-sink",
        &format!("sink_name={SINK_NAME}"),
        "rate=48000",
        "channels=2",
    ])?;
    let id = output.trim();
    if id.is_empty() {
        return Err(EngineError::backend("pactl 未返回空接收器模块 id。"));
    }
    Ok(id.to_string())
}

fn unload_module(module_id: Option<&str>) -> Result<()> {
    let id = match module_id {
        Some(id) if !id.is_empty() => Some(id.to_string()),
        _ => module_id_for_sink(SINK_NAME)?,
    };
    if let Some(id) = id {
        if let Err(err) = pactl(&["unload-module", &id]) {
            // 模块可能已被系统清理；确认不存在则视为成功。
            if module_exists(&id)? {
                return Err(err);
            }
        }
    }
    Ok(())
}

fn module_exists(module_id: &str) -> Result<bool> {
    let text = pactl(&["list", "short", "modules"])?;
    Ok(text
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .any(|id| id == module_id))
}

fn module_id_for_sink(sink_name: &str) -> Result<Option<String>> {
    let text = pactl(&["list", "short", "modules"])?;
    let needle = format!("sink_name={sink_name}");
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(id) = fields.next() else {
            continue;
        };
        let _module = fields.next();
        let args: Vec<&str> = fields.collect();
        if args.iter().any(|arg| arg.contains(needle.as_str())) {
            return Ok(Some(id.to_string()));
        }
    }
    Ok(None)
}
