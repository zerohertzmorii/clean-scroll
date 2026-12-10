//! Bounded, context-tagged wheel input. No OS calls or waiting in offer().
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

pub(crate) const MAX_QUEUED_DELTA: i32 = 15_360;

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
}

impl Batch {
    pub(crate) fn has_delta(&self) -> bool {
        self.vertical != 0 || self.horizontal != 0
    }
}

pub(crate) struct ContextQueue {
    generation: AtomicU64,
    pending: Mutex<Batch>,
    // Diagnostic totals, not a full distance ledger: raw and scaled values
    // are deliberately kept separate. No input identities are persisted.
    cancelled_raw: AtomicU64,
    cancelled_scaled_milli: AtomicU64,
}

impl ContextQueue {
    pub(crate) const fn new() -> Self {
        Self {
            generation: AtomicU64::new(0),
            pending: Mutex::new(Batch { token: None, vertical: 0, horizontal: 0 }),
            cancelled_raw: AtomicU64::new(0),
            cancelled_scaled_milli: AtomicU64::new(0),
        }
    }

    pub(crate) fn reset(&self) {
        self.invalidate();
        *self.pending.lock().unwrap_or_else(|p| p.into_inner()) = Batch::default();
        self.cancelled_raw.store(0, Ordering::Relaxed);
        self.cancelled_scaled_milli.store(0, Ordering::Relaxed);
    }

    fn invalidate(&self) {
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

    pub(crate) fn cancel_scaled(&self, vertical: f64, horizontal: f64) {
        let milli = ((vertical.abs() + horizontal.abs()) * 1000.0).round() as u64;
        self.cancelled_scaled_milli.fetch_add(milli, Ordering::Relaxed);
    }

    // A missing context (including modifiers) always passes through. If the
    // worker holds the short queue lock, fail open rather than blocking the
    // low-level hook, and invalidate any old in-flight gesture.
    pub(crate) fn offer(&self, context: Option<Context>, delta: Option<(bool, i32)>) -> bool {
        let Some(context) = context else {
            self.invalidate();
            return false;
        };
        let Ok(mut pending) = self.pending.try_lock() else {
            self.invalidate();
            return false;
        };
        let generation = self.generation.load(Ordering::Acquire);
        if !pending.token.is_some_and(|t| t.generation == generation && t.context == context) {
            self.cancel_raw(*pending);
            let generation = if pending.token.is_some_and(|t| t.generation == generation) {
                self.generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1)
            } else {
                generation
            };
            *pending = Batch { token: Some(Token { context, generation }), ..Batch::default() };
        }
        let Some((horizontal, delta)) = delta else { return false; };
        let axis = if horizontal { &mut pending.horizontal } else { &mut pending.vertical };
        let Some(next) = axis.checked_add(delta)
            .filter(|next| (-MAX_QUEUED_DELTA..=MAX_QUEUED_DELTA).contains(next))
        else { return false; };
        *axis = next;
        true
    }

    pub(crate) fn drain(&self) -> Batch {
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        if pending.token.is_some_and(|token| !self.is_current(token)) {
            self.cancel_raw(*pending);
            *pending = Batch::default();
        }
        let batch = *pending;
        pending.vertical = 0;
        pending.horizontal = 0;
        batch
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn context(id: usize) -> Context {
        Context { foreground: id, hovered: id + 1, focus: id + 2, capture: 0 }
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
    fn bounded_queue_rejects_overflow_and_accepts_reversal() {
        let q = ContextQueue::new();
        assert!(q.offer(Some(context(1)), Some((false, MAX_QUEUED_DELTA))));
        assert!(!q.offer(Some(context(1)), Some((false, 120))));
        assert!(q.offer(Some(context(1)), Some((false, -120))));
        assert_eq!(q.drain().vertical, MAX_QUEUED_DELTA - 120);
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
