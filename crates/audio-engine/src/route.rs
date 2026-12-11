use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{EngineError, Result};

pub(crate) const ROUTE_STATE_FILE: &str = "route-state.json";

/// Windows：一个音频角色切换前的默认输出端点。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct SavedEndpoint {
    /// ERole 的数值：0=eConsole，1=eMultimedia，2=eCommunications。
    pub role: u32,
    pub id: String,
    pub name: String,
}

/// 异常退出后恢复系统音频路由所需的信息。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct RouteState {
    pub platform: String,
    /// 启动前的默认输出设备名。
    pub default_output: String,
    /// macOS：默认输出设备 UID，用于跨设备 ID 变化恢复。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_uid: Option<String>,
    /// Linux：本应用创建的空接收器名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sink_name: Option<String>,
    /// Linux：空接收器的模块 id。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module_id: Option<String>,
    /// Windows：三个音频角色在切换前的默认输出端点。
    #[serde(default)]
    pub endpoints: Vec<SavedEndpoint>,
}

impl RouteState {
    pub(crate) fn new(platform: &str, default_output: impl Into<String>) -> Self {
        Self {
            platform: platform.to_string(),
            default_output: default_output.into(),
            device_uid: None,
            sink_name: None,
            module_id: None,
            endpoints: Vec::new(),
        }
    }
}

fn state_path(state_dir: &Path) -> PathBuf {
    state_dir.join(ROUTE_STATE_FILE)
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
pub(crate) fn write_route_state(state_dir: &Path, state: &RouteState) -> Result<()> {
    std::fs::create_dir_all(state_dir)?;
    let path = state_path(state_dir);
    let temp = state_dir.join(format!("{ROUTE_STATE_FILE}.tmp"));
    let json = serde_json::to_vec_pretty(state)
        .map_err(|e| EngineError::RouteState(format!("无法序列化路由状态：{e}")))?;
    std::fs::write(&temp, json)?;
    std::fs::rename(&temp, &path)?;
    Ok(())
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
pub(crate) fn read_route_state(state_dir: &Path) -> Result<Option<RouteState>> {
    let path = state_path(state_dir);
    match std::fs::read(&path) {
        Ok(bytes) => {
            let state = serde_json::from_slice(&bytes).map_err(|e| {
                EngineError::RouteState(format!("路由状态文件 {} 无法解析：{e}", path.display()))
            })?;
            Ok(Some(state))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(EngineError::Io(err)),
    }
}

pub(crate) fn remove_route_state(state_dir: &Path) -> Result<()> {
    let path = state_path(state_dir);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(EngineError::Io(err)),
    }
}

/// 应用启动时调用：若上次异常退出留下了未恢复的系统音频路由，则恢复并删除状态文件。
pub fn recover_stale_route(state_dir: &Path) -> Result<()> {
    platform::recover_stale_route(state_dir)
}

#[cfg(target_os = "linux")]
use crate::platform::linux as platform;
#[cfg(target_os = "macos")]
use crate::platform::macos as platform;
#[cfg(target_os = "windows")]
use crate::platform::windows as platform;
