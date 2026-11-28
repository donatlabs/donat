//! Slowing down whoever is guessing passwords.
//!
//! Failed logins are counted per address being tried and per peer trying, in
//! memory, over a sliding window. Past the limit, further attempts on that key
//! are refused without looking at the password until the window has moved on.
//!
//! In memory means per replica and forgotten on restart. That is a deliberate
//! size: this is a brake on guessing, not an account lockout — it must never
//! be something an outsider can use to keep a person out for long, and it
//! must never need a database write to refuse a request.

use std::collections::HashMap;
use std::sync::Mutex;

/// Failed attempts allowed on one address inside one window.
pub const LIMIT: usize = 10;
/// And from one peer, across every address it tries. Higher, because a peer
/// is often a proxy or an office with many people behind it.
pub const PEER_LIMIT: usize = 100;
/// The window, in seconds.
pub const WINDOW_SECONDS: u64 = 15 * 60;
/// Past this many keys, the oldest half is forgotten. A flood of distinct
/// addresses must not be a way to grow this without bound.
const MAX_KEYS: usize = 50_000;

#[derive(Default)]
pub struct Throttle {
    failures: Mutex<HashMap<String, Vec<u64>>>,
}

impl Throttle {
    /// Whether an attempt on `key` may be looked at, at `now` (Unix seconds),
    /// given that `limit` failures are allowed inside one window. When it may
    /// not, how many seconds until it may.
    pub fn admit(&self, key: &str, limit: usize, now: u64) -> Result<(), u64> {
        let mut failures = self.failures.lock().unwrap_or_else(|e| e.into_inner());
        let Some(times) = failures.get_mut(key) else {
            return Ok(());
        };
        times.retain(|at| now.saturating_sub(*at) < WINDOW_SECONDS);
        if times.len() < limit {
            return Ok(());
        }
        // The window frees a slot when enough of its oldest failures leave it.
        let mut sorted = times.clone();
        sorted.sort_unstable();
        let oldest = sorted[sorted.len() - limit];
        Err((oldest + WINDOW_SECONDS).saturating_sub(now).max(1))
    }

    /// Record a failed attempt on `key`.
    pub fn failed(&self, key: &str, now: u64) {
        let mut failures = self.failures.lock().unwrap_or_else(|e| e.into_inner());
        if failures.len() >= MAX_KEYS && !failures.contains_key(key) {
            let mut newest: Vec<(String, u64)> = failures
                .iter()
                .map(|(key, times)| (key.clone(), times.iter().copied().max().unwrap_or(0)))
                .collect();
            newest.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
            newest.truncate(MAX_KEYS / 2);
            let keep: std::collections::HashSet<String> =
                newest.into_iter().map(|(key, _)| key).collect();
            failures.retain(|key, _| keep.contains(key));
        }
        let times = failures.entry(key.to_string()).or_default();
        times.retain(|at| now.saturating_sub(*at) < WINDOW_SECONDS);
        times.push(now);
    }

    /// Forget `key`'s failures: somebody who signed in is not guessing.
    pub fn succeeded(&self, key: &str) {
        self.failures
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attempts_are_admitted_until_the_limit_and_refused_after_it() {
        let throttle = Throttle::default();
        for attempt in 0..LIMIT as u64 {
            assert_eq!(
                throttle.admit("ada@example.test", LIMIT, 1_000 + attempt),
                Ok(())
            );
            throttle.failed("ada@example.test", 1_000 + attempt);
        }
        assert_eq!(
            throttle.admit("ada@example.test", LIMIT, 1_020),
            Err(1_000 + WINDOW_SECONDS - 1_020),
            "refused until the oldest failure leaves the window"
        );
        // Somebody else is not affected.
        assert_eq!(throttle.admit("grace@example.test", LIMIT, 1_020), Ok(()));
    }

    #[test]
    fn a_higher_limit_admits_what_a_lower_one_refuses() {
        let throttle = Throttle::default();
        for _ in 0..LIMIT {
            throttle.failed("peer", 1_000);
        }
        assert!(throttle.admit("peer", LIMIT, 1_001).is_err());
        assert_eq!(throttle.admit("peer", PEER_LIMIT, 1_001), Ok(()));
    }

    #[test]
    fn the_window_moves_on() {
        let throttle = Throttle::default();
        for _ in 0..LIMIT {
            throttle.failed("key", 1_000);
        }
        assert!(
            throttle
                .admit("key", LIMIT, 1_000 + WINDOW_SECONDS - 1)
                .is_err()
        );
        assert_eq!(throttle.admit("key", LIMIT, 1_000 + WINDOW_SECONDS), Ok(()));
    }

    #[test]
    fn a_success_forgets_the_failures_before_it() {
        let throttle = Throttle::default();
        for _ in 0..LIMIT {
            throttle.failed("key", 1_000);
        }
        throttle.succeeded("key");
        assert_eq!(throttle.admit("key", LIMIT, 1_001), Ok(()));
    }

    #[test]
    fn a_flood_of_keys_does_not_grow_without_bound() {
        let throttle = Throttle::default();
        for index in 0..(MAX_KEYS + 10) {
            throttle.failed(&format!("key-{index}"), index as u64);
        }
        let held = throttle.failures.lock().unwrap().len();
        assert!(held <= MAX_KEYS, "{held} keys held");
        // The most recent ones are the ones kept.
        assert!(
            throttle
                .failures
                .lock()
                .unwrap()
                .contains_key(&format!("key-{}", MAX_KEYS + 9))
        );
    }
}
