//! OS-independent event chronology and frame cadence.
use std::time::{Duration, Instant};
use crate::smoothing::{ClassicTailAxis, FluidAxis};

pub(crate) const INTERVAL: Duration = Duration::from_millis(12);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub(crate) speed: u32,
    pub(crate) smoothing: u32,
}

impl Default for Options {
    fn default() -> Self { Self { speed: 100, smoothing: 160 } }
}

impl Options {
    pub(crate) fn packed(self) -> u32 {
        (self.smoothing.clamp(40, 400) << 16) | self.speed.clamp(50, 200)
    }

    pub(crate) fn unpack(value: u32) -> Self {
        Self { speed: (value & 0xffff).clamp(50, 200), smoothing: (value >> 16).clamp(40, 400) }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Impulse {
    pub(crate) at: Instant,
    pub(crate) horizontal: bool,
    pub(crate) delta: i32,
    pub(crate) options: Options,
}

// Only start a frame after its deadline. Late frames do not cause catch-up
// bursts, and early wake notifications never reset or advance the deadline.
#[derive(Default)]
pub(crate) struct Cadence {
    next: Option<Instant>,
}

impl Cadence {
    pub(crate) fn deadline(&self) -> Option<Instant> { self.next }

    pub(crate) fn start(&mut self, now: Instant) {
        if self.next.is_none() { self.next = Some(now + INTERVAL); }
    }

    pub(crate) fn finish(&mut self, now: Instant, has_work: bool) {
        self.next = has_work.then(|| now + INTERVAL);
    }
}

pub(crate) enum Axis {
    Classic(ClassicTailAxis),
    Fluid(FluidAxis),
}

impl Axis {
    pub(crate) fn new(fluid: bool) -> Self {
        if fluid { Self::Fluid(FluidAxis::default()) }
        else { Self::Classic(ClassicTailAxis::default()) }
    }

    pub(crate) fn add(&mut self, delta: i32, speed: u32, smoothing: u32) {
        match self {
            Self::Classic(axis) => axis.add(delta, speed, smoothing),
            Self::Fluid(axis) => axis.add(delta, speed, smoothing),
        }
    }

    pub(crate) fn step(&mut self, elapsed: f64, smoothing: u32) -> i32 {
        match self {
            Self::Classic(axis) => axis.step(elapsed, smoothing),
            Self::Fluid(axis) => axis.step(elapsed),
        }
    }

    pub(crate) fn is_idle(&self) -> bool {
        match self {
            Self::Classic(axis) => axis.is_idle(),
            Self::Fluid(axis) => axis.is_idle(),
        }
    }

    pub(crate) fn remaining_distance(&self) -> f64 {
        match self {
            Self::Classic(axis) => axis.remaining_distance(),
            Self::Fluid(axis) => axis.remaining_distance(),
        }
    }
}


pub(crate) struct Timeline {
    vertical: Axis,
    horizontal: Axis,
    cursor: Option<Instant>,
    options: Options,
}

impl Timeline {
    pub(crate) fn new(fluid: bool) -> Self {
        Self { vertical: Axis::new(fluid), horizontal: Axis::new(fluid), cursor: None, options: Options::default() }
    }

    pub(crate) fn has_work(&self) -> bool {
        !self.vertical.is_idle() || !self.horizontal.is_idle()
    }

    pub(crate) fn remaining(&self) -> (f64, f64) {
        (self.vertical.remaining_distance(), self.horizontal.remaining_distance())
    }

    fn advance_to(&mut self, at: Instant) -> (i32, i32) {
        let Some(previous) = self.cursor else {
            self.cursor = Some(at);
            return (0, 0);
        };
        let Some(elapsed) = at.checked_duration_since(previous) else {
            // Defensive handling for a platform clock anomaly. Never rewind.
            return (0, 0);
        };
        self.cursor = Some(at);
        let ms = elapsed.as_secs_f64() * 1000.0;
        (self.vertical.step(ms, self.options.smoothing),
         self.horizontal.step(ms, self.options.smoothing))
    }

    pub(crate) fn frame(&mut self, events: &[Impulse], cutoff: Instant, live: Options) -> (i32, i32) {
        let mut out = (0, 0);
        for event in events {
            // Age the old curve to the new input's admission time BEFORE
            // adding it. Intermediate steps are summed, not injected.
            let step = self.advance_to(event.at.min(cutoff));
            out.0 += step.0;
            out.1 += step.1;
            self.options = event.options;
            let axis = if event.horizontal { &mut self.horizontal } else { &mut self.vertical };
            axis.add(event.delta, event.options.speed, event.options.smoothing);
        }
        let step = self.advance_to(cutoff);
        out.0 += step.0;
        out.1 += step.1;
        // A slider change without input takes effect from this frame boundary
        // onward; never apply the new value to elapsed past time.
        self.options = live;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn event(at: Instant, delta: i32, horizontal: bool) -> Impulse {
        Impulse { at, delta, horizontal, options: Options::default() }
    }

    #[test]
    fn seeded_mixed_impulses_preserve_signed_distance() {
        for fluid in [false, true] {
            for seed in 1u64..=64 {
                let mut rng = seed;
                let mut next = || {
                    rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                    (rng >> 32) as u32
                };
                let mut timeline = Timeline::new(fluid);
                let mut at = Instant::now();
                let mut expected = [0i64; 2];
                let mut emitted = [0i64; 2];
                for _ in 0..256 {
                    let horizontal = next() % 2 == 0;
                    let delta = (next() % 481) as i32 - 240;
                    let options = Options {
                        speed: 50 + next() % 151,
                        smoothing: 40 + next() % 361,
                    };
                    let axis = usize::from(horizontal);
                    expected[axis] += i64::from(delta) * i64::from(options.speed);
                    let event = Impulse { at, horizontal, delta, options };
                    at += Duration::from_millis(u64::from(1 + next() % 45));
                    let (v,h) = timeline.frame(&[event], at, options);
                    emitted[0] += i64::from(v) * 100;
                    emitted[1] += i64::from(h) * 100;
                    let (rv,rh) = timeline.remaining();
                    assert_eq!(expected[0], emitted[0] + (rv*100.0).round() as i64, "seed {seed}, vertical");
                    assert_eq!(expected[1], emitted[1] + (rh*100.0).round() as i64, "seed {seed}, horizontal");
                }
            }
        }
    }

    #[test]
    fn early_wakes_and_delayed_frames_do_not_move_or_catch_up_deadlines() {
        let t = Instant::now();
        let mut cadence = Cadence::default();
        cadence.start(t);
        let due = t + INTERVAL;
        for ms in 1..12 {
            cadence.start(t + Duration::from_millis(ms));
            assert_eq!(cadence.deadline(), Some(due));
        }
        let late = t + Duration::from_millis(75);
        cadence.finish(late, true);
        assert_eq!(cadence.deadline(), Some(late + INTERVAL));
        cadence.finish(late + INTERVAL, false);
        assert_eq!(cadence.deadline(), None);
    }

    #[test]
    fn fresh_impulse_at_cutoff_is_not_retroactively_aged() {
        let t = Instant::now();
        for fluid in [false, true] {
            let mut one = Timeline::new(fluid);
            let mut two = Timeline::new(fluid);
            let cutoff = t + INTERVAL;
            let a = one.frame(&[event(t, 120, false)], cutoff, Options::default());
            let b = two.frame(&[event(t, 120, false), event(cutoff, 120, false)], cutoff, Options::default());
            assert_eq!(a, b);
            assert!(a.0 > 0);
            let rest = two.frame(&[], t + Duration::from_secs(2), Options::default());
            assert_eq!(b.0 + rest.0, 240);
            assert!(!two.has_work());
        }
    }

    #[test]
    fn timestamped_reversal_and_independent_axes_preserve_distance() {
        let t = Instant::now();
        for fluid in [false, true] {
            let mut timeline = Timeline::new(fluid);
            let impulses = [
                event(t, 120, false),
                event(t + Duration::from_millis(6), -120, false),
                event(t + Duration::from_millis(8), -240, true),
            ];
            let first = timeline.frame(&impulses, t + INTERVAL, Options::default());
            let rest = timeline.frame(&[], t + Duration::from_secs(2), Options::default());
            assert_eq!((first.0 + rest.0, first.1 + rest.1), (0, -240));
        }
    }

    #[test]
    fn interpolation_never_silently_clamps_admitted_distance() {
        let t = Instant::now();
        for fluid in [false, true] {
            let mut timeline = Timeline::new(fluid);
            let options = Options { speed: 200, smoothing: 400 };
            let first = Impulse { at: t, horizontal: false, delta: 15360, options };
            let second = Impulse { at: t + Duration::from_millis(1), ..first };
            // Deliberately exceeds the production admission budget to verify
            // that the pure interpolation never discards accepted distance.
            let (v, _) = timeline.frame(&[first, second], t + INTERVAL, options);
            let (tail, _) = timeline.frame(&[], t + Duration::from_secs(3), options);
            assert_eq!(v + tail, 61440);
        }
    }

    #[test]
    fn per_impulse_speed_is_sampled_at_acceptance() {
        let t = Instant::now();
        let mut timeline = Timeline::new(false);
        let mut second = event(t + INTERVAL, 120, false);
        second.options.speed = 200;
        let first = timeline.frame(&[event(t, 120, false), second], t + INTERVAL, Options::default());
        let rest = timeline.frame(&[], t + Duration::from_secs(2), Options::default());
        assert_eq!(first.0 + rest.0, 360);
    }

    #[test]
    fn clock_reversal_never_rewinds_the_timeline() {
        let t = Instant::now();
        let mut timeline = Timeline::new(false);
        let first = timeline.frame(&[event(t, 120, false)], t + INTERVAL, Options::default());
        assert_eq!(timeline.frame(&[], t, Options::default()), (0, 0));
        let rest = timeline.frame(&[], t + Duration::from_secs(2), Options::default());
        assert_eq!(first.0 + rest.0, 120);
    }

    #[test]
    fn dormant_classic_tail_uses_last_observed_duration_and_keeps_distance() {
        let t = Instant::now();
        let initial = Options { speed: 100, smoothing: 80 };
        let changed = Options { speed: 50, smoothing: 40 };
        let mut dormant = Timeline::new(false);
        let mut polled = Timeline::new(false);
        for timeline in [&mut dormant, &mut polled] {
            let first = Impulse { at: t, horizontal: false, delta: 120, options: initial };
            assert_eq!(timeline.frame(&[first], t, initial), (0, 0));
            let total: i32 = (1..=17).map(|tick| {
                timeline.frame(&[], t + Duration::from_millis(tick * 12), initial).0
            }).sum();
            assert_eq!(total, 120);
            assert!(!timeline.has_work());
        }
        // The dormant worker no longer polls sliders every 12 ms. Retain
        // the last observed duration while ageing its subunit tail. A worker
        // that continued polling would observe the new duration at 216 ms.
        assert_eq!(polled.frame(&[], t + Duration::from_millis(216), changed), (0, 0));
        let at = t + Duration::from_millis(228);
        let next = Impulse { at, horizontal: false, delta: 120, options: changed };
        for timeline in [&mut dormant, &mut polled] {
            assert_eq!(timeline.frame(&[next], at, changed), (0, 0));
        }
        let mut totals = (120, 120);
        for ms in [240, 252, 264, 276] {
            let at = t + Duration::from_millis(ms);
            let a = dormant.frame(&[], at, changed).0;
            let b = polled.frame(&[], at, changed).0;
            assert_eq!(a, b);
            totals.0 += a;
            totals.1 += b;
        }
        let at = t + Duration::from_millis(288);
        let a = dormant.frame(&[], at, changed).0;
        let b = polled.frame(&[], at, changed).0;
        // This is an intentional sampling boundary, not a parity claim:
        // a retained subunit can shift one integer unit to a later batch.
        assert_eq!((a, b), (5, 6));
        totals.0 += a + dormant.frame(&[], t + Duration::from_secs(1), changed).0;
        totals.1 += b + polled.frame(&[], t + Duration::from_secs(1), changed).0;
        assert_eq!(totals, (180, 180));
        for timeline in [&dormant, &polled] {
            assert!(!timeline.has_work());
            let (v, h) = timeline.remaining();
            assert!(v.abs() < 1e-9 && h.abs() < 1e-9);
        }
    }

    #[test]
    fn options_round_trip_and_clamp() {
        let options = Options { speed: 173, smoothing: 241 };
        assert_eq!(Options::unpack(options.packed()), options);
        assert_eq!(Options::unpack(Options { speed: 0, smoothing: 999 }.packed()), Options { speed: 50, smoothing: 400 });
    }
}
