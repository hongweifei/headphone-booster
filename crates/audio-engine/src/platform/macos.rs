use std::ffi::{c_char, c_void, CStr};
use std::path::Path;
use std::ptr;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use coreaudio_sys::{
    kAudioDevicePropertyDeviceUID, kAudioDevicePropertyStreams,
    kAudioHardwarePropertyDefaultOutputDevice, kAudioHardwarePropertyDevices,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyName, kAudioObjectPropertyScopeGlobal,
    kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject, AudioDeviceID,
    AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectPropertyAddress,
    AudioObjectSetPropertyData,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};

use crate::error::{EngineError, Result};
use crate::faults::Faults;
use crate::platform::cpal_output;
use crate::platform::{
    spawn_thread, CaptureInfo, OutputInfo, PlaybackShared, ReadySender, CAPTURE_THREAD_NAME,
    PLAYBACK_THREAD_NAME,
};
use crate::ring::SpscRing;
use crate::route::{read_route_state, remove_route_state, write_route_state, RouteState};
use crate::types::OutputDevice;

pub(crate) const BACKEND: &str = "CoreAudio";
const BLACKHOLE_NAME: &str = "BlackHole 2ch";
const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringGetCString(
        string: *const c_void,
        buffer: *mut c_char,
        buffer_size: isize,
        encoding: u32,
    ) -> u8;
    fn CFRelease(value: *const c_void);
}

pub(crate) fn list_output_devices() -> Result<Vec<OutputDevice>> {
    let mut result = Vec::new();
    for device in output_device_ids()? {
        let Ok(name) = device_name(device) else {
            continue;
        };
        if name.is_empty() || name.contains(BLACKHOLE_NAME) {
            continue;
        }
        if result.iter().any(|d: &OutputDevice| d.name == name) {
            continue;
        }
        result.push(OutputDevice {
            id: name.clone(),
            name,
        });
    }
    Ok(result)
}

pub(crate) struct Route {
    previous_name: String,
    previous_uid: Option<String>,
    state_dir: std::path::PathBuf,
}

impl Route {
    pub(crate) fn resolved_output(&self, requested: &Option<String>) -> Option<String> {
        requested
            .clone()
            .or_else(|| Some(self.previous_name.clone()))
    }

    pub(crate) fn restore(self) -> Result<()> {
        restore_default_output(self.previous_uid.as_deref(), &self.previous_name)?;
        remove_route_state(&self.state_dir)
    }
}

pub(crate) fn prepare_route(state_dir: &Path) -> Result<Route> {
    let blackhole = find_device(BLACKHOLE_NAME).ok_or_else(|| {
        EngineError::device(format!(
            "未检测到 {BLACKHOLE_NAME} 虚拟音频设备。请先安装：brew install blackhole-2ch，安装后重新启动应用。"
        ))
    })?;
    let current = current_default_output()?;
    let previous_name = device_name(current).unwrap_or_else(|_| "系统默认输出".to_string());
    let previous_uid = device_uid(current).ok();
    if previous_name.contains(BLACKHOLE_NAME) {
        return Err(EngineError::route(format!(
            "系统默认输出已经是 {BLACKHOLE_NAME}。请先在系统设置中切回物理输出设备后再启动。"
        )));
    }

    let mut state = RouteState::new("macos", previous_name.clone());
    state.device_uid = previous_uid.clone();
    write_route_state(state_dir, &state)?;

    if let Err(err) = set_default_output(blackhole) {
        let _ = remove_route_state(state_dir);
        return Err(err);
    }

    Ok(Route {
        previous_name,
        previous_uid,
        state_dir: state_dir.to_path_buf(),
    })
}

pub(crate) fn recover_stale_route(state_dir: &Path) -> Result<()> {
    let Some(state) = read_route_state(state_dir)? else {
        return Ok(());
    };
    if state.platform != "macos" {
        remove_route_state(state_dir)?;
        return Ok(());
    }
    restore_default_output(state.device_uid.as_deref(), &state.default_output)?;
    remove_route_state(state_dir)
}

fn restore_default_output(uid: Option<&str>, name: &str) -> Result<()> {
    let device = uid
        .and_then(|uid| find_device_by_uid(uid))
        .or_else(|| find_device(name))
        .ok_or_else(|| {
            EngineError::route(format!(
                "无法恢复系统默认输出：找不到设备「{name}」。请在系统设置中手动选择输出设备。"
            ))
        })?;
    set_default_output(device)?;
    Ok(())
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
        cpal_output::run(shared, output, &[BLACKHOLE_NAME], ready);
    })
}

fn run_capture(faults: Arc<Faults>, ready: ReadySender<CaptureInfo>) {
    let result = build_capture(&faults);
    match result {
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

fn build_capture(faults: &Arc<Faults>) -> Result<(CaptureInfo, cpal::Stream)> {
    let host = cpal::default_host();
    let device = host
        .input_devices()
        .map_err(|e| EngineError::device(format!("无法枚举输入设备：{e}")))?
        .find(|device| {
            device
                .description()
                .map(|description| description.name().contains(BLACKHOLE_NAME))
                .unwrap_or(false)
        })
        .ok_or_else(|| {
            EngineError::device(format!(
                "无法打开 {BLACKHOLE_NAME} 采集设备。请确认已运行 brew install blackhole-2ch。"
            ))
        })?;

    let config = device
        .default_input_config()
        .map_err(|e| EngineError::device(format!("无法读取 {BLACKHOLE_NAME} 采集格式：{e}")))?;
    if config.sample_format() != SampleFormat::F32 {
        return Err(EngineError::device(format!(
            "{BLACKHOLE_NAME} 的采集格式不是 float32（当前为 {:?}），无法继续。",
            config.sample_format()
        )));
    }
    let channels = config.channels();
    let sample_rate = config.sample_rate();
    if channels == 0 {
        return Err(EngineError::device("采集设备声道数为 0"));
    }

    let ring = Arc::new(SpscRing::new(((sample_rate as usize) / 2).max(2048)));
    let callback_ring = Arc::clone(&ring);
    let fault_sink = Arc::clone(faults);
    let channel_count = channels as usize;

    let stream = device
        .build_input_stream(
            StreamConfig {
                channels,
                sample_rate,
                buffer_size: cpal::BufferSize::Default,
            },
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                push_input(&callback_ring, data, channel_count);
            },
            move |err: cpal::Error| {
                let code = cpal_output::fault_code(&err);
                if code != 0 {
                    fault_sink.report_capture_code(code);
                }
            },
            None,
        )
        .map_err(|e| EngineError::device(format!("创建 {BLACKHOLE_NAME} 采集流失败：{e}")))?;
    stream
        .play()
        .map_err(|e| EngineError::device(format!("启动 {BLACKHOLE_NAME} 采集流失败：{e}")))?;

    Ok((
        CaptureInfo {
            ring,
            sample_rate,
            channels,
            label: format!("{BLACKHOLE_NAME}（系统采集）"),
        },
        stream,
    ))
}

#[inline]
fn push_input(ring: &SpscRing, data: &[f32], channels: usize) {
    if channels == 2 {
        ring.push_interleaved(data);
        return;
    }
    let frames = data.len() / channels;
    let mut chunk = [0.0f32; 1024];
    let mut frame = 0;
    while frame < frames {
        let count = (frames - frame).min(chunk.len() / 2);
        for i in 0..count {
            let base = (frame + i) * channels;
            let l = data[base];
            let r = if channels > 1 { data[base + 1] } else { l };
            chunk[i * 2] = l;
            chunk[i * 2 + 1] = r;
        }
        ring.push_interleaved(&chunk[..count * 2]);
        frame += count;
    }
}

fn property_address(selector: u32, scope: u32, element: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: scope,
        mElement: element,
    }
}

fn check_status(status: i32, context: &str) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(EngineError::route(format!(
            "{context} 失败（OSStatus {status}）"
        )))
    }
}

fn output_device_ids() -> Result<Vec<AudioDeviceID>> {
    let mut size = 0u32;
    let address = property_address(
        kAudioHardwarePropertyDevices,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain,
    );
    let status = unsafe {
        AudioObjectGetPropertyDataSize(
            kAudioObjectSystemObject,
            &address,
            0,
            ptr::null(),
            &mut size,
        )
    };
    check_status(status, "枚举 CoreAudio 设备")?;
    let count = size as usize / std::mem::size_of::<AudioDeviceID>();
    let mut devices = vec![0 as AudioDeviceID; count];
    let status = unsafe {
        AudioObjectGetPropertyData(
            kAudioObjectSystemObject,
            &address,
            0,
            ptr::null(),
            &mut size,
            devices.as_mut_ptr().cast(),
        )
    };
    check_status(status, "读取 CoreAudio 设备列表")?;
    Ok(devices
        .into_iter()
        .filter(|device| has_output_streams(*device))
        .collect())
}

fn has_output_streams(device: AudioDeviceID) -> bool {
    let address = property_address(
        kAudioDevicePropertyStreams,
        kAudioObjectPropertyScopeOutput,
        kAudioObjectPropertyElementMain,
    );
    let mut size = 0u32;
    let status =
        unsafe { AudioObjectGetPropertyDataSize(device, &address, 0, ptr::null(), &mut size) };
    status == 0 && size > 0
}

fn current_default_output() -> Result<AudioDeviceID> {
    let address = property_address(
        kAudioHardwarePropertyDefaultOutputDevice,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain,
    );
    let mut device: AudioDeviceID = 0;
    let mut size = std::mem::size_of::<AudioDeviceID>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            kAudioObjectSystemObject,
            &address,
            0,
            ptr::null(),
            &mut size,
            (&mut device as *mut AudioDeviceID).cast(),
        )
    };
    check_status(status, "读取系统默认输出设备")?;
    if device == 0 {
        return Err(EngineError::route("系统默认输出设备为空"));
    }
    Ok(device)
}

fn set_default_output(device: AudioDeviceID) -> Result<()> {
    let address = property_address(
        kAudioHardwarePropertyDefaultOutputDevice,
        kAudioObjectPropertyScopeGlobal,
        kAudioObjectPropertyElementMain,
    );
    let size = std::mem::size_of::<AudioDeviceID>() as u32;
    let status = unsafe {
        AudioObjectSetPropertyData(
            kAudioObjectSystemObject,
            &address,
            0,
            ptr::null(),
            size,
            (&device as *const AudioDeviceID).cast(),
        )
    };
    check_status(status, "切换系统默认输出设备")
}

fn device_name(device: AudioDeviceID) -> Result<String> {
    string_property(
        device,
        kAudioObjectPropertyName,
        kAudioObjectPropertyScopeGlobal,
    )
    .map(|name| name.unwrap_or_default())
}

fn device_uid(device: AudioDeviceID) -> Result<String> {
    string_property(
        device,
        kAudioDevicePropertyDeviceUID,
        kAudioObjectPropertyScopeGlobal,
    )
    .map(|uid| uid.unwrap_or_default())
}

fn string_property(device: AudioDeviceID, selector: u32, scope: u32) -> Result<Option<String>> {
    let address = property_address(selector, scope, kAudioObjectPropertyElementMain);
    let mut value: *mut c_void = ptr::null_mut();
    let mut size = std::mem::size_of::<*mut c_void>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            device,
            &address,
            0,
            ptr::null(),
            &mut size,
            (&mut value as *mut *mut c_void).cast(),
        )
    };
    check_status(status, "读取 CoreAudio 设备属性")?;
    if value.is_null() {
        return Ok(None);
    }
    let text = cfstring_to_string(value as *const c_void);
    unsafe { CFRelease(value as *const c_void) };
    Ok(text)
}

fn cfstring_to_string(value: *const c_void) -> Option<String> {
    let mut buffer = [0i8; 512];
    let ok = unsafe {
        CFStringGetCString(
            value,
            buffer.as_mut_ptr() as *mut c_char,
            buffer.len() as isize,
            CF_STRING_ENCODING_UTF8,
        )
    };
    if ok == 0 {
        return None;
    }
    Some(
        unsafe { CStr::from_ptr(buffer.as_ptr() as *const c_char) }
            .to_string_lossy()
            .into_owned(),
    )
}

fn find_device(name: &str) -> Option<AudioDeviceID> {
    output_device_ids().ok()?.into_iter().find(|device| {
        device_name(*device)
            .map(|device_name| device_name == name || device_name.contains(name))
            .unwrap_or(false)
    })
}

fn find_device_by_uid(uid: &str) -> Option<AudioDeviceID> {
    output_device_ids().ok()?.into_iter().find(|device| {
        device_uid(*device)
            .map(|device_uid| device_uid == uid)
            .unwrap_or(false)
    })
}
