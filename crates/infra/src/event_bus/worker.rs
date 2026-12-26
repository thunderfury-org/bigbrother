use std::{future::Future, time::Duration};

use chrono::{DateTime, Utc};
use tokio::time::sleep;
use tracing::{error, warn};

use super::policy::{EventOutcome, IntoEventOutcome, RetryPolicy};
use crate::event::store::{SeaOrmEventStore, sanitize_and_truncate_error};
use bigbrother_application::ports::Event;
use bigbrother_domain::error::{AppError, AppResult};

#[derive(Clone)]
pub struct EventWorker {
    store: SeaOrmEventStore,
    event_name: &'static str,
    batch_size: u64,
    policy: RetryPolicy,
    db_retry_base_delay: Duration,
}

impl EventWorker {
    pub fn new(store: SeaOrmEventStore, event_name: &'static str, policy: RetryPolicy) -> Self {
        Self {
            store,
            event_name,
            batch_size: 10,
            policy,
            db_retry_base_delay: Duration::from_millis(100),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_db_retry_base_delay(mut self, delay: Duration) -> Self {
        self.db_retry_base_delay = delay;
        self
    }

    #[cfg(test)]
    pub(crate) async fn drain_due_with_handler<S, E, Func, Fut, Res>(
        &self,
        state: S,
        handler: &Func,
    ) -> AppResult<Option<DateTime<Utc>>>
    where
        S: Clone + Send + Sync + 'static,
        E: Event,
        Func: Fn(S, E) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Res> + Send + 'static,
        Res: IntoEventOutcome + Send + 'static,
    {
        self.drain_due_with_handler_and_exhausted(
            state,
            handler,
            &|_state, _event, _err, _n| async {},
        )
        .await
    }

    pub async fn drain_due_with_handler_and_exhausted<S, E, Func, Fut, Res, Exh, ExhFut>(
        &self,
        state: S,
        handler: &Func,
        on_exhausted: &Exh,
    ) -> AppResult<Option<DateTime<Utc>>>
    where
        S: Clone + Send + Sync + 'static,
        E: Event,
        Func: Fn(S, E) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Res> + Send + 'static,
        Res: IntoEventOutcome + Send + 'static,
        Exh: Fn(S, E, AppError, u32) -> ExhFut + Send + Sync + 'static,
        ExhFut: Future<Output = ()> + Send + 'static,
    {
        let max_attempts = self.policy.max_attempts.max(1);

        loop {
            let now = Utc::now();
            let records = self
                .store
                .list_due(self.event_name, now, self.batch_size)
                .await?;
            if records.is_empty() {
                break;
            }

            for record in records {
                let payload: E = match serde_json::from_str(&record.payload) {
                    Ok(payload) => payload,
                    Err(err) => {
                        let attempts = record.attempts.saturating_add(1);
                        let reason = format!("malformed payload: {err}");
                        let log_reason = sanitize_and_truncate_error(&reason);
                        error!(
                            event_name = self.event_name,
                            event_id = record.id,
                            attempts,
                            error = %log_reason,
                            "Failed to deserialize event payload; moving to dead_letter"
                        );
                        self.mark_dead_letter_with_retry(record.id, attempts, &reason)
                            .await?;
                        continue;
                    }
                };

                match handler(state.clone(), payload).await.into_event_outcome() {
                    EventOutcome::Ack => {
                        self.mark_succeeded_with_retry(record.id).await?;
                    }
                    EventOutcome::DeadLetter(err) => {
                        let attempts = record.attempts.saturating_add(1);
                        let err_msg = err.to_string();
                        let log_err = sanitize_and_truncate_error(&err_msg);
                        error!(
                            event_name = self.event_name,
                            event_id = record.id,
                            attempts,
                            error = %log_err,
                            "Non-retryable error processing event; moving to dead_letter"
                        );
                        self.mark_dead_letter_with_retry(record.id, attempts, &err_msg)
                            .await?;
                    }
                    EventOutcome::Retry {
                        error: err,
                        min_retry_at,
                    } => {
                        let attempts = record.attempts.saturating_add(1);
                        let err_msg = err.to_string();
                        let log_err = sanitize_and_truncate_error(&err_msg);
                        if attempts >= max_attempts {
                            error!(
                                event_name = self.event_name,
                                event_id = record.id,
                                attempts,
                                max_attempts,
                                error = %log_err,
                                "Event reached max retry attempts; moving to dead_letter"
                            );
                            self.mark_dead_letter_with_retry(record.id, attempts, &err_msg)
                                .await?;
                            if let Ok(exhausted_payload) =
                                serde_json::from_str::<E>(&record.payload)
                            {
                                on_exhausted(state.clone(), exhausted_payload, err, attempts).await;
                            }
                        } else {
                            let backoff = self.policy.backoff_for_attempt(attempts, record.id);
                            let mut next_attempt_at = Utc::now()
                                + chrono::Duration::from_std(backoff)
                                    .unwrap_or_else(|_| chrono::Duration::zero());
                            if let Some(floor) = min_retry_at
                                && floor > next_attempt_at
                            {
                                next_attempt_at = floor;
                            }
                            warn!(
                                event_name = self.event_name,
                                event_id = record.id,
                                attempts,
                                max_attempts,
                                next_attempt_at = %next_attempt_at,
                                error = %log_err,
                                "Retryable error processing event; rescheduled for backoff"
                            );
                            self.reschedule_with_retry(
                                record.id,
                                attempts,
                                next_attempt_at,
                                &err_msg,
                            )
                            .await?;
                        }
                    }
                }
            }
        }

        self.store.next_pending_attempt_at(self.event_name).await
    }

    async fn mark_succeeded_with_retry(&self, id: i64) -> AppResult<()> {
        self.retry_db_write("mark_succeeded", id, || self.store.mark_succeeded(id))
            .await
    }

    async fn reschedule_with_retry(
        &self,
        id: i64,
        attempts: u32,
        next_attempt_at: DateTime<Utc>,
        last_error: &str,
    ) -> AppResult<()> {
        self.retry_db_write("reschedule", id, || {
            self.store
                .reschedule(id, attempts, next_attempt_at, last_error)
        })
        .await
    }

    async fn mark_dead_letter_with_retry(
        &self,
        id: i64,
        attempts: u32,
        last_error: &str,
    ) -> AppResult<()> {
        self.retry_db_write("mark_dead_letter", id, || {
            self.store.mark_dead_letter(id, attempts, last_error)
        })
        .await
    }

    async fn retry_db_write<F, Fut>(&self, op: &str, id: i64, mut f: F) -> AppResult<()>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = AppResult<()>>,
    {
        let mut retries = 0u32;
        loop {
            match f().await {
                Ok(()) => return Ok(()),
                Err(err) => {
                    if retries >= 3 {
                        error!(
                            event_name = self.event_name,
                            event_id = id,
                            op,
                            retries,
                            error = %err,
                            "Failed to persist event state after retries"
                        );
                        return Err(err);
                    }
                    retries += 1;
                    error!(
                        event_name = self.event_name,
                        event_id = id,
                        op,
                        retry = retries,
                        error = %err,
                        "Failed to persist event state; retrying"
                    );
                    if !self.db_retry_base_delay.is_zero() {
                        let backoff = self.db_retry_base_delay.saturating_mul(1 << (retries - 1));
                        sleep(backoff).await;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
