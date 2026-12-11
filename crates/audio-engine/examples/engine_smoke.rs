use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use audio_engine::{EngineError, EngineEvent, EngineHandle, Settings};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let state_dir = PathBuf::from("target/engine-smoke-state");
    audio_engine::recover_stale_route(&state_dir)?;

    let default_before = default_output_name();
    println!("启动前系统默认输出：{default_before:?}");

    let engine = EngineHandle::new(state_dir)?;
    let settings = Settings {
        gain_db: 12.0,
        limiter_enabled: true,
        mono_enabled: false,
        output_device_id: None,
    };
    let status = match engine.start(
        settings,
        Arc::new(|event| match event {
            EngineEvent::Failed(message) => eprintln!("运行期故障：{message}"),
            EngineEvent::StateChanged(status) => println!("状态变化：{status:?}"),
        }),
    ) {
        Ok(status) => status,
        Err(err) => {
            eprintln!("启动失败：{err}");
            if matches!(&err, EngineError::VirtualDevice(_)) {
                eprintln!("提示：本机未安装 VB-Cable，安装后重新运行此示例。");
            }
            let default_after = default_output_name();
            eprintln!("失败后系统默认输出：{default_after:?}");
            if default_before == default_after {
                eprintln!("失败路径未改变系统默认输出");
            } else {
                eprintln!("警告：失败路径改变了系统默认输出");
            }
            return Err(err.into());
        }
    };

    println!("后端：{}", status.backend);
    println!(
        "采集：{}（输出采样率 {} Hz，{} 声道）",
        status.capture_label, status.sample_rate, status.channels
    );
    println!("输出：{}", status.output_label);

    std::thread::sleep(Duration::from_secs(4));

    let meter = engine.meter();
    println!(
        "电平：L {:.1} dBFS，R {:.1} dBFS，限幅 {:.2} dB，欠载 {}",
        meter.peak_l_dbfs, meter.peak_r_dbfs, meter.reduction_db, meter.underruns
    );

    engine.stop()?;
    let stopped = engine.status();
    println!(
        "已停止：running={}，错误={:?}",
        stopped.running, stopped.error
    );

    let default_after = default_output_name();
    println!("停止后系统默认输出：{default_after:?}");
    if default_before != default_after {
        eprintln!("警告：系统默认输出在运行期间发生了变化");
        return Err("默认输出设备被改变".into());
    }
    println!("系统默认输出未改变");
    Ok(())
}

#[cfg(target_os = "windows")]
fn default_output_name() -> Option<String> {
    // cpal 会在当前线程把 COM 初始化为 STA；放到独立线程里查询，
    // 避免污染随后由引擎执行的路由切换（要求 MTA）。
    std::thread::spawn(|| {
        use cpal::traits::{DeviceTrait, HostTrait};
        let host = cpal::default_host();
        let device = host.default_output_device()?;
        let description = device.description().ok()?;
        Some(description.name().to_string())
    })
    .join()
    .ok()
    .flatten()
}

#[cfg(target_os = "macos")]
fn default_output_name() -> Option<String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let device = host.default_output_device()?;
    let description = device.description().ok()?;
    Some(description.name().to_string())
}

#[cfg(target_os = "linux")]
fn default_output_name() -> Option<String> {
    std::process::Command::new("pactl")
        .arg("get-default-sink")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
}
