//! Compile and test production platform-independent modules on Linux or Windows.
//! This does not install a hook, run an installer or emulate Win32.
#![allow(dead_code)]
#[path = "../src/app_events.rs"]
mod app_events;
#[path = "../src/smoothing.rs"]
mod smoothing;
#[path = "../src/scroll_budget.rs"]
mod scroll_budget;
#[path = "../src/scroll_timing.rs"]
mod scroll_timing;
#[path = "../src/scroll_context.rs"]
mod scroll_context;
#[path = "../src/session_gate.rs"]
mod session_gate;
#[path = "../src/curve_preview.rs"]
mod curve_preview;

#[path = "../src/app_rules.rs"]
mod app_rules;
