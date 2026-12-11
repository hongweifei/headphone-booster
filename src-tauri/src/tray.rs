use std::thread;

use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};
use tauri_plugin_autostart::ManagerExt;

use crate::commands;

const TRAY_ID: &str = "main-tray";
const MENU_SHOW: &str = "tray-show";
const MENU_START: &str = "tray-start";
const MENU_STOP: &str = "tray-stop";
const MENU_AUTOSTART: &str = "tray-autostart";
const MENU_QUIT: &str = "tray-quit";

/// 托盘需要在菜单点击后同步勾选状态，故持有菜单项。
pub(crate) struct TrayState {
    autostart_item: CheckMenuItem<Wry>,
}

pub(crate) fn setup(app: &AppHandle) -> tauri::Result<()> {
    let autostart_enabled = match app.autolaunch().is_enabled() {
        Ok(enabled) => enabled,
        Err(err) => {
            tracing::error!("读取开机自启状态失败：{err}");
            false
        }
    };

    let show = MenuItem::with_id(app, MENU_SHOW, "显示窗口", true, None::<&str>)?;
    let start = MenuItem::with_id(app, MENU_START, "开始外放", true, None::<&str>)?;
    let stop = MenuItem::with_id(app, MENU_STOP, "停止外放", true, None::<&str>)?;
    let autostart = CheckMenuItem::with_id(
        app,
        MENU_AUTOSTART,
        "开机自启",
        true,
        autostart_enabled,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, MENU_QUIT, "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &start, &stop, &autostart, &quit])?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("耳机外放")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            MENU_SHOW => show_main_window(app),
            MENU_START => spawn_start(app.clone()),
            MENU_STOP => spawn_stop(app.clone()),
            MENU_AUTOSTART => {
                let enabled = app.autolaunch().is_enabled().unwrap_or(false);
                set_autostart(app, !enabled);
            }
            MENU_QUIT => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;

    app.manage(TrayState {
        autostart_item: autostart,
    });
    Ok(())
}

pub(crate) fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if let Err(err) = window.unminimize() {
            tracing::error!("恢复主窗口失败：{err}");
        }
        if let Err(err) = window.show() {
            tracing::error!("显示主窗口失败：{err}");
        }
        if let Err(err) = window.set_focus() {
            tracing::error!("聚焦主窗口失败：{err}");
        }
    }
}

fn toggle_main_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let visible = window.is_visible().unwrap_or(false);
    let minimized = window.is_minimized().unwrap_or(false);
    if visible && !minimized {
        if let Err(err) = window.hide() {
            tracing::error!("隐藏主窗口失败：{err}");
        }
    } else {
        show_main_window(app);
    }
}

pub(crate) fn spawn_start(app: AppHandle) {
    spawn("tray-start", move || {
        if let Err(err) = commands::start_from_saved(&app) {
            tracing::error!("托盘开始外放失败：{err}");
            show_main_window(&app);
        }
    });
}

pub(crate) fn spawn_stop(app: AppHandle) {
    spawn("tray-stop", move || {
        if let Err(err) = commands::stop_from_app(&app) {
            tracing::error!("托盘停止外放失败：{err}");
        }
    });
}

pub(crate) fn spawn_autostart_start(app: AppHandle) {
    spawn("autostart-start", move || {
        if let Err(err) = commands::start_from_saved(&app) {
            tracing::error!("开机自启启动外放失败：{err}");
            show_main_window(&app);
        }
    });
}

fn spawn(name: &str, task: impl FnOnce() + Send + 'static) {
    if let Err(err) = thread::Builder::new().name(name.to_string()).spawn(task) {
        tracing::error!("无法创建 {name} 线程：{err}");
    }
}

/// 启用/禁用开机自启，返回插件的实际状态并广播给界面。
pub(crate) fn set_autostart(app: &AppHandle, enabled: bool) -> bool {
    let autolaunch = app.autolaunch();
    let result = if enabled {
        autolaunch.enable()
    } else {
        autolaunch.disable()
    };
    if let Err(err) = result {
        tracing::error!(
            "{}开机自启失败：{err}",
            if enabled { "启用" } else { "禁用" }
        );
    }
    let actual = match autolaunch.is_enabled() {
        Ok(state) => state,
        Err(err) => {
            tracing::error!("读取开机自启状态失败：{err}");
            false
        }
    };
    sync_autostart_item(app, actual);
    let _ = app.emit("autostart-changed", actual);
    actual
}

fn sync_autostart_item(app: &AppHandle, enabled: bool) {
    if let Some(state) = app.try_state::<TrayState>() {
        if let Err(err) = state.autostart_item.set_checked(enabled) {
            tracing::error!("更新托盘「开机自启」勾选状态失败：{err}");
        }
    }
}
