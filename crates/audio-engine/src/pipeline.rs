use std::sync::Arc;

use crate::control::{Controls, Meters};
use crate::drift::{DriftResampler, SampleOut};
use crate::limiter::Limiter;
use crate::ring::SpscRing;

/// 播放路径：采集 → 可选单声道 → 增益 → 前瞻限幅 → 漂移校正重采样 → 输出设备。
///
/// 所有缓冲在构造时分配；`render` 在音频回调中只做栈上计算和原子写入。
pub(crate) struct RenderPipeline {
    capture: Arc<SpscRing>,
    controls: Arc<Controls>,
    meters: Arc<Meters>,
    limiter: Limiter,
    resampler: DriftResampler,
    out_channels: usize,
}

impl RenderPipeline {
    pub(crate) fn new(
        source_rate: u32,
        output_rate: u32,
        output_channels: usize,
        capture: Arc<SpscRing>,
        controls: Arc<Controls>,
        meters: Arc<Meters>,
    ) -> Self {
        Self {
            capture,
            controls,
            meters,
            limiter: Limiter::new(source_rate),
            resampler: DriftResampler::new(source_rate, output_rate),
            out_channels: output_channels.max(1),
        }
    }

    /// 填充交错输出缓冲。回调内不得分配、加锁或记录日志。
    pub(crate) fn render(&mut self, out: &mut [f32]) {
        let frames = out.len() / self.out_channels;
        if frames == 0 {
            return;
        }

        let gain = 10.0f32.powf(self.controls.gain_db() / 20.0);
        let mono = self.controls.mono_enabled();
        let limiter_enabled = self.controls.limiter_enabled();

        let mut reduction = 0.0f32;
        let mut interleaved = [0.0f32; 1024];

        // 1. 把采集到的源帧处理（单声道、增益、限幅）后送入漂移缓冲。
        loop {
            let n = self.capture.pop_interleaved(&mut interleaved);
            if n == 0 {
                break;
            }
            for i in 0..n {
                let l = interleaved[i * 2];
                let r = interleaved[i * 2 + 1];
                let (l, r) = if mono {
                    let m = (l + r) * 0.5;
                    (m, m)
                } else {
                    (l, r)
                };
                let (limited, attenuation) =
                    self.limiter.process(l * gain, r * gain, limiter_enabled);
                if attenuation > reduction {
                    reduction = attenuation;
                }
                self.resampler.push(limited);
            }
        }

        // 2. 按目标采样率与修正比例插值输出。
        let mut peak_l = 0.0f32;
        let mut peak_r = 0.0f32;
        let mut starved = false;

        for frame_index in 0..frames {
            let (l, r) = if starved {
                (0.0, 0.0)
            } else {
                match self.resampler.sample() {
                    SampleOut::Frame(frame) => {
                        if limiter_enabled {
                            (frame[0].clamp(-1.0, 1.0), frame[1].clamp(-1.0, 1.0))
                        } else {
                            (frame[0], frame[1])
                        }
                    }
                    SampleOut::Warmup => (0.0, 0.0),
                    SampleOut::Underrun => {
                        starved = true;
                        self.meters.count_underrun();
                        (0.0, 0.0)
                    }
                }
            };

            let (pl, pr) = if mono {
                let m = (l + r) * 0.5;
                self.write_frame(out, frame_index, m, m);
                (m.abs(), m.abs())
            } else {
                self.write_frame(out, frame_index, l, r);
                (l.abs(), r.abs())
            };
            if pl > peak_l {
                peak_l = pl;
            }
            if pr > peak_r {
                peak_r = pr;
            }
        }

        self.resampler.on_output_frames(frames as u32);
        self.meters.publish(peak_l, peak_r, reduction);
    }

    #[inline]
    fn write_frame(&self, out: &mut [f32], frame_index: usize, l: f32, r: f32) {
        let base = frame_index * self.out_channels;
        match self.out_channels {
            1 => out[base] = (l + r) * 0.5,
            2 => {
                out[base] = l;
                out[base + 1] = r;
            }
            channels => {
                out[base] = l;
                out[base + 1] = r;
                for sample in out[base + 2..base + channels].iter_mut() {
                    *sample = 0.0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Settings;

    struct Harness {
        pipeline: RenderPipeline,
        ring: Arc<SpscRing>,
        controls: Arc<Controls>,
        out_channels: usize,
    }

    impl Harness {
        fn new(source_rate: u32, output_rate: u32, channels: usize) -> Self {
            let controls = Arc::new(Controls::new(&Settings::default()));
            let meters = Arc::new(Meters::new());
            let ring = Arc::new(SpscRing::new(source_rate as usize * 2));
            let pipeline = RenderPipeline::new(
                source_rate,
                output_rate,
                channels,
                ring.clone(),
                controls.clone(),
                meters,
            );
            Self {
                pipeline,
                ring,
                controls,
                out_channels: channels,
            }
        }

        fn feed(&self, frames: usize, l: f32, r: f32) {
            let mut block = vec![0.0f32; frames * 2];
            for i in 0..frames {
                block[i * 2] = l;
                block[i * 2 + 1] = r;
            }
            assert_eq!(self.ring.push_interleaved(&block), frames);
        }

        /// 反复「喂源帧 + 渲染输出」，返回最后一次输出块。
        fn run(
            &mut self,
            source_block: u32,
            out_block: u32,
            blocks: usize,
            l: f32,
            r: f32,
        ) -> Vec<f32> {
            let mut out = vec![0.0f32; out_block as usize * self.out_channels];
            for _ in 0..blocks {
                self.feed(source_block as usize, l, r);
                self.pipeline.render(&mut out);
            }
            out
        }
    }

    fn last_frame(out: &[f32], channels: usize) -> &[f32] {
        let frames = out.len() / channels;
        &out[(frames - 1) * channels..]
    }

    #[test]
    fn holds_dc_at_same_rate() {
        let mut h = Harness::new(48_000, 48_000, 2);
        let out = h.run(480, 480, 20, 0.25, 0.25);
        let frame = last_frame(&out, 2);
        assert!((frame[0] - 0.25).abs() < 1.0e-3, "frame={frame:?}");
        assert!((frame[1] - 0.25).abs() < 1.0e-3);
    }

    #[test]
    fn holds_dc_across_sample_rates() {
        let mut h = Harness::new(48_000, 44_100, 2);
        let out = h.run(480, 441, 24, 0.25, -0.125);
        let frame = last_frame(&out, 2);
        assert!((frame[0] - 0.25).abs() < 2.0e-3, "frame={frame:?}");
        assert!((frame[1] + 0.125).abs() < 2.0e-3);
    }

    #[test]
    fn limiter_caps_output_at_ceiling() {
        let mut h = Harness::new(48_000, 48_000, 2);
        let out = h.run(480, 480, 30, 1.0, 1.0);
        let max = out.iter().fold(0.0f32, |acc, v| acc.max(v.abs()));
        assert!(max <= 0.9661, "max={max}");
        assert!(max > 0.9650, "max={max}");
    }

    #[test]
    fn limiter_disabled_allows_no_delay_gain_ceiling() {
        let mut h = Harness::new(48_000, 48_000, 2);
        h.controls.set_limiter(false);
        let out = h.run(480, 480, 20, 0.8, 0.8);
        let frame = last_frame(&out, 2);
        assert!((frame[0] - 0.8).abs() < 1.0e-3);
    }

    #[test]
    fn gain_is_applied() {
        let mut h = Harness::new(48_000, 48_000, 2);
        h.controls.set_gain_db(6.0206);
        h.controls.set_limiter(false);
        let out = h.run(480, 480, 20, 0.1, 0.1);
        let frame = last_frame(&out, 2);
        assert!((frame[0] - 0.2).abs() < 2.0e-3, "frame={frame:?}");
    }

    #[test]
    fn mono_mix_averages_channels() {
        let mut h = Harness::new(48_000, 48_000, 2);
        h.controls.set_mono(true);
        h.controls.set_limiter(false);
        let out = h.run(480, 480, 20, 0.5, -0.5);
        let frame = last_frame(&out, 2);
        assert!(frame[0].abs() < 1.0e-3, "frame={frame:?}");
        assert!(frame[1].abs() < 1.0e-3);
    }

    #[test]
    fn multi_channel_output_keeps_left_right_and_silences_rest() {
        let mut h = Harness::new(48_000, 48_000, 4);
        h.controls.set_limiter(false);
        let out = h.run(480, 480, 20, 0.3, 0.2);
        let frame = last_frame(&out, 4);
        assert!((frame[0] - 0.3).abs() < 1.0e-3);
        assert!((frame[1] - 0.2).abs() < 1.0e-3);
        assert_eq!(frame[2], 0.0);
        assert_eq!(frame[3], 0.0);
    }
}
