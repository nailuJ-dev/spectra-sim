use spectra_sim::execution::{
    AdmissionError, LifecycleError, ResourceLimits, ResourcePool, ResourceRequest, ResourceUsage,
    TaskLifecycle, TaskOutcome, TaskState,
};

fn pool() -> ResourcePool {
    ResourcePool::new(ResourceLimits {
        tasks: 1,
        memory_bytes: 10,
        disk_bytes: 20,
    })
}

fn request() -> ResourceRequest {
    ResourceRequest {
        memory_bytes: 10,
        disk_bytes: 20,
    }
}

#[test]
fn successful_completion_releases_reservation() {
    let pool = pool();
    let mut task = TaskLifecycle::new();
    assert_eq!(task.state(), TaskState::Pending);
    task.start(&pool, request()).unwrap();
    assert_eq!(task.state(), TaskState::Running);
    assert_eq!(pool.usage().tasks, 1);
    task.finish(TaskOutcome::Succeeded).unwrap();
    assert_eq!(task.state(), TaskState::Succeeded);
    assert!(task.state().is_terminal());
    assert_eq!(pool.usage(), ResourceUsage::default());
}

#[test]
fn failed_admission_keeps_pending_and_allows_retry() {
    let pool = pool();
    let lease = pool.try_reserve(request()).unwrap();
    let mut task = TaskLifecycle::new();
    assert_eq!(
        task.start(&pool, request()),
        Err(LifecycleError::Admission(AdmissionError::Tasks))
    );
    assert_eq!(task.state(), TaskState::Pending);
    drop(lease);
    task.start(&pool, request()).unwrap();
    task.finish(TaskOutcome::Failed).unwrap();
    assert_eq!(task.state(), TaskState::Failed);
    assert_eq!(pool.usage(), ResourceUsage::default());
}

#[test]
fn pending_cancellation_never_reserves_resources() {
    let pool = pool();
    let mut task = TaskLifecycle::new();
    task.request_cancel().unwrap();
    task.request_cancel().unwrap();
    assert_eq!(task.state(), TaskState::Cancelled);
    assert!(task.start(&pool, request()).is_err());
    assert_eq!(pool.usage(), ResourceUsage::default());
}

#[test]
fn running_cancellation_keeps_resources_until_acknowledged() {
    let pool = pool();
    let mut task = TaskLifecycle::new();
    task.start(&pool, request()).unwrap();
    task.request_cancel().unwrap();
    task.request_cancel().unwrap();
    assert_eq!(task.state(), TaskState::CancellationRequested);
    assert_eq!(pool.usage().tasks, 1);
    task.finish(TaskOutcome::Cancelled).unwrap();
    assert_eq!(task.state(), TaskState::Cancelled);
    assert_eq!(pool.usage(), ResourceUsage::default());
}

#[test]
fn completion_after_cancel_request_records_actual_outcome() {
    for (outcome, expected) in [
        (TaskOutcome::Succeeded, TaskState::Succeeded),
        (TaskOutcome::Failed, TaskState::Failed),
    ] {
        let pool = pool();
        let mut task = TaskLifecycle::new();
        task.start(&pool, request()).unwrap();
        task.request_cancel().unwrap();
        task.finish(outcome).unwrap();
        assert_eq!(task.state(), expected);
        assert_eq!(pool.usage(), ResourceUsage::default());
    }
}

#[test]
fn invalid_transitions_leave_state_and_reservations_unchanged() {
    let pool = pool();
    let mut task = TaskLifecycle::new();
    assert!(task.finish(TaskOutcome::Succeeded).is_err());
    task.start(&pool, request()).unwrap();
    let before = pool.usage();
    assert!(task.start(&pool, request()).is_err());
    assert!(task.finish(TaskOutcome::Cancelled).is_err());
    assert_eq!(task.state(), TaskState::Running);
    assert_eq!(pool.usage(), before);
    task.finish(TaskOutcome::Succeeded).unwrap();
    assert!(task.finish(TaskOutcome::Failed).is_err());
    assert!(task.request_cancel().is_err());
    assert!(task.start(&pool, request()).is_err());
    assert_eq!(task.state(), TaskState::Succeeded);
    assert_eq!(pool.usage(), ResourceUsage::default());
}

#[test]
fn dropping_owner_releases_its_lease() {
    let pool = pool();
    {
        let mut task = TaskLifecycle::new();
        task.start(&pool, request()).unwrap();
        assert_eq!(pool.usage().tasks, 1);
    }
    assert_eq!(pool.usage(), ResourceUsage::default());
}

#[test]
fn terminal_states_are_explicit() {
    for state in [
        TaskState::Succeeded,
        TaskState::Failed,
        TaskState::Cancelled,
    ] {
        assert!(state.is_terminal());
    }
    for state in [
        TaskState::Pending,
        TaskState::Running,
        TaskState::CancellationRequested,
    ] {
        assert!(!state.is_terminal());
    }
}
