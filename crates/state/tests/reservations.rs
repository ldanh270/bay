use rdocker_state::Store;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Barrier};

struct StateDirectory(PathBuf);

impl StateDirectory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rdocker-state-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for StateDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn concurrent_requests_reserve_a_name_once_across_connections() {
    let directory = StateDirectory::new();
    let path = directory.0.join("engine.sqlite3");
    let store_one = Store::open(&path).unwrap();
    let store_two = Store::open(&path).unwrap();
    let barrier = Arc::new(Barrier::new(2));

    let first = {
        let barrier = Arc::clone(&barrier);
        std::thread::spawn(move || {
            barrier.wait();
            store_one
                .reserve_container("id1", "web", "alpine", "{}")
                .unwrap()
        })
    };
    barrier.wait();
    let second = store_two
        .reserve_container("id2", "web", "alpine", "{}")
        .unwrap();

    assert_ne!(first.join().unwrap(), second);
}

#[test]
fn reservation_survives_reopen_and_can_be_released_by_its_owner() {
    let directory = StateDirectory::new();
    let path = directory.0.join("engine.sqlite3");
    let store = Store::open(&path).unwrap();
    assert!(
        store
            .reserve_container("original", "web", "alpine", "{}")
            .unwrap()
    );
    drop(store);

    let store = Store::open(&path).unwrap();
    assert!(
        !store
            .reserve_container("other", "web", "alpine", "{}")
            .unwrap()
    );
    assert!(!store.release_reservation("other").unwrap());
    assert!(store.release_reservation("original").unwrap());
    assert!(
        store
            .reserve_container("other", "web", "alpine", "{}")
            .unwrap()
    );
}

#[test]
fn engine_identity_is_stable_and_unique_to_its_database() {
    let directory = StateDirectory::new();
    let first = directory.0.join("first.sqlite3");
    let second = directory.0.join("second.sqlite3");
    let id = Store::open(&first).unwrap().engine_id().unwrap();

    assert_eq!(id.len(), 32);
    assert_ne!(id, Store::open(second).unwrap().engine_id().unwrap());
    assert_eq!(id, Store::open(first).unwrap().engine_id().unwrap());
}

#[test]
fn waiting_by_id_can_read_an_auto_removed_exit_while_the_name_is_reusable() {
    let store = Store::open(":memory:").unwrap();
    assert!(
        store
            .reserve_container("first", "web", "alpine", "{}")
            .unwrap()
    );
    store.publish_container("first").unwrap();
    assert!(store.claim_start("first").unwrap());
    assert!(!store.claim_start("first").unwrap());
    store.mark_running("first").unwrap();
    store
        .finish_container("first", 7, true, None, true)
        .unwrap();

    assert!(store.container("web", false).unwrap().is_none());
    assert!(store.containers().unwrap().is_empty());
    assert!(
        store
            .reserve_container("second", "web", "alpine", "{}")
            .unwrap()
    );
    assert_eq!(
        store.container("first", true).unwrap().unwrap().exit_code,
        Some(7)
    );
}

#[test]
fn starting_again_clears_run_state_and_preserves_exit_results_for_waiters() {
    let store = Store::open(":memory:").unwrap();
    assert!(
        store
            .reserve_container("id", "web", "alpine", "{}")
            .unwrap()
    );
    store.publish_container("id").unwrap();
    assert!(store.claim_start("id").unwrap());
    store.mark_running("id").unwrap();
    store.finish_container("id", 42, true, None, false).unwrap();

    assert!(store.claim_start("id").unwrap());
    let second_run = store.container("id", false).unwrap().unwrap();
    assert_eq!(second_run.status, "starting");
    assert!(!second_run.started);
    assert_eq!(second_run.exit_code, None);

    store
        .finish_container("id", 125, false, Some("failed to start"), false)
        .unwrap();
    assert_eq!(store.exit_after("id", 0).unwrap(), Some((42, None)));
    assert_eq!(
        store.exit_after("id", second_run.last_exit).unwrap(),
        Some((125, Some("failed to start".into())))
    );
}
