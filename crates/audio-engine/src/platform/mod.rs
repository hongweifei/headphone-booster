use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread::JoinHandle;

use crate::control::{Controls, Meters};
use crate::error::Result;
use crate::faults::Faults;
use crate::ring::SpscRing;

/// 采集线程成功初始化后交给播放线程的信息。
pub(crate) struct CaptureInfo {
    pub ring: Arc<SpscRing>,
    pub sample_rate: u32,
    pub channels: u16,
    pub label: String,
}

/// 回放线程成功初始化后的实际输出格式。
pub(crate) struct OutputInfo {
    pub sample_rate: u32,
    pub channels: u16,
    pub label: String,
}

pub(crate) const BACKEND: &str = platform::BACKEND;

#[cfg(target_os = "windows")]
pub(crate) mod windows;
#[cfg(target_os = "windows")]
use windows as platform;

#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(target_os = "macos")]
use macos as platform;

#[cfg(target_os = "linux")]
pub(crate) mod linux;
#[cfg(target_os = "linux")]
use linux as platform;

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod cpal_output;

pub(crate) use platform::{
    list_output_devices, prepare_route, spawn_capture, spawn_playback, Route,
};

/// 供平台实现共用的线程名。
pub(crate) const CAPTURE_THREAD_NAME: &str = "audio-capture";
pub(crate) const PLAYBACK_THREAD_NAME: &str = "audio-playback";

pub(crate) type ReadySender<T> = Sender<Result<T>>;

pub(crate) struct PlaybackShared {
    pub source_rate: u32,
    pub capture: Arc<SpscRing>,
    pub controls: Arc<Controls>,
    pub meters: Arc<Meters>,
    pub faults: Arc<Faults>,
}

pub(crate) fn spawn_thread(name: &str, f: impl FnOnce() + Send + 'static) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name(name.to_string())
        .spawn(f)
        .expect("无法创建音频线程")
}
