//! Best-effort lifecycle barrier: independent suspend, lock and disconnect
//! reasons. No waits, input injection, or application state mutation here.
use std::sync::atomic::{AtomicU32, Ordering};

const SUSPENDED: u32 = 1;
const LOCKED: u32 = 2;
const DISCONNECTED: u32 = 4;
pub(crate) const WTS_MESSAGE: u32 = 0x02b1; // WM_WTSSESSION_CHANGE

pub(crate) struct PauseGate(AtomicU32);
impl PauseGate {
    pub(crate) const fn new() -> Self { Self(AtomicU32::new(0)) }
    pub(crate) fn paused(&self) -> bool { self.0.load(Ordering::Acquire) != 0 }

    // Only the window thread changes these bits. Publish pause before
    // invalidating the epoch; invalidate before releasing a pause reason.
    pub(crate) fn transition(&self, reason: u32, pause: bool, invalidate: impl FnOnce()) {
        if pause {
            self.0.fetch_or(reason, Ordering::AcqRel);
            invalidate();
        } else {
            invalidate();
            self.0.fetch_and(!reason, Ordering::AcqRel);
        }
    }
}

// Documented WM_POWERBROADCAST values. AUTOMATIC is the resume notification
// always sent on supported clients; don't repeat on RESUMESUSPEND.
pub(crate) fn power(event: usize) -> Option<(u32, bool)> {
    match event {
        0x04 => Some((SUSPENDED, true)), // PBT_APMSUSPEND
        0x06 | 0x12 => Some((SUSPENDED, false)), // RESUMECRITICAL / RESUMEAUTOMATIC
        _ => None,
    }
}

// WM_WTSSESSION_CHANGE for this session only. A connect does not imply
// unlock, and a resume does not imply that the session is connected.
pub(crate) fn session(event: usize) -> Option<(u32, bool)> {
    match event {
        0x07 => Some((LOCKED, true)),  // WTS_SESSION_LOCK
        0x08 => Some((LOCKED, false)), // WTS_SESSION_UNLOCK
        0x02 | 0x04 => Some((DISCONNECTED, true)), // console/remote disconnect
        0x01 | 0x03 => Some((DISCONNECTED, false)), // console/remote connect
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reasons_are_independent_and_resume_invalidates_before_unpausing() {
        let gate=PauseGate::new();
        gate.transition(LOCKED,true,|| assert!(gate.paused()));
        gate.transition(SUSPENDED,true,|| assert!(gate.paused()));
        gate.transition(DISCONNECTED,true,|| assert!(gate.paused()));
        gate.transition(SUSPENDED,false,|| assert!(gate.paused()));
        gate.transition(DISCONNECTED,false,|| assert!(gate.paused()));
        assert!(gate.paused());
        gate.transition(LOCKED,false,|| assert!(gate.paused()));
        assert!(!gate.paused());
    }
    #[test]
    fn documented_notifications_and_unrelated_events() {
        assert_eq!(power(4),Some((SUSPENDED,true)));
        assert_eq!(power(0x12),Some((SUSPENDED,false)));
        assert_eq!(power(7),None);
        assert_eq!(power(10),None);
        assert_eq!(session(7),Some((LOCKED,true)));
        assert_eq!(session(8),Some((LOCKED,false)));
        assert_eq!(session(2),Some((DISCONNECTED,true)));
        assert_eq!(session(3),Some((DISCONNECTED,false)));
        assert_eq!(session(5),None);
    }
}
