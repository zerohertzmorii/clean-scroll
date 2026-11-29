//! Opt-in global mouse-wheel hook. Injected events are never intercepted again.

use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, LPARAM, LRESULT, WPARAM, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateWaitableTimerExW, GetCurrentThreadId, SetEvent, SetWaitableTimer,
    WaitForMultipleObjects, WaitForSingleObject, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE,
    TIMER_ALL_ACCESS,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_WHEEL, MOUSEINPUT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT,
    HHOOK, MWMO_INPUTAVAILABLE, PM_NOREMOVE, PM_REMOVE, QS_ALLINPUT, WH_MOUSE_LL, WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_QUIT, WM_USER,
};

use crate::smoothing::{ClassicTailAxis, FluidAxis};

const MAX_QUEUED_DELTA: i32 = 15_360;
const ANIMATION_INTERVAL_MS: u32 = 12;
// Fallback bound for a lost wake or quit signal, so a failed SetEvent or
// PostThreadMessageW cannot block shutdown forever. Longer than strictly
// needed on purpose: every idle poll costs a timer wakeup. A normal shutdown
// still returns immediately because the signals usually succeed.
const SAFETY_WAIT_MS: u32 = 5000;
static ACTIVE: AtomicBool = AtomicBool::new(false);
static HOOK_RUNNING: AtomicBool = AtomicBool::new(false);
static HOOK_THREAD_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static SEND_FAILED: AtomicBool = AtomicBool::new(false);
static WAKE_FAILED: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
static HOOK_REMOVED: AtomicBool = AtomicBool::new(false);
static PENDING_VERTICAL: AtomicI32 = AtomicI32::new(0);
static PENDING_HORIZONTAL: AtomicI32 = AtomicI32::new(0);
static SPEED_PERCENT: AtomicU32 = AtomicU32::new(100);
static SMOOTHING_MS: AtomicU32 = AtomicU32::new(160);
static WAKE_HANDLE: AtomicIsize = AtomicIsize::new(0);
static PASS_SMALL_DELTAS: AtomicBool = AtomicBool::new(true);
#[cfg(test)]
static ANIMATION_ITERATIONS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

pub struct WheelHook {
    thread_id: u32,
    hook_thread: Option<JoinHandle<()>>,
    animation_thread: Option<JoinHandle<()>>,
    wake_event: Arc<WakeEvent>,
    hook_stop: Arc<AtomicBool>,
}

fn os_error(context: &str, error: &std::io::Error) -> String {
    match error.raw_os_error() {
        Some(code) => format!("{context} (OS error {code})."),
        None => format!("{context}."),
    }
}

impl WheelHook {
    pub fn start(speed_percent: u32, smoothing_ms: u32, fluid: bool) -> Result<Self, String> {
        if ACTIVE.load(Ordering::Acquire) {
            return Err("Smoothing is already active.".to_owned());
        }

        // Keep retries from overlapping an earlier installation that timed out.
        let reservation = HookThreadReservation::acquire(&HOOK_THREAD_IN_FLIGHT)
            .ok_or_else(|| "A previous hook thread is still stopping.".to_owned())?;

        Self::set_options(speed_percent, smoothing_ms);
        SEND_FAILED.store(false, Ordering::Release);
        WAKE_FAILED.store(false, Ordering::Release);
        #[cfg(test)]
        HOOK_REMOVED.store(false, Ordering::Release);
        PENDING_VERTICAL.store(0, Ordering::Release);
        PENDING_HORIZONTAL.store(0, Ordering::Release);

        let wake_event = Arc::new(WakeEvent::new()?);
        WAKE_HANDLE.store(wake_event.handle(), Ordering::Release);

        // A rendezvous lets a timed-out receiver disconnect the sender even if
        // the hook finishes installing at the edge of the timeout.
        let (ready_tx, ready_rx) = mpsc::sync_channel(0);
        let hook_stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&hook_stop);
        let hook_thread = match thread::Builder::new()
            .name("clean-scroll-hook".to_owned())
            .spawn(move || {
                let _reservation = reservation;
                // Create the thread's message queue before reporting its id.
                let mut message = MSG::default();
                unsafe {
                    PeekMessageW(&mut message, null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
                }

                let module = unsafe { GetModuleHandleW(std::ptr::null()) };
                if module.is_null() {
                    let _ = ready_tx.send(Err(os_error(
                        "Could not find the program module", &std::io::Error::last_os_error()
                    )));
                    return;
                }
                let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), module, 0) };
                if hook.is_null() {
                    let _ = ready_tx.send(Err(os_error(
                        "Could not install the mouse hook", &std::io::Error::last_os_error()
                    )));
                    return;
                }

                HOOK_RUNNING.store(true, Ordering::Release);
                let _installed_hook = InstalledHook(hook);

                let thread_id = unsafe { GetCurrentThreadId() };
                if ready_tx.send(Ok(thread_id)).is_err() {
                    return;
                }
                hook_message_loop(&thread_stop);
            }) {
            Ok(thread) => thread,
            Err(err) => {
                WAKE_HANDLE.store(0, Ordering::Release);
                return Err(os_error("Could not create the mouse hook thread", &err));
            }
        };

        let thread_id = match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(id)) => id,
            Ok(Err(message)) => {
                let _ = hook_thread.join();
                WAKE_HANDLE.store(0, Ordering::Release);
                return Err(message);
            }
            Err(_) => {
                // The hook thread sees the closed ready channel and stops.
                WAKE_HANDLE.store(0, Ordering::Release);
                return Err("The mouse hook did not start in time.".to_owned());
            }
        };

        let animation_wake = Arc::clone(&wake_event);
        let (start_tx, start_rx) = mpsc::sync_channel::<()>(0);
        let animation_thread = match thread::Builder::new()
            .name("clean-scroll-animation".to_owned())
            .spawn(move || {
                if start_rx.recv().is_ok() {
                    animate(animation_wake, fluid);
                }
            })
        {
            Ok(thread) => thread,
            Err(err) => {
                hook_stop.store(true, Ordering::Release);
                unsafe { PostThreadMessageW(thread_id, WM_QUIT, 0, 0) };
                let _ = hook_thread.join();
                WAKE_HANDLE.store(0, Ordering::Release);
                return Err(os_error("Could not create the scroll thread", &err));
            }
        };

        ACTIVE.store(true, Ordering::Release);
        if !HOOK_RUNNING.load(Ordering::Acquire) {
            ACTIVE.store(false, Ordering::Release);
            drop(start_tx);
            let _ = animation_thread.join();
            let _ = hook_thread.join();
            WAKE_HANDLE.store(0, Ordering::Release);
            return Err("The mouse hook stopped during startup.".to_owned());
        }
        if start_tx.send(()).is_err() {
            ACTIVE.store(false, Ordering::Release);
            hook_stop.store(true, Ordering::Release);
            unsafe { PostThreadMessageW(thread_id, WM_QUIT, 0, 0) };
            let _ = animation_thread.join();
            let _ = hook_thread.join();
            WAKE_HANDLE.store(0, Ordering::Release);
            return Err("Could not start the scroll thread.".to_owned());
        }

        Ok(Self {
            thread_id,
            hook_thread: Some(hook_thread),
            animation_thread: Some(animation_thread),
            wake_event,
            hook_stop,
        })
    }

    pub fn set_options(speed_percent: u32, smoothing_ms: u32) {
        SPEED_PERCENT.store(speed_percent.clamp(50, 200), Ordering::Release);
        SMOOTHING_MS.store(smoothing_ms.clamp(40, 400), Ordering::Release);
    }

    pub fn set_pass_small_deltas(enabled: bool) {
        PASS_SMALL_DELTAS.store(enabled, Ordering::Release);
    }

    pub fn is_active(&self) -> bool {
        ACTIVE.load(Ordering::Acquire) && HOOK_RUNNING.load(Ordering::Acquire)
    }

    pub fn send_failed(&self) -> bool {
        SEND_FAILED.load(Ordering::Acquire)
    }

    pub fn wake_failed(&self) -> bool {
        WAKE_FAILED.load(Ordering::Acquire)
    }
}

struct InstalledHook(HHOOK);

struct HookThreadReservation<'a>(&'a AtomicBool);

impl<'a> HookThreadReservation<'a> {
    fn acquire(flag: &'a AtomicBool) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self(flag))
    }
}

impl Drop for HookThreadReservation<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Drop for InstalledHook {
    fn drop(&mut self) {
        HOOK_RUNNING.store(false, Ordering::Release);
        ACTIVE.store(false, Ordering::Release);
        let removed = unsafe { UnhookWindowsHookEx(self.0) } != 0;
        #[cfg(test)]
        HOOK_REMOVED.store(removed, Ordering::Release);
        #[cfg(not(test))]
        let _ = removed;
    }
}

impl Drop for WheelHook {
    fn drop(&mut self) {
        // Stop suppressing original events before shutting down either thread.
        ACTIVE.store(false, Ordering::Release);
        self.wake_event.set();
        self.hook_stop.store(true, Ordering::Release);
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        if let Some(thread) = self.animation_thread.take() {
            let _ = thread.join();
        }
        if let Some(thread) = self.hook_thread.take() {
            let _ = thread.join();
        }
        WAKE_HANDLE.store(0, Ordering::Release);
        PENDING_VERTICAL.store(0, Ordering::Release);
        PENDING_HORIZONTAL.store(0, Ordering::Release);
    }
}

/// Auto-reset event used to wake the animation thread only when there is work.
struct WakeEvent {
    handle: isize,
}

#[derive(Debug, PartialEq, Eq)]
enum WakeResult {
    Signaled,
    Timeout,
    Failed,
}

impl WakeEvent {
    fn new() -> Result<Self, String> {
        let handle = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if handle.is_null() {
            Err(os_error("Could not create the wake event", &std::io::Error::last_os_error()))
        } else {
            Ok(Self {
                handle: handle as isize,
            })
        }
    }

    fn handle(&self) -> isize {
        self.handle
    }

    fn set(&self) -> bool {
        unsafe { SetEvent(self.handle as _) != 0 }
    }

    fn wait(&self, timeout_ms: u32) -> WakeResult {
        match unsafe { WaitForSingleObject(self.handle as _, timeout_ms) } {
            WAIT_OBJECT_0 => WakeResult::Signaled,
            WAIT_TIMEOUT => WakeResult::Timeout,
            _ => WakeResult::Failed,
        }
    }
}

impl Drop for WakeEvent {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.handle as _);
        }
    }
}

/// High-resolution one-shot timer for the 12 ms animation cadence.
///
/// `WaitForSingleObject` timeouts follow the roughly 15.6 ms system tick, which
/// would halve the injection rate. A high-resolution waitable timer keeps the
/// rate near 83 Hz without raising the global timer resolution.
struct HighResTimer {
    handle: isize,
}

impl HighResTimer {
    fn new() -> Result<Self, String> {
        let handle = unsafe {
            CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        };
        if handle.is_null() {
            Err(os_error("Could not create a high-resolution timer", &std::io::Error::last_os_error()))
        } else {
            Ok(Self {
                handle: handle as isize,
            })
        }
    }

    fn arm(&self, timeout_ms: u32) -> bool {
        // Negative values are relative; the unit is 100 ns.
        let due_time = -i64::from(timeout_ms) * 10_000;
        unsafe {
            SetWaitableTimer(
                self.handle as _,
                &due_time,
                0,
                None,
                std::ptr::null(),
                0,
            ) != 0
        }
    }
}

impl Drop for HighResTimer {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.handle as _);
        }
    }
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == 0 && lparam != 0 && ACTIVE.load(Ordering::Acquire) {
        let event = &*(lparam as *const MSLLHOOKSTRUCT);
        let queue = match wparam as u32 {
            WM_MOUSEWHEEL => Some(&PENDING_VERTICAL),
            WM_MOUSEHWHEEL => Some(&PENDING_HORIZONTAL),
            _ => None,
        };
        if event.flags & LLMHF_INJECTED == 0 {
            if let Some(queue) = queue {
                let delta = (event.mouseData >> 16) as u16 as i16 as i32;
                if delta != 0 {
                    if pass_through_delta(delta, PASS_SMALL_DELTAS.load(Ordering::Acquire)) {
                        // This is a delta heuristic, not device identification.
                        return CallNextHookEx(null_mut(), code, wparam, lparam);
                    }
                    if enqueue_and_wake(queue, delta, &ACTIVE, &WAKE_FAILED, || {
                        let handle = WAKE_HANDLE.load(Ordering::Acquire);
                        handle != 0 && SetEvent(handle as _) != 0
                    }) {
                        return 1;
                    }
                }
            }
        }
    }
    CallNextHookEx(null_mut(), code, wparam, lparam)
}

fn mark_wake_failure(active: &AtomicBool, failed: &AtomicBool) {
    failed.store(true, Ordering::Release);
    active.store(false, Ordering::Release);
}

fn hook_message_loop(stop: &AtomicBool) {
    let mut message = MSG::default();
    'hook: while !stop.load(Ordering::Acquire) {
        let result = unsafe { MsgWaitForMultipleObjectsEx(0, std::ptr::null(), SAFETY_WAIT_MS, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        if result == WAIT_FAILED { break; }
        while unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if message.message == WM_QUIT || stop.load(Ordering::Acquire) { break 'hook; }
            unsafe { TranslateMessage(&message); DispatchMessageW(&message); }
        }
    }
}

fn enqueue_and_wake(queue: &AtomicI32, delta: i32, active: &AtomicBool, failed: &AtomicBool, signal: impl FnOnce() -> bool) -> bool {
    if !queue_delta(queue, delta) { return false; }
    if !signal() { mark_wake_failure(active, failed); }
    // The event was accepted into the queue, even if signaling failed. It may
    // already have been consumed, so never pass this same event through too.
    true
}

/// Optional conservative heuristic; a delta does not identify its device.
fn pass_through_delta(delta: i32, enabled: bool) -> bool {
    enabled && delta % 120 != 0
}

fn queue_delta(queue: &AtomicI32, delta: i32) -> bool {
    queue
        .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
            current
                .checked_add(delta)
                .filter(|next| (-MAX_QUEUED_DELTA..=MAX_QUEUED_DELTA).contains(next))
        })
        .is_ok()
}

enum Axis {
    Classic(ClassicTailAxis),
    Fluid(FluidAxis),
}

impl Axis {
    fn new(fluid: bool) -> Self {
        if fluid { Self::Fluid(FluidAxis::default()) }
        else { Self::Classic(ClassicTailAxis::default()) }
    }

    fn add(&mut self, delta: i32, speed: u32, smoothing: u32) {
        match self {
            Self::Classic(axis) => axis.add(delta, speed, smoothing),
            Self::Fluid(axis) => axis.add(delta, speed, smoothing),
        }
    }

    fn step(&mut self, elapsed: f64, smoothing: u32) -> i32 {
        match self {
            Self::Classic(axis) => axis.step(elapsed, smoothing),
            Self::Fluid(axis) => axis.step(elapsed),
        }
    }

    fn is_idle(&self) -> bool {
        match self {
            Self::Classic(axis) => axis.is_idle(),
            Self::Fluid(axis) => axis.is_idle(),
        }
    }
}

fn animate(wake_event: Arc<WakeEvent>, fluid: bool) {
    struct StopOnDrop;
    impl Drop for StopOnDrop {
        fn drop(&mut self) {
            ACTIVE.store(false, Ordering::Release);
        }
    }
    let _stop_on_drop = StopOnDrop;
    let mut vertical = Axis::new(fluid);
    let mut horizontal = Axis::new(fluid);
    let mut previous = Instant::now();
    let timer = HighResTimer::new();
    while ACTIVE.load(Ordering::Acquire) {
        #[cfg(test)]
        ANIMATION_ITERATIONS.fetch_add(1, Ordering::Relaxed);

        let now = Instant::now();
        let elapsed_ms = now.duration_since(previous).as_secs_f64() * 1000.0;
        previous = now;

        let speed = SPEED_PERCENT.load(Ordering::Acquire);
        let smoothing = SMOOTHING_MS.load(Ordering::Acquire);
        vertical.add(PENDING_VERTICAL.swap(0, Ordering::AcqRel), speed, smoothing);
        horizontal.add(PENDING_HORIZONTAL.swap(0, Ordering::AcqRel), speed, smoothing);

        let vertical_step = vertical.step(elapsed_ms, smoothing);
        let horizontal_step = horizontal.step(elapsed_ms, smoothing);
        if (vertical_step != 0 && !send_wheel(vertical_step, false))
            || (horizontal_step != 0 && !send_wheel(horizontal_step, true))
        {
            // Fail open: subsequent physical wheel events pass through normally.
            SEND_FAILED.store(true, Ordering::Release);
            ACTIVE.store(false, Ordering::Release);
            break;
        }

        let has_work = !vertical.is_idle() || !horizontal.is_idle();
        let wait_result = if has_work {
            match &timer {
                Ok(timer) if timer.arm(ANIMATION_INTERVAL_MS) => {
                    let handles = [wake_event.handle() as _, timer.handle as _];
                    match unsafe {
                        WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE)
                    } {
                        WAIT_OBJECT_0 => WakeResult::Signaled,
                        value if value == WAIT_OBJECT_0 + 1 => WakeResult::Timeout,
                        _ => WakeResult::Failed,
                    }
                }
                // Fallback for systems without a high-resolution timer.
                _ => wake_event.wait(ANIMATION_INTERVAL_MS),
            }
        } else {
            let result = wake_event.wait(SAFETY_WAIT_MS);
            // A long idle wait is not part of the animation interval.
            previous = Instant::now();
            result
        };
        if wait_result == WakeResult::Failed {
            ACTIVE.store(false, Ordering::Release);
            break;
        }
    }
}

fn send_wheel(delta: i32, horizontal: bool) -> bool {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: delta as u32,
                dwFlags: if horizontal {
                    MOUSEEVENTF_HWHEEL
                } else {
                    MOUSEEVENTF_WHEEL
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) == 1 }
}

#[cfg(test)]
mod tests {
    use super::{
        enqueue_and_wake, hook_message_loop, pass_through_delta, queue_delta, Axis, HighResTimer, HookThreadReservation, WakeEvent, WakeResult, WheelHook, ACTIVE,
        ANIMATION_ITERATIONS, HOOK_REMOVED, MAX_QUEUED_DELTA,
    };
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    use std::time::Duration;
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Threading::{WaitForMultipleObjects, INFINITE};

    #[test]
    fn queue_is_bounded_and_rejects_overflow() {
        let queue = AtomicI32::new(MAX_QUEUED_DELTA - 100);
        assert!(!queue_delta(&queue, 120));
        assert_eq!(queue.load(Ordering::Relaxed), MAX_QUEUED_DELTA - 100);
    }

    #[test]
    fn failed_wake_disables_future_processing_without_replaying_accepted_input() {
        let queue = AtomicI32::new(0);
        let active = AtomicBool::new(true);
        let failed = AtomicBool::new(false);
        assert!(enqueue_and_wake(&queue, 120, &active, &failed, || false));
        assert_eq!(queue.load(Ordering::Acquire), 120);
        assert!(!active.load(Ordering::Acquire));
        assert!(failed.load(Ordering::Acquire));
    }

    #[test]
    fn failed_wake_after_concurrent_dequeue_still_does_not_replay() {
        let queue = AtomicI32::new(0);
        let active = AtomicBool::new(true);
        let failed = AtomicBool::new(false);
        assert!(enqueue_and_wake(&queue, 120, &active, &failed, || {
            assert_eq!(queue.swap(0, Ordering::AcqRel), 120);
            false
        }));
        assert_eq!(queue.load(Ordering::Acquire), 0);
        assert!(!active.load(Ordering::Acquire));
        assert!(failed.load(Ordering::Acquire));
    }

    #[test]
    fn full_queue_passes_input_without_signaling_or_disabling() {
        let queue = AtomicI32::new(MAX_QUEUED_DELTA);
        let active = AtomicBool::new(true);
        let failed = AtomicBool::new(false);
        assert!(!enqueue_and_wake(&queue, 120, &active, &failed, || panic!("must not signal")));
        assert!(active.load(Ordering::Acquire));
        assert!(!failed.load(Ordering::Acquire));
    }

    #[test]
    fn successful_wake_keeps_processing_enabled() {
        let queue = AtomicI32::new(0);
        let active = AtomicBool::new(true);
        let failed = AtomicBool::new(false);
        assert!(enqueue_and_wake(&queue, -120, &active, &failed, || true));
        assert_eq!(queue.load(Ordering::Acquire), -120);
        assert!(active.load(Ordering::Acquire));
        assert!(!failed.load(Ordering::Acquire));
    }

    #[test]
    fn hook_loop_exits_without_a_posted_quit_message() {
        use std::sync::{mpsc, Arc};
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let (started_tx, started_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            hook_message_loop(&worker_stop);
            done_tx.send(()).unwrap();
        });
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        stop.store(true, Ordering::Release);
        done_rx.recv_timeout(Duration::from_secs(8)).expect("loop must notice stop without WM_QUIT");
        thread.join().unwrap();
    }

    #[test]
    fn hook_thread_reservation_blocks_overlapping_retry() {
        let flag = AtomicBool::new(false);
        let first = HookThreadReservation::acquire(&flag).expect("first reservation");
        assert!(HookThreadReservation::acquire(&flag).is_none());
        drop(first);
        assert!(HookThreadReservation::acquire(&flag).is_some());
    }

    #[test]
    fn queue_accumulates_valid_input() {
        let queue = AtomicI32::new(120);
        assert!(queue_delta(&queue, -120));
        assert_eq!(queue.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn optional_heuristic_passes_irregular_deltas() {
        assert!(pass_through_delta(60, true));
        assert!(pass_through_delta(-30, true));
        assert!(pass_through_delta(180, true));
        assert!(!pass_through_delta(60, false));
    }

    #[test]
    fn classic_notches_are_smoothed() {
        assert!(!pass_through_delta(120, true));
        assert!(!pass_through_delta(-240, true));
    }

    #[test]
    fn both_profiles_preserve_a_wheel_step() {
        for fluid in [false, true] {
            for delta in [120, -120] {
                let mut axis = Axis::new(fluid);
                axis.add(delta, 100, 160);
                let total: i32 = (0..500).map(|_| axis.step(8.0, 160)).sum();
                assert_eq!(total, delta, "fluid={fluid}, delta={delta}");
                assert!(axis.is_idle());
            }
        }
    }

    #[test]
    fn both_profiles_preserve_steps_at_test_cadence() {
        for fluid in [false, true] {
            for delta in [120, -120] {
                let mut axis = Axis::new(fluid);
                axis.add(delta, 100, 160);
                let total: i32 = (0..500).map(|_| axis.step(12.0, 160)).sum();
                assert_eq!(total, delta, "fluid={fluid}, delta={delta}");
                assert!(axis.is_idle());
            }
        }
    }

    #[test]
    fn wake_event_signals_and_times_out() {
        let event = WakeEvent::new().expect("wake event creation");
        assert_eq!(event.wait(0), WakeResult::Timeout);
        assert!(event.set());
        assert_eq!(event.wait(1000), WakeResult::Signaled);
        assert_eq!(event.wait(0), WakeResult::Timeout);
    }

    #[test]
    fn high_resolution_timer_fires() {
        let Ok(timer) = HighResTimer::new() else {
            // Unsupported systems use the event-timeout fallback in animate().
            return;
        };
        assert!(timer.arm(8));
        let handles = [timer.handle as _];
        let result = unsafe { WaitForMultipleObjects(1, handles.as_ptr(), 0, INFINITE) };
        assert_eq!(result, WAIT_OBJECT_0);
    }

    #[test]
    #[ignore = "Briefly enables a system-wide mouse hook; requires explicit permission."]
    fn live_hook_can_start_and_stop() {
        ANIMATION_ITERATIONS.store(0, Ordering::Relaxed);
        let hook = WheelHook::start(100, 160, false).expect("mouse hook startup");
        assert!(hook.is_active());
        std::thread::sleep(Duration::from_millis(400));
        let iterations = ANIMATION_ITERATIONS.load(Ordering::Relaxed);
        drop(hook);
        assert!(!ACTIVE.load(Ordering::Acquire));
        assert!(
            HOOK_REMOVED.load(Ordering::Acquire),
            "Windows must remove the hook"
        );
        assert!(
            iterations <= 3,
            "The animation thread should not poll while idle; observed {iterations} iterations"
        );
    }

    #[test]
    #[ignore = "Briefly enables a system-wide mouse hook; requires explicit permission."]
    fn live_fluid_hook_can_start_and_stop() {
        let hook = WheelHook::start(100, 160, true).expect("mouse hook startup");
        assert!(hook.is_active());
        std::thread::sleep(Duration::from_millis(400));
        drop(hook);
        assert!(!ACTIVE.load(Ordering::Acquire));
        assert!(HOOK_REMOVED.load(Ordering::Acquire), "Windows must remove the hook");
    }

    #[test]
    #[ignore = "Keeps a system-wide mouse hook active for 12 seconds; requires explicit permission."]
    fn live_hook_idle_measurement() {
        let hook = WheelHook::start(100, 160, false).expect("mouse hook startup");
        assert!(hook.is_active());
        std::thread::sleep(Duration::from_secs(12));
        assert!(hook.is_active());
        drop(hook);
        assert!(!ACTIVE.load(Ordering::Acquire));
        assert!(HOOK_REMOVED.load(Ordering::Acquire));
    }
}
