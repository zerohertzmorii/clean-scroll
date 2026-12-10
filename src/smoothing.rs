//! Small, deterministic scroll interpolation; independent of Windows APIs.

// With no new impulse, carry moves monotonically from its current value to
// carry + remaining. If both endpoints lie strictly inside the zero-rounding
// interval, no later step (including Fluid's final rounding) can emit a unit.
// Keep a small margin around half-unit ties instead of relying on floating
// point cancellation at the boundary. Do not fold remaining into carry: a
// later impulse may arrive before the nominal curve expires.
fn silent_tail(remaining: f64, carry: f64) -> bool {
    const LIMIT: f64 = 0.5 - 1e-9;
    carry.abs() < LIMIT && (carry + remaining).abs() < LIMIT
}

/// Finite Classic curve with the same initial slope as the old exponential.
#[derive(Default)]
pub struct ClassicTailAxis {
    remaining: f64,
    carry: f64,
    time_left_ms: f64,
    duration_ms: f64,
}

impl ClassicTailAxis {
    pub fn add(&mut self, delta: i32, speed_percent: u32, smoothing_ms: u32) {
        if delta == 0 { return; }
        let scaled = f64::from(delta) * f64::from(speed_percent) / 100.0;
        // Capacity is enforced before the hook accepts an impulse.
        self.remaining += scaled;
        self.duration_ms = f64::from(smoothing_ms.max(1)) * 3.0;
        self.time_left_ms = if self.remaining == 0.0 { 0.0 } else { self.duration_ms };
    }

    pub fn is_idle(&self) -> bool {
        self.time_left_ms <= 0.0 || silent_tail(self.remaining, self.carry)
    }

    pub(crate) fn remaining_distance(&self) -> f64 { self.remaining + self.carry }

    pub fn step(&mut self, elapsed_ms: f64, smoothing_ms: u32) -> i32 {
        // A silent tail needs no timer, but must still age lazily when the
        // timeline advances before adding another impulse.
        if elapsed_ms <= 0.0 || self.time_left_ms <= 0.0 { return 0; }
        let duration = f64::from(smoothing_ms.max(1)) * 3.0;
        if duration != self.duration_ms {
            self.time_left_ms *= duration / self.duration_ms;
            self.duration_ms = duration;
        }
        let next_time = (self.time_left_ms - elapsed_ms).max(0.0);
        let ratio = next_time / self.time_left_ms;
        let next_remaining = self.remaining * ratio * ratio * ratio;
        self.carry += self.remaining - next_remaining;
        self.remaining = next_remaining;
        self.time_left_ms = next_time;
        let output = self.carry.round() as i32;
        self.carry -= f64::from(output);
        output
    }
}

/// Experimental finite-duration ease-out. Fractions are retained until they
/// can be emitted as integer wheel deltas, including the final rounded tail.
#[derive(Default)]
pub struct FluidAxis {
    remaining: f64,
    carry: f64,
    time_left_ms: f64,
}

impl FluidAxis {
    pub fn add(&mut self, delta: i32, speed_percent: u32, smoothing_ms: u32) {
        if delta == 0 { return; }
        let scaled = f64::from(delta) * f64::from(speed_percent) / 100.0;
        // Capacity is enforced before the hook accepts an impulse.
        self.remaining += scaled;
        self.time_left_ms = if self.remaining == 0.0 {
            0.0
        } else {
            f64::from(smoothing_ms.max(1))
        };
    }

    pub fn is_idle(&self) -> bool {
        self.time_left_ms <= 0.0 || silent_tail(self.remaining, self.carry)
    }

    pub(crate) fn remaining_distance(&self) -> f64 { self.remaining + self.carry }

    pub fn step(&mut self, elapsed_ms: f64) -> i32 {
        if elapsed_ms <= 0.0 || self.time_left_ms <= 0.0 { return 0; }
        if self.remaining == 0.0 {
            let output = self.carry.round() as i32;
            self.carry -= f64::from(output);
            self.time_left_ms = 0.0;
            return output;
        }
        let next_time = (self.time_left_ms - elapsed_ms).max(0.0);
        let ratio = next_time / self.time_left_ms;
        let next_remaining = self.remaining * ratio * ratio * ratio;
        self.carry += self.remaining - next_remaining;
        self.remaining = next_remaining;
        self.time_left_ms = next_time;
        let mut output = self.carry.trunc() as i32;
        self.carry -= f64::from(output);
        // Becoming silent is not expiry: preserve the curve and fraction
        // until their original deadline or a later impulse advances them.
        if self.time_left_ms <= 0.0 {
            let tail = self.carry.round() as i32;
            output += tail;
            self.carry -= f64::from(tail);
            self.remaining = 0.0;
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::{ClassicTailAxis, FluidAxis};

    #[test]
    fn classic_tail_preserves_scaled_distance_across_gestures() {
        for speed in 50..=200 {
            for delta in [120, -120] {
                let mut axis = ClassicTailAxis::default();
                let mut total = 0;
                for _ in 0..5 {
                    axis.add(delta, speed, 160);
                    for _ in 0..500 {
                        if axis.is_idle() { break; }
                        let step = axis.step(12.0, 160);
                        assert!(step == 0 || step.signum() == delta.signum());
                        total += step;
                    }
                    assert!(axis.is_idle());
                }
                let expected = (f64::from(delta) * f64::from(speed) * 5.0 / 100.0).round() as i32;
                assert_eq!(total, expected, "delta={delta}, speed={speed}");
            }
        }
    }

    #[test]
    fn classic_tail_handles_reversal_and_variable_elapsed_time() {
        let mut axis = ClassicTailAxis::default();
        axis.add(120, 100, 160);
        assert_eq!(axis.step(0.0, 160), 0);
        let first = axis.step(19.0, 160);
        axis.add(-120, 100, 160);
        let mut total = first;
        for elapsed in [3.0, 11.0, 40.0, 7.0, 1000.0] { total += axis.step(elapsed, 160); }
        assert_eq!(total, 0);
        assert!(axis.is_idle());
    }

    #[test]
    fn classic_tail_stops_scheduling_after_its_last_possible_output() {
        let mut axis = ClassicTailAxis::default();
        axis.add(120, 100, 160);
        let mut total = axis.step(12.0, 160);
        assert_eq!(total, 9);
        let mut ticks = 1;
        while !axis.is_idle() && ticks < 40 {
            total += axis.step(12.0, 160);
            ticks += 1;
        }
        assert_eq!((total, ticks), (120, 34));
        assert!(axis.is_idle());
        // Six further 12-ms steps to the nominal 480-ms deadline have no
        // output. The optimization skips their scheduling, not their data.
        assert!(axis.time_left_ms > 0.0);
        assert_eq!(axis.step(72.0, 160), 0);
        assert_eq!(axis.time_left_ms, 0.0);
    }

    #[test]
    fn zero_steps_and_half_unit_ties_must_not_end_a_curve_early() {
        for delta in [1, -1] {
            let mut classic = ClassicTailAxis::default();
            let mut fluid = FluidAxis::default();
            classic.add(delta, 50, 160);
            fluid.add(delta, 50, 160);
            assert!(!classic.is_idle());
            assert!(!fluid.is_idle());
            assert_eq!(classic.step(12.0, 160), 0);
            assert_eq!(fluid.step(12.0), 0);
            assert!(!classic.is_idle());
            assert!(!fluid.is_idle());
            // Both profiles still owe a final rounded unit after the zero.
            assert_eq!(classic.step(1000.0, 160), delta);
            assert_eq!(fluid.step(1000.0), delta);
            assert!(classic.is_idle());
            assert!(fluid.is_idle());
        }
    }

    #[test]
    fn classic_silent_tail_ages_before_a_later_impulse() {
        for sign in [1, -1] {
            for gap in [0.0, 6.0, 12.0, 47.0, 1000.0] {
                for delta in [120, -120, 1, -1] {
                    for speed in [50, 103, 200] {
                        let mut lazy = ClassicTailAxis::default();
                        let mut stepped = ClassicTailAxis::default();
                        for axis in [&mut lazy, &mut stepped] {
                            axis.add(sign * 120, 100, 160);
                            for _ in 0..34 { axis.step(12.0, 160); }
                            assert!(axis.is_idle());
                            assert!(axis.time_left_ms > 0.0);
                        }
                        assert_eq!(lazy.step(gap, 160), 0);
                        let mut left = gap;
                        while left > 0.0 {
                            let elapsed = left.min(12.0);
                            assert_eq!(stepped.step(elapsed, 160), 0);
                            left -= elapsed;
                        }
                        lazy.add(delta, speed, 160);
                        stepped.add(delta, speed, 160);
                        // Compare lazy ageing with uninterrupted ticks, even
                        // when the next input precedes the old curve's end.
                        for elapsed in [1.0, 6.0, 12.0, 17.0, 2000.0] {
                            assert_eq!(lazy.step(elapsed, 160), stepped.step(elapsed, 160));
                            assert!((lazy.remaining_distance() - stepped.remaining_distance()).abs() < 1e-9);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn fluid_silent_fraction_ages_before_a_later_impulse() {
        for sign in [1, -1] {
            for gap in [0.0, 6.0, 12.0, 47.0, 1000.0] {
                for delta in [120, -120, 1, -1] {
                    for speed in [50, 103, 200] {
                        let mut lazy = FluidAxis::default();
                        let mut stepped = FluidAxis::default();
                        for axis in [&mut lazy, &mut stepped] {
                            axis.add(sign * 120, 101, 160);
                            let sum: i32 = (0..12).map(|_| axis.step(12.0)).sum();
                            assert_eq!(sum, sign * 121);
                            assert!(axis.is_idle());
                            assert!(axis.time_left_ms > 0.0);
                            assert!((axis.remaining_distance() - f64::from(sign) * 0.2).abs() < 1e-9);
                        }
                        assert_eq!(lazy.step(gap), 0);
                        let mut left = gap;
                        while left > 0.0 {
                            let elapsed = left.min(12.0);
                            assert_eq!(stepped.step(elapsed), 0);
                            left -= elapsed;
                        }
                        lazy.add(delta, speed, 160);
                        stepped.add(delta, speed, 160);
                        for elapsed in [1.0, 6.0, 12.0, 17.0, 2000.0] {
                            assert_eq!(lazy.step(elapsed), stepped.step(elapsed));
                            assert!((lazy.remaining_distance() - stepped.remaining_distance()).abs() < 1e-9);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn classic_tail_applies_duration_changes_during_motion() {
        let mut unchanged = ClassicTailAxis::default();
        let mut slower = ClassicTailAxis::default();
        unchanged.add(120, 100, 160);
        slower.add(120, 100, 160);
        assert_eq!(unchanged.step(12.0, 160), slower.step(12.0, 160));
        assert!(slower.step(12.0, 320) < unchanged.step(12.0, 160));
    }

    #[test]
    fn classic_tail_preserves_carry_after_idle_and_opposing_input() {
        for (delta, expected) in [(120, 1_236), (-120, -1_236)] {
            let mut axis = ClassicTailAxis::default();
            let mut total = 0;
            for _ in 0..10 {
                axis.add(delta, 103, 160);
                while !axis.is_idle() { total += axis.step(12.0, 160); }
                assert_eq!(axis.step(12.0, 160), 0);
                axis.add(120, 100, 160);
                axis.add(-120, 100, 160);
                assert!(axis.is_idle());
            }
            assert_eq!(total, expected);
        }
    }

    #[test]
    fn cancellation_distance_includes_unemitted_rounding_remainder() {
        for delta in [120, -120] {
            let mut classic = ClassicTailAxis::default();
            let mut fluid = FluidAxis::default();
            classic.add(delta, 103, 160);
            fluid.add(delta, 103, 160);
            let classic_sent = classic.step(12.0, 160);
            let fluid_sent = fluid.step(12.0);
            let total = f64::from(delta) * 1.03;
            assert!((f64::from(classic_sent) + classic.remaining_distance() - total).abs() < 1e-9);
            assert!((f64::from(fluid_sent) + fluid.remaining_distance() - total).abs() < 1e-9);
        }
    }

    #[test]
    fn fluid_completes_and_preserves_both_directions() {
        for delta in [120, -120] {
            let mut axis = FluidAxis::default();
            axis.add(delta, 100, 160);
            let mut sum = 0;
            for _ in 0..19 { sum += axis.step(8.0); assert!(!axis.is_idle()); }
            sum += axis.step(8.0);
            assert_eq!(sum, delta);
            assert!(axis.is_idle());
            assert_eq!(axis.step(8.0), 0);
        }
    }

    #[test]
    fn fluid_preserves_fraction_and_opposing_input() {
        let mut axis = FluidAxis::default();
        axis.add(120, 150, 160);
        let first = axis.step(37.0);
        axis.add(-120, 150, 160);
        let rest: i32 = (0..20).map(|_| axis.step(8.0)).sum();
        assert_eq!(first + rest, 0);
        assert!(axis.is_idle());
    }

    #[test]
    fn fluid_zero_delta_does_not_restart_and_no_time_emits_nothing() {
        let mut axis = FluidAxis::default();
        axis.add(120, 100, 80);
        assert_eq!(axis.step(0.0), 0);
        let first = axis.step(40.0);
        axis.add(0, 100, 400);
        let second = axis.step(40.0);
        assert_eq!(first + second, 120);
        assert!(axis.is_idle());
    }

    #[test]
    fn fluid_matches_total_across_variable_intervals() {
        let mut axis = FluidAxis::default();
        axis.add(121, 75, 160);
        let total: i32 = [3.0, 11.0, 1.0, 17.0, 28.0, 100.0]
            .into_iter().map(|ms| axis.step(ms)).sum();
        assert_eq!(total, 91);
        assert!(axis.is_idle());
    }

    #[test]
    fn fluid_preserves_scaled_steps_across_supported_speeds() {
        for speed in 50..=200 {
            for delta in [120, -120] {
                let mut axis = FluidAxis::default();
                axis.add(delta, speed, 160);
                let sum: i32 = (0..20).map(|_| axis.step(8.0)).sum();
                let expected = (f64::from(delta) * f64::from(speed) / 100.0).round() as i32;
                assert_eq!(sum, expected, "delta={delta}, speed={speed}");
                assert!(axis.is_idle());
            }
        }
    }

    #[test]
    fn fluid_finishes_small_fractional_input() {
        for (delta, expected) in [(1, 1), (-1, -1)] {
            let mut axis = FluidAxis::default();
            axis.add(delta, 50, 160);
            let sum: i32 = (0..20).map(|_| axis.step(8.0)).sum();
            assert_eq!(sum, expected);
            assert!(axis.is_idle());
        }
    }

    #[test]
    fn fluid_preserves_rounding_carry_across_gestures() {
        for (delta, expected) in [(120, 1_236), (-120, -1_236)] {
            let mut axis = FluidAxis::default();
            let mut total = 0;
            for _ in 0..10 {
                axis.add(delta, 103, 160);
                while !axis.is_idle() { total += axis.step(8.0); }
                assert_eq!(axis.step(8.0), 0);
            }
            assert_eq!(total, expected);
        }
    }

    #[test]
    fn fluid_opposing_input_leaves_fractional_carry_idle() {
        let mut axis = FluidAxis::default();
        axis.add(120, 103, 160);
        while !axis.is_idle() { axis.step(8.0); }
        axis.add(120, 100, 160);
        axis.add(-120, 100, 160);
        assert!(axis.is_idle());
        assert_eq!(axis.step(8.0), 0);
    }

    #[test]
    fn fluid_opposing_unprocessed_steps_do_not_keep_timer_awake() {
        let mut axis = FluidAxis::default();
        axis.add(120, 100, 160);
        axis.add(-120, 100, 160);
        assert!(axis.is_idle());
        assert_eq!(axis.step(8.0), 0);
    }
}
