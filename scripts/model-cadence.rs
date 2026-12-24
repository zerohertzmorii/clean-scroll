//! Nominal model-only comparison, independent of OS scheduling and hardware.
//! All samples come from the same functions used by the settings preview.
#![allow(dead_code)]
#[path = "../src/smoothing.rs"]
mod smoothing;
#[path = "../src/curve_preview.rs"]
mod curve_preview;

fn main() {
    println!("profile,speed,smoothing_ms,interval_ms,frames,first_output_ms,last_output_ms,half_ms,ninety_ms,total");
    for fluid in [false,true] {
        for speed in [50,75,100,150,200] {
            for smoothing in [40,80,160,240,400] {
                for interval in [8,12,17,24] {
                    let p = curve_preview::build(fluid,speed,smoothing,interval);
                    let threshold = |percent: i32| {
                        p.samples[..p.frames].iter().position(|v| *v * 100 >= p.total * percent)
                            .map(|index| (index as u32 + 1) * interval).unwrap_or(0)
                    };
                    println!("{},{speed},{smoothing},{interval},{},{},{},{},{},{}",
                        if fluid {"Fluid"} else {"Classic"}, p.frames, p.first_ms, p.last_ms,
                        threshold(50),threshold(90),p.total);
                }
            }
        }
    }
}
