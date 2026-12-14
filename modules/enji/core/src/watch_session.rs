//! Audio interruptions and output changes can overlap and arrive in either order.
//! Signal handlers never touch the engine. Only the worker decides to resume.
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    Began,
    Ended { should_resume: bool },
    Detached,
    RouteChanged,
    Reset,
}

impl Event {
    pub fn pauses(&self) -> bool {
        matches!(self, Self::Began | Self::Detached | Self::Reset)
    }
}

/// One permission per playing track. Changing tracks or manually pausing
/// cancels it. A headset reconnect alone cannot override an interruption.
#[derive(Default)]
pub(crate) struct Recovery {
    token: Option<u64>,
    interrupted: bool,
    detached: Option<Instant>,
}

impl Recovery {
    pub fn cancel(&mut self) {
        *self = Self::default();
    }

    pub fn waiting_for_end(&self) -> bool {
        self.interrupted
    }

    pub fn observe(
        &mut self,
        token: u64,
        mut was_playing: bool,
        events: &[Event],
        same_headphones: bool,
        now: Instant,
    ) -> bool {
        if self.token != Some(token) {
            self.cancel();
        }
        let mut offered = false;
        for event in events {
            match event {
                Event::Began | Event::Detached => {
                    if was_playing {
                        self.token = Some(token);
                    }
                    was_playing = false;
                    offered = false;
                    if self.token.is_some() {
                        if *event == Event::Began {
                            self.interrupted = true;
                        } else {
                            self.detached.get_or_insert(now);
                        }
                    }
                }
                Event::Ended {
                    should_resume: true,
                } if self.interrupted => {
                    self.interrupted = false;
                    offered = true;
                    // Audio focus can return before the headset switches back.
                    self.detached = Some(now);
                }
                Event::Ended {
                    should_resume: true,
                } => {}
                Event::RouteChanged => offered = self.detached.is_some(),
                Event::Reset
                | Event::Ended {
                    should_resume: false,
                } => {
                    self.cancel();
                    was_playing = false;
                    offered = false;
                }
            }
        }
        // No timers while paused. Check the age when watchOS reports a route.
        if !self.interrupted
            && self
                .detached
                .is_some_and(|at| now.duration_since(at) > Duration::from_secs(30))
        {
            self.cancel();
        }
        if offered && self.token.is_some() && !self.interrupted && same_headphones {
            self.cancel();
            return true;
        }
        false
    }
}

#[derive(Default)]
pub(crate) struct SessionEvents {
    pending: Mutex<Vec<Event>>,
    rebuild: AtomicBool,
}

impl SessionEvents {
    pub fn push(&self, event: Event) {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if event.pauses() {
            self.invalidate();
        }
        pending.push(event);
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

    pub fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn pause_pending(&self) -> bool {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(Event::pauses)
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
    use Event::*;

    const ALLOW: Event = Ended {
        should_resume: true,
    };
    const DENY: Event = Ended {
        should_resume: false,
    };

    #[test]
    fn watch_interruption_resumes_the_same_playing_track_just_once() {
        let now = Instant::now();
        let mut r = Recovery::default();
        assert!(!r.observe(1, false, &[Began, ALLOW], true, now));
        assert!(!r.observe(1, true, &[Began], true, now));
        assert!(r.waiting_for_end());
        assert!(r.observe(1, false, &[ALLOW], true, now));
        assert!(!r.observe(1, false, &[ALLOW, RouteChanged], true, now));
        let events = SessionEvents::default();
        events.push(Began);
        events.push(ALLOW);
        assert!(events.pause_pending());
        assert!(r.observe(2, true, &events.take(), true, now));
        assert!(!events.pause_pending());
    }

    #[test]
    fn watch_manual_pause_replacement_reset_and_denial_veto_resumption() {
        let now = Instant::now();
        let mut r = Recovery::default();
        for veto in [DENY, Reset] {
            assert!(!r.observe(1, true, &[Began, Detached, veto], true, now));
            assert!(!r.observe(1, false, &[RouteChanged, ALLOW], true, now));
        }
        assert!(!r.observe(1, true, &[Began], true, now));
        r.cancel();
        assert!(!r.observe(1, false, &[ALLOW], true, now));
        assert!(!r.observe(1, true, &[Began], true, now));
        assert!(!r.observe(2, true, &[ALLOW], true, now));
        assert!(!r.observe(1, false, &[ALLOW], true, now));
    }

    #[test]
    fn watch_reconnect_cannot_preempt_a_call_or_play_on_a_different_output() {
        let now = Instant::now();
        let mut r = Recovery::default();
        assert!(!r.observe(1, true, &[RouteChanged], true, now));
        assert!(!r.observe(1, true, &[Detached], false, now));
        assert!(!r.observe(1, false, &[RouteChanged], false, now));
        assert!(r.observe(1, false, &[RouteChanged], true, now));
        assert!(!r.observe(1, true, &[Began, Detached, RouteChanged], true, now));
        assert!(!r.observe(1, false, &[RouteChanged], true, now));
        assert!(!r.observe(1, false, &[ALLOW], false, now));
        assert!(r.observe(1, false, &[RouteChanged], true, now));
        assert!(!r.observe(1, true, &[Detached, Began, ALLOW, Detached], true, now));
        assert!(!r.observe(
            1,
            false,
            &[RouteChanged],
            true,
            now + Duration::from_secs(31)
        ));
        assert!(!r.observe(1, true, &[Began, Detached], false, now));
        assert!(!r.observe(
            1,
            false,
            &[RouteChanged],
            true,
            now + Duration::from_secs(45)
        ));
        assert!(r.observe(1, false, &[ALLOW], true, now + Duration::from_secs(60)));
    }

    #[test]
    fn explicit_play_recovers_without_an_interruption_end() {
        let events = SessionEvents::default();
        events.push(Event::Began);
        assert!(!events.activate(|| panic!(), || panic!()));
        assert_eq!(events.take(), [Event::Began]);
        assert!(events.activate(|| true, || panic!()));
        assert!(events.needs_rebuild());
        assert!(events.take_rebuild());
        assert!(!events.take_rebuild());
        assert!(events.take().is_empty());
    }

    #[test]
    fn disconnect_during_activation_or_retry_prevents_playback() {
        let events = SessionEvents::default();
        assert!(!events.activate(
            || {
                events.push(Event::Detached);
                true
            },
            || panic!()
        ));
        assert_eq!(events.take(), [Event::Detached]);
        let mut attempts = 0;
        assert!(!events.activate(
            || {
                attempts += 1;
                false
            },
            || events.push(Event::Detached)
        ));
        assert_eq!(attempts, 1);
        assert_eq!(events.take(), [Event::Detached]);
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
