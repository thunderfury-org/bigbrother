use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use tokio::sync::{Barrier, Notify};

use super::LibraryLockCoordinator;
use crate::{domain::media::MediaType, error::AppError};

#[tokio::test]
async fn same_media_key_serializes_concurrent_tasks() {
    let coordinator = LibraryLockCoordinator::new();
    let active = Arc::new(AtomicUsize::new(0));
    let max_active = Arc::new(AtomicUsize::new(0));
    let first_entered = Arc::new(Notify::new());
    let release_first = Arc::new(Notify::new());

    let c1 = coordinator.clone();
    let a1 = Arc::clone(&active);
    let m1 = Arc::clone(&max_active);
    let entered = Arc::clone(&first_entered);
    let release = Arc::clone(&release_first);
    let t1 = tokio::spawn(async move {
        let _guard = c1.acquire_media(MediaType::Movie, 27205).await.unwrap();
        let cur = a1.fetch_add(1, Ordering::SeqCst) + 1;
        m1.fetch_max(cur, Ordering::SeqCst);
        entered.notify_one();
        release.notified().await;
        a1.fetch_sub(1, Ordering::SeqCst);
    });

    first_entered.notified().await;

    let c2 = coordinator.clone();
    let a2 = Arc::clone(&active);
    let m2 = Arc::clone(&max_active);
    let t2 = tokio::spawn(async move {
        let _guard = c2.acquire_media(MediaType::Movie, 27205).await.unwrap();
        let cur = a2.fetch_add(1, Ordering::SeqCst) + 1;
        m2.fetch_max(cur, Ordering::SeqCst);
        a2.fetch_sub(1, Ordering::SeqCst);
    });

    // Yield to verify t2 cannot enter while t1 holds the lock.
    tokio::task::yield_now().await;
    assert_eq!(active.load(Ordering::SeqCst), 1);

    release_first.notify_one();
    t1.await.unwrap();
    t2.await.unwrap();
    assert_eq!(max_active.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn different_media_keys_or_types_proceed_in_parallel() {
    let coordinator = LibraryLockCoordinator::new();
    let barrier = Arc::new(Barrier::new(3));

    let c1 = coordinator.clone();
    let b1 = Arc::clone(&barrier);
    let t1 = tokio::spawn(async move {
        let _g = c1.acquire_media(MediaType::Movie, 100).await.unwrap();
        b1.wait().await;
    });

    let c2 = coordinator.clone();
    let b2 = Arc::clone(&barrier);
    let t2 = tokio::spawn(async move {
        let _g = c2.acquire_media(MediaType::Tv, 100).await.unwrap();
        b2.wait().await;
    });

    let c3 = coordinator.clone();
    let b3 = Arc::clone(&barrier);
    let t3 = tokio::spawn(async move {
        let _g = c3.acquire_media(MediaType::Movie, 200).await.unwrap();
        b3.wait().await;
    });

    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        t1.await.unwrap();
        t2.await.unwrap();
        t3.await.unwrap();
    })
    .await
    .expect("distinct media keys must execute concurrently");
}

#[tokio::test]
async fn normalized_drive_dir_key_serializes_same_path_and_allows_other_paths_and_drives() {
    let coordinator = LibraryLockCoordinator::new();
    let active_same = Arc::new(AtomicUsize::new(0));
    let max_same = Arc::new(AtomicUsize::new(0));
    let first_entered = Arc::new(Notify::new());
    let release_first = Arc::new(Notify::new());

    let c1 = coordinator.clone();
    let a1 = Arc::clone(&active_same);
    let m1 = Arc::clone(&max_same);
    let entered = Arc::clone(&first_entered);
    let release = Arc::clone(&release_first);
    let t1 = tokio::spawn(async move {
        let _g = c1
            .acquire_drive_dir("pan123-main", "/Media/电影/Inception")
            .await
            .unwrap();
        let cur = a1.fetch_add(1, Ordering::SeqCst) + 1;
        m1.fetch_max(cur, Ordering::SeqCst);
        entered.notify_one();
        release.notified().await;
        a1.fetch_sub(1, Ordering::SeqCst);
    });

    first_entered.notified().await;

    // Different drive and different path on same drive run concurrently without waiting for t1.
    let parallel_barrier = Arc::new(Barrier::new(2));
    let c_other_drive = coordinator.clone();
    let b_a = Arc::clone(&parallel_barrier);
    let t_other_drive = tokio::spawn(async move {
        let _g = c_other_drive
            .acquire_drive_dir("pan115-main", "/Media/电影/Inception")
            .await
            .unwrap();
        b_a.wait().await;
    });
    let c_other_path = coordinator.clone();
    let b_b = Arc::clone(&parallel_barrier);
    let t_other_path = tokio::spawn(async move {
        let _g = c_other_path
            .acquire_drive_dir("pan123-main", "/Media/电影/Matrix")
            .await
            .unwrap();
        b_b.wait().await;
    });
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        t_other_drive.await.unwrap();
        t_other_path.await.unwrap();
    })
    .await
    .expect("different drives or paths must not block");

    // Unnormalized equivalent path must serialize behind t1.
    let c2 = coordinator.clone();
    let a2 = Arc::clone(&active_same);
    let m2 = Arc::clone(&max_same);
    let t2 = tokio::spawn(async move {
        let _g = c2
            .acquire_drive_dir("pan123-main", "  Media//电影/Inception/ ")
            .await
            .unwrap();
        let cur = a2.fetch_add(1, Ordering::SeqCst) + 1;
        m2.fetch_max(cur, Ordering::SeqCst);
        a2.fetch_sub(1, Ordering::SeqCst);
    });

    tokio::task::yield_now().await;
    assert_eq!(active_same.load(Ordering::SeqCst), 1);

    release_first.notify_one();
    t1.await.unwrap();
    t2.await.unwrap();
    assert_eq!(max_same.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn per_drive_sync_lock_isolates_drives_and_allows_concurrent_shared_imports() {
    let coordinator = LibraryLockCoordinator::new();

    // Two shared locks on the same drive proceed concurrently.
    let shared_barrier = Arc::new(Barrier::new(2));
    let c1 = coordinator.clone();
    let b1 = Arc::clone(&shared_barrier);
    let s1 = tokio::spawn(async move {
        let _g = c1.acquire_drive_shared("pan123-main").await.unwrap();
        b1.wait().await;
    });
    let c2 = coordinator.clone();
    let b2 = Arc::clone(&shared_barrier);
    let s2 = tokio::spawn(async move {
        let _g = c2.acquire_drive_shared("pan123-main").await.unwrap();
        b2.wait().await;
    });
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        s1.await.unwrap();
        s2.await.unwrap();
    })
    .await
    .expect("multiple shared drive locks must execute concurrently");

    // Exclusive sync lock on pan123-main blocks shared lock on pan123-main, but NOT pan115-main.
    let exclusive = coordinator
        .acquire_drive_exclusive("pan123-main")
        .await
        .unwrap();

    let other_drive_done = Arc::new(AtomicUsize::new(0));
    let c_other = coordinator.clone();
    let od = Arc::clone(&other_drive_done);
    let t_other = tokio::spawn(async move {
        let _g = c_other.acquire_drive_shared("pan115-main").await.unwrap();
        od.store(1, Ordering::SeqCst);
    });
    t_other.await.unwrap();
    assert_eq!(other_drive_done.load(Ordering::SeqCst), 1);

    let same_drive_entered = Arc::new(AtomicUsize::new(0));
    let c_same = coordinator.clone();
    let sde = Arc::clone(&same_drive_entered);
    let t_same = tokio::spawn(async move {
        let _g = c_same.acquire_drive_shared("pan123-main").await.unwrap();
        sde.store(1, Ordering::SeqCst);
    });

    tokio::task::yield_now().await;
    assert_eq!(same_drive_entered.load(Ordering::SeqCst), 0);

    drop(exclusive);
    t_same.await.unwrap();
    assert_eq!(same_drive_entered.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn lock_order_is_enforced_in_session_and_task_scope() {
    let coordinator = LibraryLockCoordinator::new();

    // Valid order: Drive -> Media -> DriveDir.
    {
        let session = coordinator.session();
        let _d = session.acquire_drive_shared("pan123-main").await.unwrap();
        let _m = session.acquire_media(MediaType::Movie, 10).await.unwrap();
        let _dir = session
            .acquire_drive_dir("pan123-main", "/Media/A")
            .await
            .unwrap();
    }

    // Invalid: Drive after Media.
    {
        let session = coordinator.session();
        let _m = session.acquire_media(MediaType::Movie, 10).await.unwrap();
        let err = session
            .acquire_drive_shared("pan123-main")
            .await
            .err()
            .expect("acquiring drive after media must fail");
        assert!(matches!(err, AppError::Internal(_)));
    }

    // Invalid: Media after DriveDir.
    {
        let session = coordinator.session();
        let _dir = session
            .acquire_drive_dir("pan123-main", "/Media/A")
            .await
            .unwrap();
        let err = session
            .acquire_media(MediaType::Tv, 20)
            .await
            .err()
            .expect("acquiring media after drive_dir must fail");
        assert!(matches!(err, AppError::Internal(_)));
    }

    // Invalid: Self-reentrant Media lock inside task-local scope.
    LibraryLockCoordinator::with_lock_order_scope(async {
        let _m1 = coordinator
            .acquire_media(MediaType::Movie, 42)
            .await
            .unwrap();
        let err = coordinator
            .acquire_media(MediaType::Movie, 42)
            .await
            .err()
            .expect("reentrant media lock must fail instead of deadlocking");
        assert!(matches!(err, AppError::Internal(_)));
    })
    .await;

    // Dropping DriveDir releases rank 3 so acquiring another DriveDir succeeds in the same session.
    {
        let session = coordinator.session();
        let _d = session.acquire_drive_shared("pan123-main").await.unwrap();
        let _m = session.acquire_media(MediaType::Movie, 10).await.unwrap();
        let dir1 = session
            .acquire_drive_dir("pan123-main", "/Media/A")
            .await
            .unwrap();
        drop(dir1);
        let _dir2 = session
            .acquire_drive_dir("pan123-main", "/Media/B")
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn multi_drive_shared_acquisition_sorts_keys_to_avoid_deadlock() {
    let coordinator = LibraryLockCoordinator::new();
    let barrier = Arc::new(Barrier::new(2));

    let c1 = coordinator.clone();
    let b1 = Arc::clone(&barrier);
    let t1 = tokio::spawn(async move {
        let session = c1.session();
        let _guards = session
            .acquire_drives_shared(&["quark-main", "pan115-main", "pan123-main"])
            .await
            .unwrap();
        b1.wait().await;
    });

    let c2 = coordinator.clone();
    let b2 = Arc::clone(&barrier);
    let t2 = tokio::spawn(async move {
        let session = c2.session();
        let _guards = session
            .acquire_drives_shared(&["pan123-main", "quark-main", "pan115-main"])
            .await
            .unwrap();
        b2.wait().await;
    });

    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        t1.await.unwrap();
        t2.await.unwrap();
    })
    .await
    .expect("sorted shared acquisitions must not deadlock");
}

#[tokio::test]
async fn weak_lock_entries_are_cleaned_up_after_guards_drop() {
    let coordinator = LibraryLockCoordinator::new();
    {
        let session = coordinator.session();
        let d = session.acquire_drive_shared("pan123-main").await.unwrap();
        let m = d.acquire_media(MediaType::Movie, 99).await.unwrap();
        let _dir = m
            .acquire_drive_dir("pan123-main", "/Media/Tmp")
            .await
            .unwrap();
        assert_eq!(coordinator.live_lock_counts(), (1, 1, 1));
    }
    assert_eq!(coordinator.live_lock_counts(), (0, 0, 0));

    // Exercise direct coordinator multi-drive, exclusive session chaining, and shared dir chaining.
    let _drives = coordinator
        .acquire_drives_shared(&["pan123-main", "pan115-main"])
        .await
        .unwrap();
    drop(_drives);

    {
        let session = coordinator.session();
        let ex = session
            .acquire_drive_exclusive("pan123-main")
            .await
            .unwrap();
        let m = ex.acquire_media(MediaType::Tv, 55).await.unwrap();
        drop(m);
        let _dir = ex
            .acquire_drive_dir("pan123-main", "/Media/Sync")
            .await
            .unwrap();
    }

    {
        let d = coordinator
            .acquire_drive_shared("pan115-main")
            .await
            .unwrap();
        let _dir = d
            .acquire_drive_dir("pan115-main", "/Emby/Movie")
            .await
            .unwrap();
    }

    // Exceed PRUNE_THRESHOLD to verify transient entries prune automatically.
    for idx in 0..160 {
        let _g = coordinator
            .acquire_drive_dir("pan123-main", &format!("/Media/Item-{idx}"))
            .await
            .unwrap();
    }
    assert_eq!(coordinator.live_lock_counts(), (0, 0, 0));
}
