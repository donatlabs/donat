//! Slowing down whoever is guessing passwords.
//!
//! Attempts are counted in memory over a sliding window, under three kinds of
//! key at once, each with its own limit:
//!
//! - **an address from one client** ([`LIMIT`]) — the brake on guessing one
//!   account. Keyed on the pair, so the person whose account is being guessed
//!   is not the one who is stopped: their own client has its own count.
//! - **an address from anywhere** ([`ADDRESS_LIMIT`]) — for a guess spread
//!   across many clients. High enough that reaching it takes a deliberate
//!   effort, because this is the one count an outsider can run up against
//!   somebody else.
//! - **a client across every address** ([`CLIENT_LIMIT`]) — for one client
//!   trying one password against many accounts.
//!
//! An attempt is counted when it is admitted, not when it fails, so requests
//! sent at once cannot all pass before any of them is counted; one that turns
//! out to be a sign-in is taken back off.
//!
//! In memory means per replica and forgotten on restart. That is a deliberate
//! size: this is a brake, not an account lockout, and it must never need a
//! database write to refuse a request.

use std::collections::HashMap;
use std::sync::Mutex;

/// Attempts allowed on one address from one client inside one window.
pub const LIMIT: usize = 10;
/// On one address, from every client together.
pub const ADDRESS_LIMIT: usize = 100;
/// From one client, across every address it tries.
pub const CLIENT_LIMIT: usize = 100;
/// Recovery requests one address may be the subject of inside one window on
/// this replica, whoever asks. Low, because each could be a message in
/// somebody's mailbox — and being refused costs the person nothing: a link
/// already sent still works. This is the bound that costs no database to
/// apply; the one that holds across replicas is the table's
/// (`users::start_recovery`).
pub const RECOVERY_LIMIT: usize = 3;
/// Refused sign-ins journaled from one client network inside one window, on
/// one replica. A refusal for the credentials is something anybody can cause
/// for any address, and each would be a row in `donat.auth_event`; past this,
/// the refusals are still refused and still counted, just not written down.
/// Counted per network, not per address: an IPv6 client picks any of the
/// addresses of its /64 (`super::client_network`).
pub const JOURNAL_LIMIT: usize = 20;
/// The window, in seconds.
pub const WINDOW_SECONDS: u64 = 15 * 60;
/// Past this many keys, the oldest half is forgotten. A flood of distinct
/// addresses must not be a way to grow this without bound.
const MAX_KEYS: usize = 50_000;

#[derive(Default)]
pub struct Throttle {
    attempts: Mutex<HashMap<String, Vec<u64>>>,
}

impl Throttle {
    /// Admit one attempt counted under every key in `keys`, each with its
    /// limit, at `now` (Unix seconds) — or refuse it, saying how many seconds
    /// until it would be admitted.
    ///
    /// All or nothing, under one lock: an attempt is either counted under all
    /// of its keys or under none.
    pub fn attempt(&self, keys: &[(&str, usize)], now: u64) -> Result<(), u64> {
        self.attempt_within(keys, WINDOW_SECONDS, now)
    }

    /// [`Throttle::attempt`], over a window of `window` seconds instead of
    /// [`WINDOW_SECONDS`].
    ///
    /// For a limit that is stated per some other span — starting a device
    /// flow is bounded per minute. A key is always counted over the same
    /// window: its attempts are pruned by whichever window it is asked about,
    /// so one key asked about over two windows would be counted over the
    /// shorter.
    pub fn attempt_within(&self, keys: &[(&str, usize)], window: u64, now: u64) -> Result<(), u64> {
        let mut attempts = self.attempts.lock().unwrap_or_else(|e| e.into_inner());
        let mut retry_after = 0;
        for (key, limit) in keys {
            let Some(times) = attempts.get_mut(*key) else {
                continue;
            };
            times.retain(|at| now.saturating_sub(*at) < window);
            if times.len() >= *limit {
                // The window frees a slot when enough of its oldest attempts
                // have left it.
                let mut sorted = times.clone();
                sorted.sort_unstable();
                let frees = sorted[sorted.len() - limit] + window;
                retry_after = retry_after.max(frees.saturating_sub(now).max(1));
            }
        }
        if retry_after > 0 {
            return Err(retry_after);
        }
        if attempts.len() + keys.len() > MAX_KEYS {
            forget_oldest(&mut attempts);
        }
        for (key, _) in keys {
            attempts.entry((*key).to_string()).or_default().push(now);
        }
        Ok(())
    }

    /// Forget everything counted under `key`: whoever just proved they are
    /// the account's owner was not guessing.
    pub fn clear(&self, key: &str) {
        self.attempts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
    }

    /// Take one attempt made at `at` back off `key`: it turned out not to be
    /// a guess, and should not count against everybody else who shares the
    /// key.
    pub fn forgive(&self, key: &str, at: u64) {
        let mut attempts = self.attempts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(times) = attempts.get_mut(key) {
            if let Some(position) = times.iter().rposition(|time| *time == at) {
                times.remove(position);
            }
            if times.is_empty() {
                attempts.remove(key);
            }
        }
    }
}

fn forget_oldest(attempts: &mut HashMap<String, Vec<u64>>) {
    let mut newest: Vec<(String, u64)> = attempts
        .iter()
        .map(|(key, times)| (key.clone(), times.iter().copied().max().unwrap_or(0)))
        .collect();
    newest.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
    newest.truncate(MAX_KEYS / 2);
    let keep: std::collections::HashSet<String> = newest.into_iter().map(|(key, _)| key).collect();
    attempts.retain(|key, _| keep.contains(key));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attempts_are_admitted_until_the_limit_and_refused_after_it() {
        let throttle = Throttle::default();
        for attempt in 0..LIMIT as u64 {
            assert_eq!(
                throttle.attempt(&[("pair", LIMIT)], 1_000 + attempt),
                Ok(())
            );
        }
        assert_eq!(
            throttle.attempt(&[("pair", LIMIT)], 1_020),
            Err(1_000 + WINDOW_SECONDS - 1_020),
            "refused until the oldest attempt leaves the window"
        );
        // Another key is not affected.
        assert_eq!(throttle.attempt(&[("another", LIMIT)], 1_020), Ok(()));
    }

    #[test]
    fn an_attempt_is_counted_under_every_key_or_under_none() {
        let throttle = Throttle::default();
        for _ in 0..3 {
            assert_eq!(
                throttle.attempt(&[("narrow", 3), ("wide", 100)], 1_000),
                Ok(())
            );
        }
        // The narrow key is full: the attempt is refused and the wide key is
        // not charged for it.
        assert!(
            throttle
                .attempt(&[("narrow", 3), ("wide", 100)], 1_001)
                .is_err()
        );
        assert_eq!(
            throttle.attempts.lock().unwrap().get("wide").map(Vec::len),
            Some(3)
        );
        // The wide key still admits what the narrow one does not share.
        assert_eq!(
            throttle.attempt(&[("other-narrow", 3), ("wide", 100)], 1_001),
            Ok(())
        );
    }

    #[test]
    fn the_longest_wait_among_the_keys_is_the_one_reported() {
        let throttle = Throttle::default();
        assert_eq!(throttle.attempt(&[("early", 1)], 1_000), Ok(()));
        assert_eq!(throttle.attempt(&[("late", 1)], 1_100), Ok(()));
        assert_eq!(
            throttle.attempt(&[("early", 1), ("late", 1)], 1_200),
            Err(1_100 + WINDOW_SECONDS - 1_200)
        );
    }

    #[test]
    fn the_window_moves_on() {
        let throttle = Throttle::default();
        for _ in 0..LIMIT {
            assert_eq!(throttle.attempt(&[("key", LIMIT)], 1_000), Ok(()));
        }
        assert!(
            throttle
                .attempt(&[("key", LIMIT)], 1_000 + WINDOW_SECONDS - 1)
                .is_err()
        );
        assert_eq!(
            throttle.attempt(&[("key", LIMIT)], 1_000 + WINDOW_SECONDS),
            Ok(())
        );
    }

    #[test]
    fn a_sign_in_clears_its_own_key_and_is_taken_back_off_the_shared_ones() {
        let throttle = Throttle::default();
        for _ in 0..LIMIT {
            assert_eq!(
                throttle.attempt(&[("pair", LIMIT), ("client", 100)], 1_000),
                Ok(())
            );
        }
        throttle.clear("pair");
        throttle.forgive("client", 1_000);
        assert_eq!(throttle.attempt(&[("pair", LIMIT)], 1_001), Ok(()));
        assert_eq!(
            throttle
                .attempts
                .lock()
                .unwrap()
                .get("client")
                .map(Vec::len),
            Some(LIMIT - 1),
            "one attempt forgiven, the failures before it still counted"
        );
        // Forgiving the last attempt on a key leaves nothing behind.
        throttle.forgive("pair", 1_001);
        assert!(!throttle.attempts.lock().unwrap().contains_key("pair"));
        // And forgiving what was never counted changes nothing.
        throttle.forgive("absent", 1);
    }

    #[test]
    fn a_limit_may_be_counted_over_a_window_of_its_own() {
        let throttle = Throttle::default();
        for _ in 0..3 {
            assert_eq!(throttle.attempt_within(&[("minute", 3)], 60, 1_000), Ok(()));
        }
        assert_eq!(
            throttle.attempt_within(&[("minute", 3)], 60, 1_030),
            Err(30),
            "refused until the oldest attempt is a minute old"
        );
        assert_eq!(throttle.attempt_within(&[("minute", 3)], 60, 1_060), Ok(()));
    }

    #[test]
    fn a_flood_of_keys_does_not_grow_without_bound() {
        let throttle = Throttle::default();
        for index in 0..(MAX_KEYS + 10) {
            let key = format!("key-{index}");
            assert_eq!(
                throttle.attempt(&[(key.as_str(), LIMIT)], index as u64),
                Ok(())
            );
        }
        let held = throttle.attempts.lock().unwrap().len();
        assert!(held <= MAX_KEYS, "{held} keys held");
        // The most recent ones are the ones kept.
        assert!(
            throttle
                .attempts
                .lock()
                .unwrap()
                .contains_key(&format!("key-{}", MAX_KEYS + 9))
        );
    }
}
