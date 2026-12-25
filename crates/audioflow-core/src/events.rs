use std::collections::VecDeque;
use std::sync::mpsc::{RecvError, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};

use crate::model::{
    AppUpdateProgress, HardwareState, ProcessSwitchEvent, SoftEqInstallProgress, UpdateCheckResult,
};
use crate::state::lock_unpoison;

/// Semantic intent of a floating HUD notice. The producer decides the meaning;
/// the HUD renderer only maps it to colors and layout, so localized badge text
/// can never change how a notice is styled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudNoticeKind {
    Volume,
    Muted,
    PeqOn,
    PeqOff,
    Gain,
    Output,
    Auto,
    Info,
}

#[derive(Debug, Clone)]
pub enum CoreEvent {
    DevicesChanged,
    VolumeChanged {
        endpoint_id: String,
        volume: f32,
        muted: bool,
    },
    HardwareSynced {
        endpoint_id: String,
        hardware: HardwareState,
        full: bool,
    },
    ProcessProfileSwitched(ProcessSwitchEvent),
    UpdateAvailable(UpdateCheckResult),
    UpdateProgress(AppUpdateProgress),
    SoftEqProgress(SoftEqInstallProgress),
    TrayMenuChanged,
    HotkeysConfigChanged,
    HotkeyConflictsChanged,
    ProfileApplyRequested {
        profile_id: String,
        device_key: Option<String>,
    },
    HeadphoneApplyRequested {
        headphone_id: String,
        endpoint_id: String,
    },
    QuitRequested,
    HudNotice {
        title: String,
        subtitle: String,
        badge: Option<String>,
        kind: HudNoticeKind,
        is_auto: bool,
    },
}

/// Upper bound of pending events per subscriber. Prevents a stalled consumer
/// (or a burst of hardware reads) from growing memory without limit.
const MAX_PENDING_EVENTS: usize = 256;

struct SubscriberQueue {
    events: Mutex<VecDeque<CoreEvent>>,
    ready: Condvar,
}

fn is_coalescable(ev: &CoreEvent) -> bool {
    matches!(
        ev,
        CoreEvent::TrayMenuChanged
            | CoreEvent::HardwareSynced { .. }
            | CoreEvent::VolumeChanged { .. }
            | CoreEvent::UpdateProgress(_)
            | CoreEvent::HotkeyConflictsChanged
    )
}

fn endpoint_key(ev: &CoreEvent) -> Option<&str> {
    match ev {
        CoreEvent::VolumeChanged { endpoint_id, .. }
        | CoreEvent::HardwareSynced { endpoint_id, .. } => Some(endpoint_id.as_str()),
        _ => None,
    }
}

impl SubscriberQueue {
    fn new() -> Self {
        Self {
            events: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
        }
    }

    fn push(&self, event: CoreEvent) {
        let mut events = lock_unpoison(&self.events);
        if events.len() >= MAX_PENDING_EVENTS {
            // Prefer evicting an outdated snapshot/coalescable event over an
            // explicit command such as QuitRequested. When the incoming update
            // belongs to an endpoint, evict an older update for that SAME endpoint
            // first so another endpoint's only pending update is never dropped.
            let incoming_ep = endpoint_key(&event);
            let same_ep_evict = incoming_ep.and_then(|ep| {
                events.iter().position(|queued| {
                    is_coalescable(queued) && endpoint_key(queued) == Some(ep)
                })
            });
            let evict = same_ep_evict
                .or_else(|| events.iter().position(is_coalescable))
                .unwrap_or(0);
            events.remove(evict);
        }
        events.push_back(event);
        drop(events);
        self.ready.notify_one();
    }
}

struct Subscriber {
    queue: Arc<SubscriberQueue>,
    filter: Box<dyn Fn(&CoreEvent) -> bool + Send>,
}

pub struct EventReceiver {
    queue: Arc<SubscriberQueue>,
}

impl EventReceiver {
    pub fn try_recv(&self) -> Result<CoreEvent, TryRecvError> {
        let mut events = lock_unpoison(&self.queue.events);
        events.pop_front().ok_or(TryRecvError::Empty)
    }

    pub fn recv(&self) -> Result<CoreEvent, RecvError> {
        let mut events = lock_unpoison(&self.queue.events);
        loop {
            if let Some(event) = events.pop_front() {
                return Ok(event);
            }
            events = self
                .queue
                .ready
                .wait(events)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
}

#[derive(Default)]
pub struct EventHub {
    subscribers: Mutex<Vec<Subscriber>>,
}

impl EventHub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe(&self) -> EventReceiver {
        self.subscribe_matching(|_| true)
    }

    /// Subscribe to only the events a consumer actually handles. Filtered-out
    /// events are never cloned into that subscriber's queue.
    pub fn subscribe_matching<F>(&self, filter: F) -> EventReceiver
    where
        F: Fn(&CoreEvent) -> bool + Send + 'static,
    {
        let queue = Arc::new(SubscriberQueue::new());
        lock_unpoison(&self.subscribers).push(Subscriber {
            queue: Arc::clone(&queue),
            filter: Box::new(filter),
        });
        EventReceiver { queue }
    }

    pub fn emit(&self, event: CoreEvent) {
        let mut subs = lock_unpoison(&self.subscribers);
        // `EventReceiver` holds the only other strong reference to its queue, so
        // a strong count of 1 here means the receiver was dropped: prune it.
        subs.retain(|s| Arc::strong_count(&s.queue) > 1);
        for subscriber in subs.iter() {
            if (subscriber.filter)(&event) {
                subscriber.queue.push(event.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtered_subscriber_receives_only_matching_events_without_cloning_others() {
        let hub = EventHub::new();
        let filtered = hub.subscribe_matching(|event| matches!(event, CoreEvent::QuitRequested));
        let all = hub.subscribe();
        hub.emit(CoreEvent::TrayMenuChanged);
        hub.emit(CoreEvent::QuitRequested);
        assert!(matches!(filtered.try_recv(), Ok(CoreEvent::QuitRequested)));
        assert!(filtered.try_recv().is_err());
        assert!(matches!(all.try_recv(), Ok(CoreEvent::TrayMenuChanged)));
        assert!(matches!(all.try_recv(), Ok(CoreEvent::QuitRequested)));
    }

    #[test]
    fn subscriber_queue_is_bounded_and_keeps_newest() {
        let hub = EventHub::new();
        let rx = hub.subscribe();
        for index in 0..(MAX_PENDING_EVENTS + 32) {
            hub.emit(CoreEvent::VolumeChanged {
                endpoint_id: "ep".to_string(),
                volume: index as f32,
                muted: false,
            });
        }
        let mut count = 0usize;
        let mut last = None;
        while let Ok(event) = rx.try_recv() {
            count += 1;
            last = Some(event);
        }
        assert_eq!(count, MAX_PENDING_EVENTS);
        assert!(matches!(
            last,
            Some(CoreEvent::VolumeChanged { volume, .. }) if (volume - (MAX_PENDING_EVENTS + 31) as f32).abs() < 0.01
        ));
    }

    #[test]
    fn full_queue_evicts_same_endpoint_updates_before_other_endpoints() {
        let hub = EventHub::new();
        let rx = hub.subscribe();
        hub.emit(CoreEvent::VolumeChanged {
            endpoint_id: "ep-other".to_string(),
            volume: 0.5,
            muted: false,
        });
        for index in 0..MAX_PENDING_EVENTS {
            hub.emit(CoreEvent::VolumeChanged {
                endpoint_id: "ep-busy".to_string(),
                volume: index as f32,
                muted: false,
            });
        }
        // One slot overflowed; "ep-other" must still be present.
        let mut saw_other = false;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, CoreEvent::VolumeChanged { ref endpoint_id, .. } if endpoint_id == "ep-other") {
                saw_other = true;
            }
        }
        assert!(saw_other, "busy endpoint must not evict other endpoint's update");
    }

    #[test]
    fn dropped_receivers_are_pruned_on_emit() {
        let hub = EventHub::new();
        {
            let _temp = hub.subscribe();
            assert_eq!(lock_unpoison(&hub.subscribers).len(), 1);
        }
        hub.emit(CoreEvent::TrayMenuChanged);
        assert_eq!(lock_unpoison(&hub.subscribers).len(), 0);
    }
}
