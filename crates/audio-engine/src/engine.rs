use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::control::{linear_to_dbfs, Controls, Meters};
use crate::error::{EngineError, Result};
use crate::faults::{fault_message, Faults};
use crate::platform;
use crate::types::{AudioStatus, EngineEvent, MeterSnapshot, Settings, SettingsPatch};

const INIT_TIMEOUT: Duration = Duration::from_secs(10);

/// 音频引擎句柄。所有公开方法线程安全，`EngineHandle` 为 `Send + Sync`。
pub struct EngineHandle {
    state_dir: PathBuf,
    inner: Mutex<Inner>,
}

struct Inner {
    settings: Settings,
    status: AudioStatus,
    controls: Arc<Controls>,
    meters: Arc<Meters>,
    event: Arc<dyn Fn(EngineEvent) + Send + Sync>,
    running: Option<Running>,
}

struct Running {
    faults: Arc<Faults>,
    capture: JoinHandle<()>,
    playback: JoinHandle<()>,
    monitor: JoinHandle<()>,
    route: platform::Route,
}

impl EngineHandle {
    pub fn new(state_dir: PathBuf) -> Result<Self> {
        let settings = Settings::default();
        let controls = Arc::new(Controls::new(&settings));
        let meters = Arc::new(Meters::new());
        let status = stopped_status(&settings);
        Ok(Self {
            state_dir,
            inner: Mutex::new(Inner {
                settings,
                status,
                controls,
                meters,
                event: Arc::new(|_| {}),
                running: None,
            }),
        })
    }

    pub fn start(
        &self,
        settings: Settings,
        on_event: Arc<dyn Fn(EngineEvent) + Send + Sync>,
    ) -> Result<AudioStatus> {
        let mut inner = self.lock();
        if inner.running.is_some() {
            return Err(EngineError::AlreadyRunning);
        }

        let settings = settings.sanitized();
        inner.event = on_event;
        inner.settings = settings.clone();
        apply_settings_to_controls(&inner.controls, &settings);
        inner.meters.reset();
        inner.status = stopped_status(&settings);

        match start_unlocked(&self.state_dir, &mut inner) {
            Ok(status) => {
                inner.status = status.clone();
                Ok(status)
            }
            Err(err) => {
                inner.status.error = Some(err.to_string());
                Err(err)
            }
        }
    }

    pub fn stop(&self) -> Result<()> {
        let mut inner = self.lock();
        stop_unlocked(&mut inner)
    }

    /// 运行中修改设置；输出设备变化时内部重启引擎。
    pub fn apply(&self, patch: SettingsPatch) -> Result<AudioStatus> {
        let mut inner = self.lock();
        let previous = inner.settings.clone();
        let next = previous.apply_patch(&patch);
        let output_changed = next.output_device_id != previous.output_device_id;
        inner.settings = next.clone();

        if inner.running.is_some() {
            apply_settings_to_controls(&inner.controls, &next);
            if output_changed {
                let event = Arc::clone(&inner.event);
                stop_unlocked(&mut inner)?;
                inner.settings = next.clone();
                apply_settings_to_controls(&inner.controls, &next);
                inner.event = event;
                match start_unlocked(&self.state_dir, &mut inner) {
                    Ok(status) => inner.status = status,
                    Err(err) => {
                        inner.status = stopped_status(&inner.settings);
                        inner.status.error = Some(err.to_string());
                        return Err(err);
                    }
                }
            } else {
                inner.status.gain_db = next.gain_db;
                inner.status.limiter_enabled = next.limiter_enabled;
                inner.status.mono_enabled = next.mono_enabled;
            }
        } else {
            inner.status = stopped_status(&next);
        }

        Ok(inner.status.clone())
    }

    pub fn status(&self) -> AudioStatus {
        self.lock().status.clone()
    }

    pub fn meter(&self) -> MeterSnapshot {
        let inner = self.lock();
        let meters = &inner.meters;
        MeterSnapshot {
            peak_l_dbfs: linear_to_dbfs(f32::from_bits(
                meters.peak_l.load(std::sync::atomic::Ordering::Relaxed),
            )),
            peak_r_dbfs: linear_to_dbfs(f32::from_bits(
                meters.peak_r.load(std::sync::atomic::Ordering::Relaxed),
            )),
            reduction_db: f32::from_bits(
                meters
                    .reduction_db
                    .load(std::sync::atomic::Ordering::Relaxed),
            ),
            underruns: meters.underruns.load(std::sync::atomic::Ordering::Relaxed),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn start_unlocked(state_dir: &Path, inner: &mut Inner) -> Result<AudioStatus> {
    let settings = inner.settings.clone();
    let route = platform::prepare_route(state_dir)?;
    let faults = Arc::new(Faults::new());

    let (capture_tx, capture_rx) = mpsc::channel();
    let capture = platform::spawn_capture(Arc::clone(&faults), capture_tx);
    let capture_info = match capture_rx.recv_timeout(INIT_TIMEOUT) {
        Ok(Ok(info)) => info,
        Ok(Err(err)) => {
            faults.request_stop();
            let _ = capture.join();
            return Err(with_restore_error(route, err));
        }
        Err(_) => {
            faults.request_stop();
            let _ = capture.join();
            return Err(with_restore_error(
                route,
                EngineError::StartTimeout("等待系统采集初始化超时".to_string()),
            ));
        }
    };

    let output = route.resolved_output(&settings.output_device_id);
    let shared = platform::PlaybackShared {
        source_rate: capture_info.sample_rate,
        capture: Arc::clone(&capture_info.ring),
        controls: Arc::clone(&inner.controls),
        meters: Arc::clone(&inner.meters),
        faults: Arc::clone(&faults),
    };
    let (output_tx, output_rx) = mpsc::channel();
    let playback = platform::spawn_playback(shared, output, output_tx);
    let output_info = match output_rx.recv_timeout(INIT_TIMEOUT) {
        Ok(Ok(info)) => info,
        Ok(Err(err)) => {
            faults.request_stop();
            let _ = capture.join();
            let _ = playback.join();
            return Err(with_restore_error(route, err));
        }
        Err(_) => {
            faults.request_stop();
            let _ = capture.join();
            let _ = playback.join();
            return Err(with_restore_error(
                route,
                EngineError::StartTimeout("等待输出设备初始化超时".to_string()),
            ));
        }
    };

    let monitor = spawn_monitor(Arc::clone(&faults), Arc::clone(&inner.event));

    let status = AudioStatus {
        running: true,
        backend: platform::BACKEND.to_string(),
        capture_label: format!(
            "{}（{} Hz · {} 声道源）",
            capture_info.label, capture_info.sample_rate, capture_info.channels
        ),
        output_label: output_info.label,
        sample_rate: output_info.sample_rate,
        channels: output_info.channels,
        gain_db: settings.gain_db,
        limiter_enabled: settings.limiter_enabled,
        mono_enabled: settings.mono_enabled,
        error: None,
    };

    inner.running = Some(Running {
        faults,
        capture,
        playback,
        monitor,
        route,
    });
    Ok(status)
}

/// 启动失败时尽力恢复系统路由；若恢复也失败，把两个错误都带回界面。
fn with_restore_error(route: platform::Route, original: EngineError) -> EngineError {
    match route.restore() {
        Ok(()) => original,
        Err(restore_err) => EngineError::Init(format!(
            "{original}；同时恢复系统默认输出失败：{restore_err}"
        )),
    }
}

fn stop_unlocked(inner: &mut Inner) -> Result<()> {
    let Some(running) = inner.running.take() else {
        inner.status = stopped_status(&inner.settings);
        return Ok(());
    };

    running.faults.request_stop();
    let _ = running.capture.join();
    let _ = running.playback.join();
    let _ = running.monitor.join();
    let restore = running.route.restore();

    inner.meters.reset();
    inner.status = stopped_status(&inner.settings);

    if let Err(err) = restore {
        inner.status.error = Some(err.to_string());
        return Err(err);
    }
    Ok(())
}

fn spawn_monitor(
    faults: Arc<Faults>,
    on_event: Arc<dyn Fn(EngineEvent) + Send + Sync>,
) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("audio-monitor".to_string())
        .spawn(move || loop {
            if let Some(message) = faults.take_message() {
                faults.request_stop();
                on_event(EngineEvent::Failed(message));
                break;
            }
            let capture_code = faults.take_capture_code();
            if capture_code != 0 {
                faults.request_stop();
                on_event(EngineEvent::Failed(fault_message(capture_code, "采集")));
                break;
            }
            let playback_code = faults.take_playback_code();
            if playback_code != 0 {
                faults.request_stop();
                on_event(EngineEvent::Failed(fault_message(playback_code, "输出")));
                break;
            }
            if faults.stop_requested() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        })
        .expect("无法创建音频监控线程")
}

fn apply_settings_to_controls(controls: &Controls, settings: &Settings) {
    controls.set_gain_db(settings.gain_db);
    controls.set_limiter(settings.limiter_enabled);
    controls.set_mono(settings.mono_enabled);
}

fn stopped_status(settings: &Settings) -> AudioStatus {
    AudioStatus {
        running: false,
        backend: platform::BACKEND.to_string(),
        capture_label: String::new(),
        output_label: settings.output_device_id.clone().unwrap_or_default(),
        sample_rate: 0,
        channels: 0,
        gain_db: settings.gain_db,
        limiter_enabled: settings.limiter_enabled,
        mono_enabled: settings.mono_enabled,
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_handle_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<EngineHandle>();
    }
}
