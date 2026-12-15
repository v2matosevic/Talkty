//! Recognition can overlap a pause, but only identical, flushed audio is reusable.
use crate::audio::{RATE, paused, quiet, spoken};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, AtomicU32, Ordering},
};
#[derive(Default)]
pub struct Control {
    pub stop: AtomicBool,
    pub cancel: Arc<AtomicBool>,
    peak: AtomicU32,
    pub started: AtomicBool,
    pub first_packet: OnceLock<std::time::Instant>,
    pub stopped_at: OnceLock<std::time::Instant>,
}
impl Control {
    pub fn stop(&self) {
        self.stopped_at.get_or_init(std::time::Instant::now);
        self.stop.store(true, Ordering::Release)
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
        self.stop()
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
    pub fn meter(&self, p: &[i16]) {
        self.first_packet.get_or_init(std::time::Instant::now);
        self.peak.fetch_max(
            p.iter().map(|x| x.unsigned_abs() as u32).max().unwrap_or(0),
            Ordering::Relaxed,
        );
    }
    pub fn peak(&self) -> f32 {
        self.peak.swap(0, Ordering::Relaxed) as f32 / 32768.
    }
}
#[derive(Default)]
pub struct Pauses {
    checked: usize,
    passes: u8,
    paused: bool,
}
pub enum Decision {
    Wait,
    Start(Arc<[i16]>),
    Invalidate,
}
impl Pauses {
    pub fn inspect(&mut self, pcm: &[i16], cloud: bool) -> Decision {
        if pcm.len() < self.checked + RATE / 10 {
            return Decision::Wait;
        }
        self.checked = pcm.len();
        let was = self.paused;
        self.paused = paused(pcm, cloud);
        if was && !self.paused {
            return Decision::Invalidate;
        }
        if was || !self.paused || self.passes >= if cloud { 1 } else { 3 } {
            return Decision::Wait;
        }
        let all = &pcm[spoken(pcm)];
        if all.len() < RATE || quiet(all) {
            return Decision::Wait;
        }
        self.passes += 1;
        Decision::Start(all.into())
    }
}
pub struct Candidate<T> {
    pub pcm: Arc<[i16]>,
    pub token: Arc<AtomicBool>,
    pub result: T,
}
impl<T> Candidate<T> {
    pub fn cancel(&self) {
        self.token.store(true, Ordering::Release)
    }
    pub fn matches(&self, pcm: &[i16]) -> bool {
        !self.token.load(Ordering::Acquire) && *self.pcm == *pcm
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changed_word_invalidates_even_if_duration_same() {
        let c = Candidate {
            pcm: Arc::from([1, 2, 3]),
            token: Arc::default(),
            result: (),
        };
        assert!(c.matches(&[1, 2, 3]));
        assert!(!c.matches(&[1, 2, 4]));
        c.cancel();
        assert!(!c.matches(&[1, 2, 3]));
    }
    #[test]
    fn at_most_one_extra_paid_request() {
        let mut p = Pauses::default();
        let mut pcm = vec![2000; RATE];
        pcm.extend(vec![0; RATE]);
        assert!(matches!(p.inspect(&pcm, true), Decision::Start(_)));
        pcm.extend(vec![3000; RATE]);
        assert!(matches!(p.inspect(&pcm, true), Decision::Invalidate));
        pcm.extend(vec![0; RATE]);
        assert!(matches!(p.inspect(&pcm, true), Decision::Wait));
    }
}
