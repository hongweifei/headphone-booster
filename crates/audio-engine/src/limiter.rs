/// 限幅阈值与天花板：-0.3 dBFS。
const THRESHOLD: f32 = 0.9660;
/// 前瞻时间：4 ms（按源采样率）。
const LOOKAHEAD_SECONDS: f32 = 0.004;
/// 恢复时间常数：120 ms。
const RELEASE_SECONDS: f32 = 0.120;

/// 前瞻限幅器。
///
/// 对立体声取 `max(|l|, |r|)` 的滑动窗口最大值；增益下降即时，恢复为一阶平滑；
/// 输出上限由调用方再做 [-1, 1] 硬夹紧（仅限幅开启时）。
pub(crate) struct Limiter {
    lookahead: usize,
    delay: Vec<[f32; 2]>,
    delay_pos: usize,
    peaks: Vec<f32>,
    deque: Vec<u64>,
    deque_head: usize,
    deque_len: usize,
    abs_index: u64,
    gain: f32,
    release_coeff: f32,
}

impl Limiter {
    pub(crate) fn new(sample_rate: u32) -> Self {
        let lookahead = ((sample_rate as f32 * LOOKAHEAD_SECONDS).round() as usize).max(1);
        let release_coeff = 1.0 - (-1.0f32 / (RELEASE_SECONDS * sample_rate as f32)).exp();
        Self {
            lookahead,
            delay: vec![[0.0; 2]; lookahead],
            delay_pos: 0,
            peaks: vec![0.0; lookahead],
            deque: vec![0; lookahead + 1],
            deque_head: 0,
            deque_len: 0,
            abs_index: 0,
            gain: 1.0,
            release_coeff,
        }
    }

    #[inline]
    fn window_value(&self, abs: u64) -> f32 {
        self.peaks[(abs as usize) % self.lookahead]
    }

    /// 处理一帧，返回（延迟后的输出帧，限幅衰减量 dB）。
    #[inline]
    pub(crate) fn process(&mut self, l: f32, r: f32, enabled: bool) -> ([f32; 2], f32) {
        let abs = self.abs_index;
        let lookahead = self.lookahead;

        // 先淘汰窗口外的索引，再写入当前峰值，避免覆盖仍被引用的槽位。
        while self.deque_len > 0 {
            let front = self.deque[self.deque_head];
            if front + lookahead as u64 <= abs {
                self.deque_head = (self.deque_head + 1) % self.deque.len();
                self.deque_len -= 1;
            } else {
                break;
            }
        }

        let peak = l.abs().max(r.abs());
        self.peaks[(abs as usize) % lookahead] = peak;

        while self.deque_len > 0 {
            let back_pos = (self.deque_head + self.deque_len - 1) % self.deque.len();
            let back_abs = self.deque[back_pos];
            if self.window_value(back_abs) <= peak {
                self.deque_len -= 1;
            } else {
                break;
            }
        }
        let insert_pos = (self.deque_head + self.deque_len) % self.deque.len();
        self.deque[insert_pos] = abs;
        self.deque_len += 1;

        let envelope = self.window_value(self.deque[self.deque_head]);
        let target_gain = if envelope > THRESHOLD {
            THRESHOLD / envelope
        } else {
            1.0
        };
        if target_gain < self.gain {
            self.gain = target_gain;
        } else {
            self.gain += (target_gain - self.gain) * self.release_coeff;
        }

        let delayed = self.delay[self.delay_pos];
        self.delay[self.delay_pos] = [l, r];
        self.delay_pos = (self.delay_pos + 1) % lookahead;

        self.abs_index = abs.wrapping_add(1);

        if enabled {
            let reduction = if self.gain < 1.0 {
                -20.0 * self.gain.max(1.0e-6).log10()
            } else {
                0.0
            };
            let l = (delayed[0] * self.gain).clamp(-1.0, 1.0);
            let r = (delayed[1] * self.gain).clamp(-1.0, 1.0);
            ([l, r], reduction)
        } else {
            (delayed, 0.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_dc_to_ceiling_with_lookahead_delay() {
        let mut limiter = Limiter::new(48_000);
        let delay = limiter.lookahead;
        let mut last = 0.0;
        for _ in 0..(delay * 4) {
            let (out, reduction) = limiter.process(1.0, 1.0, true);
            last = out[0];
            assert!(out[0].abs() <= 1.0);
            assert!(reduction >= 0.0);
        }
        assert!((last - THRESHOLD).abs() < 1.0e-4, "last={last}");
    }

    #[test]
    fn release_is_slower_than_attack() {
        let mut limiter = Limiter::new(48_000);
        for _ in 0..2_000 {
            limiter.process(1.0, 1.0, true);
        }
        let loud_gain = limiter.gain;
        assert!(loud_gain <= THRESHOLD + 1.0e-6);
        // 输入恢复静音后，增益不会立刻回到 1。
        let mut out = [0.0f32; 2];
        for _ in 0..(limiter.lookahead + 10) {
            out = limiter.process(0.0, 0.0, true).0;
        }
        assert!(limiter.gain > loud_gain);
        assert!(limiter.gain < 1.0);
        assert_eq!(out, [0.0, 0.0]);
    }
}
