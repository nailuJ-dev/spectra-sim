use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use spectra_sim::artifact_io::{ArtifactDirectory, MAX_TRANSFER_BYTES};
use spectra_sim::execution::artifact_job::{ArtifactJob, ArtifactJobError};
use spectra_sim::execution::observability::ExecutionMonitor;
use spectra_sim::execution::{AdmissionError, CancellationToken, LifecycleError, ResourceLimits};
use spectra_sim::SimError;

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        for _ in 0..32 {
            let id = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("spectra-job-test-{}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("test directory: {error}"),
            }
        }
        panic!("test directory names exhausted");
    }

    fn store(&self) -> ArtifactDirectory {
        let store = ArtifactDirectory::open(&self.0).unwrap();
        store.publish_new("input", b"sample", 6).unwrap();
        store
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn monitor(memory_bytes: u64) -> ExecutionMonitor {
    ExecutionMonitor::new(ResourceLimits {
        tasks: 1,
        memory_bytes,
        disk_bytes: 6,
    })
}

fn job() -> ArtifactJob {
    ArtifactJob::new("input", "output", 6, 6).unwrap()
}

fn copy(input: &[u8], output: &mut [u8], _: &CancellationToken) -> spectra_sim::Result<usize> {
    output[..input.len()].copy_from_slice(input);
    Ok(input.len())
}

#[test]
fn complete_pipeline_produces_artifact_and_terminal_report() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let monitor = monitor(13);
    let job = job();
    assert_eq!(job.request().memory_bytes, 13);
    assert_eq!(job.request().disk_bytes, 6);
    let token = CancellationToken::default();
    job.execute(&monitor, &store, &token, |input, output, token| {
        let snapshot = monitor.snapshot();
        assert_eq!(snapshot.declared_reservations.memory_bytes, 13);
        assert_eq!(snapshot.live_states.running, 1);
        copy(input, output, token)
    })
    .unwrap();
    assert_eq!(store.read("output", 6).unwrap(), b"sample");
    let report = monitor.snapshot();
    assert_eq!(report.history.admitted, 1);
    assert_eq!(report.history.succeeded, 1);
    assert_eq!(report.declared_reservations.tasks, 0);
    let json = serde_json::to_vec_pretty(&report).unwrap();
    store.publish_new("report.json", &json, 32768).unwrap();
    assert_eq!(store.read("report.json", 32768).unwrap(), json);
}

#[test]
fn rejects_invalid_names_and_caps_before_admission() {
    assert!(ArtifactJob::new("../input", "output", 6, 6).is_err());
    assert!(ArtifactJob::new("input", "INPUT", 6, 6).is_err());
    assert!(ArtifactJob::new("input", "output", MAX_TRANSFER_BYTES + 1, 0).is_err());
}

#[test]
fn insufficient_budget_never_calls_transform() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let monitor = monitor(12);
    let result = job().execute(
        &monitor,
        &store,
        &CancellationToken::default(),
        |_, _, _| panic!("rejected task executed"),
    );
    assert!(matches!(
        result,
        Err(ArtifactJobError::Lifecycle(LifecycleError::Admission(
            AdmissionError::Memory
        )))
    ));
    assert_eq!(monitor.snapshot().history.refused_memory, 1);
    assert_eq!(monitor.snapshot().declared_reservations.tasks, 0);
    assert!(!fixture.0.join("output").exists());
}

#[test]
fn pre_cancelled_job_does_not_reserve_or_read() {
    let fixture = Fixture::new();
    let store = ArtifactDirectory::open(&fixture.0).unwrap();
    let monitor = monitor(13);
    let token = CancellationToken::default();
    token.cancel();
    let result = job().execute(&monitor, &store, &token, copy);
    assert!(matches!(result, Err(ArtifactJobError::Cancelled)));
    let report = monitor.snapshot();
    assert_eq!(report.history.admitted, 0);
    assert_eq!(report.history.cancelled, 1);
    assert_eq!(report.declared_reservations.tasks, 0);
}

#[test]
fn cooperative_cancellation_prevents_publication() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let monitor = monitor(13);
    let token = CancellationToken::default();
    let result = job().execute(&monitor, &store, &token, |input, output, token| {
        token.cancel();
        copy(input, output, token)
    });
    assert!(matches!(result, Err(ArtifactJobError::Cancelled)));
    let report = monitor.snapshot();
    assert_eq!(report.history.cancelled, 1);
    assert_eq!(report.history.admitted, 1);
    assert_eq!(report.declared_reservations.tasks, 0);
    assert!(!fixture.0.join("output").exists());
}

#[test]
fn bad_transform_length_and_error_release_resources() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let monitor = monitor(13);
    let token = CancellationToken::default();
    let result = job().execute(&monitor, &store, &token, |_, _, _| Ok(7));
    assert!(matches!(
        result,
        Err(ArtifactJobError::Transform(SimError::DimensionLimit {
            actual: 7,
            max: 6
        }))
    ));
    let result = job().execute(&monitor, &store, &token, |_, _, _| {
        Err(SimError::InvalidArgument("fixture failure".into()))
    });
    assert!(matches!(result, Err(ArtifactJobError::Transform(_))));
    assert_eq!(monitor.snapshot().history.failed, 2);
    assert_eq!(monitor.snapshot().declared_reservations.tasks, 0);
    assert!(!fixture.0.join("output").exists());
}

#[test]
fn input_and_output_failures_do_not_publish_or_leak_reservations() {
    let fixture = Fixture::new();
    let store = ArtifactDirectory::open(&fixture.0).unwrap();
    let monitor = monitor(13);
    let token = CancellationToken::default();
    let result = job().execute(&monitor, &store, &token, copy);
    assert!(matches!(result, Err(ArtifactJobError::Input(_))));
    store.publish_new("input", b"sample", 6).unwrap();
    store.publish_new("output", b"old", 6).unwrap();
    let result = job().execute(&monitor, &store, &token, copy);
    assert!(matches!(result, Err(ArtifactJobError::Output(_))));
    assert_eq!(store.read("output", 6).unwrap(), b"old");
    assert_eq!(monitor.snapshot().history.failed, 2);
    assert_eq!(monitor.snapshot().declared_reservations.tasks, 0);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 2);
}

#[test]
fn zero_length_payload_is_valid() {
    let fixture = Fixture::new();
    let store = ArtifactDirectory::open(&fixture.0).unwrap();
    store.publish_new("input", b"", 0).unwrap();
    let job = ArtifactJob::new("input", "output", 0, 0).unwrap();
    let monitor = monitor(1);
    job.execute(&monitor, &store, &CancellationToken::default(), copy)
        .unwrap();
    assert!(store.read("output", 0).unwrap().is_empty());
    assert_eq!(monitor.snapshot().history.succeeded, 1);
}

#[test]
fn contention_rejects_then_recovers_without_leaking_capacity() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let monitor = monitor(13);
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let worker_monitor = &monitor;
        let worker_store = &store;
        let worker = scope.spawn(move || {
            job().execute(
                worker_monitor,
                worker_store,
                &CancellationToken::default(),
                |input, output, token| {
                    ready_tx.send(()).unwrap();
                    done_rx.recv().unwrap();
                    copy(input, output, token)
                },
            )
        });
        ready_rx.recv().unwrap();
        let other = ArtifactJob::new("input", "retry", 6, 6).unwrap();
        let rejected = other.execute(&monitor, &store, &CancellationToken::default(), copy);
        let snapshot = monitor.snapshot();
        done_tx.send(()).unwrap();
        worker.join().unwrap().unwrap();
        assert!(matches!(
            rejected,
            Err(ArtifactJobError::Lifecycle(LifecycleError::Admission(
                AdmissionError::Tasks
            )))
        ));
        assert_eq!(snapshot.declared_reservations.tasks, 1);
        other
            .execute(&monitor, &store, &CancellationToken::default(), copy)
            .unwrap();
    });
    let report = monitor.snapshot();
    assert_eq!(report.history.refused_tasks, 1);
    assert_eq!(report.history.succeeded, 2);
    assert_eq!(report.declared_reservations.tasks, 0);
    assert_eq!(store.read("retry", 6).unwrap(), b"sample");
}

#[cfg(panic = "unwind")]
#[test]
fn unwind_releases_reservation_and_allows_next_job() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let monitor = monitor(13);
    let token = CancellationToken::default();
    let result = std::panic::catch_unwind(|| {
        let _ = job().execute(&monitor, &store, &token, |_, _, _| {
            panic!("injected callback panic")
        });
    });
    assert!(result.is_err());
    let report = monitor.snapshot();
    assert_eq!(report.history.abandoned, 1);
    assert_eq!(report.declared_reservations.tasks, 0);
    assert!(!fixture.0.join("output").exists());
    job().execute(&monitor, &store, &token, copy).unwrap();
    assert_eq!(monitor.snapshot().history.succeeded, 1);
}

#[test]
fn repeated_failures_and_recovery_keep_journal_bounded() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let monitor = monitor(13);
    let token = CancellationToken::default();
    for _ in 0..256 {
        let result = job().execute(&monitor, &store, &token, |_, _, _| {
            Err(SimError::InvalidArgument("injected failure".into()))
        });
        assert!(matches!(result, Err(ArtifactJobError::Transform(_))));
    }
    let report = monitor.snapshot();
    assert_eq!(report.history.failed, 256);
    assert_eq!(report.declared_reservations.tasks, 0);
    assert_eq!(report.declared_reservations.memory_bytes, 0);
    assert_eq!(report.declared_reservations.disk_bytes, 0);
    assert_eq!(report.recent_events.len(), 128);
    assert_eq!(report.history.evicted_events, 896);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 1);
    job().execute(&monitor, &store, &token, copy).unwrap();
    assert_eq!(monitor.snapshot().history.succeeded, 1);
}
