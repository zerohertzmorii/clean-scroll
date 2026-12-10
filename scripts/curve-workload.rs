//! Deterministic production-curve workload. No hook, GUI, input injection or
//! sleeps. Compile this same harness against each pinned source revision.
//! Frame counts describe model work, not Windows CPU, latency or wakeups.
#[path = "../src/smoothing.rs"]
mod smoothing;
use smoothing::{ClassicTailAxis, FluidAxis};

fn main() {
    println!("profile,delta,speed,smoothing_ms,step_ms,frames,output_frames,output,remaining");
    for fluid in [false, true] {
        for delta in [120, -120, 1, -1] {
            for speed in [50, 100, 101, 103, 200] {
                for smoothing in [40, 160, 400] {
                    for step in [8, 12, 17] {
                        let mut classic = ClassicTailAxis::default();
                        let mut ease = FluidAxis::default();
                        if fluid { ease.add(delta, speed, smoothing); }
                        else { classic.add(delta, speed, smoothing); }
                        let mut frames = 0;
                        let mut output_frames = 0;
                        let mut output = 0;
                        while if fluid { !ease.is_idle() } else { !classic.is_idle() } {
                            let next = if fluid { ease.step(f64::from(step)) }
                                else { classic.step(f64::from(step), smoothing) };
                            frames += 1;
                            assert!(frames < 1000, "curve did not finish");
                            output_frames += u32::from(next != 0);
                            output += next;
                        }
                        let remaining = if fluid { ease.remaining_distance() } else { classic.remaining_distance() };
                        let accepted = f64::from(delta) * f64::from(speed) / 100.0;
                        assert!((accepted - f64::from(output) - remaining).abs() < 1e-8, "distance changed");
                        assert!(remaining.abs() <= 0.500_000_001, "unemitted integer output");
                        println!("{},{delta},{speed},{smoothing},{step},{frames},{output_frames},{output},{remaining:.10}",
                            if fluid { "Fluid" } else { "Classic" });
                    }
                }
            }
        }
    }
}
