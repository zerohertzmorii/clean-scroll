//! One isolated nominal notch, using the production interpolation. No OS
//! calls, sleeps, input injection, allocations or persistent drawing state.
use crate::smoothing::{ClassicTailAxis, FluidAxis};

const MAX_FRAMES: usize = 150; // 1200 ms / 8 ms
pub(crate) struct Preview {
    pub(crate) samples: [i32; MAX_FRAMES],
    pub(crate) frames: usize,
    pub(crate) total: i32,
    pub(crate) first_ms: u32,
    pub(crate) last_ms: u32,
}

pub(crate) fn build(fluid: bool, speed: u32, smoothing: u32, interval: u32) -> Preview {
    let speed = speed.clamp(50, 200);
    let smoothing = smoothing.clamp(40, 400);
    let interval = interval.clamp(8, 24);
    let mut classic = ClassicTailAxis::default();
    let mut short = FluidAxis::default();
    if fluid { short.add(120, speed, smoothing); }
    else { classic.add(120, speed, smoothing); }
    let mut result = Preview { samples: [0; MAX_FRAMES], frames: 0, total: 0, first_ms: 0, last_ms: 0 };
    while result.frames < MAX_FRAMES && if fluid { !short.is_idle() } else { !classic.is_idle() } {
        let delta = if fluid { short.step(f64::from(interval)) }
            else { classic.step(f64::from(interval), smoothing) };
        result.total += delta;
        result.samples[result.frames] = result.total;
        result.frames += 1;
        if delta != 0 {
            let at = result.frames as u32 * interval;
            if result.first_ms == 0 { result.first_ms = at; }
            result.last_ms = at;
        }
    }
    debug_assert!(if fluid { short.is_idle() } else { classic.is_idle() });
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_monotonic_preview_and_distance() {
        for fluid in [false, true] {
            for speed in [50, 75, 100, 101, 150, 200] {
                for smoothing in [40, 80, 160, 240, 400] {
                    for interval in [8, 12, 17, 24] {
                        let p = build(fluid, speed, smoothing, interval);
                        assert_eq!(p.total, (1.2 * f64::from(speed)).round() as i32);
                        assert!(p.frames > 0 && p.frames <= MAX_FRAMES);
                        assert!(p.samples[..p.frames].windows(2).all(|pair| pair[0] <= pair[1]));
                        assert!(p.first_ms >= interval && p.last_ms >= p.first_ms);
                        assert!(p.last_ms <= smoothing * (if fluid { 1 } else { 3 }) + interval);
                    }
                }
            }
        }
    }
    #[test]
    fn classic_default_matches_production_reference() {
        let p = build(false, 100, 160, 12);
        assert_eq!((p.samples[0], p.total, p.frames, p.last_ms), (9,120,34,408));
    }
}
