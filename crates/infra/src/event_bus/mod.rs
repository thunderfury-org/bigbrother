use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex as StdMutex},
    time::Duration,
};

use chrono::{DateTime, Utc};
use sea_orm::DatabaseConnection;
use tokio::sync::{
    RwLock,
    watch::{self, Receiver, Sender},
};
use tokio::task::JoinHandle;
use tracing::{error, info};

use crate::event::store::SeaOrmEventStore;
use bigbrother_application::ports::{Event, EventPublisher, publish_event, publish_event_at};
use bigbrother_domain::error::{AppError, AppResult};

pub mod policy;
pub(crate) mod worker;

pub use crate::event::store::EventPruneCounts;
pub use policy::{EventOutcome, IntoEventOutcome, RetryPolicy, exponential_backoff_capped};

#[derive(Clone)]
pub struct EventBus {
    store: SeaOrmEventStore,
    notifiers: Arc<RwLock<HashMap<String, watch::Sender<()>>>>,
    workers: Arc<StdMutex<Vec<JoinHandle<()>>>>,
    error_retry_delay: Duration,
}

impl EventBus {
    pub fn new(db: DatabaseConnection) -> Self {
        Self {
            store: SeaOrmEventStore::new(db),
            notifiers: Arc::new(RwLock::new(HashMap::new())),
            workers: Arc::new(StdMutex::new(Vec::new())),
            error_retry_delay: Duration::from_secs(10),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_error_retry_delay(mut self, delay: Duration) -> Self {
        self.error_retry_delay = delay;
        self
    }

    pub async fn publish<E: Event>(&self, payload: &E) -> AppResult<()> {
        publish_event(self, payload).await
    }

    pub async fn publish_at<E: Event>(
        &self,
        payload: &E,
        next_attempt_at: DateTime<Utc>,
    ) -> AppResult<()> {
        publish_event_at(self, payload, next_attempt_at).await
    }

    pub async fn prune_terminal_events(
        &self,
        succeeded_retention: Duration,
        dead_letter_retention: Duration,
    ) -> AppResult<EventPruneCounts> {
        self.store
            .prune_terminal(Utc::now(), succeeded_retention, dead_letter_retention)
            .await
    }

    pub async fn subscribe<S, E, Func, Fut, Res>(&self, state: S, handler: Func) -> AppResult<()>
    where
        S: Clone + Send + Sync + 'static,
        E: Event,
        Func: Fn(S, E) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Res> + Send + 'static,
        Res: IntoEventOutcome + Send + 'static,
    {
        self.subscribe_with_policy(state, RetryPolicy::for_notifications(), handler)
            .await
    }

    pub async fn subscribe_with_policy<S, E, Func, Fut, Res>(
        &self,
        state: S,
        policy: RetryPolicy,
        handler: Func,
    ) -> AppResult<()>
    where
        S: Clone + Send + Sync + 'static,
        E: Event,
        Func: Fn(S, E) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Res> + Send + 'static,
        Res: IntoEventOutcome + Send + 'static,
    {
        self.subscribe_with_exhausted_hook(
            state,
            policy,
            handler,
            |_state, _event, _err, _n| async {},
        )
        .await
    }

    pub async fn subscribe_with_exhausted_hook<S, E, Func, Fut, Res, Exh, ExhFut>(
        &self,
        state: S,
        policy: RetryPolicy,
        handler: Func,
        on_exhausted: Exh,
    ) -> AppResult<()>
    where
        S: Clone + Send + Sync + 'static,
        E: Event,
        Func: Fn(S, E) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Res> + Send + 'static,
        Res: IntoEventOutcome + Send + 'static,
        Exh: Fn(S, E, AppError, u32) -> ExhFut + Send + Sync + 'static,
        ExhFut: Future<Output = ()> + Send + 'static,
    {
        let (_tx, mut rx) = self.create_channel(E::NAME).await?;
        let worker = worker::EventWorker::new(self.store.clone(), E::NAME, policy);
        let error_retry_delay = self.error_retry_delay;
        let handle = tokio::spawn(async move {
            let mut retry_backoff = false;
            let mut next_wake_at: Option<DateTime<Utc>> = None;
            let mut first_run = true;

            loop {
                if !first_run {
                    if retry_backoff {
                        tokio::select! {
                            res = rx.changed() => {
                                if res.is_err() {
                                    return;
                                }
                            }
                            _ = tokio::time::sleep(error_retry_delay) => {}
                        }
                    } else if let Some(wake_at) = next_wake_at {
                        let wait = (wake_at - Utc::now()).to_std().unwrap_or(Duration::ZERO);
                        if wait.is_zero() {
                            tokio::task::yield_now().await;
                        } else {
                            tokio::select! {
                                res = rx.changed() => {
                                    if res.is_err() {
                                        return;
                                    }
                                }
                                _ = tokio::time::sleep(wait) => {}
                            }
                        }
                    } else if rx.changed().await.is_err() {
                        return;
                    }
                }
                first_run = false;
                let _ = rx.borrow_and_update();

                match worker
                    .drain_due_with_handler_and_exhausted(state.clone(), &handler, &on_exhausted)
                    .await
                {
                    Ok(wake_at) => {
                        retry_backoff = false;
                        next_wake_at = wake_at;
                    }
                    Err(err) => {
                        error!("Failed to drain event worker for '{}', {}", E::NAME, err);
                        retry_backoff = true;
                        next_wake_at = None;
                    }
                }
            }
        });
        self.workers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(handle);

        info!("Subscribed to event '{}'", E::NAME);
        Ok(())
    }

    pub async fn shutdown(&self) {
        self.notifiers.write().await.clear();
        let workers = {
            let mut guard = self
                .workers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::take(&mut *guard)
        };
        for handle in &workers {
            handle.abort();
        }
        for handle in workers {
            let _ = handle.await;
        }
    }

    async fn create_channel(&self, event: &str) -> AppResult<(Sender<()>, Receiver<()>)> {
        {
            let notifiers = self.notifiers.read().await;
            if notifiers.contains_key(event) {
                return Err(AppError::InvalidParameter(format!(
                    "Event '{}' is already subscribed",
                    event
                )));
            }
        }

        let mut notifiers = self.notifiers.write().await;
        if notifiers.contains_key(event) {
            return Err(AppError::InvalidParameter(format!(
                "Event '{}' is already subscribed",
                event
            )));
        }

        let (tx, rx) = watch::channel(());
        notifiers.insert(event.to_owned(), tx.clone());
        Ok((tx, rx))
    }
}

#[async_trait::async_trait]
impl EventPublisher for EventBus {
    async fn publish_raw(&self, event_name: &'static str, payload_json: String) -> AppResult<()> {
        self.publish_raw_at(event_name, payload_json, Utc::now())
            .await
    }

    async fn publish_raw_at(
        &self,
        event_name: &'static str,
        payload_json: String,
        next_attempt_at: DateTime<Utc>,
    ) -> AppResult<()> {
        self.store
            .append_at(event_name, &payload_json, next_attempt_at)
            .await?;

        let notifiers = self.notifiers.read().await;
        if let Some(tx) = notifiers.get(event_name) {
            let _ = tx.send(());
        }

        Ok(())
    }
}

#[cfg(test)]
#[path = "bus_tests.rs"]
mod tests;
