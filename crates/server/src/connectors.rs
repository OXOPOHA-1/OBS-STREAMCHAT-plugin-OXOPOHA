//! The set of running connectors.
//!
//! Saving the settings must not cut chats that did not change: a connector whose key is still
//! wanted keeps running, only removed ones stop and only new ones start.

use std::sync::Arc;

use parking_lot::Mutex;
use streamchat_core::Connector;

#[derive(Default)]
pub struct ConnectorSet {
    running: Mutex<Vec<Arc<dyn Connector>>>,
}

impl ConnectorSet {
    pub fn new() -> ConnectorSet {
        ConnectorSet::default()
    }

    /// Makes the running set equal to `wanted` (compared by key, first occurrence wins).
    /// Returns how many connectors were started and stopped.
    pub fn apply(&self, wanted: Vec<Arc<dyn Connector>>) -> (usize, usize) {
        let mut running = self.running.lock();
        let mut old: Vec<Arc<dyn Connector>> = std::mem::take(&mut *running);
        let mut fresh: Vec<Arc<dyn Connector>> = Vec::new();
        for c in wanted {
            if running.iter().any(|r| r.key() == c.key()) {
                continue;
            }
            match old.iter().position(|o| o.key() == c.key()) {
                Some(i) => running.push(old.swap_remove(i)),
                None => {
                    running.push(c.clone());
                    fresh.push(c);
                }
            }
        }
        let (started, stopped) = (fresh.len(), old.len());
        // Stop first: a renamed channel should release its resources before the new one connects.
        for c in old {
            c.stop();
        }
        for c in fresh {
            c.start();
        }
        (started, stopped)
    }

    /// "Find the stream now" for every connector.
    pub fn refresh_all(&self) {
        let all: Vec<Arc<dyn Connector>> = self.running.lock().clone();
        for c in all {
            c.refresh();
        }
    }

    pub fn stop_all(&self) {
        let all: Vec<Arc<dyn Connector>> = std::mem::take(&mut *self.running.lock());
        for c in all {
            c.stop();
        }
    }

    pub fn keys(&self) -> Vec<String> {
        self.running.lock().iter().map(|c| c.key().to_string()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Counters {
        started: AtomicUsize,
        stopped: AtomicUsize,
        refreshed: AtomicUsize,
    }

    struct Fake {
        key: String,
        counters: Arc<Counters>,
    }

    impl Connector for Fake {
        fn key(&self) -> &str {
            &self.key
        }
        fn start(self: Arc<Self>) {
            self.counters.started.fetch_add(1, Ordering::SeqCst);
        }
        fn stop(&self) {
            self.counters.stopped.fetch_add(1, Ordering::SeqCst);
        }
        fn refresh(&self) {
            self.counters.refreshed.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn unchanged_connectors_keep_running() {
        let counters = Arc::new(Counters::default());
        let make = |keys: &[&str]| -> Vec<Arc<dyn Connector>> {
            keys.iter()
                .map(|k| Arc::new(Fake { key: (*k).to_string(), counters: counters.clone() }) as Arc<dyn Connector>)
                .collect()
        };
        let set = ConnectorSet::new();
        assert_eq!(set.apply(make(&["twitch:a", "kick:b", "twitch:a"])), (2, 0));
        assert_eq!(set.apply(make(&["twitch:a", "youtube:ch:c"])), (1, 1));
        assert_eq!(set.keys(), ["twitch:a", "youtube:ch:c"]);
        set.refresh_all();
        set.stop_all();
        let n = |a: &AtomicUsize| a.load(Ordering::SeqCst);
        assert_eq!((n(&counters.started), n(&counters.stopped), n(&counters.refreshed)), (3, 3, 2));
        assert!(set.keys().is_empty());
    }
}
