use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex as StdMutex},
};

use sea_orm::DatabaseConnection;
use tokio::sync::{
    RwLock,
    watch::{self, Receiver, Sender},
};
use tokio::task::JoinHandle;
use tracing::{error, info};

use crate::infrastructure::event::store::SeaOrmEventStore;
use bigbrother_application::ports::{Event, EventPublisher, publish_event};
use bigbrother_domain::error::{AppError, AppResult};

pub(crate) mod worker;

#[derive(Clone)]
pub struct EventBus {
    store: SeaOrmEventStore,
    notifiers: Arc<RwLock<HashMap<String, watch::Sender<()>>>>,
    workers: Arc<StdMutex<Vec<JoinHandle<()>>>>,
    error_retry_delay: std::time::Duration,
}

impl EventBus {
    pub fn new(db: DatabaseConnection) -> Self {
        Self {
            store: SeaOrmEventStore::new(db),
            notifiers: Arc::new(RwLock::new(HashMap::new())),
            workers: Arc::new(StdMutex::new(Vec::new())),
            error_retry_delay: std::time::Duration::from_secs(10),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_error_retry_delay(mut self, delay: std::time::Duration) -> Self {
        self.error_retry_delay = delay;
        self
    }

    pub async fn publish<E: Event>(&self, payload: &E) -> AppResult<()> {
        publish_event(self, payload).await
    }

    pub async fn subscribe<S, E, Func, Fut>(&self, state: S, handler: Func) -> AppResult<()>
    where
        S: Clone + Send + Sync + 'static,
        E: Event,
        Func: Fn(S, E) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = AppResult<()>> + Send + 'static,
    {
        let (tx, mut rx) = self.create_channel(E::NAME).await?;
        let worker = worker::EventWorker::new(self.store.clone(), E::NAME);
        let error_retry_delay = self.error_retry_delay;
        let handle = tokio::spawn(async move {
            tx.send_replace(());
            let mut retry_backoff = false;

            loop {
                if retry_backoff {
                    tokio::select! {
                        res = rx.changed() => {
                            if res.is_err() {
                                return;
                            }
                        }
                        _ = tokio::time::sleep(error_retry_delay) => {}
                    }
                } else if rx.changed().await.is_err() {
                    return;
                }

                match worker
                    .drain_with_handler::<S, E, Func, Fut>(state.clone(), &handler)
                    .await
                {
                    Ok(()) => {
                        retry_backoff = false;
                    }
                    Err(err) => {
                        error!("Failed to drain event worker for '{}', {}", E::NAME, err);
                        retry_backoff = true;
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
        self.store.append(event_name, &payload_json).await?;

        let notifiers = self.notifiers.read().await;
        if let Some(tx) = notifiers.get(event_name) {
            let _ = tx.send(());
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use sea_orm::{ConnectOptions, Database};
    use serde::{Deserialize, Serialize};
    use tokio::time::{Duration, sleep};

    use crate::infrastructure::event::publisher::EventBusPublisher;
    use crate::migration::{Migrator, MigratorTrait};
    use bigbrother_application::ports::{Message, MessageSender};

    #[derive(Clone, Serialize, Deserialize)]
    struct SampleEvent;

    impl Event for SampleEvent {
        const NAME: &'static str = "SampleEvent";
    }

    async fn test_bus() -> EventBus {
        let mut options = ConnectOptions::new("sqlite::memory:");
        options.sqlx_logging(false);
        let db = Database::connect(options).await.unwrap();
        Migrator::up(&db, None).await.unwrap();
        EventBus::new(db)
    }

    #[tokio::test]
    async fn rejects_duplicate_subscription_for_same_event() {
        let bus = test_bus().await;

        bus.subscribe::<(), SampleEvent, _, _>((), |_state, _event| async { Ok(()) })
            .await
            .unwrap();

        let error = bus
            .subscribe::<(), SampleEvent, _, _>((), |_state, _event| async { Ok(()) })
            .await
            .unwrap_err();

        assert!(error.to_string().contains("already subscribed"));
    }

    #[tokio::test]
    async fn publish_service_reaches_subscribed_handler() {
        let bus = test_bus().await;
        let received = Arc::new(Mutex::new(Vec::new()));

        bus.subscribe::<Arc<Mutex<Vec<String>>>, bigbrother_application::ports::Message, _, _>(
            received.clone(),
            |received, payload| async move {
                received.lock().unwrap().push(payload.message);
                Ok(())
            },
        )
        .await
        .unwrap();

        EventBusPublisher::new(bus.clone())
            .send(&Message::new("hello chain", Some(7)))
            .await
            .unwrap();

        for _ in 0..20 {
            if received.lock().unwrap().len() == 1 {
                break;
            }
            sleep(Duration::from_millis(10)).await;
        }

        assert_eq!(received.lock().unwrap().as_slice(), ["hello chain"]);
    }

    #[tokio::test]
    async fn event_publisher_port_delivers_to_subscribed_handler() {
        let bus = test_bus().await;
        let received = Arc::new(Mutex::new(Vec::new()));

        bus.subscribe::<Arc<Mutex<Vec<String>>>, bigbrother_application::ports::Message, _, _>(
            received.clone(),
            |received, payload| async move {
                received.lock().unwrap().push(payload.message);
                Ok(())
            },
        )
        .await
        .unwrap();

        let port: bigbrother_application::ports::EventPublisherHandle = Arc::new(bus);
        publish_event(port.as_ref(), &Message::new("via port", Some(9)))
            .await
            .unwrap();

        for _ in 0..20 {
            if received.lock().unwrap().len() == 1 {
                break;
            }
            sleep(Duration::from_millis(10)).await;
        }

        assert_eq!(received.lock().unwrap().as_slice(), ["via port"]);
    }

    #[tokio::test]
    async fn worker_recovers_after_drain_error_without_new_publish() {
        let mut options = ConnectOptions::new("sqlite::memory:");
        options.sqlx_logging(false);
        let db = Database::connect(options).await.unwrap();
        Migrator::up(&db, None).await.unwrap();

        let bus = EventBus::new(db.clone()).with_error_retry_delay(Duration::from_millis(20));

        use std::sync::atomic::{AtomicUsize, Ordering};
        let processed = Arc::new(AtomicUsize::new(0));
        let processed_clone = processed.clone();
        let db_clone = db.clone();

        bus.subscribe::<Arc<AtomicUsize>, SampleEvent, _, _>(
            processed_clone,
            move |processed, _event| {
                let db = db_clone.clone();
                async move {
                    let current = processed.fetch_add(1, Ordering::SeqCst);
                    if current == 0 {
                        use sea_orm::ConnectionTrait;
                        db.execute_unprepared("ALTER TABLE event RENAME TO event_bak")
                            .await
                            .unwrap();
                    }
                    Ok(())
                }
            },
        )
        .await
        .unwrap();

        // Publish event
        bus.publish(&SampleEvent).await.unwrap();

        // Wait until first attempt fails and renames table
        for _ in 0..50 {
            if processed.load(Ordering::SeqCst) >= 1 {
                break;
            }
            sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(processed.load(Ordering::SeqCst), 1);

        // Wait for ack retries (100ms + 200ms + 400ms = 700ms) to fail and enter retry backoff
        sleep(Duration::from_millis(850)).await;

        // Restore table so subsequent drain can succeed
        use sea_orm::ConnectionTrait;
        db.execute_unprepared("ALTER TABLE event_bak RENAME TO event")
            .await
            .unwrap();

        // Without any new publish, the error timer (20ms) should self-heal and drain again
        for _ in 0..50 {
            if processed.load(Ordering::SeqCst) >= 2 {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }

        assert_eq!(processed.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn shutdown_aborts_blocked_worker_tasks_promptly() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::sync::Notify;

        struct DropGuard(Arc<AtomicBool>);
        impl Drop for DropGuard {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }

        let bus = test_bus().await;
        let entered = Arc::new(Notify::new());
        let dropped = Arc::new(AtomicBool::new(false));

        let entered_clone = entered.clone();
        let dropped_clone = dropped.clone();
        bus.subscribe::<(), SampleEvent, _, _>((), move |_, _| {
            let entered = entered_clone.clone();
            let _guard = DropGuard(dropped_clone.clone());
            async move {
                let _guard = _guard;
                entered.notify_one();
                sleep(Duration::from_secs(30)).await;
                Ok(())
            }
        })
        .await
        .unwrap();

        bus.publish(&SampleEvent).await.unwrap();
        tokio::time::timeout(Duration::from_secs(1), entered.notified())
            .await
            .expect("worker should enter handler");

        tokio::time::timeout(Duration::from_secs(1), bus.shutdown())
            .await
            .expect("EventBus::shutdown should abort blocked worker promptly");

        assert!(
            dropped.load(Ordering::SeqCst),
            "in-flight handler future should be dropped on shutdown"
        );
    }
}
