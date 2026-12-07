use spectra_sim::execution::{
    AdmissionError, CancellationToken, ResourceLimits, ResourcePool, ResourceRequest, ResourceUsage,
};

fn pool() -> ResourcePool {
    ResourcePool::new(ResourceLimits {
        tasks: 2,
        memory_bytes: 100,
        disk_bytes: 200,
    })
}

fn request(memory_bytes: u64, disk_bytes: u64) -> ResourceRequest {
    ResourceRequest {
        memory_bytes,
        disk_bytes,
    }
}

#[test]
fn rejection_leaves_all_dimensions_unchanged() {
    let pool = pool();
    let lease = pool.try_reserve(request(60, 100)).unwrap();
    let before = pool.usage();
    assert_eq!(
        pool.try_reserve(request(41, 0)).unwrap_err(),
        AdmissionError::Memory
    );
    assert_eq!(
        pool.try_reserve(request(0, 101)).unwrap_err(),
        AdmissionError::Disk
    );
    assert_eq!(pool.usage(), before);
    drop(lease);
    assert_eq!(pool.usage(), ResourceUsage::default());
}

#[test]
fn task_capacity_is_shared_between_clones() {
    let pool = pool();
    let clone = pool.clone();
    let first = pool.try_reserve(request(0, 0)).unwrap();
    let second = clone.try_reserve(request(0, 0)).unwrap();
    assert_eq!(
        clone.try_reserve(request(0, 0)).unwrap_err(),
        AdmissionError::Tasks
    );
    drop(first);
    let third = clone.try_reserve(request(100, 200)).unwrap();
    drop((second, third));
    assert_eq!(pool.usage(), ResourceUsage::default());
}

#[test]
fn extreme_requests_cannot_overflow_accounting() {
    let pool = ResourcePool::new(ResourceLimits {
        tasks: 2,
        memory_bytes: u64::MAX,
        disk_bytes: u64::MAX,
    });
    let lease = pool.try_reserve(request(u64::MAX, u64::MAX)).unwrap();
    assert_eq!(
        pool.try_reserve(request(1, 0)).unwrap_err(),
        AdmissionError::Memory
    );
    drop(lease);
    assert_eq!(pool.usage(), ResourceUsage::default());
}

#[test]
fn concurrent_reservations_release_on_thread_exit() {
    let pool = pool();
    let worker_pool = pool.clone();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _lease = worker_pool.try_reserve(request(100, 200)).unwrap();
        ready_tx.send(()).unwrap();
        done_rx.recv().unwrap();
    });
    ready_rx.recv().unwrap();
    let rejected = pool.try_reserve(request(1, 0));
    done_tx.send(()).unwrap();
    worker.join().unwrap();
    assert_eq!(rejected.unwrap_err(), AdmissionError::Memory);
    assert_eq!(pool.usage(), ResourceUsage::default());
}

#[test]
fn cancellation_is_shared_and_idempotent() {
    let token = CancellationToken::default();
    let clone = token.clone();
    assert!(!clone.is_cancelled());
    token.cancel();
    token.cancel();
    assert!(clone.is_cancelled());
}

#[test]
fn cancellation_does_not_release_live_resources() {
    let pool = pool();
    let lease = pool.try_reserve(request(1, 1)).unwrap();
    let token = CancellationToken::default();
    token.cancel();
    assert_eq!(pool.usage().tasks, 1);
    drop(lease);
    assert_eq!(pool.usage().tasks, 0);
}
