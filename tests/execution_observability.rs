use spectra_sim::execution::observability::{
    EventKind, ExecutionMonitor, MeasurementStatus, JOURNAL_CAPACITY, REPORT_SCHEMA_VERSION,
};
use spectra_sim::execution::{
    AdmissionError, LifecycleError, ResourceLimits, ResourceRequest, TaskOutcome, TaskState,
};

fn monitor() -> ExecutionMonitor {
    ExecutionMonitor::new(ResourceLimits {
        tasks: 2,
        memory_bytes: 10,
        disk_bytes: 20,
    })
}

fn request(memory_bytes: u64, disk_bytes: u64) -> ResourceRequest {
    ResourceRequest {
        memory_bytes,
        disk_bytes,
    }
}

#[test]
fn report_tracks_state_and_reservations_together() {
    let monitor = monitor();
    let mut task = monitor.create_task().unwrap();
    assert_eq!(monitor.snapshot().live_states.pending, 1);
    task.start(request(7, 9)).unwrap();
    let report = monitor.snapshot();
    assert_eq!(report.live_states.running, 1);
    assert_eq!(report.declared_reservations.tasks, 1);
    assert_eq!(report.declared_reservations.memory_bytes, 7);
    task.request_cancel().unwrap();
    task.request_cancel().unwrap();
    let report = monitor.snapshot();
    assert_eq!(report.live_states.cancellation_requested, 1);
    assert_eq!(report.declared_reservations.disk_bytes, 9);
    task.finish(TaskOutcome::Succeeded).unwrap();
    let report = monitor.snapshot();
    assert_eq!(report.live_states.succeeded, 1);
    assert_eq!(report.history.succeeded, 1);
    assert_eq!(report.history.cancelled, 0);
    assert_eq!(report.declared_reservations.tasks, 0);
    drop(task);
    let report = monitor.snapshot();
    assert_eq!(report.live_states.succeeded, 0);
    assert_eq!(report.history.succeeded, 1);
    assert_eq!(report.history.dropped, 1);
    assert_eq!(report.history.abandoned, 0);
}

#[test]
fn admission_reasons_and_retry_do_not_change_live_state() {
    let monitor = monitor();
    let mut first = monitor.create_task().unwrap();
    let mut second = monitor.create_task().unwrap();
    let mut third = monitor.create_task().unwrap();
    first.start(request(10, 20)).unwrap();
    assert_eq!(
        second.start(request(1, 0)),
        Err(LifecycleError::Admission(AdmissionError::Memory))
    );
    assert_eq!(
        second.start(request(0, 1)),
        Err(LifecycleError::Admission(AdmissionError::Disk))
    );
    second.start(request(0, 0)).unwrap();
    assert_eq!(
        third.start(request(0, 0)),
        Err(LifecycleError::Admission(AdmissionError::Tasks))
    );
    let report = monitor.snapshot();
    assert_eq!(report.history.refused_memory, 1);
    assert_eq!(report.history.refused_disk, 1);
    assert_eq!(report.history.refused_tasks, 1);
    assert_eq!(report.live_states.pending, 1);
    assert_eq!(report.live_states.running, 2);
    assert_eq!(report.history.admitted, 2);
    assert_eq!(report.declared_reservations.memory_bytes, 10);
    drop(first);
    third.start(request(10, 20)).unwrap();
    assert_eq!(monitor.snapshot().history.admitted, 3);
}

#[test]
fn invalid_transition_is_journaled_without_mutating_state() {
    let monitor = monitor();
    let mut task = monitor.create_task().unwrap();
    assert!(task.finish(TaskOutcome::Failed).is_err());
    let report = monitor.snapshot();
    assert_eq!(report.history.invalid_transitions, 1);
    assert_eq!(report.history.failed, 0);
    assert_eq!(report.live_states.pending, 1);
    let event = report.recent_events.last().unwrap();
    assert_eq!(event.before, Some(TaskState::Pending));
    assert_eq!(event.after, event.before);
    assert_eq!(
        event.event,
        EventKind::InvalidTransition {
            operation: "finish"
        }
    );
}

#[test]
fn pending_cancel_and_drop_are_distinct_from_abandonment() {
    let monitor = monitor();
    let mut cancelled = monitor.create_task().unwrap();
    cancelled.request_cancel().unwrap();
    cancelled.request_cancel().unwrap();
    drop(cancelled);
    let mut abandoned = monitor.create_task().unwrap();
    abandoned.start(request(5, 6)).unwrap();
    abandoned.request_cancel().unwrap();
    drop(abandoned);
    let report = monitor.snapshot();
    assert_eq!(report.history.cancelled, 1);
    assert_eq!(report.history.abandoned, 1);
    assert_eq!(report.history.dropped, 2);
    assert_eq!(report.declared_reservations.tasks, 0);
    assert_eq!(report.live_states.cancellation_requested, 0);
}

#[test]
fn terminal_failure_and_confirmed_cancellation_count_once() {
    let monitor = monitor();
    let mut failed = monitor.create_task().unwrap();
    failed.start(request(1, 1)).unwrap();
    failed.finish(TaskOutcome::Failed).unwrap();
    assert!(failed.finish(TaskOutcome::Failed).is_err());
    let mut cancelled = monitor.create_task().unwrap();
    cancelled.start(request(1, 1)).unwrap();
    cancelled.request_cancel().unwrap();
    cancelled.finish(TaskOutcome::Cancelled).unwrap();
    let report = monitor.snapshot();
    assert_eq!(report.history.failed, 1);
    assert_eq!(report.history.cancelled, 1);
    assert_eq!(report.history.invalid_transitions, 1);
    assert_eq!(report.declared_reservations.tasks, 0);
}

#[test]
fn journal_is_bounded_and_eviction_is_visible() {
    let monitor = monitor();
    for _ in 0..JOURNAL_CAPACITY {
        drop(monitor.create_task().unwrap());
    }
    let report = monitor.snapshot();
    assert_eq!(report.recent_events.len(), JOURNAL_CAPACITY);
    assert_eq!(report.history.evicted_events, JOURNAL_CAPACITY as u64);
    assert_eq!(report.history.abandoned, JOURNAL_CAPACITY as u64);
    assert_eq!(report.history.dropped, report.created_tasks);
    assert!(!report.history.saturated);
}

#[test]
fn versioned_json_distinguishes_declared_and_measured_usage() {
    let monitor = monitor();
    let mut task = monitor.create_task().unwrap();
    task.start(request(1, 1)).unwrap();
    let report = monitor.snapshot();
    assert_eq!(report.measurement_status, MeasurementStatus::NotCollected);
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["schema_version"], REPORT_SCHEMA_VERSION);
    assert_eq!(json["measurement_status"], "not_collected");
    assert_eq!(json["declared_reservations"]["memory_bytes"], 1);
    assert_eq!(json["recent_events"][0]["event"]["kind"], "created");
    assert_eq!(json["recent_events"][1]["after"], "running");
}

#[test]
fn concurrent_snapshots_preserve_accounting_invariants() {
    let monitor = monitor();
    let workers: Vec<_> = (0..8)
        .map(|_| {
            let monitor = monitor.clone();
            std::thread::spawn(move || {
                for _ in 0..100 {
                    let mut task = monitor.create_task().unwrap();
                    if task.start(request(1, 2)).is_ok() {
                        task.request_cancel().unwrap();
                        task.finish(TaskOutcome::Cancelled).unwrap();
                    }
                    let report = monitor.snapshot();
                    let states = report.live_states;
                    let active = states.running + states.cancellation_requested;
                    assert_eq!(report.declared_reservations.tasks as u64, active);
                    assert_eq!(report.declared_reservations.memory_bytes, active);
                    assert_eq!(report.declared_reservations.disk_bytes, 2 * active);
                    assert_eq!(
                        report.created_tasks,
                        report.history.dropped
                            + states.pending
                            + active
                            + states.succeeded
                            + states.failed
                            + states.cancelled
                    );
                    assert!(active <= 2);
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    let report = monitor.snapshot();
    assert_eq!(report.created_tasks, 800);
    assert_eq!(report.history.dropped, 800);
    assert_eq!(report.history.admitted + report.history.refused_tasks, 800);
    assert_eq!(report.history.admitted, report.history.cancelled);
    assert_eq!(report.history.abandoned, report.history.refused_tasks);
    assert_eq!(report.declared_reservations.tasks, 0);
}

#[cfg(feature = "schema")]
#[test]
fn report_has_a_json_schema() {
    let schema = schemars::schema_for!(spectra_sim::execution::observability::ExecutionReport);
    let json = serde_json::to_value(schema).unwrap();
    assert!(json["properties"]["schema_version"].is_object());
    assert!(json["properties"]["declared_reservations"].is_object());
}
