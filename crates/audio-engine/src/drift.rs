/// 漂移校正目标水位（毫秒）。
pub(crate) const TARGET_LEVEL_MS: f32 = 80.0;
/// 比例修正上限：±0.2%。
pub(crate) const MAX_CORRECTION: f32 = 0.002;
/// 误差达到 40 ms 即输出满额修正。
const FULL_SCALE_ERROR_MS: f32 = 40.0;
/// 每 250 ms 更新一次，一阶平滑系数。
const SMOOTHING: f32 = 0.25;

/// 依据缓冲区水位计算重采样比例修正；正值表示加快消费。
pub(crate) struct RatioController {
    correction: f32,
}

impl RatioController {
    pub(crate) fn new() -> Self {
        Self { correction: 0.0 }
    }

    pub(crate) fn update(&mut self, level_ms: f32) {
        let error = level_ms - TARGET_LEVEL_MS;
        let desired = (error / FULL_SCALE_ERROR_MS).clamp(-1.0, 1.0) * MAX_CORRECTION;
        self.correction += (desired - self.correction) * SMOOTHING;
    }

    #[inline]
    pub(crate) fn correction(&self) -> f32 {
        self.correction
    }
}

/// 三阶 Hermite（Catmull-Rom）插值。
#[inline]
pub(crate) fn hermite(x0: f32, x1: f32, x2: f32, x3: f32, t: f32) -> f32 {
    let c0 = x1;
    let c1 = 0.5 * (x2 - x0);
    let c2 = x0 - 2.5 * x1 + 2.0 * x2 - 0.5 * x3;
    let c3 = 0.5 * (x3 - x0) + 1.5 * (x1 - x2);
    ((c3 * t + c2) * t + c1) * t + c0
}

pub(crate) enum SampleOut {
    Frame([f32; 2]),
    /// 尚未攒够起始水位，不属于欠载。
    Warmup,
    /// 已启动但数据不足，应输出静音并累计欠载。
    Underrun,
}

/// 漂移校正重采样器：写入的是「源采样率」的已处理立体声帧，
/// 读取时按输出采样率与 ±0.2% 修正比例做 Hermite 插值。
pub(crate) struct DriftResampler {
    data: Vec<[f32; 2]>,
    mask: usize,
    logical_cap: usize,
    write_abs: u64,
    read_abs: u64,
    frac: f32,
    src_rate: u32,
    out_rate: u32,
    prime_frames: u64,
    primed: bool,
    ratio: RatioController,
    ratio_accum: u32,
    ratio_period: u32,
    last_level_ms: f32,
}

impl DriftResampler {
    pub(crate) fn new(src_rate: u32, out_rate: u32) -> Self {
        let src = src_rate.max(1);
        let logical_cap = (src as usize / 2).max(64);
        let physical = logical_cap.next_power_of_two().max(128);
        let prime_frames = ((src as f64 * (TARGET_LEVEL_MS as f64 / 1000.0)).round() as u64).max(4);
        Self {
            data: vec![[0.0; 2]; physical],
            mask: physical - 1,
            logical_cap,
            write_abs: 0,
            read_abs: 0,
            frac: 0.0,
            src_rate: src,
            out_rate: out_rate.max(1),
            prime_frames,
            primed: false,
            ratio: RatioController::new(),
            ratio_accum: 0,
            ratio_period: (out_rate / 4).max(1),
            last_level_ms: 0.0,
        }
    }

    #[inline]
    fn frame(&self, abs: u64) -> [f32; 2] {
        self.data[(abs as usize) & self.mask]
    }

    #[inline]
    pub(crate) fn level_frames(&self) -> u64 {
        self.write_abs.saturating_sub(self.read_abs)
    }

    pub(crate) fn level_ms(&self) -> f32 {
        (self.level_frames() as f64 * 1000.0 / self.src_rate as f64) as f32
    }

    /// 写入一帧；缓冲区满时丢弃最旧数据（正常情况下不会发生）。
    #[inline]
    pub(crate) fn push(&mut self, frame: [f32; 2]) {
        if self.write_abs.saturating_sub(self.read_abs) >= self.logical_cap as u64 {
            self.read_abs += 1;
            if self.frac > 0.0 {
                self.frac = 0.0;
            }
        }
        let slot = (self.write_abs as usize) & self.mask;
        self.data[slot] = frame;
        self.write_abs += 1;
    }

    #[inline]
    fn step(&self) -> f32 {
        (self.src_rate as f32 / self.out_rate as f32) * (1.0 + self.ratio.correction())
    }

    /// 产生一个输出帧。
    #[inline]
    pub(crate) fn sample(&mut self) -> SampleOut {
        if !self.primed {
            if self.level_frames() > self.prime_frames {
                self.read_abs = self.write_abs - self.prime_frames;
                self.frac = 0.0;
                self.primed = true;
            } else {
                return SampleOut::Warmup;
            }
        }
        if self.write_abs < self.read_abs + 3 {
            // 欠载后重新预热：等待重新攒到 80 ms 目标水位再输出，避免长期停留在
            // 几帧的低水位并反复欠载。
            self.primed = false;
            return SampleOut::Underrun;
        }

        let t = self.frac;
        let x0 = self.frame(self.read_abs - 1);
        let x1 = self.frame(self.read_abs);
        let x2 = self.frame(self.read_abs + 1);
        let x3 = self.frame(self.read_abs + 2);
        let out = [
            hermite(x0[0], x1[0], x2[0], x3[0], t),
            hermite(x0[1], x1[1], x2[1], x3[1], t),
        ];

        self.frac += self.step();
        if self.frac >= 1.0 {
            let advance = self.frac.floor() as u64;
            self.read_abs = self.read_abs.saturating_add(advance);
            self.frac -= advance as f32;
            if self.frac >= 1.0 {
                self.frac = 0.0;
            }
        }
        SampleOut::Frame(out)
    }

    /// 每 250 ms 输出后调用，按当前水位更新修正比例。
    #[inline]
    pub(crate) fn on_output_frames(&mut self, frames: u32) {
        if !self.primed {
            return;
        }
        self.ratio_accum += frames;
        if self.ratio_accum >= self.ratio_period {
            self.ratio_accum %= self.ratio_period;
            self.last_level_ms = self.level_ms();
            self.ratio.update(self.last_level_ms);
        }
    }

    #[cfg(test)]
    pub(crate) fn is_primed(&self) -> bool {
        self.primed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn correction_direction_follows_level_error() {
        let mut high = RatioController::new();
        for _ in 0..40 {
            high.update(200.0);
        }
        assert!(high.correction() > 0.0);
        assert!(high.correction() <= MAX_CORRECTION + 1.0e-9);

        let mut low = RatioController::new();
        for _ in 0..40 {
            low.update(0.0);
        }
        assert!(low.correction() < 0.0);
        assert!(low.correction() >= -MAX_CORRECTION - 1.0e-9);
    }

    #[test]
    fn hermite_reproduces_constant() {
        for t in [0.0, 0.25, 0.5, 0.75, 0.999] {
            assert!((hermite(0.3, 0.3, 0.3, 0.3, t) - 0.3).abs() < 1.0e-6);
        }
    }

    #[test]
    fn resampler_holds_dc_across_rates() {
        let mut resampler = DriftResampler::new(48_000, 44_100);
        let mut last = [0.0f32; 2];
        let mut produced = 0;
        for _ in 0..100 {
            for _ in 0..480 {
                resampler.push([0.25, -0.5]);
            }
            for _ in 0..441 {
                if let SampleOut::Frame(frame) = resampler.sample() {
                    last = frame;
                    produced += 1;
                }
            }
        }
        assert!(produced > 39_000);
        assert!((last[0] - 0.25).abs() < 1.0e-4, "last={last:?}");
        assert!((last[1] + 0.5).abs() < 1.0e-4);
    }
}

#[cfg(test)]
mod reprime_tests {
    use super::*;

    #[test]
    fn underrun_reprimes_to_target_level() {
        let mut resampler = DriftResampler::new(48_000, 48_000);
        for _ in 0..20 {
            for _ in 0..480 {
                resampler.push([0.5, 0.5]);
            }
            for _ in 0..480 {
                if let SampleOut::Frame(frame) = resampler.sample() {
                    assert!((frame[0] - 0.5).abs() < 1.0e-4);
                }
            }
        }
        assert!(resampler.is_primed());

        let mut saw_underrun = false;
        for _ in 0..20_000 {
            if matches!(resampler.sample(), SampleOut::Underrun) {
                saw_underrun = true;
                break;
            }
        }
        assert!(saw_underrun);
        assert!(!resampler.is_primed(), "欠载后必须重新预热");

        let mut produced = 0usize;
        let mut last = [0.0f32; 2];
        for _ in 0..40 {
            for _ in 0..480 {
                resampler.push([0.5, 0.5]);
            }
            for _ in 0..480 {
                if let SampleOut::Frame(frame) = resampler.sample() {
                    produced += 1;
                    last = frame;
                }
            }
        }
        assert!(
            produced > 10_000,
            "重新预热后必须持续输出，produced={produced}"
        );
        assert!((last[0] - 0.5).abs() < 1.0e-4, "last={last:?}");
        assert!(resampler.is_primed());
    }
}
