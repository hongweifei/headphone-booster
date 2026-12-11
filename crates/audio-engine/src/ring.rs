use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering};

/// 单生产者/单消费者无锁环形缓冲，内容为交错立体声 `f32`。
///
/// 采集线程写入，播放线程读取；音频回调内无分配、无加锁。
pub(crate) struct SpscRing {
    data: UnsafeCell<Box<[f32]>>,
    capacity_frames: usize,
    write: AtomicUsize,
    read: AtomicUsize,
}

// 安全性：只有一个生产者线程调用 `push*`，只有一个消费者线程调用 `pop*`；
// 写指针仅生产者推进，读指针仅消费者推进，跨线程可见性由 acquire/release 保证。
unsafe impl Sync for SpscRing {}
unsafe impl Send for SpscRing {}

impl SpscRing {
    pub(crate) fn new(capacity_frames: usize) -> Self {
        assert!(capacity_frames > 0, "环形缓冲区容量必须大于 0");
        Self {
            data: UnsafeCell::new(vec![0.0; capacity_frames * 2].into_boxed_slice()),
            capacity_frames,
            write: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
        }
    }

    #[inline]
    fn frame_ptr(&self, frame_index: usize) -> *mut f32 {
        // SAFETY: 调用方保证 frame_index < capacity_frames，且同一槽位的读写由 SPSC 协议分隔。
        unsafe {
            let base = (*self.data.get()).as_mut_ptr();
            base.add(frame_index * 2)
        }
    }

    /// 写入交错立体声帧（每帧两个 float），返回实际写入帧数。
    #[inline]
    pub(crate) fn push_interleaved(&self, interleaved: &[f32]) -> usize {
        let want = interleaved.len() / 2;
        if want == 0 {
            return 0;
        }
        let w = self.write.load(Ordering::Relaxed);
        let r = self.read.load(Ordering::Acquire);
        let used = w.wrapping_sub(r);
        if used >= self.capacity_frames {
            return 0;
        }
        let n = want.min(self.capacity_frames - used);
        for i in 0..n {
            let slot = w.wrapping_add(i) % self.capacity_frames;
            let ptr = self.frame_ptr(slot);
            // SAFETY: 该槽位位于 [read, write) 之外，生产者独占。
            unsafe {
                *ptr = interleaved[i * 2];
                *ptr.add(1) = interleaved[i * 2 + 1];
            }
        }
        self.write.store(w.wrapping_add(n), Ordering::Release);
        n
    }

    /// 弹出最多 `out.len()/2` 帧立体声数据，返回实际帧数。
    #[inline]
    pub(crate) fn pop_interleaved(&self, out: &mut [f32]) -> usize {
        let want = out.len() / 2;
        if want == 0 {
            return 0;
        }
        let r = self.read.load(Ordering::Relaxed);
        let w = self.write.load(Ordering::Acquire);
        let available = w.wrapping_sub(r);
        let n = want.min(available);
        for i in 0..n {
            let slot = r.wrapping_add(i) % self.capacity_frames;
            let ptr = self.frame_ptr(slot);
            // SAFETY: 该槽位位于 [read, write) 内，消费者独占。
            unsafe {
                out[i * 2] = *ptr;
                out[i * 2 + 1] = *ptr.add(1);
            }
        }
        self.read.store(r.wrapping_add(n), Ordering::Release);
        n
    }

    #[cfg(test)]
    #[inline]
    pub(crate) fn available_frames(&self) -> usize {
        let r = self.read.load(Ordering::Relaxed);
        let w = self.write.load(Ordering::Acquire);
        w.wrapping_sub(r).min(self.capacity_frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_pop_preserves_order_and_drops_when_full() {
        let ring = SpscRing::new(4);
        assert_eq!(ring.push_interleaved(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]), 3);
        assert_eq!(ring.available_frames(), 3);
        // 满了以后继续写入应丢弃而不是覆盖未读数据。
        assert_eq!(ring.push_interleaved(&[7.0, 8.0]), 1);
        let mut out = [0.0f32; 8];
        assert_eq!(ring.pop_interleaved(&mut out), 4);
        assert_eq!(out, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]);
        assert_eq!(ring.available_frames(), 0);
    }
}
