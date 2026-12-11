use std::sync::atomic::Ordering;
use std::sync::{Arc, MutexGuard};

use audio_engine::{AudioStatus, OutputDevice, Settings, SettingsPatch};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_autostart::ManagerExt;

use crate::AppState;

#[tauri::command]
pub async fn list_output_devices() -> Result<Vec<OutputDevice>, String> {
    audio_engine::list_output_devices().map_err(|err| err.to_string())
}

#[tauri::command]
pub fn engine_status(state: State<'_, AppState>) -> AudioStatus {
    state.engine.status()
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Option<Settings> {
    crate::preferences::load(&state.data_dir)
}

#[tauri::command]
pub fn get_autostart(app: AppHandle) -> bool {
    match app.autolaunch().is_enabled() {
        Ok(enabled) => enabled,
        Err(err) => {
            tracing::error!("读取开机自启状态失败：{err}");
            false
        }
    }
}

#[tauri::command]
pub fn set_autostart(enabled: bool, app: AppHandle) -> bool {
    crate::tray::set_autostart(&app, enabled)
}

#[tauri::command]
pub async fn start_engine(
    options: Settings,
    state: State<'_, AppState>,
    app: AppHandle,
) -> Result<AudioStatus, String> {
    let settings = {
        let mut saved = lock_settings(&state)?;
        let settings = if state.settings_dirty.swap(false, Ordering::SeqCst) {
            saved.clone()
        } else {
            options.sanitized()
        };
        *saved = settings.clone();
        settings
    };
    crate::preferences::save(&state.data_dir, &settings);
    start_with_settings(&app, &state, settings)
}

/// 托盘与开机自启使用同一份启动逻辑：取持久化设置，启动并广播状态。
pub(crate) fn start_from_saved(app: &AppHandle) -> Result<AudioStatus, String> {
    let state = app.state::<AppState>();
    let settings = lock_settings(&state)?.clone();
    crate::preferences::save(&state.data_dir, &settings);
    start_with_settings(app, &state, settings)
}

pub(crate) fn stop_from_app(app: &AppHandle) -> Result<AudioStatus, String> {
    let state = app.state::<AppState>();
    let result = state.engine.stop();
    let status = state.engine.status();
    let _ = app.emit("engine-state", &status);
    result.map_err(|err| err.to_string())?;
    Ok(status)
}

#[tauri::command]
pub async fn stop_engine(app: AppHandle) -> Result<AudioStatus, String> {
    stop_from_app(&app)
}

#[tauri::command]
pub async fn update_settings(
    patch: SettingsPatch,
    state: State<'_, AppState>,
    app: AppHandle,
) -> Result<AudioStatus, String> {
    let was_running = state.engine.status().running;
    let updated = {
        let mut saved = lock_settings(&state)?;
        *saved = saved.apply_patch(&patch);
        saved.clone()
    };
    crate::preferences::save(&state.data_dir, &updated);

    match state.engine.apply(patch) {
        Ok(status) => {
            if !status.running {
                state.settings_dirty.store(true, Ordering::SeqCst);
            }
            let _ = app.emit("engine-state", &status);
            Ok(status)
        }
        Err(err) => {
            state.settings_dirty.store(true, Ordering::SeqCst);
            if !was_running {
                tracing::warn!("更新设置失败：{err}");
            }
            let status = state.engine.status();
            let _ = app.emit("engine-state", &status);
            Err(err.to_string())
        }
    }
}

fn start_with_settings(
    app: &AppHandle,
    state: &AppState,
    settings: Settings,
) -> Result<AudioStatus, String> {
    match state.engine.start(settings, Arc::clone(&state.event_cb)) {
        Ok(status) => {
            let _ = app.emit("engine-state", &status);
            Ok(status)
        }
        Err(err) => {
            tracing::error!("启动音频引擎失败：{err}");
            let status = state.engine.status();
            let _ = app.emit("engine-state", &status);
            Err(err.to_string())
        }
    }
}

fn lock_settings(state: &AppState) -> Result<MutexGuard<'_, Settings>, String> {
    state
        .settings
        .lock()
        .map_err(|_| "设置状态锁已损坏".to_string())
}
