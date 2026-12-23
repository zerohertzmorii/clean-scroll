//! UI-thread mailbox. Window procedures enqueue only; the outer message loop
//! owns and mutates App. No mailbox borrow survives a Win32 call.
use std::collections::VecDeque;

const LIMIT: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    OpenSettings,
    ShowMenu,
    Command(u32),
    Value(u32, u32),
    Monitor,
    Save,
    TaskbarCreated,
    DisplaySettings,
    TrayRetry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Push {
    Wake,
    Queued,
    Closed,
    Overflow,
}

#[derive(Default)]
pub(crate) struct Mailbox {
    queue: VecDeque<Event>,
    closed: bool,
    failed: bool,
}

impl Mailbox {
    pub(crate) fn push(&mut self, event: Event) -> Push {
        if self.closed { return Push::Closed; }

        // Repeated timers or shell restarts can arrive while a modal window
        // pumps messages. One pending notification of each type is sufficient.
        if matches!(event, Event::Monitor | Event::Save | Event::TaskbarCreated | Event::DisplaySettings | Event::TrayRetry)
            && self.queue.contains(&event)
        {
            return Push::Queued;
        }

        // Keep only the latest consecutive update of the same slider. Never
        // move a value across a command or another event.
        if let Event::Value(id, _) = event {
            if let Some(last) = self.queue.back_mut() {
                if matches!(*last, Event::Value(previous, _) if previous == id) {
                    *last = event;
                    return Push::Queued;
                }
            }
        }

        if self.queue.len() == LIMIT {
            self.fail();
            return Push::Overflow;
        }
        let was_empty = self.queue.is_empty();
        self.queue.push_back(event);
        if was_empty { Push::Wake } else { Push::Queued }
    }

    pub(crate) fn pop(&mut self) -> Option<Event> { self.queue.pop_front() }

    pub(crate) fn close(&mut self) {
        self.closed = true;
        self.queue.clear();
    }

    pub(crate) fn fail(&mut self) {
        self.failed = true;
        self.close();
    }

    pub(crate) fn failed(&self) -> bool { self.failed }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_empty_to_nonempty_needs_wake() {
        let mut mailbox = Mailbox::default();
        assert_eq!(mailbox.push(Event::OpenSettings), Push::Wake);
        assert_eq!(mailbox.push(Event::Command(100)), Push::Queued);
        assert_eq!(mailbox.pop(), Some(Event::OpenSettings));
        assert_eq!(mailbox.pop(), Some(Event::Command(100)));
        assert_eq!(mailbox.pop(), None);
        assert_eq!(mailbox.push(Event::ShowMenu), Push::Wake);
    }

    #[test]
    fn nested_notifications_are_deferred_in_order() {
        let mut mailbox = Mailbox::default();
        mailbox.push(Event::Command(100));
        assert_eq!(mailbox.pop(), Some(Event::Command(100)));
        // Simulates messages delivered while the outer command is in a modal
        // call: no command is executed by push, and FIFO order is retained.
        mailbox.push(Event::Value(210, 125));
        mailbox.push(Event::Command(101));
        mailbox.push(Event::Value(210, 150));
        assert_eq!(mailbox.pop(), Some(Event::Value(210, 125)));
        assert_eq!(mailbox.pop(), Some(Event::Command(101)));
        assert_eq!(mailbox.pop(), Some(Event::Value(210, 150)));
    }

    #[test]
    fn consecutive_slider_updates_coalesce_without_crossing_commands() {
        let mut mailbox = Mailbox::default();
        mailbox.push(Event::Value(210, 100));
        mailbox.push(Event::Value(210, 120));
        mailbox.push(Event::Command(100));
        mailbox.push(Event::Value(210, 140));
        mailbox.push(Event::Value(211, 200));
        assert_eq!(mailbox.pop(), Some(Event::Value(210, 120)));
        assert_eq!(mailbox.pop(), Some(Event::Command(100)));
        assert_eq!(mailbox.pop(), Some(Event::Value(210, 140)));
        assert_eq!(mailbox.pop(), Some(Event::Value(211, 200)));
        assert_eq!(mailbox.pop(), None);
    }

    #[test]
    fn periodic_notifications_remain_bounded_during_modal_loop() {
        let mut mailbox = Mailbox::default();
        for _ in 0..10_000 {
            mailbox.push(Event::Monitor);
            mailbox.push(Event::Save);
            mailbox.push(Event::TaskbarCreated);
            mailbox.push(Event::DisplaySettings);
            mailbox.push(Event::TrayRetry);
        }
        assert!(!mailbox.failed());
        assert_eq!(mailbox.pop(), Some(Event::Monitor));
        assert_eq!(mailbox.pop(), Some(Event::Save));
        assert_eq!(mailbox.pop(), Some(Event::TaskbarCreated));
        assert_eq!(mailbox.pop(), Some(Event::DisplaySettings));
        assert_eq!(mailbox.pop(), Some(Event::TrayRetry));
        assert_eq!(mailbox.pop(), None);
    }

    #[test]
    fn overflow_and_failed_wake_close_mailbox() {
        let mut mailbox = Mailbox::default();
        for _ in 0..LIMIT { mailbox.push(Event::Command(100)); }
        assert_eq!(mailbox.push(Event::Command(100)), Push::Overflow);
        assert!(mailbox.failed());
        assert_eq!(mailbox.pop(), None);
        assert_eq!(mailbox.push(Event::Monitor), Push::Closed);

        let mut mailbox = Mailbox::default();
        mailbox.push(Event::OpenSettings);
        mailbox.fail();
        assert!(mailbox.failed());
        assert_eq!(mailbox.pop(), None);
    }

    #[test]
    fn normal_close_rejects_late_notifications_without_failure() {
        let mut mailbox = Mailbox::default();
        mailbox.push(Event::Command(100));
        mailbox.close();
        assert!(!mailbox.failed());
        assert_eq!(mailbox.pop(), None);
        assert_eq!(mailbox.push(Event::Save), Push::Closed);
    }
}
