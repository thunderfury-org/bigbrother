use std::{
    collections::hash_map::RandomState,
    hash::{BuildHasher, Hash, Hasher},
    time::Duration,
};

use chrono::{DateTime, Utc};

use bigbrother_domain::error::{AppError, AppResult};

/// Computes capped exponential delay `min(base * 2^(attempt - 1), max)`.
pub fn exponential_backoff_capped(base: Duration, max: Duration, attempt: u32) -> Duration {
    if base.is_zero() || max.is_zero() {
        return Duration::ZERO;
    }
    let exp = attempt.saturating_sub(1).min(31);
    let factor = 1u32.checked_shl(exp).unwrap_or(u32::MAX);
    base.saturating_mul(factor).min(max)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
    pub jitter_percent: u8,
}

impl RetryPolicy {
    pub const fn for_notifications() -> Self {
        Self {
            max_attempts: 7,
            base_delay: Duration::from_secs(5),
            max_delay: Duration::from_secs(300),
            jitter_percent: 20,
        }
    }

    pub const fn for_interactive_replies() -> Self {
        Self {
            max_attempts: 4,
            base_delay: Duration::from_secs(3),
            max_delay: Duration::from_secs(30),
            jitter_percent: 20,
        }
    }

    pub const fn for_media_sources() -> Self {
        Self {
            max_attempts: 6,
            base_delay: Duration::from_secs(10),
            max_delay: Duration::from_secs(300),
            jitter_percent: 20,
        }
    }

    /// Computes exponential backoff `min(base * 2^(attempt - 1), max_delay)` with `±jitter_percent%`.
    pub fn backoff_for_attempt(&self, attempt: u32, seed: i64) -> Duration {
        let capped = exponential_backoff_capped(self.base_delay, self.max_delay, attempt);
        if capped.is_zero() || self.jitter_percent == 0 {
            return capped;
        }
        let pct = u64::from(self.jitter_percent.min(100));
        let mut hasher = RandomState::new().build_hasher();
        seed.hash(&mut hasher);
        attempt.hash(&mut hasher);
        let hash = hasher.finish();
        let span = pct * 2 + 1;
        let offset_pct = (hash % span) as i128 - pct as i128;
        let base_ns = capped.as_nanos() as i128;
        let max_ns = self.max_delay.as_nanos().min(u64::MAX as u128) as i128;
        let jittered_ns = base_ns + (base_ns * offset_pct) / 100;
        Duration::from_nanos(jittered_ns.clamp(0, max_ns) as u64)
    }
}

#[derive(Debug, Clone)]
pub enum EventOutcome {
    Ack,
    Retry {
        error: AppError,
        min_retry_at: Option<DateTime<Utc>>,
    },
    DeadLetter(AppError),
}

pub trait IntoEventOutcome {
    fn into_event_outcome(self) -> EventOutcome;
}

impl IntoEventOutcome for EventOutcome {
    fn into_event_outcome(self) -> EventOutcome {
        self
    }
}

impl IntoEventOutcome for AppResult<()> {
    fn into_event_outcome(self) -> EventOutcome {
        match self {
            Ok(()) => EventOutcome::Ack,
            Err(error) if error.is_retryable() => EventOutcome::Retry {
                error,
                min_retry_at: None,
            },
            Err(error) => EventOutcome::DeadLetter(error),
        }
    }
}
