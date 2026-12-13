//! The audio thread consumes a pause once. An interruption need not have
//! a matching end notification, so explicit Play can always ask watchOS again.
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(crate) struct SessionEvents {
    pause: AtomicBool,
    rebuild: AtomicBool,
}

impl SessionEvents {
    pub fn interrupt(&self) {
        self.pause.store(true, Ordering::Release);
        self.invalidate();
    }

    pub fn invalidate(&self) {
        self.rebuild.store(true, Ordering::Release);
    }

    pub fn needs_rebuild(&self) -> bool {
        self.rebuild.load(Ordering::Acquire)
    }

    pub fn take_rebuild(&self) -> bool {
        self.rebuild.swap(false, Ordering::AcqRel)
    }

    pub fn take_pause(&self) -> bool {
        self.pause.swap(false, Ordering::AcqRel)
    }

    pub fn pause_pending(&self) -> bool {
        self.pause.load(Ordering::Acquire)
    }

    /// If the route is still changing, try once more after it settles.
    /// A new disconnect always wins, including during activation itself.
    pub fn activate(&self, mut attempt: impl FnMut() -> bool, settle: impl FnOnce()) -> bool {
        if self.pause_pending() {
            return false;
        }
        let mut ready = attempt();
        if !ready && !self.pause_pending() {
            settle();
            ready = !self.pause_pending() && attempt();
        }
        ready && !self.pause_pending()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_play_recovers_without_an_interruption_end() {
        let events = SessionEvents::default();
        events.interrupt();
        assert!(!events.activate(|| panic!(), || panic!()));
        assert!(events.take_pause());
        assert!(events.activate(|| true, || panic!()));
        assert!(events.needs_rebuild());
        assert!(events.take_rebuild());
        assert!(!events.take_rebuild());
        assert!(!events.take_pause());
    }

    #[test]
    fn disconnect_during_activation_or_retry_prevents_playback() {
        let events = SessionEvents::default();
        assert!(!events.activate(
            || {
                events.interrupt();
                true
            },
            || panic!()
        ));
        assert!(events.take_pause());
        let mut attempts = 0;
        assert!(!events.activate(
            || {
                attempts += 1;
                false
            },
            || events.interrupt()
        ));
        assert_eq!(attempts, 1);
        assert!(events.take_pause());
    }

    #[test]
    fn handoff_retries_once_and_only_once() {
        for ready in [false, true] {
            let events = SessionEvents::default();
            let mut attempts = 0;
            let result = events.activate(
                || {
                    attempts += 1;
                    ready && attempts == 2
                },
                || {},
            );
            assert_eq!(result, ready);
            assert_eq!(attempts, 2);
        }
    }
}
