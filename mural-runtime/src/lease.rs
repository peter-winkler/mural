//! Render-inhibit leases: time-limited requests from outside callers (e.g. a
//! GPU benchmark script) to keep the wallpaper paused.
//!
//! Each lease has a reason, an opaque token and a deadline. The runtime holds
//! `PauseReason::Lease` while at least one lease is live; a lease ends when its
//! holder releases it or its TTL runs out, so a crashed caller cannot leave the
//! wallpaper frozen. The table is pure bookkeeping: time is passed in, and the
//! runtime drives expiry from a glib timer (see `runtime::RenderInhibit`).

use serde::Serialize;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::time::{Duration, Instant};

/// Longest lease a caller may take; longer requests are capped to this.
pub const MAX_LEASE_TTL_SECS: u64 = 86_400;
/// Live leases one runtime keeps, so a looping caller cannot grow it unbounded.
const MAX_LEASES: usize = 256;
/// Reasons are for display (`status`); longer ones are cut to this many chars.
const MAX_REASON_CHARS: usize = 200;

/// A lease as reported to callers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LeaseInfo {
    pub token: String,
    pub reason: String,
    /// Whole seconds until the lease expires, rounded up.
    pub expires_in: u64,
}

struct Lease {
    token: String,
    reason: String,
    expires_at: Instant,
}

impl Lease {
    fn info(&self, now: Instant) -> LeaseInfo {
        let left = self.expires_at.saturating_duration_since(now);
        LeaseInfo {
            token: self.token.clone(),
            reason: self.reason.clone(),
            expires_in: left.as_secs() + u64::from(left.subsec_nanos() > 0),
        }
    }
}

/// The live leases of one runtime. Every operation first drops leases whose
/// deadline has passed, so an expired token is unknown even before the expiry
/// timer has fired.
pub struct LeaseTable {
    leases: Vec<Lease>,
    issued: u64,
    token_key: RandomState,
}

impl LeaseTable {
    pub fn new() -> Self {
        Self {
            leases: Vec::new(),
            issued: 0,
            token_key: RandomState::new(),
        }
    }

    /// Take a new lease for `ttl_secs` (capped at [`MAX_LEASE_TTL_SECS`]).
    pub fn acquire(
        &mut self,
        reason: &str,
        ttl_secs: u64,
        now: Instant,
    ) -> Result<LeaseInfo, String> {
        self.expire(now);
        let ttl = checked_ttl(ttl_secs)?;
        let reason = reason.trim();
        if reason.is_empty() {
            return Err("reason is required".into());
        }
        if self.leases.len() >= MAX_LEASES {
            return Err(format!("too many leases (limit {MAX_LEASES})"));
        }
        let token = self.new_token();
        let lease = Lease {
            token,
            reason: reason.chars().take(MAX_REASON_CHARS).collect(),
            expires_at: now + ttl,
        };
        let info = lease.info(now);
        self.leases.push(lease);
        Ok(info)
    }

    /// Restart a live lease's TTL at `ttl_secs` from now.
    pub fn renew(&mut self, token: &str, ttl_secs: u64, now: Instant) -> Result<LeaseInfo, String> {
        self.expire(now);
        let ttl = checked_ttl(ttl_secs)?;
        let lease = self
            .leases
            .iter_mut()
            .find(|l| l.token == token)
            .ok_or("unknown token")?;
        lease.expires_at = now + ttl;
        Ok(lease.info(now))
    }

    /// Release a live lease. Returns it, or `None` for an unknown or expired token.
    pub fn release(&mut self, token: &str, now: Instant) -> Option<LeaseInfo> {
        self.expire(now);
        let index = self.leases.iter().position(|l| l.token == token)?;
        Some(self.leases.remove(index).info(now))
    }

    /// Drop every lease whose deadline is at or before `now`; returns them.
    pub fn expire(&mut self, now: Instant) -> Vec<LeaseInfo> {
        let mut expired = Vec::new();
        self.leases.retain(|l| {
            let live = l.expires_at > now;
            if !live {
                expired.push(l.info(now));
            }
            live
        });
        expired
    }

    pub fn is_empty(&self) -> bool {
        self.leases.is_empty()
    }

    /// Live leases in the order they were taken.
    pub fn list(&mut self, now: Instant) -> Vec<LeaseInfo> {
        self.expire(now);
        self.leases.iter().map(|l| l.info(now)).collect()
    }

    /// The earliest deadline among live leases.
    pub fn next_expiry(&self) -> Option<Instant> {
        self.leases.iter().map(|l| l.expires_at).min()
    }

    fn new_token(&mut self) -> String {
        loop {
            self.issued += 1;
            let mut hasher = self.token_key.build_hasher();
            hasher.write_u64(self.issued);
            let token = format!("{:016x}", hasher.finish());
            if !self.leases.iter().any(|l| l.token == token) {
                return token;
            }
        }
    }
}

fn checked_ttl(ttl_secs: u64) -> Result<Duration, String> {
    if ttl_secs == 0 {
        return Err("ttl must be at least 1 second".into());
    }
    Ok(Duration::from_secs(ttl_secs.min(MAX_LEASE_TTL_SECS)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leases_are_counted_until_the_last_is_released() {
        let now = Instant::now();
        let mut table = LeaseTable::new();
        let a = table.acquire("bench", 60, now).unwrap();
        let b = table.acquire("nested", 60, now).unwrap();
        assert_ne!(a.token, b.token);
        assert_eq!(a.expires_in, 60);
        assert!(table.release(&a.token, now).is_some());
        assert!(!table.is_empty(), "the nested lease still holds");
        assert!(table.release(&b.token, now).is_some());
        assert!(table.is_empty());
    }

    #[test]
    fn leases_expire_at_their_deadline() {
        let now = Instant::now();
        let mut table = LeaseTable::new();
        let short = table.acquire("short", 5, now).unwrap();
        table.acquire("long", 10, now).unwrap();
        assert_eq!(table.next_expiry(), Some(now + Duration::from_secs(5)));
        let left = table.list(now + Duration::from_millis(4_500));
        assert_eq!(
            left.iter().map(|l| l.expires_in).collect::<Vec<_>>(),
            [1, 6]
        );
        let expired = table.expire(now + Duration::from_secs(5));
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].token, short.token);
        assert!(!table.is_empty());
        assert!(table.expire(now + Duration::from_secs(10)).len() == 1 && table.is_empty());
        assert_eq!(table.next_expiry(), None);
    }

    #[test]
    fn unknown_and_expired_tokens_are_refused() {
        let now = Instant::now();
        let mut table = LeaseTable::new();
        assert!(table.release("nope", now).is_none());
        let lease = table.acquire("bench", 1, now).unwrap();
        let later = now + Duration::from_secs(1);
        // Expired but not yet reaped by the timer: still unknown.
        assert!(table.release(&lease.token, later).is_none());
        assert_eq!(
            table.renew(&lease.token, 30, later),
            Err("unknown token".into())
        );
        // Released twice: the second is unknown.
        let lease = table.acquire("bench", 10, now).unwrap();
        assert!(table.release(&lease.token, now).is_some());
        assert!(table.release(&lease.token, now).is_none());
    }

    #[test]
    fn renew_restarts_the_ttl() {
        let now = Instant::now();
        let mut table = LeaseTable::new();
        let lease = table.acquire("bench", 10, now).unwrap();
        let renewed = table
            .renew(&lease.token, 30, now + Duration::from_secs(8))
            .unwrap();
        assert_eq!(renewed.expires_in, 30);
        assert!(table.expire(now + Duration::from_secs(37)).is_empty());
        assert_eq!(table.expire(now + Duration::from_secs(38)).len(), 1);
    }

    #[test]
    fn requests_are_validated() {
        let now = Instant::now();
        let mut table = LeaseTable::new();
        assert!(table.acquire("bench", 0, now).is_err());
        assert!(table.acquire("  ", 10, now).is_err());
        let capped = table.acquire("bench", 1_000_000, now).unwrap();
        assert_eq!(capped.expires_in, MAX_LEASE_TTL_SECS);
        let long = table.acquire(&"x".repeat(500), 10, now).unwrap();
        assert_eq!(long.reason.chars().count(), MAX_REASON_CHARS);
        for _ in 2..MAX_LEASES {
            table.acquire("fill", 10, now).unwrap();
        }
        assert!(table.acquire("one too many", 10, now).is_err());
    }
}
