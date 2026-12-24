//! Shared admission budget and signed distance accounting in 1/100 wheel units.
//! A scaled input is exactly delta * speed_percent in these units.
//! Access is serialized by the short input queue lock, never by Win32 calls.
use std::ops::{Add, Sub};

pub(crate) const CAPACITY: i64 = 30_720 * 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Distance {
    pub(crate) v: i64,
    pub(crate) h: i64,
}

impl Distance {
    pub(crate) const ZERO: Self = Self { v: 0, h: 0 };

    pub(crate) fn axis(horizontal: bool, cents: i64) -> Self {
        if horizontal { Self { v: 0, h: cents } }
        else { Self { v: cents, h: 0 } }
    }

    pub(crate) fn output(v: i32, h: i32) -> Self {
        Self { v: i64::from(v) * 100, h: i64::from(h) * 100 }
    }

    pub(crate) fn residual(v: f64, h: f64) -> Self {
        Self { v: (v * 100.0).round() as i64, h: (h * 100.0).round() as i64 }
    }

    fn abs(self) -> Self { Self { v: self.v.abs(), h: self.h.abs() } }

    fn within(self, limit: i64) -> bool {
        self.v.abs() <= limit && self.h.abs() <= limit
    }
}

impl Add for Distance {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self { v: self.v + rhs.v, h: self.h + rhs.h }
    }
}

impl Sub for Distance {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self { v: self.v - rhs.v, h: self.h - rhs.h }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Settlement {
    pub(crate) inserted: Distance,
    pub(crate) cancelled: Distance,
    // If SendInput returns a partial count, its contract does not identify
    // all successful elements. Keep that batch separate; never replay it.
    pub(crate) uncertain: Distance,
    pub(crate) retained: Distance,
}

pub(crate) struct Budget {
    queued: Distance,
    queued_abs: Distance,
    worker: Distance,
    worker_abs: Distance,
    // Signed totals per axis; positive/negative motion can cancel. These
    // describe insertion into the OS stream, not application displacement.
    accepted: Distance,
    inserted: Distance,
    cancelled: Distance,
    uncertain: Distance,
    fault: Distance,
}

impl Budget {
    pub(crate) const fn new() -> Self {
        Self {
            queued: Distance::ZERO, queued_abs: Distance::ZERO,
            worker: Distance::ZERO, worker_abs: Distance::ZERO,
            accepted: Distance::ZERO, inserted: Distance::ZERO,
            cancelled: Distance::ZERO, uncertain: Distance::ZERO,
            fault: Distance::ZERO,
        }
    }

    pub(crate) fn admit(&mut self, value: Distance) -> bool {
        let abs = value.abs();
        if !(self.worker_abs + self.queued_abs + abs).within(CAPACITY) { return false; }
        self.queued = self.queued + value;
        self.queued_abs = self.queued_abs + abs;
        self.accepted = self.accepted + value;
        true
    }

    pub(crate) fn cancel_queued(&mut self) {
        self.cancelled = self.cancelled + self.queued;
        self.queued = Distance::ZERO;
        self.queued_abs = Distance::ZERO;
    }

    pub(crate) fn drain(&mut self) -> Distance {
        let value = self.queued;
        self.worker = self.worker + value;
        self.worker_abs = self.worker_abs + self.queued_abs;
        self.queued = Distance::ZERO;
        self.queued_abs = Distance::ZERO;
        value
    }

    // Only the worker settles its drained motion, after the OS call, while
    // other admitted events remain in queued. A mismatch is an explicit fault,
    // not silently reclassified as context cancellation.
    pub(crate) fn settle(&mut self, s: Settlement) -> bool {
        let difference = self.worker - s.inserted - s.cancelled - s.uncertain - s.retained;
        self.fault = self.fault + difference;
        self.inserted = self.inserted + s.inserted;
        self.cancelled = self.cancelled + s.cancelled;
        self.uncertain = self.uncertain + s.uncertain;
        self.worker = s.retained;
        self.worker_abs = s.retained.abs();
        // Floating-point interpolation keeps its own fractional carry. The
        // exact signed cent residual is checked at every frame boundary.
        difference == Distance::ZERO
            && (self.worker_abs + self.queued_abs).within(CAPACITY + 100)
    }

    // After both threads have stopped, no more admission/injection can occur.
    // Normal worker shutdown already settles the curve. If it panicked, the
    // unaccounted portion is uncertain rather than assumed not delivered.
    pub(crate) fn stop(&mut self, worker_panicked: bool) {
        self.cancel_queued();
        if worker_panicked { self.uncertain = self.uncertain + self.worker; }
        else { self.cancelled = self.cancelled + self.worker; }
        self.worker = Distance::ZERO;
        self.worker_abs = Distance::ZERO;
    }

    pub(crate) fn diagnostics(&self) -> String {
        let line=|name:&str,d:Distance|format!("{name}: V={} H={}",d.v,d.h);
        [line("Accepted",self.accepted),line("Inserted",self.inserted),
         line("Cancelled",self.cancelled),line("Uncertain",self.uncertain),
         line("Fault",self.fault),line("Queued",self.queued),line("Worker residual",self.worker)].join("\n")
    }

    #[cfg(test)]
    pub(crate) fn balanced(&self) -> bool {
        self.accepted == self.inserted + self.cancelled + self.uncertain
            + self.fault + self.queued + self.worker
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(cents: i64) -> Distance { Distance::axis(false, cents) }

    #[test]
    fn in_flight_reservation_survives_drain_until_settlement() {
        let mut b = Budget::new();
        assert!(b.admit(v(CAPACITY)));
        assert_eq!(b.drain(), v(CAPACITY));
        assert!(!b.admit(v(12000)));
        assert!(b.settle(Settlement { inserted: v(12000), retained: v(CAPACITY - 12000), ..Settlement::default() }));
        assert!(b.admit(v(12000)));
        assert!(b.balanced());
    }

    #[test]
    fn new_gesture_cannot_release_an_unsettled_old_frame() {
        let mut b = Budget::new();
        assert!(b.admit(v(CAPACITY - 12000)));
        b.drain();
        assert!(b.admit(v(12000)));
        b.cancel_queued();
        assert!(!b.admit(v(12001)));
        assert!(b.settle(Settlement { cancelled: v(CAPACITY - 12000), ..Settlement::default() }));
        assert!(b.admit(v(CAPACITY)));
        assert!(b.balanced());
    }

    #[test]
    fn absolute_reservation_counts_reversals_and_axes_are_independent() {
        let mut b = Budget::new();
        assert!(b.admit(v(CAPACITY / 2)));
        assert!(b.admit(v(-CAPACITY / 2)));
        assert!(!b.admit(v(1)));
        assert!(b.admit(Distance::axis(true, CAPACITY)));
        assert_eq!(b.drain(), Distance::axis(true, CAPACITY));
        assert!(b.settle(Settlement { retained: Distance::axis(true, CAPACITY), ..Settlement::default() }));
        assert!(b.admit(v(CAPACITY)));
        assert!(b.balanced());
    }

    #[test]
    fn rounding_context_cancel_and_partial_output_are_separate() {
        let mut b = Budget::new();
        b.admit(v(12360));
        b.drain();
        assert!(b.settle(Settlement { inserted: v(12300), retained: v(60), ..Settlement::default() }));
        b.admit(v(-12000));
        b.drain();
        assert!(b.settle(Settlement { cancelled: v(60), uncertain: v(-12000), ..Settlement::default() }));
        assert_eq!(b.inserted, v(12300));
        assert_eq!(b.cancelled, v(60));
        assert_eq!(b.uncertain, v(-12000));
        assert!(b.balanced());
    }

    #[test]
    fn mismatch_is_detected_and_not_reported_as_intentional_cancellation() {
        let mut b = Budget::new();
        b.admit(v(12000));
        b.drain();
        assert!(!b.settle(Settlement { inserted: v(10000), ..Settlement::default() }));
        assert_eq!(b.fault, v(2000));
        assert_eq!(b.cancelled, Distance::ZERO);
        assert!(b.balanced());
    }

    #[test]
    fn shutdown_accounts_for_pending_and_worker_motion() {
        let mut b = Budget::new();
        b.admit(v(12000));
        b.drain();
        b.admit(v(-3000));
        b.stop(false);
        assert_eq!(b.cancelled, v(9000));
        assert_eq!(b.worker, Distance::ZERO);
        assert_eq!(b.queued, Distance::ZERO);
        assert!(b.balanced());
    }
}
