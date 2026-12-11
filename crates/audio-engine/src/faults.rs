use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

/// 运行期故障共享状态。音频回调只写原子量，不加锁、不分配。
pub(crate) struct Faults {
    stop: AtomicBool,
    message: Mutex<Option<String>>,
    capture_code: AtomicU32,
    playback_code: AtomicU32,
}

impl Faults {
    pub(crate) fn new() -> Self {
        Self {
            stop: AtomicBool::new(false),
            message: Mutex::new(None),
            capture_code: AtomicU32::new(0),
            playback_code: AtomicU32::new(0),
        }
    }

    #[inline]
    pub(crate) fn stop_requested(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    pub(crate) fn request_stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    /// 采集/回放线程（非实时上下文）报告具体错误。
    #[allow(dead_code)]
    pub(crate) fn report_message(&self, message: impl Into<String>) {
        if let Ok(mut slot) = self.message.lock() {
            if slot.is_none() {
                *slot = Some(message.into());
            }
        }
        self.request_stop();
    }

    /// 音频错误回调只记录错误码。
    #[allow(dead_code)]
    pub(crate) fn report_capture_code(&self, code: u32) {
        if code != 0 {
            self.capture_code.store(code, Ordering::Release);
            self.request_stop();
        }
    }

    pub(crate) fn report_playback_code(&self, code: u32) {
        if code != 0 {
            self.playback_code.store(code, Ordering::Release);
            self.request_stop();
        }
    }

    pub(crate) fn take_message(&self) -> Option<String> {
        self.message.lock().ok().and_then(|mut slot| slot.take())
    }

    pub(crate) fn take_capture_code(&self) -> u32 {
        self.capture_code.swap(0, Ordering::AcqRel)
    }

    pub(crate) fn take_playback_code(&self) -> u32 {
        self.playback_code.swap(0, Ordering::AcqRel)
    }
}

/// 错误码到中文提示的映射，供监控线程在实时上下文之外格式化消息。
pub(crate) fn fault_message(code: u32, what: &str) -> String {
    let reason = match code {
        1 => "设备已断开或不可用",
        2 => "系统音频路由已改变",
        3 => "设备被其他程序占用",
        4 => "没有访问音频设备的权限",
        5 => "音频流配置已失效",
        6 => "不支持当前音频流配置",
        7 => "音频服务不可用",
        _ => "音频后端返回错误",
    };
    format!("{what}失败：{reason}。音频引擎已停止，请检查设备后重新启动。")
}
