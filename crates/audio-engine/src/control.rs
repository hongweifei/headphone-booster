use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use crate::types::Settings;

/// 音频回调共享的可调参数。全部为原子量，回调内不加锁。
pub(crate) struct Controls {
    gain_db: AtomicU32,
    limiter_enabled: AtomicBool,
    mono_enabled: AtomicBool,
}

impl Controls {
    pub(crate) fn new(settings: &Settings) -> Self {
        Self {
            gain_db: AtomicU32::new(settings.gain_db.to_bits()),
            limiter_enabled: AtomicBool::new(settings.limiter_enabled),
            mono_enabled: AtomicBool::new(settings.mono_enabled),
        }
    }

    pub(crate) fn set_gain_db(&self, gain_db: f32) {
        let gain_db = if gain_db.is_finite() {
            gain_db.clamp(0.0, 30.0)
        } else {
            0.0
        };
        self.gain_db.store(gain_db.to_bits(), Ordering::Relaxed);
    }

    pub(crate) fn set_limiter(&self, enabled: bool) {
        self.limiter_enabled.store(enabled, Ordering::Relaxed);
    }

    pub(crate) fn set_mono(&self, enabled: bool) {
        self.mono_enabled.store(enabled, Ordering::Relaxed);
    }

    #[inline]
    pub(crate) fn gain_db(&self) -> f32 {
        f32::from_bits(self.gain_db.load(Ordering::Relaxed))
    }

    #[inline]
    pub(crate) fn limiter_enabled(&self) -> bool {
        self.limiter_enabled.load(Ordering::Relaxed)
    }

    #[inline]
    pub(crate) fn mono_enabled(&self) -> bool {
        self.mono_enabled.load(Ordering::Relaxed)
    }
}

/// 音频回调发布的电平与欠载统计。
pub(crate) struct Meters {
    pub(crate) peak_l: AtomicU32,
    pub(crate) peak_r: AtomicU32,
    pub(crate) reduction_db: AtomicU32,
    pub(crate) underruns: AtomicU64,
}

impl Meters {
    pub(crate) fn new() -> Self {
        Self {
            peak_l: AtomicU32::new(0.0f32.to_bits()),
            peak_r: AtomicU32::new(0.0f32.to_bits()),
            reduction_db: AtomicU32::new(0.0f32.to_bits()),
            underruns: AtomicU64::new(0),
        }
    }

    pub(crate) fn reset(&self) {
        self.peak_l.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.peak_r.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.reduction_db.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.underruns.store(0, Ordering::Relaxed);
    }

    pub(crate) fn publish(&self, peak_l: f32, peak_r: f32, reduction_db: f32) {
        self.peak_l.store(peak_l.to_bits(), Ordering::Relaxed);
        self.peak_r.store(peak_r.to_bits(), Ordering::Relaxed);
        self.reduction_db
            .store(reduction_db.to_bits(), Ordering::Relaxed);
    }

    pub(crate) fn count_underrun(&self) {
        self.underruns.fetch_add(1, Ordering::Relaxed);
    }
}

/// 线性幅度转为 dBFS，静音下限 -120 dB。
pub(crate) fn linear_to_dbfs(linear: f32) -> f32 {
    if linear <= 0.0 {
        -120.0
    } else {
        (20.0 * linear.log10()).max(-120.0)
    }
}
