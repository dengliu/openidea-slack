//! Per-method Slack API token-bucket rate limiter, activity burst-to-decay
//! polling cadence, and two-level thread promotion helpers.
use std::collections::BTreeMap;

/// Duration (seconds) a thread stays promoted for active reply polling after
/// user interaction or an incoming mention/reply.
pub const THREAD_PROMOTION_TTL_SEC: i64 = 1800;

/// Slack Web API rate-limit tier bucket so a 429 on one method family
/// (e.g. Tier-1 `conversations.history`) never stalls unrelated methods
/// (such as Tier-2 `search.messages` or Tier-4 `chat.postMessage`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RateBucket {
    /// Tier 1 (restricted on non-Marketplace OAuth apps): `conversations.history`, `conversations.replies`.
    History,
    /// Tier 2 (~20 req/min): `search.messages`, `search.files`.
    Search,
    /// Tier 3 (~50 req/min): `users.*`, `users.conversations`, `conversations.info`, `emoji.list`, `files.*`.
    Metadata,
    /// Tier 4 (~60+ req/min): `chat.*`, `reactions.*`, `conversations.mark`, `canvases.*`.
    Write,
}

impl RateBucket {
    pub fn label(self) -> &'static str {
        match self {
            Self::History => "History",
            Self::Search => "Search",
            Self::Metadata => "Metadata",
            Self::Write => "Write",
        }
    }

    pub fn for_method(method: &str) -> Self {
        match method {
            "conversations.history" | "conversations.replies" => Self::History,
            "search.messages" | "search.files" => Self::Search,
            m if m.starts_with("chat.")
                || m.starts_with("reactions.")
                || m == "conversations.mark"
                || m.starts_with("canvases.") =>
            {
                Self::Write
            }
            _ => Self::Metadata,
        }
    }

    fn default_capacity_and_rate(self) -> (f64, f64) {
        match self {
            Self::History => (3.0, 1.0 / 60.0),
            Self::Search => (6.0, 20.0 / 60.0),
            Self::Metadata => (15.0, 50.0 / 60.0),
            Self::Write => (20.0, 1.0),
        }
    }
}

#[derive(Clone, Debug)]
struct BucketState {
    capacity: f64,
    tokens: f64,
    refill_per_sec: f64,
    last_refill_sec: i64,
    blocked_until_sec: i64,
    consecutive_429s: u32,
}

impl BucketState {
    fn new(bucket: RateBucket) -> Self {
        let (capacity, refill_per_sec) = bucket.default_capacity_and_rate();
        Self {
            capacity,
            tokens: capacity,
            refill_per_sec,
            last_refill_sec: 0,
            blocked_until_sec: 0,
            consecutive_429s: 0,
        }
    }

    fn refill(&mut self, now_sec: i64) {
        if self.last_refill_sec == 0 {
            self.last_refill_sec = now_sec;
            return;
        }
        let elapsed = now_sec.saturating_sub(self.last_refill_sec);
        if elapsed > 0 {
            self.tokens = (self.tokens + (elapsed as f64) * self.refill_per_sec).min(self.capacity);
            self.last_refill_sec = now_sec;
        }
    }
}

/// Isolated per-bucket token-bucket & 429 backoff coordinator.
#[derive(Clone, Debug, Default)]
pub struct RateLimiter {
    buckets: BTreeMap<RateBucket, BucketState>,
}

impl RateLimiter {
    fn state_mut(&mut self, bucket: RateBucket) -> &mut BucketState {
        self.buckets
            .entry(bucket)
            .or_insert_with(|| BucketState::new(bucket))
    }

    /// Remaining hard 429 cooldown seconds for `bucket` (`0` when unblocked).
    pub fn cooldown_sec(&self, bucket: RateBucket, now_sec: i64) -> u32 {
        self.buckets
            .get(&bucket)
            .map(|st| st.blocked_until_sec.saturating_sub(now_sec).max(0) as u32)
            .unwrap_or(0)
    }

    /// Returns `true` if `bucket` is currently blocked by an active HTTP 429 `Retry-After` window.
    pub fn is_blocked(&self, bucket: RateBucket, now_sec: i64) -> bool {
        self.cooldown_sec(bucket, now_sec) > 0
    }

    /// Attempts to consume 1 token from `bucket`; returns `Err(wait_sec)` when blocked or empty.
    pub fn try_acquire(&mut self, bucket: RateBucket, now_sec: i64) -> Result<(), u32> {
        let st = self.state_mut(bucket);
        if st.blocked_until_sec > now_sec {
            return Err((st.blocked_until_sec - now_sec) as u32);
        }
        st.refill(now_sec);
        if st.tokens >= 1.0 {
            st.tokens -= 1.0;
            Ok(())
        } else {
            let needed = (1.0 - st.tokens).max(0.0);
            let wait = (needed / st.refill_per_sec).ceil() as u32;
            Err(wait.max(1))
        }
    }

    /// Records an HTTP 429 for `bucket` ONLY, applying exponential backoff on consecutive 429s.
    /// Returns the effective backoff in seconds.
    pub fn record_rate_limit(
        &mut self,
        bucket: RateBucket,
        retry_after_sec: u32,
        now_sec: i64,
    ) -> u32 {
        let st = self.state_mut(bucket);
        st.consecutive_429s = st.consecutive_429s.saturating_add(1);
        let exp_floor = if st.consecutive_429s <= 1 {
            retry_after_sec
        } else {
            30u32.saturating_mul(1u32 << (st.consecutive_429s - 2).min(3))
        };
        let backoff_sec = retry_after_sec.max(exp_floor).clamp(5, 300);
        st.blocked_until_sec = now_sec.saturating_add(i64::from(backoff_sec));
        st.tokens = 0.0;
        st.last_refill_sec = now_sec;
        backoff_sec
    }

    /// Records a successful response for `bucket`, resetting its consecutive 429 counter.
    pub fn record_success(&mut self, bucket: RateBucket) {
        if let Some(st) = self.buckets.get_mut(&bucket) {
            st.consecutive_429s = 0;
            st.blocked_until_sec = 0;
        }
    }

    pub fn clear(&mut self) {
        self.buckets.clear();
    }
}

/// Computes the adaptive active-tab poll interval (seconds) using activity burst -> idle decay:
/// - No recorded send/receive activity yet: `base_sec`
/// - `0..=60s` after send/receive (active burst): `min(base_sec, 10)` (snappy replies)
/// - `61..=180s` (warm follow-up): `min(base_sec, 20)`
/// - `181..=300s` (steady): `base_sec`
/// - `301..=900s` (cool decay): `clamp(base_sec * 2, base_sec, 120)`
/// - `>900s` (deep idle): `clamp(base_sec * 3, base_sec, 180)`
pub fn adaptive_poll_interval_sec(
    base_sec: u32,
    last_activity_sec: Option<i64>,
    now_sec: i64,
) -> u32 {
    let base = base_sec.clamp(3, 300);
    let Some(last) = last_activity_sec else {
        return base;
    };
    let idle = now_sec.saturating_sub(last);
    if idle <= 60 {
        base.clamp(3, 10)
    } else if idle <= 180 {
        base.clamp(3, 20)
    } else if idle <= 300 {
        base
    } else if idle <= 900 {
        base.saturating_mul(2).clamp(base, 120)
    } else {
        base.saturating_mul(3).clamp(base, 180)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_buckets_isolate_429_backoff_across_method_families() {
        let mut limiter = RateLimiter::default();
        assert_eq!(
            RateBucket::for_method("conversations.history"),
            RateBucket::History
        );
        assert_eq!(
            RateBucket::for_method("search.messages"),
            RateBucket::Search
        );
        assert_eq!(RateBucket::for_method("users.info"), RateBucket::Metadata);
        assert_eq!(
            RateBucket::for_method("chat.postMessage"),
            RateBucket::Write
        );

        let now = 1_700_000_000;
        let b1 = limiter.record_rate_limit(RateBucket::History, 22, now);
        assert_eq!(b1, 22);
        assert!(limiter.is_blocked(RateBucket::History, now));
        assert!(limiter.try_acquire(RateBucket::History, now).is_err());

        // Unrelated buckets remain 100% unblocked!
        assert!(!limiter.is_blocked(RateBucket::Search, now));
        assert!(!limiter.is_blocked(RateBucket::Write, now));
        assert!(!limiter.is_blocked(RateBucket::Metadata, now));
        assert!(limiter.try_acquire(RateBucket::Search, now).is_ok());
        assert!(limiter.try_acquire(RateBucket::Write, now).is_ok());
        assert!(limiter.try_acquire(RateBucket::Metadata, now).is_ok());

        // Consecutive 429 on History escalates exponentially (30s -> 60s -> 120s).
        let b2 = limiter.record_rate_limit(RateBucket::History, 10, now + 23);
        assert_eq!(b2, 30);
        let b3 = limiter.record_rate_limit(RateBucket::History, 10, now + 54);
        assert_eq!(b3, 60);

        // Success resets History's consecutive counter.
        limiter.record_success(RateBucket::History);
        let b4 = limiter.record_rate_limit(RateBucket::History, 12, now + 200);
        assert_eq!(b4, 12);
    }

    #[test]
    fn adaptive_cadence_bursts_on_activity_and_decays_when_idle() {
        let t0 = 1_700_000_000;
        assert_eq!(adaptive_poll_interval_sec(60, None, t0), 60);
        assert_eq!(adaptive_poll_interval_sec(7, Some(t0), t0 + 5), 7);
        assert_eq!(adaptive_poll_interval_sec(60, Some(t0), t0 + 10), 10);
        assert_eq!(adaptive_poll_interval_sec(60, Some(t0), t0 + 90), 20);
        assert_eq!(adaptive_poll_interval_sec(60, Some(t0), t0 + 240), 60);
        assert_eq!(adaptive_poll_interval_sec(60, Some(t0), t0 + 600), 120);
        assert_eq!(adaptive_poll_interval_sec(60, Some(t0), t0 + 1200), 180);

        // Simulate 1 hour of idle polling after an initial quiet baseline (starting at idle=301s):
        // Baseline fixed 60s = 60 polls/hr vs decay to 120s/180s = 23 polls/hr (~61.7% fewer calls!).
        let mut t = t0 + 301;
        let end = t + 3600;
        let mut adaptive_polls = 0usize;
        while t < end {
            adaptive_polls += 1;
            t += i64::from(adaptive_poll_interval_sec(60, Some(t0), t));
        }
        let baseline_polls = 3600 / 60;
        assert_eq!(baseline_polls, 60);
        assert!(adaptive_polls <= 25, "adaptive_polls={adaptive_polls}");
    }
}
