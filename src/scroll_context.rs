//! Bounded, context-tagged wheel input. No OS calls or waiting in offer().
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;
use crate::scroll_timing::{Impulse, Options};
use crate::scroll_budget::{Budget, Distance, Settlement};
use std::sync::Mutex;

pub(crate) const MAX_QUEUED_DELTA: i32 = 15_360;
pub(crate) const MAX_EVENTS: usize = 128;
// Also bound raw absolute input. Scaled queue + worker reservations share
// the separate per-axis budget.
const MAX_ABSOLUTE_DELTA: u32 = 30_720;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Context {
    pub(crate) foreground: usize,
    pub(crate) hovered: usize,
    pub(crate) focus: usize,
    pub(crate) capture: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Token {
    pub(crate) context: Context,
    generation: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Batch {
    pub(crate) token: Option<Token>,
    pub(crate) vertical: i32,
    pub(crate) horizontal: i32,
    pub(crate) count: usize,
    pub(crate) scaled: Distance,
}

impl Batch {
    pub(crate) fn has_delta(&self) -> bool {
        self.count != 0
    }
}

struct Pending {
    batch: Batch,
    events: Vec<Impulse>,
    vertical_abs: u32,
    horizontal_abs: u32,
    budget: Budget,
}

impl Pending {
    fn clear(&mut self, token: Option<Token>) {
        self.batch = Batch { token, ..Batch::default() };
        self.events.clear();
        self.vertical_abs = 0;
        self.horizontal_abs = 0;
    }
}

pub(crate) struct ContextQueue {
    generation: AtomicU64,
    pending: Mutex<Pending>,
    // Armed under the queue lock before an idle wait. The producer consumes
    // this flag after accepting input; active frames do not need a wake.
    idle_waiter: AtomicBool,
    // Diagnostic totals, not a full distance ledger: raw and scaled values
    // are deliberately kept separate. No input identities are persisted.
    cancelled_raw: AtomicU64,
    overloads: AtomicU64,
}

impl ContextQueue {
    pub(crate) const fn new() -> Self {
        Self {
            generation: AtomicU64::new(0),
            pending: Mutex::new(Pending {
                batch: Batch { token: None, vertical: 0, horizontal: 0, count: 0, scaled: Distance::ZERO },
                events: Vec::new(), vertical_abs: 0, horizontal_abs: 0,
                budget: Budget::new(),
            }),
            idle_waiter: AtomicBool::new(false),
            cancelled_raw: AtomicU64::new(0),
            overloads: AtomicU64::new(0),
        }
    }

    pub(crate) fn reset(&self) {
        self.invalidate();
        self.idle_waiter.store(false, Ordering::Release);
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        pending.clear(None);
        pending.budget = Budget::new();
        // Allocate before installing the hook, not during capture.
        pending.events.reserve(MAX_EVENTS);
        drop(pending);
        self.cancelled_raw.store(0, Ordering::Relaxed);
        self.overloads.store(0, Ordering::Relaxed);
    }

    pub(crate) fn generation(&self) -> u64 { self.generation.load(Ordering::Acquire) }

    pub(crate) fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn invalidate_token(&self, token: Token) {
        // Do not invalidate a newer gesture accepted by the hook.
        let _ = self.generation.compare_exchange(
            token.generation, token.generation.wrapping_add(1),
            Ordering::AcqRel, Ordering::Acquire,
        );
    }

    pub(crate) fn is_current(&self, token: Token) -> bool {
        self.generation.load(Ordering::Acquire) == token.generation
    }

    pub(crate) fn cancel_raw(&self, batch: Batch) {
        let amount = u64::from(batch.vertical.unsigned_abs())
            + u64::from(batch.horizontal.unsigned_abs());
        self.cancelled_raw.fetch_add(amount, Ordering::Relaxed);
    }

    fn cancel_pending(&self, pending: &mut Pending) {
        self.cancel_raw(pending.batch);
        pending.budget.cancel_queued();
        pending.clear(None);
    }

    fn reject_overload(&self, pending: &mut Pending) -> bool {
        self.overloads.fetch_add(1, Ordering::Relaxed);
        self.invalidate();
        self.cancel_pending(pending);
        false
    }

    pub(crate) fn diagnostics(&self) -> String {
        let snapshot=match self.pending.try_lock() {
            Ok(pending)=>pending.budget.snapshot(),
            Err(_)=>return "Queue snapshot busy or unavailable. Retry diagnostics.".to_owned(),
        };
        let lines=snapshot.into_iter().map(|(name,d)|format!("{name}: V={} H={}",d.v,d.h))
            .collect::<Vec<_>>().join("\n");
        format!("Signed distance (1/100 wheel unit; V/H):\n{lines}\nOverload rejections: {}",
            self.overloads.load(Ordering::Relaxed))
    }

    pub(crate) fn settle_frame(&self, s: Settlement) -> bool {
        self.pending.lock().unwrap_or_else(|p| p.into_inner()).budget.settle(s)
    }

    pub(crate) fn stopped(&self, worker_panicked: bool) {
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        self.cancel_pending(&mut pending);
        pending.budget.stop(worker_panicked);
    }

    // A missing context (including modifiers) always passes through. If the
    // worker holds the short queue lock, fail open rather than blocking the hook.
    #[cfg(test)]
    pub(crate) fn offer(&self, context: Option<Context>, delta: Option<(bool, i32)>) -> bool {
        self.offer_timed(context, delta, Options::default())
    }

    #[cfg(test)]
    pub(crate) fn offer_timed(&self, context: Option<Context>, delta: Option<(bool, i32)>, options: Options) -> bool {
        self.offer_for_generation(self.generation(),context,delta,options)
    }

    pub(crate) fn offer_for_generation(&self, expected:u64, context: Option<Context>, delta: Option<(bool, i32)>, options: Options) -> bool {
        let Some(context) = context else {
            self.invalidate();
            return false;
        };
        let Ok(mut pending) = self.pending.try_lock() else {
            self.invalidate();
            return false;
        };
        let generation = self.generation();
        // An event sampled before a lifecycle/context invalidation must
        // never be re-tagged as a new gesture after that barrier.
        if generation!=expected {return false;}
        if !pending.batch.token.is_some_and(|t| t.generation == generation && t.context == context) {
            let generation = if pending.batch.token.is_some_and(|t| t.generation == generation) {
                let next=generation.wrapping_add(1);
                if self.generation.compare_exchange(generation,next,Ordering::AcqRel,Ordering::Acquire).is_err(){return false;}
                next
            } else {
                generation
            };
            self.cancel_pending(&mut pending);
            pending.clear(Some(Token { context, generation }));
        }
        let Some((horizontal, delta)) = delta else { return false; };
        if delta == 0 { return false; }
        if pending.events.len() >= MAX_EVENTS { return self.reject_overload(&mut pending); }
        let (axis, absolute) = if horizontal {
            (pending.batch.horizontal, pending.horizontal_abs)
        } else {
            (pending.batch.vertical, pending.vertical_abs)
        };
        let Some(next) = axis.checked_add(delta)
            .filter(|next| (-MAX_QUEUED_DELTA..=MAX_QUEUED_DELTA).contains(next))
        else { return self.reject_overload(&mut pending); };
        let Some(absolute) = absolute.checked_add(delta.unsigned_abs())
            .filter(|value| *value <= MAX_ABSOLUTE_DELTA)
        else { return self.reject_overload(&mut pending); };
        let options = Options::unpack(options.packed());
        let scaled = Distance::axis(horizontal, i64::from(delta) * i64::from(options.speed));
        if !pending.budget.admit(scaled) { return self.reject_overload(&mut pending); }
        pending.batch.scaled = pending.batch.scaled + scaled;
        // Stamp acceptance inside the same lock as drain's cutoff. This
        // prevents a late publication from being aged before the last frame.
        pending.events.push(Impulse { at: Instant::now(), horizontal, delta, options });
        if horizontal {
            pending.batch.horizontal = next;
            pending.horizontal_abs = absolute;
        } else {
            pending.batch.vertical = next;
            pending.vertical_abs = absolute;
        }
        pending.batch.count += 1;
        true
    }

    pub(crate) fn take_idle_wake(&self) -> bool {
        self.idle_waiter.swap(false, Ordering::AcqRel)
    }

    pub(crate) fn prepare_idle_wait(&self) -> bool {
        let pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        // The check and arming share the producer lock. A producer either
        // published first (we see work) or publishes after arming (it signals).
        let empty = pending.events.is_empty();
        self.idle_waiter.store(empty, Ordering::Release);
        empty
    }

    pub(crate) fn disarm_idle_wait(&self) {
        self.idle_waiter.store(false, Ordering::Release);
    }

    pub(crate) fn drain_into(&self, scratch: &mut Vec<Impulse>) -> (Batch, Instant) {
        scratch.clear();
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        if pending.batch.token.is_some_and(|token| !self.is_current(token)) {
            self.cancel_pending(&mut pending);
        }
        let batch = pending.batch;
        let drained = pending.budget.drain();
        debug_assert_eq!(drained, batch.scaled);
        // Transfer the preallocated buffers in O(1); never process the
        // impulses or call Win32 while holding the queue lock.
        std::mem::swap(&mut pending.events, scratch);
        pending.clear(batch.token);
        let cutoff = Instant::now();
        (batch, cutoff)
    }

    #[cfg(test)]
    pub(crate) fn drain(&self) -> Batch {
        self.drain_into(&mut Vec::with_capacity(MAX_EVENTS)).0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn context(id: usize) -> Context {
        Context { foreground: id, hovered: id + 1, focus: id + 2, capture: 0 }
    }

    #[test]
    fn repeated_context_switch_and_settlement_workload() {
        let q=ContextQueue::new();
        q.reset();
        let mut scratch=Vec::with_capacity(MAX_EVENTS);
        let capacities=(scratch.capacity(),q.pending.lock().unwrap().events.capacity());
        for i in 0..4096 {
            let id=i%13+1;
            assert!(q.offer(Some(context(id)),Some((false,120))));
            assert!(q.offer(Some(context(id)),Some((true,-120))));
            let (batch,_)=q.drain_into(&mut scratch);
            assert_eq!(batch.count,2);
            let settlement=match i%4 {
                0=>Settlement{inserted:batch.scaled,..Settlement::default()},
                1=>{q.invalidate();Settlement{cancelled:batch.scaled,..Settlement::default()}},
                2=>{q.invalidate();Settlement{uncertain:batch.scaled,..Settlement::default()}},
                _=>Settlement{retained:batch.scaled,..Settlement::default()},
            };
            assert!(q.settle_frame(settlement));
            if i%4==3 {assert!(q.settle_frame(Settlement{cancelled:batch.scaled,..Settlement::default()}));}
            assert!(q.pending.lock().unwrap().budget.balanced());
            let pending_capacity=q.pending.lock().unwrap().events.capacity();
            assert!((scratch.capacity(),pending_capacity)==capacities || (pending_capacity,scratch.capacity())==capacities);
        }
        q.stopped(false);
        assert!(q.pending.lock().unwrap().budget.balanced());
    }

    #[test]
    fn stale_sample_cannot_resurrect_a_motion_epoch() {
        let q=ContextQueue::new();
        assert!(q.offer(Some(context(1)),Some((false,120))));
        let old=q.generation();
        q.invalidate();
        assert!(!q.offer_for_generation(old,Some(context(2)),Some((false,120)),Options::default()));
        assert!(!q.drain().has_delta());
        assert!(q.offer(Some(context(2)),Some((false,120))));
        assert_eq!(q.drain().vertical,120);
    }

    #[test]
    fn same_context_combines_axes_and_retains_identity() {
        let q = ContextQueue::new();
        assert!(q.offer(Some(context(1)), Some((false, 120))));
        assert!(q.offer(Some(context(1)), Some((true, -240))));
        let batch = q.drain();
        assert_eq!((batch.vertical, batch.horizontal), (120, -240));
        assert_eq!(batch.token, q.drain().token);
        assert!(q.is_current(batch.token.unwrap()));
    }

    #[test]
    fn different_context_replaces_pending_and_invalidates_worker_token() {
        let q = ContextQueue::new();
        q.offer(Some(context(1)), Some((false, 120)));
        let old = q.drain().token.unwrap();
        q.offer(Some(context(1)), Some((false, 240)));
        assert!(q.offer(Some(context(2)), Some((false, 120))));
        assert!(!q.is_current(old));
        let next = q.drain();
        assert_eq!(next.vertical, 120);
        assert_eq!(next.token.unwrap().context, context(2));
        assert_eq!(q.cancelled_raw.load(Ordering::Relaxed), 240);
        q.invalidate_token(old);
        assert!(q.is_current(next.token.unwrap()));
    }

    #[test]
    fn modifier_or_unknown_context_passes_through_and_cancels_pending() {
        let q = ContextQueue::new();
        q.offer(Some(context(1)), Some((false, 120)));
        let token = q.drain().token.unwrap();
        q.offer(Some(context(1)), Some((true, -120)));
        assert!(!q.offer(None, Some((false, 120))));
        assert!(!q.is_current(token));
        assert!(!q.drain().has_delta());
        assert_eq!(q.cancelled_raw.load(Ordering::Relaxed), 120);
    }

    #[test]
    fn fine_delta_observes_context_without_being_queued() {
        let q = ContextQueue::new();
        q.offer(Some(context(1)), Some((false, 120)));
        let old = q.drain().token.unwrap();
        assert!(!q.offer(Some(context(1)), None));
        assert!(q.is_current(old));
        assert!(!q.offer(Some(context(2)), None));
        assert!(!q.is_current(old));
        assert!(!q.drain().has_delta());
    }

    #[test]
    fn hook_never_waits_for_worker_lock() {
        let q = ContextQueue::new();
        q.offer(Some(context(1)), Some((false, 120)));
        let old = q.drain().token.unwrap();
        let held = q.pending.lock().unwrap();
        assert!(!q.offer(Some(context(1)), Some((false, 120))));
        drop(held);
        assert!(!q.is_current(old));
    }

    #[test]
    fn bounded_queue_rejects_overflow_and_cancels_old_gesture() {
        let q = ContextQueue::new();
        assert!(q.offer(Some(context(1)), Some((false, MAX_QUEUED_DELTA))));
        assert!(!q.offer(Some(context(1)), Some((false, 120))));
        assert!(q.offer(Some(context(1)), Some((false, -120))));
        assert_eq!(q.drain().vertical, -120);
        assert_eq!(q.overloads.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn audit_saturation_case_is_rejected_before_suppression() {
        let q = ContextQueue::new();
        let options = Options { speed: 200, smoothing: 400 };
        assert!(q.offer_timed(Some(context(1)), Some((false, MAX_QUEUED_DELTA)), options));
        let old = q.drain();
        let token = old.token.unwrap();
        assert_eq!(old.scaled.v, 3_072_000);
        // The drained motion still occupies the shared budget.
        assert!(!q.offer_timed(Some(context(1)), Some((false, MAX_QUEUED_DELTA)), options));
        assert!(!q.is_current(token));
        assert!(q.settle_frame(Settlement { cancelled: old.scaled, ..Settlement::default() }));
        assert!(q.offer_timed(Some(context(1)), Some((false, MAX_QUEUED_DELTA)), options));
        assert!(q.pending.lock().unwrap().budget.balanced());
    }

    #[test]
    fn idle_notification_is_consumed_once_and_preexisting_work_prevents_sleep() {
        let q = ContextQueue::new();
        assert!(q.prepare_idle_wait());
        assert!(q.offer(Some(context(1)), Some((false, 120))));
        assert!(q.take_idle_wake());
        assert!(q.offer(Some(context(1)), Some((false, 120))));
        assert!(!q.take_idle_wake());
        assert!(!q.prepare_idle_wait());
        q.drain();
        assert!(q.prepare_idle_wait());
        q.disarm_idle_wait();
        assert!(!q.take_idle_wake());
    }

    #[test]
    fn ordered_impulses_keep_reversals_and_have_nonoverlapping_frame_cutoffs() {
        let q = ContextQueue::new();
        let mut scratch = Vec::with_capacity(MAX_EVENTS);
        q.offer(Some(context(1)), Some((false, 120)));
        q.offer(Some(context(1)), Some((false, -120)));
        let (batch, cutoff) = q.drain_into(&mut scratch);
        assert!(batch.has_delta());
        assert_eq!(batch.vertical, 0);
        assert_eq!(scratch.len(), 2);
        assert_eq!((scratch[0].delta, scratch[1].delta), (120, -120));
        assert!(scratch[0].at <= scratch[1].at && scratch[1].at <= cutoff);
        q.offer(Some(context(1)), Some((true, 120)));
        let (_, next_cutoff) = q.drain_into(&mut scratch);
        assert!(cutoff <= scratch[0].at && scratch[0].at <= next_cutoff);
    }

    #[test]
    fn event_capacity_bounds_even_zero_net_motion() {
        let q = ContextQueue::new();
        for i in 0..MAX_EVENTS {
            assert!(q.offer(Some(context(1)), Some((false, if i % 2 == 0 { 120 } else { -120 }))));
        }
        assert!(!q.offer(Some(context(1)), Some((false, 120))));
        assert_eq!(q.drain().count, 0);
        assert_eq!(q.overloads.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn absolute_budget_bounds_opposing_large_impulses() {
        let q = ContextQueue::new();
        assert!(q.offer(Some(context(1)), Some((false, MAX_QUEUED_DELTA))));
        assert!(q.offer(Some(context(1)), Some((false, -MAX_QUEUED_DELTA))));
        assert!(!q.offer(Some(context(1)), Some((false, 120))));
        assert_eq!(q.drain().count, 0);
        assert_eq!(q.overloads.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn focus_capture_and_hover_are_part_of_the_identity() {
        let q = ContextQueue::new();
        let mut c = context(1);
        q.offer(Some(c), Some((false, 120)));
        let mut old = q.drain().token.unwrap();
        for change in 0..3 {
            match change {
                0 => c.focus += 1,
                1 => c.hovered += 1,
                _ => c.capture = 123,
            }
            q.offer(Some(c), Some((false, 120)));
            assert!(!q.is_current(old));
            old = q.drain().token.unwrap();
        }
    }
}
