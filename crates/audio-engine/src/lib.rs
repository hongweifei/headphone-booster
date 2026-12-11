//! 耳机外放音频引擎：系统声音采集、单声道混合、增益、前瞻限幅、
//! 漂移校正重采样与物理输出回放。核心不依赖 Tauri。

mod control;
mod drift;
mod engine;
mod error;
mod faults;
mod limiter;
mod pipeline;
mod platform;
mod ring;
mod route;
mod types;

pub use engine::EngineHandle;
pub use error::{EngineError, Result};
pub use route::recover_stale_route;
pub use types::{AudioStatus, EngineEvent, MeterSnapshot, OutputDevice, Settings, SettingsPatch};

/// 枚举可用的物理输出设备。返回值中的 `id` 即设备名。
pub fn list_output_devices() -> Result<Vec<OutputDevice>> {
    platform::list_output_devices()
}
