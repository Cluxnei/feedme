//! Throttling of logins and of what gives access, in memory: feedme is one process, and a restart forgiving everyone is fine.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::{Error, Result};

const WINDOW: Duration = Duration::from_secs(15 * 60);
/// From one address against one account. Keyed by both, so that nobody can lock somebody else out.
const PER_ACCOUNT: usize = 5;
/// From one address against any account.
const PER_CLIENT: usize = 30;
/// Against one account from everywhere together, from browsers that never logged in to it. Past it they
/// share one attempt each `SLOWED`: a stranger who keeps taking it can still keep the person out of a
/// browser that is new to them, but never out of the ones they logged in with before, which do not count.
const PER_ACCOUNT_ANYWHERE: usize = 20;
const SLOWED: Duration = Duration::from_secs(20);
/// Memory bound. Past it, addresses whose window has passed are dropped.
const MAX_KEYS: usize = 10_000;

/// A client address, with a username or for all of them.
type Key = (String, Option<String>);

#[derive(Default)]
pub struct Throttle {
    attempts: Mutex<HashMap<Key, Vec<Instant>>>,
    /// By username.
    anywhere: Mutex<HashMap<String, Vec<Instant>>>,
}

/// Who an address is counted as. One customer of a provider has a whole /64 of IPv6, so that is what
/// counts, and an IPv4 address is itself however it is written.
fn network(client: &str) -> String {
    match client
        .parse::<IpAddr>()
        .map(|address| address.to_canonical())
    {
        Ok(IpAddr::V6(address)) => {
            let [a, b, c, d, ..] = address.segments();
            format!("{}/64", Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0))
        }
        Ok(address) => address.to_string(),
        Err(_) => client.to_owned(),
    }
}

/// Usernames come from the request: keep the key short whatever is sent.
fn key(username: &str) -> String {
    username.chars().take(33).collect()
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
        let client = network(client);
        let keys = [
            ((client.clone(), Some(key(username))), PER_ACCOUNT),
            ((client, None), PER_CLIENT),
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

    /// Counts an attempt from a browser that never logged in to the account, or asks it to wait.
    pub fn attempt_as_stranger(&self, username: &str) -> Result<()> {
        self.attempt_as_stranger_at(username, Instant::now())
    }

    fn attempt_as_stranger_at(&self, username: &str, now: Instant) -> Result<()> {
        let mut accounts = self.anywhere.lock().unwrap_or_else(PoisonError::into_inner);
        if accounts.len() > MAX_KEYS {
            accounts.retain(|_, times| times.iter().any(|time| now - *time < WINDOW));
        }
        let times = accounts.entry(key(username)).or_default();
        times.retain(|time| now - *time < WINDOW);
        if let Some(last) = times.last().filter(|_| times.len() >= PER_ACCOUNT_ANYWHERE)
            && now - *last < SLOWED
        {
            let wait = SLOWED - (now - *last);
            return Err(Error::RateLimited {
                retry_after: wait.as_secs() + 1,
            });
        }
        times.push(now);
        Ok(())
    }

    /// Forgets an attempt that turned out to be the person's, on a browser new to them.
    pub fn succeeded_as_stranger(&self, username: &str) {
        let mut accounts = self.anywhere.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(times) = accounts.get_mut(&key(username)) {
            times.pop();
        }
    }

    /// Forgets the account's failures, and the successful attempt itself for the address.
    pub fn succeeded(&self, username: &str, client: &str) {
        let client = network(client);
        let mut attempts = self.attempts.lock().unwrap_or_else(PoisonError::into_inner);
        attempts.remove(&(client.clone(), Some(key(username))));
        if let Some(times) = attempts.get_mut(&(client, None)) {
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
    fn an_ipv6_network_is_one_client() {
        let throttle = Throttle::default();
        let now = Instant::now();
        let attempt = |client: &str| throttle.attempt_at("ana", client, now);
        for n in 0..PER_ACCOUNT {
            attempt(&format!("2001:db8:0:1::{n}")).unwrap();
        }
        assert!(attempt("2001:db8:0:1:ffff::9").is_err());
        attempt("2001:db8:0:2::1").unwrap();
        // The same IPv4 address, in both ways to write it.
        for _ in 0..PER_ACCOUNT {
            attempt("192.0.2.1").unwrap();
        }
        assert!(attempt("::ffff:192.0.2.1").is_err());
        throttle.succeeded("ana", "::ffff:192.0.2.1");
        attempt("192.0.2.1").unwrap();
    }

    #[test]
    fn an_account_slows_strangers_down() {
        let throttle = Throttle::default();
        let now = Instant::now();
        for _ in 0..PER_ACCOUNT_ANYWHERE {
            throttle.attempt_as_stranger_at("ana", now).unwrap();
        }
        assert!(matches!(
            throttle.attempt_as_stranger_at("ana", now),
            Err(Error::RateLimited { retry_after }) if retry_after <= SLOWED.as_secs() + 1
        ));
        throttle.attempt_as_stranger_at("bia", now).unwrap();
        throttle
            .attempt_as_stranger_at("ana", now + SLOWED)
            .unwrap();
        assert!(
            throttle
                .attempt_as_stranger_at("ana", now + SLOWED)
                .is_err()
        );
    }

    #[test]
    fn logging_in_on_many_new_browsers_is_no_guessing() {
        let throttle = Throttle::default();
        for _ in 0..PER_ACCOUNT_ANYWHERE * 2 {
            throttle.attempt_as_stranger("ana").unwrap();
            throttle.succeeded_as_stranger("ana");
        }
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
