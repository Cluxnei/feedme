//! Throttling of logins and of what gives access, in memory: feedme is one process, and a restart forgiving everyone is fine.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::{Error, Result};

const WINDOW: Duration = Duration::from_secs(15 * 60);
/// From one address against one account. Keyed by both, so that nobody can lock somebody else out.
const PER_ACCOUNT: usize = 5;
/// From one address against any account.
const PER_CLIENT: usize = 30;
/// Memory bound. Past it, addresses whose window has passed are dropped.
const MAX_KEYS: usize = 10_000;

/// A client address, with a username or for all of them.
type Key = (String, Option<String>);

#[derive(Default)]
pub struct Throttle {
    attempts: Mutex<HashMap<Key, Vec<Instant>>>,
}

impl Throttle {
    /// Counts an attempt, or refuses it.
    pub fn attempt(&self, username: &str, client: &str) -> Result<()> {
        self.attempt_at(username, client, Instant::now())
    }

    /// Counts something that `who` does, or refuses it past `limit` in the window.
    pub fn count(&self, who: &str, limit: usize) -> Result<()> {
        self.take([((who.to_owned(), None), limit)], Instant::now())
    }

    /// Takes the last `count` back.
    pub fn forgive(&self, who: &str) {
        let mut attempts = self.attempts.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(times) = attempts.get_mut(&(who.to_owned(), None)) {
            times.pop();
        }
    }

    fn attempt_at(&self, username: &str, client: &str, now: Instant) -> Result<()> {
        // Usernames come from the request: keep the key short whatever is sent.
        let username: String = username.chars().take(33).collect();
        let keys = [
            ((client.to_owned(), Some(username)), PER_ACCOUNT),
            ((client.to_owned(), None), PER_CLIENT),
        ];
        self.take(keys, now)
    }

    fn take<const N: usize>(&self, keys: [(Key, usize); N], now: Instant) -> Result<()> {
        let mut attempts = self.attempts.lock().unwrap_or_else(PoisonError::into_inner);
        if attempts.len() > MAX_KEYS {
            attempts.retain(|_, times| times.iter().any(|time| now - *time < WINDOW));
        }
        for (key, limit) in &keys {
            let Some(times) = attempts.get_mut(key) else {
                continue;
            };
            times.retain(|time| now - *time < WINDOW);
            if times.len() >= *limit {
                let wait = WINDOW - (now - times[0]);
                return Err(Error::RateLimited {
                    retry_after: wait.as_secs() + 1,
                });
            }
        }
        for (key, _) in keys {
            attempts.entry(key).or_default().push(now);
        }
        Ok(())
    }

    /// Forgets the account's failures, and the successful attempt itself for the address.
    pub fn succeeded(&self, username: &str, client: &str) {
        let mut attempts = self.attempts.lock().unwrap_or_else(PoisonError::into_inner);
        attempts.remove(&(client.to_owned(), Some(username.to_owned())));
        if let Some(times) = attempts.get_mut(&(client.to_owned(), None)) {
            times.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_an_account_per_client_and_recovers() {
        let throttle = Throttle::default();
        let now = Instant::now();
        for _ in 0..PER_ACCOUNT {
            throttle.attempt_at("ana", "1.1.1.1", now).unwrap();
        }
        assert!(matches!(
            throttle.attempt_at("ana", "1.1.1.1", now),
            Err(Error::RateLimited { retry_after }) if retry_after > 800
        ));
        throttle.attempt_at("ana", "2.2.2.2", now).unwrap();
        throttle.attempt_at("bia", "1.1.1.1", now).unwrap();
        throttle.attempt_at("ana", "1.1.1.1", now + WINDOW).unwrap();
    }

    #[test]
    fn limits_a_client_across_accounts() {
        let throttle = Throttle::default();
        let now = Instant::now();
        for n in 0..PER_CLIENT {
            throttle
                .attempt_at(&format!("u{n}"), "1.1.1.1", now)
                .unwrap();
        }
        assert!(throttle.attempt_at("another", "1.1.1.1", now).is_err());
    }

    #[test]
    fn success_forgives() {
        let throttle = Throttle::default();
        for _ in 0..PER_CLIENT * 2 {
            throttle.attempt("ana", "1.1.1.1").unwrap();
            throttle.succeeded("ana", "1.1.1.1");
        }
    }
}
