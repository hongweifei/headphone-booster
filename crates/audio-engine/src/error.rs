use std::fmt;

/// 音频引擎错误。所有消息均为中文，并尽量指出可操作的下一步。
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("音频设备不可用：{0}")]
    Device(String),
    #[error("{0}")]
    VirtualDevice(String),
    #[error("音频路由操作失败：{0}")]
    Route(String),
    #[error("路由状态文件无效：{0}")]
    RouteState(String),
    #[error("音频引擎启动失败：{0}")]
    Init(String),
    #[error("音频引擎启动超时：{0}")]
    StartTimeout(String),
    #[error("音频引擎已在运行")]
    AlreadyRunning,
    #[error("文件操作失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Backend(String),
}

impl EngineError {
    pub(crate) fn device(msg: impl fmt::Display) -> Self {
        Self::Device(msg.to_string())
    }

    #[allow(dead_code)]
    pub(crate) fn route(msg: impl fmt::Display) -> Self {
        Self::Route(msg.to_string())
    }

    #[allow(dead_code)]
    pub(crate) fn init(msg: impl fmt::Display) -> Self {
        Self::Init(msg.to_string())
    }

    #[allow(dead_code)]
    pub(crate) fn backend(msg: impl fmt::Display) -> Self {
        Self::Backend(msg.to_string())
    }
}

pub type Result<T, E = EngineError> = std::result::Result<T, E>;
