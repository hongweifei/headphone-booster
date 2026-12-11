use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use audio_engine::{EngineEvent, EngineHandle, Settings};
use tauri::{AppHandle, Emitter, Manager};

mod commands;
mod logging;
mod preferences;
mod tray;

pub(crate) struct AppState {
    pub(crate) engine: EngineHandle,
    pub(crate) settings: Mutex<Settings>,
    pub(crate) settings_dirty: AtomicBool,
    pub(crate) event_cb: Arc<dyn Fn(EngineEvent) + Send + Sync>,
    pub(crate) shutdown: AtomicBool,
    pub(crate) data_dir: PathBuf,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct LevelPayload {
    peak_l: f32,
    peak_r: f32,
    reduction_db: f32,
    underruns: u64,
}

pub fn run() {
    let autostart_launch = std::env::args().any(|arg| arg == "--autostart");

    tauri::Builder::default()
        // 单实例插件必须最先注册，确保第二个实例在初始化其它组件前退出。
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::show_main_window(app);
        }))
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .args(["--autostart"])
                .build(),
        )
        .setup(move |app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            logging::init(&data_dir.join("logs"));

            // 路由操作要求 MTA COM；放到独立线程执行，避免主线程既有的 STA 初始化冲突。
            let recovery_dir = data_dir.clone();
            match std::thread::spawn(move || audio_engine::recover_stale_route(&recovery_dir))
                .join()
            {
                Ok(Ok(())) => {}
                Ok(Err(err)) => {
                    tracing::error!("恢复上次异常退出遗留的音频路由失败：{err}");
                }
                Err(_) => tracing::error!("恢复遗留音频路由的线程异常退出"),
            }

            let settings =
                preferences::load(&data_dir).unwrap_or_else(preferences::product_default_settings);
            let engine = EngineHandle::new(data_dir.clone())?;
            let app_handle = app.handle().clone();
            let event_cb: Arc<dyn Fn(EngineEvent) + Send + Sync> =
                Arc::new(move |event| handle_engine_event(app_handle.clone(), event));

            app.manage(AppState {
                engine,
                settings: Mutex::new(settings),
                settings_dirty: AtomicBool::new(false),
                event_cb,
                shutdown: AtomicBool::new(false),
                data_dir,
            });

            tray::setup(app.handle())?;

            if let Some(window) = app.get_webview_window("main") {
                let window_handle = window.clone();
                window.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        if let Err(err) = window_handle.hide() {
                            tracing::error!("隐藏主窗口失败：{err}");
                        }
                    }
                });
            }

            spawn_meter_loop(app.handle().clone());

            if autostart_launch {
                tracing::info!("以 --autostart 参数启动，窗口保持隐藏并自动开始外放");
                tray::spawn_autostart_start(app.handle().clone());
            } else {
                tray::show_main_window(app.handle());
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_output_devices,
            commands::engine_status,
            commands::get_settings,
            commands::get_autostart,
            commands::set_autostart,
            commands::start_engine,
            commands::stop_engine,
            commands::update_settings,
        ])
        .build(tauri::generate_context!())
        .expect("构建 Tauri 应用失败")
        .run(|app_handle, event| match event {
            // 所有窗口关闭不应退出进程：托盘常驻依赖事件循环继续运行。
            tauri::RunEvent::ExitRequested { api, code, .. } => {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
            tauri::RunEvent::Exit => {
                let state = app_handle.state::<AppState>();
                state.shutdown.store(true, Ordering::Relaxed);
                // 退出线程通常在 STA 中运行；路由恢复需要 MTA，交给独立线程。
                let app = app_handle.clone();
                match std::thread::spawn(move || app.state::<AppState>().engine.stop()).join() {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => tracing::error!("退出时停止音频引擎失败：{err}"),
                    Err(_) => tracing::error!("退出时停止音频引擎的线程异常退出"),
                }
            }
            _ => {}
        });
}

fn handle_engine_event(app: AppHandle, event: EngineEvent) {
    match event {
        EngineEvent::StateChanged(status) => {
            let _ = app.emit("engine-state", &status);
        }
        EngineEvent::Failed(message) => {
            std::thread::spawn(move || {
                let state = app.state::<AppState>();
                if let Err(err) = state.engine.stop() {
                    tracing::error!("运行期故障后停止引擎失败：{err}");
                }
                let mut status = state.engine.status();
                status.error = Some(message);
                let _ = app.emit("engine-state", &status);
            });
        }
    }
}

fn spawn_meter_loop(app: AppHandle) {
    std::thread::Builder::new()
        .name("engine-meter".to_string())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_millis(50));
            let state = app.state::<AppState>();
            if state.shutdown.load(Ordering::Relaxed) {
                break;
            }
            if !state.engine.status().running {
                continue;
            }
            let meter = state.engine.meter();
            let _ = app.emit(
                "engine-level",
                LevelPayload {
                    peak_l: meter.peak_l_dbfs,
                    peak_r: meter.peak_r_dbfs,
                    reduction_db: meter.reduction_db,
                    underruns: meter.underruns,
                },
            );
        })
        .expect("无法创建电平轮询线程");
}
