use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

pub struct AudioRing {
    buf: Box<[AtomicU32]>,
    mask: usize,
    read: AtomicUsize,
    write: AtomicUsize,
}

impl AudioRing {
    pub fn new(min_capacity: usize) -> Self {
        let cap = min_capacity.max(2).next_power_of_two();
        let mut storage = Vec::with_capacity(cap);
        for _ in 0..cap {
            storage.push(AtomicU32::new(0));
        }
        Self {
            buf: storage.into_boxed_slice(),
            mask: cap - 1,
            read: AtomicUsize::new(0),
            write: AtomicUsize::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.mask + 1
    }

    pub fn readable(&self) -> usize {
        let w = self.write.load(Ordering::Acquire);
        let r = self.read.load(Ordering::Relaxed);
        w.wrapping_sub(r)
    }

    pub fn writable(&self) -> usize {
        let r = self.read.load(Ordering::Acquire);
        let w = self.write.load(Ordering::Relaxed);
        self.capacity().saturating_sub(w.wrapping_sub(r))
    }

    pub fn clear(&self) {
        let w = self.write.load(Ordering::Acquire);
        self.read.store(w, Ordering::Release);
    }

    pub fn push(&self, src: &[f32]) -> usize {
        let w = self.write.load(Ordering::Relaxed);
        let r = self.read.load(Ordering::Acquire);
        let free = self.capacity().saturating_sub(w.wrapping_sub(r));
        let n = src.len().min(free);
        if n == 0 {
            return 0;
        }
        let start = w & self.mask;
        let first = n.min(self.capacity() - start);
        for (i, &sample) in src[..first].iter().enumerate() {
            self.buf[start + i].store(sample.to_bits(), Ordering::Relaxed);
        }
        for (i, &sample) in src[first..n].iter().enumerate() {
            self.buf[i].store(sample.to_bits(), Ordering::Relaxed);
        }
        self.write.store(w.wrapping_add(n), Ordering::Release);
        n
    }

    pub fn pop(&self, dst: &mut [f32]) -> usize {
        let r = self.read.load(Ordering::Relaxed);
        let w = self.write.load(Ordering::Acquire);
        let avail = w.wrapping_sub(r);
        let n = dst.len().min(avail);
        if n > 0 {
            let start = r & self.mask;
            let first = n.min(self.capacity() - start);
            for (i, slot) in dst[..first].iter_mut().enumerate() {
                *slot = f32::from_bits(self.buf[start + i].load(Ordering::Relaxed));
            }
            for (i, slot) in dst[first..n].iter_mut().enumerate() {
                *slot = f32::from_bits(self.buf[i].load(Ordering::Relaxed));
            }
            self.read.store(r.wrapping_add(n), Ordering::Release);
        }
        for slot in &mut dst[n..] {
            *slot = 0.0;
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;

    use super::AudioRing;

    fn ramp(samples: usize, first: f32) -> Vec<f32> {
        (0..samples).map(|i| first + i as f32).collect()
    }

    // parity: AudioRing.CapacityIsAPowerOfTwoAndFullRingRefusesMore
    #[test]
    fn capacity_is_a_power_of_two_and_full_ring_refuses_more() {
        let ring = AudioRing::new(100);
        assert_eq!(ring.capacity(), 128);
        let data = ramp(200, 1.0);
        assert_eq!(ring.push(&data), 128);
        assert_eq!(ring.push(&data), 0);
        assert_eq!(ring.readable(), 128);
        assert_eq!(ring.writable(), 0);
    }

    // parity: AudioRing.PopWrapsAndFillsTheRestWithSilence
    #[test]
    fn pop_wraps_and_fills_the_rest_with_silence() {
        let ring = AudioRing::new(8);
        let mut out = vec![0.0f32; 6];
        ring.push(&ramp(6, 1.0));
        assert_eq!(ring.pop(&mut out), 6);
        ring.push(&ramp(5, 100.0));
        let mut wide = vec![-1.0f32; 8];
        assert_eq!(ring.pop(&mut wide), 5);
        assert_eq!(wide, vec![100.0, 101.0, 102.0, 103.0, 104.0, 0.0, 0.0, 0.0]);
    }

    // parity: AudioRing.ConcurrentProducerAndConsumerKeepOrder
    #[test]
    fn concurrent_producer_and_consumer_keep_order() {
        let ring = Arc::new(AudioRing::new(1024));
        let total = 2_000_000usize;
        let prod_ring = Arc::clone(&ring);
        let producer = thread::spawn(move || {
            let mut next = 0usize;
            let mut chunk = Vec::new();
            while next < total {
                let n = (1 + next % 97).min(total - next);
                chunk.clear();
                for i in 0..n {
                    chunk.push(((next + i) % 1_000_000 + 1) as f32);
                }
                next += prod_ring.push(&chunk);
            }
        });

        let mut seen = 0usize;
        let mut out = vec![0.0f32; 64];
        let mut ordered = true;
        while seen < total {
            let n = ring.pop(&mut out);
            for (i, &v) in out[..n].iter().enumerate() {
                ordered = ordered && v == ((seen + i) % 1_000_000 + 1) as f32;
            }
            for &v in &out[n..] {
                ordered = ordered && v == 0.0;
            }
            seen += n;
        }
        producer.join().expect("producer thread");
        assert!(ordered);
    }
}
