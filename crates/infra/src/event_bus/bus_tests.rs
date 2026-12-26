use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use chrono::{Duration as ChronoDuration, Utc};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DbBackend, Statement};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::Notify,
    time::{Duration, sleep},
};

use super::*;
use crate::{
    event::{publisher::EventBusPublisher, store::EventStatus},
    migration::{Migrator, MigratorTrait},
    test_support::list_all_event_states,
};
use bigbrother_application::ports::{Message, MessageSender};

#[derive(Clone, Serialize, Deserialize)]
struct SampleEvent;

impl Event for SampleEvent {
    const NAME: &'static str = "SampleEvent";
}

#[derive(Clone, Serialize, Deserialize)]
struct NumberedEvent(u32);

impl Event for NumberedEvent {
    const NAME: &'static str = "NumberedEvent";
}

async fn test_db_and_bus() -> (DatabaseConnection, EventBus) {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.sqlx_logging(false);
    let db = Database::connect(options).await.unwrap();
    Migrator::up(&db, None).await.unwrap();
    (db.clone(), EventBus::new(db))
}

#[tokio::test]
async fn rejects_duplicate_subscription_for_same_event() {
    let (_db, bus) = test_db_and_bus().await;

    bus.subscribe::<(), SampleEvent, _, _, _>((), |_state, _event| async { Ok(()) })
        .await
        .unwrap();

    let error = bus
        .subscribe::<(), SampleEvent, _, _, _>((), |_state, _event| async { Ok(()) })
        .await
        .unwrap_err();

    assert!(error.to_string().contains("already subscribed"));
}

#[tokio::test]
async fn publish_service_reaches_subscribed_handler() {
    let (_db, bus) = test_db_and_bus().await;
    let received = Arc::new(Mutex::new(Vec::new()));

    bus.subscribe::<Arc<Mutex<Vec<String>>>, Message, _, _, _>(
        received.clone(),
        |received, payload| async move {
            received.lock().unwrap().push(payload.message);
            Ok(())
        },
    )
    .await
    .unwrap();

    EventBusPublisher::new(bus.clone())
        .send(&Message::new("hello chain"))
        .await
        .unwrap();

    for _ in 0..20 {
        if received.lock().unwrap().len() == 1 {
            break;
        }
        sleep(Duration::from_millis(10)).await;
    }

    bus.shutdown().await;
    assert_eq!(received.lock().unwrap().as_slice(), ["hello chain"]);
}

#[tokio::test]
async fn event_publisher_port_delivers_to_subscribed_handler() {
    let (_db, bus) = test_db_and_bus().await;
    let received = Arc::new(Mutex::new(Vec::new()));

    bus.subscribe::<Arc<Mutex<Vec<String>>>, Message, _, _, _>(
        received.clone(),
        |received, payload| async move {
            received.lock().unwrap().push(payload.message);
            Ok(())
        },
    )
    .await
    .unwrap();

    let port: bigbrother_application::ports::EventPublisherHandle = Arc::new(bus.clone());
    publish_event(port.as_ref(), &Message::new("via port"))
        .await
        .unwrap();

    for _ in 0..20 {
        if received.lock().unwrap().len() == 1 {
            break;
        }
        sleep(Duration::from_millis(10)).await;
    }

    bus.shutdown().await;
    assert_eq!(received.lock().unwrap().as_slice(), ["via port"]);
}

#[tokio::test]
async fn worker_wakes_for_delayed_retry_and_for_immediate_new_publish() {
    let (_db, bus) = test_db_and_bus().await;
    let received = Arc::new(Mutex::new(Vec::<u32>::new()));

    // Event 1 scheduled 5s in the future; Event 2 published immediately must wake worker promptly.
    bus.publish_at(&NumberedEvent(1), Utc::now() + ChronoDuration::seconds(5))
        .await
        .unwrap();

    let received_clone = received.clone();
    bus.subscribe_with_policy::<Arc<Mutex<Vec<u32>>>, NumberedEvent, _, _, _>(
        received_clone,
        RetryPolicy {
            max_attempts: 2,
            base_delay: Duration::from_millis(40),
            max_delay: Duration::from_millis(80),
            jitter_percent: 0,
        },
        |received, event| async move {
            let mut guard = received.lock().unwrap();
            guard.push(event.0);
            if event.0 == 2 && guard.iter().filter(|&&v| v == 2).count() == 1 {
                return Err(AppError::Network("retry once".into(), true));
            }
            Ok(())
        },
    )
    .await
    .unwrap();

    sleep(Duration::from_millis(30)).await;
    assert!(received.lock().unwrap().is_empty());

    // Publishing immediate Event 2 must wake the sleeping worker right away.
    bus.publish(&NumberedEvent(2)).await.unwrap();

    for _ in 0..40 {
        if received.lock().unwrap().iter().filter(|&&v| v == 2).count() == 2 {
            break;
        }
        sleep(Duration::from_millis(15)).await;
    }

    bus.shutdown().await;
    assert_eq!(received.lock().unwrap().as_slice(), [2, 2]);
}

#[tokio::test]
async fn worker_recovers_after_drain_error_without_new_publish() {
    let (db, bus) = test_db_and_bus().await;
    let bus = bus.with_error_retry_delay(Duration::from_millis(20));

    let processed = Arc::new(AtomicUsize::new(0));
    let db_clone = db.clone();

    bus.subscribe::<Arc<AtomicUsize>, SampleEvent, _, _, _>(
        processed.clone(),
        move |processed, _event| {
            let db = db_clone.clone();
            async move {
                let current = processed.fetch_add(1, Ordering::SeqCst);
                if current == 0 {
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

    bus.publish(&SampleEvent).await.unwrap();

    for _ in 0..50 {
        if processed.load(Ordering::SeqCst) >= 1 {
            break;
        }
        sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(processed.load(Ordering::SeqCst), 1);

    sleep(Duration::from_millis(850)).await;

    db.execute_unprepared("ALTER TABLE event_bak RENAME TO event")
        .await
        .unwrap();

    for _ in 0..50 {
        if processed.load(Ordering::SeqCst) >= 2 {
            break;
        }
        sleep(Duration::from_millis(20)).await;
    }

    bus.shutdown().await;
    assert_eq!(processed.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn prune_terminal_events_respects_status_and_retention_windows() {
    let (db, bus) = test_db_and_bus().await;
    let now = Utc::now();
    let old_succeeded = now - ChronoDuration::days(8);
    let fresh_succeeded = now - ChronoDuration::days(2);
    let old_dead_letter = now - ChronoDuration::days(31);
    let mid_dead_letter = now - ChronoDuration::days(10);

    for (name, status, updated_at) in [
        ("E", EventStatus::Succeeded.as_str(), old_succeeded),
        ("E", EventStatus::Succeeded.as_str(), fresh_succeeded),
        ("E", EventStatus::DeadLetter.as_str(), old_dead_letter),
        ("E", EventStatus::DeadLetter.as_str(), mid_dead_letter),
        ("E", EventStatus::Pending.as_str(), old_dead_letter),
    ] {
        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            "INSERT INTO event (name, payload, status, attempts, next_attempt_at, last_error, create_time, update_time) VALUES (?, '{}', ?, 0, ?, NULL, ?, ?)",
            [
                name.into(),
                status.into(),
                updated_at.into(),
                updated_at.into(),
                updated_at.into(),
            ],
        ))
        .await
        .unwrap();
    }

    let pruned = bus
        .prune_terminal_events(
            Duration::from_secs(7 * 24 * 3600),
            Duration::from_secs(30 * 24 * 3600),
        )
        .await
        .unwrap();

    assert_eq!(
        pruned,
        EventPruneCounts {
            succeeded_deleted: 1,
            dead_letter_deleted: 1,
        }
    );

    let remaining = list_all_event_states(&db).await;
    let statuses: Vec<&str> = remaining.iter().map(|r| r.status.as_str()).collect();
    assert_eq!(
        statuses,
        vec![
            EventStatus::Succeeded.as_str(),
            EventStatus::DeadLetter.as_str(),
            EventStatus::Pending.as_str(),
        ]
    );
}

#[tokio::test]
async fn shutdown_aborts_blocked_worker_tasks_promptly() {
    struct DropGuard(Arc<AtomicBool>);
    impl Drop for DropGuard {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let (_db, bus) = test_db_and_bus().await;
    let entered = Arc::new(Notify::new());
    let dropped = Arc::new(AtomicBool::new(false));

    let entered_clone = entered.clone();
    let dropped_clone = dropped.clone();
    bus.subscribe::<(), SampleEvent, _, _, _>((), move |_, _| {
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
