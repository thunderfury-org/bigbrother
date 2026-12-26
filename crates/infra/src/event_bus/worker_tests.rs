use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use chrono::{Duration as ChronoDuration, Utc};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection};
use serde::{Deserialize, Serialize};

use super::*;
use crate::{
    event::store::{EventStatus, SeaOrmEventStore},
    migration::{Migrator, MigratorTrait},
    test_support::{EventRowState, list_all_event_states},
};
use bigbrother_domain::error::AppError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SampleEvent {
    value: u32,
}

impl Event for SampleEvent {
    const NAME: &'static str = "SampleEventWorker";
}

async fn test_db_and_store() -> (DatabaseConnection, SeaOrmEventStore) {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = Database::connect(options).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    let store = SeaOrmEventStore::new(db.clone());
    (db, store)
}

fn fast_policy(max_attempts: u32) -> RetryPolicy {
    RetryPolicy {
        max_attempts,
        base_delay: Duration::from_secs(10),
        max_delay: Duration::from_secs(60),
        jitter_percent: 0,
    }
}

#[tokio::test]
async fn drain_reschedules_retryable_event_without_blocking_healthy_event() {
    let (db, store) = test_db_and_store().await;
    store
        .append(
            SampleEvent::NAME,
            &serde_json::to_string(&SampleEvent { value: 1 }).unwrap(),
        )
        .await
        .unwrap();
    store
        .append(
            SampleEvent::NAME,
            &serde_json::to_string(&SampleEvent { value: 2 }).unwrap(),
        )
        .await
        .unwrap();

    let handled = Arc::new(Mutex::new(Vec::new()));
    let worker = EventWorker::new(store.clone(), SampleEvent::NAME, fast_policy(3))
        .with_db_retry_base_delay(Duration::ZERO);

    let before = Utc::now();
    let next_wake = worker
        .drain_due_with_handler::<Arc<Mutex<Vec<u32>>>, SampleEvent, _, _, _>(
            handled.clone(),
            &|handled, event| async move {
                handled.lock().unwrap().push(event.value);
                if event.value == 1 {
                    Err(AppError::Network("temporary outage".into(), true))
                } else {
                    Ok(())
                }
            },
        )
        .await
        .unwrap();

    assert_eq!(handled.lock().unwrap().as_slice(), [1, 2]);
    let wake_at = next_wake.expect("failed event should schedule next_wake_at");
    assert!(
        wake_at >= before + ChronoDuration::seconds(9),
        "unexpected wake_at={wake_at}, before={before}"
    );

    let states = list_all_event_states(&db).await;
    assert_eq!(
        states,
        vec![
            EventRowState {
                name: SampleEvent::NAME.to_owned(),
                status: EventStatus::Pending.as_str().to_owned(),
                attempts: 1,
                last_error: Some("network error: temporary outage".to_owned()),
            },
            EventRowState {
                name: SampleEvent::NAME.to_owned(),
                status: EventStatus::Succeeded.as_str().to_owned(),
                attempts: 0,
                last_error: None,
            },
        ]
    );
}

#[tokio::test]
async fn retry_exhaustion_moves_to_dead_letter_sanitizes_last_error_and_calls_exhausted_once() {
    let (db, store) = test_db_and_store().await;
    store
        .append(
            SampleEvent::NAME,
            &serde_json::to_string(&SampleEvent { value: 9 }).unwrap(),
        )
        .await
        .unwrap();

    let exhausted_calls = Arc::new(Mutex::new(Vec::<(u32, u32)>::new()));
    let secret_long_error = format!(
        "https://api.telegram.org/bot999:secret_tok/sendMessage {}",
        "x".repeat(600)
    );
    let err_for_handler = secret_long_error.clone();
    let policy = RetryPolicy {
        max_attempts: 3,
        base_delay: Duration::ZERO,
        max_delay: Duration::ZERO,
        jitter_percent: 0,
    };
    let worker = EventWorker::new(store.clone(), SampleEvent::NAME, policy)
        .with_db_retry_base_delay(Duration::ZERO);

    for _ in 0..3 {
        let err_msg = err_for_handler.clone();
        worker
            .drain_due_with_handler_and_exhausted::<Arc<Mutex<Vec<(u32, u32)>>>, SampleEvent, _, _, _, _, _>(
                exhausted_calls.clone(),
                &move |_calls, _event| {
                    let msg = err_msg.clone();
                    async move { Err(AppError::ExternalService(msg, true)) }
                },
                &|calls, event, _err, attempts| async move {
                    calls.lock().unwrap().push((event.value, attempts));
                },
            )
            .await
            .unwrap();
    }

    assert_eq!(exhausted_calls.lock().unwrap().as_slice(), [(9, 3)]);
    let states = list_all_event_states(&db).await;
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].status, EventStatus::DeadLetter.as_str());
    assert_eq!(states[0].attempts, 3);
    let last_error = states[0]
        .last_error
        .as_deref()
        .expect("last_error recorded");
    assert!(last_error.chars().count() <= 500);
    assert!(last_error.ends_with("..."));
    assert!(!last_error.contains("999:secret_tok"));
    assert!(last_error.contains("/bot[REDACTED]/"));
    assert!(
        store
            .list_pending(SampleEvent::NAME, 10)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn drain_moves_malformed_and_non_retryable_events_to_dead_letter_without_exhausted_hook() {
    let (db, store) = test_db_and_store().await;
    store.append(SampleEvent::NAME, "{not-json").await.unwrap();
    store
        .append(
            SampleEvent::NAME,
            &serde_json::to_string(&SampleEvent { value: 42 }).unwrap(),
        )
        .await
        .unwrap();

    let calls = Arc::new(AtomicUsize::new(0));
    let exhausted = Arc::new(AtomicUsize::new(0));
    let worker = EventWorker::new(store.clone(), SampleEvent::NAME, fast_policy(3))
        .with_db_retry_base_delay(Duration::ZERO);

    let next_wake = worker
        .drain_due_with_handler_and_exhausted::<(Arc<AtomicUsize>, Arc<AtomicUsize>), SampleEvent, _, _, _, _, _>(
            (calls.clone(), exhausted.clone()),
            &|(calls, _), _event| async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Err(AppError::InvalidParameter("bad input".into()))
            },
            &|(_, exhausted), _event, _err, _attempts| async move {
                exhausted.fetch_add(1, Ordering::SeqCst);
            },
        )
        .await
        .unwrap();

    assert_eq!(next_wake, None);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(exhausted.load(Ordering::SeqCst), 0);

    let states = list_all_event_states(&db).await;
    assert_eq!(states.len(), 2);
    assert_eq!(states[0].status, EventStatus::DeadLetter.as_str());
    assert_eq!(states[0].attempts, 1);
    assert!(
        states[0]
            .last_error
            .as_deref()
            .unwrap()
            .contains("malformed payload")
    );
    assert_eq!(states[1].status, EventStatus::DeadLetter.as_str());
    assert_eq!(states[1].attempts, 1);
    assert!(
        states[1]
            .last_error
            .as_deref()
            .unwrap()
            .contains("bad input")
    );
}

#[tokio::test]
async fn drain_respects_min_retry_at_floor_over_shorter_backoff() {
    let (_db, store) = test_db_and_store().await;
    store
        .append(
            SampleEvent::NAME,
            &serde_json::to_string(&SampleEvent { value: 3 }).unwrap(),
        )
        .await
        .unwrap();

    let policy = RetryPolicy {
        max_attempts: 3,
        base_delay: Duration::from_secs(1),
        max_delay: Duration::from_secs(5),
        jitter_percent: 0,
    };
    let worker = EventWorker::new(store.clone(), SampleEvent::NAME, policy)
        .with_db_retry_base_delay(Duration::ZERO);
    let floor = Utc::now() + ChronoDuration::seconds(45);

    let next_wake = worker
        .drain_due_with_handler::<(), SampleEvent, _, _, _>((), &move |(), _event| async move {
            EventOutcome::Retry {
                error: AppError::ExternalService("cooling".into(), true),
                min_retry_at: Some(floor),
            }
        })
        .await
        .unwrap()
        .expect("event should stay pending");

    assert!(next_wake >= floor - ChronoDuration::milliseconds(10));
}

#[tokio::test]
async fn drain_continues_until_pending_events_are_empty() {
    let (_db, store) = test_db_and_store().await;
    for value in 0..25 {
        let payload = serde_json::to_string(&SampleEvent { value }).unwrap();
        store.append(SampleEvent::NAME, &payload).await.unwrap();
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let worker = EventWorker::new(store.clone(), SampleEvent::NAME, fast_policy(3))
        .with_db_retry_base_delay(Duration::ZERO);

    let next_wake = worker
        .drain_due_with_handler::<Arc<AtomicUsize>, SampleEvent, _, _, _>(
            calls.clone(),
            &|calls, _event| async move {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        )
        .await
        .unwrap();

    assert_eq!(next_wake, None);
    assert_eq!(calls.load(Ordering::SeqCst), 25);
    assert!(
        store
            .list_pending(SampleEvent::NAME, 10)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn drain_stops_and_returns_error_when_state_write_fails() {
    let (db, store) = test_db_and_store().await;
    let payload = serde_json::to_string(&SampleEvent { value: 77 }).unwrap();
    store.append(SampleEvent::NAME, &payload).await.unwrap();

    let calls = Arc::new(AtomicUsize::new(0));
    let worker = EventWorker::new(store.clone(), SampleEvent::NAME, fast_policy(3))
        .with_db_retry_base_delay(Duration::ZERO);

    let calls_clone = calls.clone();
    let result = worker
        .drain_due_with_handler::<DatabaseConnection, SampleEvent, _, _, _>(
            db.clone(),
            &move |db: DatabaseConnection, _event: SampleEvent| {
                let calls = calls_clone.clone();
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    db.execute_unprepared("DROP TABLE event").await.unwrap();
                    Ok(())
                }
            },
        )
        .await;

    assert!(result.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn retry_policy_backoff_doubles_caps_and_stays_within_jitter_bounds() {
    let policy = RetryPolicy {
        max_attempts: 7,
        base_delay: Duration::from_secs(5),
        max_delay: Duration::from_secs(20),
        jitter_percent: 0,
    };
    assert_eq!(policy.backoff_for_attempt(1, 1), Duration::from_secs(5));
    assert_eq!(policy.backoff_for_attempt(2, 1), Duration::from_secs(10));
    assert_eq!(policy.backoff_for_attempt(3, 1), Duration::from_secs(20));
    assert_eq!(policy.backoff_for_attempt(4, 1), Duration::from_secs(20));

    let jittered = RetryPolicy {
        jitter_percent: 20,
        ..policy
    };
    for seed in 1..50 {
        let d = jittered.backoff_for_attempt(1, seed);
        assert!(
            d >= Duration::from_secs(4) && d <= Duration::from_secs(6),
            "{d:?}"
        );
        let capped = jittered.backoff_for_attempt(5, seed);
        assert!(
            capped >= Duration::from_secs(16) && capped <= Duration::from_secs(20),
            "{capped:?}"
        );
    }
}
