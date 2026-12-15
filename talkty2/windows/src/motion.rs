//! Time-based transitions. No animation clock runs on an idle desktop.
use crate::{paint::*, view::View};
use std::time::Instant;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
};
pub struct Motion {
    origin: Instant,
    transition: Instant,
    from: f32,
    to: f32,
    pub reduced: bool,
    pub phase: f32,
    arrival: Option<Instant>,
    copied: Option<(usize, Instant)>,
    meter: Meter,
    processing: Option<Instant>,
}
fn reduced_motion() -> bool {
    let mut enabled = 1i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        );
    }
    enabled == 0
}
impl Default for Motion {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            origin: now,
            transition: now,
            from: 0.,
            to: 0.,
            reduced: reduced_motion(),
            copied: None,
            meter: Meter::default(),
            processing: None,
            arrival: None,
            phase: 0.,
        }
    }
}
/// dBFS envelope with a small noise gate. One input peak per display
/// tick, no samples are stored. A loud frame rises faster than it fades.
#[derive(Default)]
struct Meter {
    level: f32,
    last: Option<Instant>,
    noise: [f32; 32],
    cursor: usize,
    floor: f32,
}
impl Meter {
    fn push(&mut self, peak: f32, delta: f32) -> f32 {
        let db = 20. * peak.clamp(0.00001, 1.).log10();
        self.noise[self.cursor] = db;
        self.cursor = (self.cursor + 1) % self.noise.len();
        if self.cursor == 0 {
            let mut sorted = self.noise;
            sorted.sort_by(f32::total_cmp);
            self.floor = (sorted[3] + 3.).clamp(-54., -40.);
        }
        let floor = if self.floor == 0. { -54. } else { self.floor };
        let signal = ((db - floor) / (-9. - floor)).clamp(0., 1.);
        let tau = if signal > self.level { 0.036 } else { 0.118 };
        self.level += (signal - self.level) * (1. - (-delta / tau).exp());
        if self.level < 0.015 { 0. } else { self.level }
    }
}
impl Motion {
    pub fn reset_take(&mut self) {
        self.meter = Meter::default();
        self.processing = None;
        self.frame();
    }
    pub fn amplitude(&mut self, peak: f32) -> f32 {
        let now = Instant::now();
        let delta = self
            .meter
            .last
            .replace(now)
            .map_or(0.032, |last| now.duration_since(last).as_secs_f32());
        self.meter.push(peak, delta)
    }
    pub fn start_processing(&mut self) {
        self.processing.get_or_insert_with(Instant::now);
    }
    pub fn progress_blend(&self) -> f32 {
        if self.reduced {
            return 1.;
        }
        self.processing.map_or(1., |t| {
            1. - (1. - t.elapsed().as_secs_f32() / 0.18).max(0.).powi(3)
        })
    }

    pub fn preferences_changed(&mut self) {
        self.reduced = reduced_motion();
        self.frame();
    }
    pub fn arrive(&mut self) {
        self.arrival = Some(Instant::now());
        self.copied = None;
    }
    pub fn arrival(&self) -> f32 {
        if self.reduced {
            return 1.;
        }
        self.arrival
            .map_or(1., |t| (t.elapsed().as_secs_f32() / 0.26).min(1.))
    }
    pub fn confirm_copy(&mut self, i: usize) {
        self.copied = Some((i, Instant::now()))
    }
    pub fn copied(&self, i: usize) -> bool {
        self.copied
            .is_some_and(|(index, t)| i == index && t.elapsed().as_millis() < 750)
    }
    pub fn moving(&self) -> bool {
        self.sliding() || self.arrival() < 1.
    }
    pub fn to(&mut self, tab: usize) {
        self.from = self.x();
        self.to = tab as f32;
        if self.reduced {
            self.from = self.to;
        }
        self.transition = Instant::now()
    }
    pub fn x(&self) -> f32 {
        if self.reduced {
            return self.to;
        }
        let t = (self.transition.elapsed().as_secs_f32() / 0.18).min(1.);
        self.from + (self.to - self.from) * (1. - (1. - t).powi(3))
    }
    pub fn sliding(&self) -> bool {
        !self.reduced && self.from != self.to && self.transition.elapsed().as_millis() < 185
    }
    pub fn frame(&mut self) {
        self.phase = if self.reduced {
            0.
        } else {
            self.origin.elapsed().as_secs_f32() % 120.
        };
    }
}
impl View {
    pub fn signal(&self, c: &Canvas, center: (i32, i32), bars: usize, pitch: i32, max: f32) {
        let t = self.motion.phase;
        let (x, y) = center;
        let col = if self.working { LILAC } else { RED };
        for i in 0..bars {
            let u = i as f32 / (bars - 1) as f32;
            let peak = if self.working {
                if self.motion.reduced {
                    0.3
                } else {
                    let phase = u * 7.2 - t * 5.;
                    0.06 + 0.65 * ((phase.cos() + 1.) * 0.5).powi(3)
                }
            } else if self.recording {
                let b = (u * 31.).round() as usize;
                self.levels[b].clamp(0., 1.)
            } else {
                0.
            };
            let h = (3. + peak * max).round() as i32;
            let a = (0.24 + peak * 1.8).clamp(0., 1.);
            c.rect(
                [
                    x + i as i32 * pitch - (bars as i32 - 1) * pitch / 2 - 1,
                    y - h / 2,
                    3,
                    h,
                ],
                2,
                blend(CARD, col, a),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn level_meter_tracks_amplitude_without_faking_voice() {
        let mut m = Meter::default();
        for _ in 0..50 {
            assert_eq!(m.push(0.0003, 0.033), 0.)
        }
        let quiet = m.push(0.01, 0.033);
        let loud = m.push(0.35, 0.033);
        let fall = m.push(0., 0.033);
        assert!(loud > quiet && quiet > 0. && fall < loud && fall > quiet);
        for _ in 0..25 {
            m.push(0., 0.033);
        }
        assert_eq!(m.push(0., 0.033), 0.);
    }
}
