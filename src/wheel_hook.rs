//! Opt-in global mouse-wheel hook. Injected events are never intercepted again.

use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, LPARAM, LRESULT, POINT, WPARAM, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateWaitableTimerExW, GetCurrentThreadId, SetEvent, SetWaitableTimer,
    WaitForMultipleObjects, WaitForSingleObject, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE,
    TIMER_ALL_ACCESS,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_WHEEL, MOUSEINPUT, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetGUIThreadInfo, GetPhysicalCursorPos,
    WindowFromPhysicalPoint, GUITHREADINFO, MsgWaitForMultipleObjectsEx, PeekMessageW, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT,
    HHOOK, MWMO_INPUTAVAILABLE, PM_NOREMOVE, PM_REMOVE, QS_ALLINPUT, WH_MOUSE_LL, WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_QUIT, WM_USER,
};

use crate::scroll_context::{Context, ContextQueue, Token, MAX_EVENTS};
use crate::scroll_budget::{Distance, Settlement};
use crate::scroll_timing::{Cadence, Options, Timeline};
#[cfg(test)]
use crate::scroll_timing::Axis;
// Fallback bound for a lost wake or quit signal, so a failed SetEvent or
// PostThreadMessageW cannot block shutdown forever. Longer than strictly
// needed on purpose: every idle poll costs a timer wakeup. A normal shutdown
// still returns immediately because the signals usually succeed.
const SAFETY_WAIT_MS: u32 = 5000;
static ACTIVE: AtomicBool = AtomicBool::new(false);
static LIFECYCLE: crate::session_gate::PauseGate = crate::session_gate::PauseGate::new();
static HOOK_RUNNING: AtomicBool = AtomicBool::new(false);
static HOOK_THREAD_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static SEND_FAILED: AtomicBool = AtomicBool::new(false);
static WAKE_FAILED: AtomicBool = AtomicBool::new(false);
static DISTANCE_FAILED: AtomicBool = AtomicBool::new(false);
static HOOK_WAIT_FAILED: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
static HOOK_REMOVED: AtomicBool = AtomicBool::new(false);
static PENDING: ContextQueue = ContextQueue::new();
static OPTIONS: AtomicU32 = AtomicU32::new((160 << 16) | 100);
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
    _policy: crate::app_policy::PolicyGuard,
}

// This is local process health, not proof that Windows still has the hook
// registered. A low-level hook can be removed silently after a timeout.
#[derive(Default)]
struct Health {
    active: bool,
    hook_running: bool,
    worker_finished: bool,
    hook_finished: bool,
    send_failed: bool,
    wake_failed: bool,
    distance_failed: bool,
    hook_wait_failed: bool,
}

impl Health {
    fn failure_message(&self) -> Option<&'static str> {
        if self.distance_failed {
            Some("Scroll distance accounting failed.")
        } else if self.send_failed {
            Some("Windows rejected all or part of a scroll batch. A partial batch cannot be retried safely.")
        } else if self.wake_failed {
            Some("The scroll worker could not signal or wait for work.")
        } else if self.hook_wait_failed {
            Some("The mouse hook's Windows message wait failed.")
        } else if self.worker_finished {
            Some("The scroll worker stopped unexpectedly.")
        } else if self.hook_finished || !self.hook_running {
            Some("The mouse hook thread stopped unexpectedly.")
        } else if !self.active {
            Some("Scroll processing stopped unexpectedly.")
        } else {
            None
        }
    }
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

        let policy = crate::app_policy::PolicyGuard::new()?;
        Self::refresh_app_policy();
        Self::set_options(speed_percent, smoothing_ms);
        SEND_FAILED.store(false, Ordering::Release);
        WAKE_FAILED.store(false, Ordering::Release);
        DISTANCE_FAILED.store(false, Ordering::Release);
        HOOK_WAIT_FAILED.store(false, Ordering::Release);
        #[cfg(test)]
        HOOK_REMOVED.store(false, Ordering::Release);
        PENDING.reset();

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
                if hook_message_loop(&thread_stop).is_err() {
                    HOOK_WAIT_FAILED.store(true, Ordering::Release);
                }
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
            _policy: policy,
        })
    }

    // Called on the window thread, including nested modal message loops.
    // Invalidate queued and in-flight epochs without waiting for either worker.
    pub(crate) fn lifecycle_transition(reason: u32, pause: bool) {
        LIFECYCLE.transition(reason, pause, || PENDING.invalidate());
    }

    pub(crate) fn lifecycle_paused()->bool { LIFECYCLE.paused() }
    pub(crate) fn local_diagnostics()->String { PENDING.diagnostics() }

    pub(crate) fn refresh_app_policy() {
        if crate::app_policy::enabled() { crate::app_policy::refresh(current_context()); }
    }

    pub fn set_options(speed_percent: u32, smoothing_ms: u32) {
        OPTIONS.store(Options { speed: speed_percent, smoothing: smoothing_ms }.packed(), Ordering::Release);
    }

    pub fn set_pass_small_deltas(enabled: bool) {
        PASS_SMALL_DELTAS.store(enabled, Ordering::Release);
    }

    #[cfg(test)]
    pub fn is_active(&self) -> bool {
        self.failure_message().is_none()
    }

    pub fn failure_message(&self) -> Option<&'static str> {
        Health {
            active: ACTIVE.load(Ordering::Acquire),
            hook_running: HOOK_RUNNING.load(Ordering::Acquire),
            worker_finished: self.animation_thread.as_ref().is_some_and(JoinHandle::is_finished),
            hook_finished: self.hook_thread.as_ref().is_some_and(JoinHandle::is_finished),
            send_failed: SEND_FAILED.load(Ordering::Acquire),
            wake_failed: WAKE_FAILED.load(Ordering::Acquire),
            distance_failed: DISTANCE_FAILED.load(Ordering::Acquire),
            hook_wait_failed: HOOK_WAIT_FAILED.load(Ordering::Acquire),
        }.failure_message()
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
        let worker_panicked = self.animation_thread.take().is_some_and(|thread| thread.join().is_err());
        if let Some(thread) = self.hook_thread.take() {
            let _ = thread.join();
        }
        WAKE_HANDLE.store(0, Ordering::Release);
        PENDING.stopped(worker_panicked);
        // The next successful start resets the inactive queue and diagnostics.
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

    fn arm(&self, duration: Duration) -> bool {
        // Relative 100 ns units; round up and never arm a zero deadline.
        let units = duration.as_nanos().div_ceil(100).clamp(1, i64::MAX as u128);
        let due_time = -(units as i64);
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

// Use physical screen coordinates consistently with MSLLHOOKSTRUCT.pt.
// The identity is deliberately conservative, not a prediction of which
// particular control a browser or other application will scroll.
fn modifier_down() -> bool {
    [VK_CONTROL, VK_SHIFT, VK_MENU].into_iter()
        .any(|key| unsafe { GetAsyncKeyState(i32::from(key)) < 0 })
}

fn context_at(point: POINT) -> Option<Context> {
    if modifier_down() { return None; }
    unsafe {
        let foreground = GetForegroundWindow();
        let hovered = WindowFromPhysicalPoint(point);
        if foreground.is_null() || hovered.is_null() { return None; }
        let mut info: GUITHREADINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(0, &mut info) == 0
            || info.hwndActive != foreground
            || GetForegroundWindow() != foreground
            || modifier_down()
        {
            return None;
        }
        Some(Context {
            foreground: foreground as usize,
            hovered: hovered as usize,
            focus: info.hwndFocus as usize,
            capture: info.hwndCapture as usize,
        })
    }
}

fn current_context() -> Option<Context> {
    let mut point = POINT::default();
    if unsafe { GetPhysicalCursorPos(&mut point) } == 0 { return None; }
    context_at(point)
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == 0 && lparam != 0 && ACTIVE.load(Ordering::Acquire) && !LIFECYCLE.paused() {
        let event = &*(lparam as *const MSLLHOOKSTRUCT);
        if event.flags & LLMHF_INJECTED == 0 {
            let horizontal = match wparam as u32 {
                WM_MOUSEWHEEL => Some(false),
                WM_MOUSEHWHEEL => Some(true),
                _ => None,
            };
            if let Some(horizontal) = horizontal {
                let delta = (event.mouseData >> 16) as u16 as i16 as i32;
                if delta != 0 {
                    let generation = PENDING.generation();
                    let fine = pass_through_delta(delta, PASS_SMALL_DELTAS.load(Ordering::Acquire));
                    let global = Options::unpack(OPTIONS.load(Ordering::Acquire));
                    let selected = context_at(event.pt).and_then(|context|
                        crate::app_policy::options(context,global).map(|options|(context,options)));
                    let (context,options)=selected.map_or((None,global),|(c,o)|(Some(c),o));
                    let accepted = !LIFECYCLE.paused() &&
                        PENDING.offer_for_generation(generation,context,(!fine).then_some((horizontal,delta)),options);
                    if signal_accepted(accepted, &ACTIVE, &WAKE_FAILED, || {
                        if !PENDING.take_idle_wake() { return true; }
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

fn hook_message_loop(stop: &AtomicBool) -> Result<(), ()> {
    let mut message = MSG::default();
    'hook: while !stop.load(Ordering::Acquire) {
        let result = unsafe { MsgWaitForMultipleObjectsEx(0, std::ptr::null(), SAFETY_WAIT_MS, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        if result == WAIT_FAILED { return Err(()); }
        while unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if message.message == WM_QUIT || stop.load(Ordering::Acquire) { break 'hook; }
            unsafe { TranslateMessage(&message); DispatchMessageW(&message); }
        }
    }
    Ok(())
}

fn signal_accepted(accepted: bool, active: &AtomicBool, failed: &AtomicBool, signal: impl FnOnce() -> bool) -> bool {
    if !accepted { return false; }
    if !signal() { mark_wake_failure(active, failed); }
    // The event was accepted into the queue, even if signaling failed. It may
    // already have been consumed, so never pass this same event through too.
    true
}

/// Optional conservative heuristic; a delta does not identify its device.
fn pass_through_delta(delta: i32, enabled: bool) -> bool {
    enabled && delta % 120 != 0
}

fn residual(motion: &Timeline) -> Distance {
    let (vertical, horizontal) = motion.remaining();
    Distance::residual(vertical, horizontal)
}

fn cancel_motion(motion: &mut Timeline, fluid: bool) -> Distance {
    let remaining = residual(motion);
    *motion = Timeline::new(fluid);
    remaining
}

fn validated_options(token: Token) -> Option<Options> {
    if LIFECYCLE.paused() || !PENDING.is_current(token)
        || current_context() != Some(token.context) { return None; }
    let global=Options::unpack(OPTIONS.load(Ordering::Acquire));
    let selected=crate::app_policy::options(token.context,global)?;
    (PENDING.is_current(token) && !LIFECYCLE.paused()).then_some(selected)
}

fn valid_context(token: Token) -> bool { validated_options(token).is_some() }

fn wait_until(wake: &WakeEvent, timer: Option<&HighResTimer>, deadline: Instant) -> WakeResult {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() { return WakeResult::Timeout; }
    if let Some(timer) = timer {
        if timer.arm(remaining) {
            let handles = [wake.handle() as _, timer.handle as _];
            return match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) } {
                WAIT_OBJECT_0 => WakeResult::Signaled,
                value if value == WAIT_OBJECT_0 + 1 => WakeResult::Timeout,
                _ => WakeResult::Failed,
            };
        }
    }
    // Older systems may not have a high-resolution timer. Round up to
    // milliseconds and check the monotonic deadline again after waking.
    let ms = remaining.as_nanos().div_ceil(1_000_000).clamp(1, u128::from(u32::MAX - 1)) as u32;
    wake.wait(ms)
}

fn animate(wake_event: Arc<WakeEvent>, fluid: bool) {
    struct StopOnDrop;
    impl Drop for StopOnDrop {
        fn drop(&mut self) {
            PENDING.disarm_idle_wait();
            ACTIVE.store(false, Ordering::Release);
        }
    }
    let _stop_on_drop = StopOnDrop;
    let mut motion = Timeline::new(fluid);
    let mut token: Option<Token> = None;
    let mut cadence = Cadence::default();
    let mut impulses = Vec::with_capacity(MAX_EVENTS);
    let timer = HighResTimer::new();
    // Reject stale frames rather than dumping accumulated motion after a
    // long scheduling stall or observed suspend gap.
    const MAX_LATENESS: Duration = Duration::from_millis(250);

    while ACTIVE.load(Ordering::Acquire) {
        if let Some(deadline) = cadence.deadline() {
            if Instant::now() < deadline {
                if wait_until(&wake_event, timer.as_ref().ok(), deadline) == WakeResult::Failed {
                    mark_wake_failure(&ACTIVE, &WAKE_FAILED);
                    break;
                }
                // A stale or stop signal is not permission to emit early.
                continue;
            }
        } else {
            if PENDING.prepare_idle_wait() {
                let result = wake_event.wait(SAFETY_WAIT_MS);
                PENDING.disarm_idle_wait();
                if result == WakeResult::Failed {
                    mark_wake_failure(&ACTIVE, &WAKE_FAILED);
                    break;
                }
                continue;
            }
            // First frame is due one interval after waking for pending work.
            cadence.start(Instant::now());
            continue;
        }

        #[cfg(test)]
        ANIMATION_ITERATIONS.fetch_add(1, Ordering::Relaxed);

        let (batch, cutoff) = PENDING.drain_into(&mut impulses);
        let mut settlement = Settlement::default();
        let mut failed = false;
        if token != batch.token {
            settlement.cancelled = cancel_motion(&mut motion, fluid);
            token = batch.token;
        }

        let stale = cadence.deadline().is_some_and(|due| cutoff.saturating_duration_since(due) > MAX_LATENESS)
            || impulses.first().is_some_and(|event| cutoff.saturating_duration_since(event.at) > MAX_LATENESS);
        if let Some(current) = token {
            if batch.has_delta() || motion.has_work() {
                let live=if stale {None} else {validated_options(current)};
                if live.is_none() || !ACTIVE.load(Ordering::Acquire) {
                    PENDING.invalidate_token(current);
                    PENDING.cancel_raw(batch);
                    settlement.cancelled = settlement.cancelled + batch.scaled
                        + cancel_motion(&mut motion, fluid);
                    token = None;
                } else {
                    let (v, h) = motion.frame(&impulses, cutoff, live.expect("validated options"));
                    let output = Distance::output(v, h);
                    if !ACTIVE.load(Ordering::Acquire)
                        || LIFECYCLE.paused()
                        || !PENDING.is_current(current)
                        || ((v != 0 || h != 0) && !valid_context(current))
                    {
                        PENDING.invalidate_token(current);
                        settlement.cancelled = settlement.cancelled + output
                            + cancel_motion(&mut motion, fluid);
                        token = None;
                    } else if v != 0 || h != 0 {
                        match send_wheel_steps(v, h) {
                            SendResult::All => settlement.inserted = output,
                            SendResult::None => {
                                settlement.cancelled = settlement.cancelled + output
                                    + cancel_motion(&mut motion, fluid);
                                failed = true;
                            }
                            SendResult::Partial => {
                                settlement.uncertain = output;
                                settlement.cancelled = settlement.cancelled
                                    + cancel_motion(&mut motion, fluid);
                                failed = true;
                            }
                        }
                    }
                }
            }
        }

        settlement.retained = residual(&motion);
        if failed {
            SEND_FAILED.store(true, Ordering::Release);
            ACTIVE.store(false, Ordering::Release);
        }
        // Release capacity only after accounting for output, cancellation,
        // and the retained curve. A concurrent new batch remains reserved.
        if !PENDING.settle_frame(settlement) {
            DISTANCE_FAILED.store(true, Ordering::Release);
            ACTIVE.store(false, Ordering::Release);
            break;
        }
        if failed { break; }

        cadence.finish(Instant::now(), motion.has_work());
    }
    let remaining = cancel_motion(&mut motion, fluid);
    if !PENDING.settle_frame(Settlement { cancelled: remaining, ..Settlement::default() }) {
        DISTANCE_FAILED.store(true, Ordering::Release);
    }
}

fn wheel_input(delta: i32, horizontal: bool) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: delta as u32,
                dwFlags: if horizontal { MOUSEEVENTF_HWHEEL } else { MOUSEEVENTF_WHEEL },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SendResult { All, None, Partial }

fn classify_send_result(requested: u32, inserted: u32) -> SendResult {
    if inserted == requested { SendResult::All }
    else if inserted == 0 { SendResult::None }
    else { SendResult::Partial }
}

fn send_wheel_steps(vertical: i32, horizontal: i32) -> SendResult {
    // Split to the signed 16-bit range of WM_MOUSEWHEEL, while preserving
    // one insertion batch. The shared per-axis budget bounds the output.
    let mut inputs: [INPUT; 6] = std::array::from_fn(|_| wheel_input(0, false));
    let mut len = 0;
    for (mut delta, horizontal) in [(vertical, false), (horizontal, true)] {
        while delta != 0 {
            let part = delta.clamp(-32_767, 32_767);
            let Some(slot) = inputs.get_mut(len) else { return SendResult::None; };
            *slot = wheel_input(part, horizontal);
            len += 1;
            delta -= part;
        }
    }
    if len == 0 { return SendResult::All; }
    let inserted = unsafe {
        SendInput(len as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32)
    };
    classify_send_result(len as u32, inserted)
}

#[cfg(test)]
mod tests {
    use super::{
        signal_accepted, hook_message_loop, pass_through_delta, Axis, HighResTimer, HookThreadReservation, WakeEvent, WakeResult, WheelHook, ACTIVE,
        ANIMATION_ITERATIONS, HOOK_REMOVED,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use crate::scroll_context::{Context, ContextQueue, MAX_QUEUED_DELTA};
    use std::time::Duration;
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Threading::{WaitForMultipleObjects, INFINITE};

    fn test_context() -> Context {
        Context { foreground: 1, hovered: 2, focus: 3, capture: 0 }
    }

    #[test]
    fn finished_worker_is_reported_even_if_local_flags_remain_enabled() {
        let mut health = super::Health { active: true, hook_running: true, ..Default::default() };
        assert_eq!(health.failure_message(), None);
        health.worker_finished = true;
        assert_eq!(health.failure_message(), Some("The scroll worker stopped unexpectedly."));
        health.worker_finished = false;
        health.hook_finished = true;
        assert_eq!(health.failure_message(), Some("The mouse hook thread stopped unexpectedly."));
    }

    #[test]
    fn concrete_failure_survives_thread_shutdown_in_status() {
        let mut health = super::Health { send_failed: true, worker_finished: true, hook_finished: true, ..Default::default() };
        assert!(health.failure_message().unwrap().contains("partial batch"));
        health.send_failed = false;
        health.wake_failed = true;
        assert!(health.failure_message().unwrap().contains("signal or wait"));
        health.wake_failed = false;
        health.hook_wait_failed = true;
        assert!(health.failure_message().unwrap().contains("message wait failed"));
        health.distance_failed = true;
        assert_eq!(health.failure_message(), Some("Scroll distance accounting failed."));
    }

    #[test]
    fn partial_send_is_never_treated_as_complete_or_retried() {
        use super::{classify_send_result, SendResult};
        assert_eq!(classify_send_result(2, 2), SendResult::All);
        assert_eq!(classify_send_result(2, 0), SendResult::None);
        assert_eq!(classify_send_result(2, 1), SendResult::Partial);
    }

    #[test]
    fn failed_wake_disables_future_processing_without_replaying_accepted_input() {
        let queue = ContextQueue::new();
        let active = AtomicBool::new(true);
        let failed = AtomicBool::new(false);
        let accepted = queue.offer(Some(test_context()), Some((false, 120)));
        assert!(signal_accepted(accepted, &active, &failed, || false));
        assert_eq!(queue.drain().vertical, 120);
        assert!(!active.load(Ordering::Acquire));
        assert!(failed.load(Ordering::Acquire));
    }

    #[test]
    fn failed_wake_after_concurrent_dequeue_still_does_not_replay() {
        let queue = ContextQueue::new();
        let active = AtomicBool::new(true);
        let failed = AtomicBool::new(false);
        let accepted = queue.offer(Some(test_context()), Some((false, 120)));
        assert!(signal_accepted(accepted, &active, &failed, || {
            assert_eq!(queue.drain().vertical, 120);
            false
        }));
        assert_eq!(queue.drain().vertical, 0);
        assert!(!active.load(Ordering::Acquire));
        assert!(failed.load(Ordering::Acquire));
    }

    #[test]
    fn full_queue_passes_input_without_signaling_or_disabling() {
        let queue = ContextQueue::new();
        let active = AtomicBool::new(true);
        let failed = AtomicBool::new(false);
        assert!(queue.offer(Some(test_context()), Some((false, MAX_QUEUED_DELTA))));
        let accepted = queue.offer(Some(test_context()), Some((false, 120)));
        assert!(!signal_accepted(accepted, &active, &failed, || panic!("must not signal")));
        assert!(active.load(Ordering::Acquire));
        assert!(!failed.load(Ordering::Acquire));
    }

    #[test]
    fn successful_wake_keeps_processing_enabled() {
        let queue = ContextQueue::new();
        let active = AtomicBool::new(true);
        let failed = AtomicBool::new(false);
        let accepted = queue.offer(Some(test_context()), Some((false, -120)));
        assert!(signal_accepted(accepted, &active, &failed, || true));
        assert_eq!(queue.drain().vertical, -120);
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
            hook_message_loop(&worker_stop).expect("message wait");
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
        assert!(timer.arm(Duration::from_millis(8)));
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
