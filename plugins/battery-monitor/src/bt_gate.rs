// RFCOMM session spacing for Bluetooth headphones and earbuds. A failed session
// backs off for 5, 10, 20, then 30 minutes. Disconnecting forgets the entry.

use std::collections::BTreeMap;

const MIN_GAP_MS: u64 = 5 * 60 * 1000;
const BACKOFF_BASE_MS: u64 = 5 * 60 * 1000;
const BACKOFF_MAX_MS: u64 = 30 * 60 * 1000;

struct Entry<T> {
    next: u64,
    failures: u32,
    last: Option<T>,
}

/// Tracks when each Bluetooth device may next open an RFCOMM session.
pub struct Gate<T: Clone> {
    devices: BTreeMap<u64, Entry<T>>,
}

impl<T: Clone> Gate<T> {
    /// Creates an empty gate.
    pub const fn new() -> Self {
        Self {
            devices: BTreeMap::new(),
        }
    }

    /// Returns whether a session to `addr` may be opened at `now` milliseconds.
    pub fn may_open(&self, addr: u64, now: u64) -> bool {
        self.devices.get(&addr).is_none_or(|entry| now >= entry.next)
    }

    /// Records a successful session and saves its reading for the next five minutes.
    pub fn succeeded(&mut self, addr: u64, now: u64, status: &T) {
        self.devices.insert(
            addr,
            Entry {
                next: now.saturating_add(MIN_GAP_MS),
                failures: 0,
                last: Some(status.clone()),
            },
        );
    }

    /// Records a failed session and applies the next backoff interval.
    pub fn failed(&mut self, addr: u64, now: u64) {
        let entry = self.devices.entry(addr).or_insert_with(|| Entry {
            next: 0,
            failures: 0,
            last: None,
        });
        let shift = entry.failures.min(3);
        entry.failures = entry.failures.saturating_add(1);
        let delay = (BACKOFF_BASE_MS << shift).min(BACKOFF_MAX_MS);
        entry.next = now.saturating_add(delay);
        entry.last = None;
    }

    /// Returns the saved reading, if the last session succeeded.
    pub fn last(&self, addr: u64) -> Option<&T> {
        self.devices.get(&addr).and_then(|entry| entry.last.as_ref())
    }

    /// Forgets devices whose addresses are absent from `connected`.
    pub fn keep(&mut self, connected: &[u64]) {
        self.devices
            .retain(|addr, _| connected.contains(addr));
    }
}

impl<T: Clone> Default for Gate<T> {
    fn default() -> Self {
        Self::new()
    }
}
