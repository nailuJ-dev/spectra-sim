//! Opt-in, bounded diagnostics for application-owned task lifecycles.
//!
//! Reports are software accounting, not operating-system measurements.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::Serialize;
use thiserror::Error;

use super::{
    AdmissionError, LifecycleError, ResourceLimits, ResourcePool, ResourceRequest, ResourceUsage,
    TaskLifecycle, TaskOutcome, TaskState,
};

/// Version of the serialized execution report.
pub const REPORT_SCHEMA_VERSION: u32 = 1;
/// Maximum number of recent events retained per monitor.
pub const JOURNAL_CAPACITY: usize = 128;

/// Current states of all retained task handles, including terminal handles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StateCounts {
    pub pending: u64,
    pub running: u64,
    pub cancellation_requested: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub cancelled: u64,
}

impl StateCounts {
    fn slot(&mut self, state: TaskState) -> &mut u64 {
        match state {
            TaskState::Pending => &mut self.pending,
            TaskState::Running => &mut self.running,
            TaskState::CancellationRequested => &mut self.cancellation_requested,
            TaskState::Succeeded => &mut self.succeeded,
            TaskState::Failed => &mut self.failed,
            TaskState::Cancelled => &mut self.cancelled,
        }
    }

    fn transition(&mut self, before: TaskState, after: TaskState) {
        if before != after {
            *self.slot(before) -= 1;
            *self.slot(after) += 1;
        }
    }
}

/// Lifetime counters. Values saturate at u64::MAX and set the saturation flag.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HistoryCounts {
    pub admitted: u64,
    pub refused_tasks: u64,
    pub refused_memory: u64,
    pub refused_disk: u64,
    pub invalid_transitions: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub cancelled: u64,
    pub abandoned: u64,
    pub dropped: u64,
    pub evicted_events: u64,
    pub saturated: bool,
}

impl HistoryCounts {
    fn increment(counter: &mut u64, saturated: &mut bool) {
        if let Some(next) = counter.checked_add(1) {
            *counter = next;
        } else {
            *saturated = true;
        }
    }

    fn record(&mut self, event: ExecutionEvent) {
        let counter = match event.event {
            EventKind::StartAccepted => &mut self.admitted,
            EventKind::AdmissionRejected {
                reason: AdmissionError::Tasks,
            } => &mut self.refused_tasks,
            EventKind::AdmissionRejected {
                reason: AdmissionError::Memory,
            } => &mut self.refused_memory,
            EventKind::AdmissionRejected {
                reason: AdmissionError::Disk,
            } => &mut self.refused_disk,
            EventKind::InvalidTransition { .. } => &mut self.invalid_transitions,
            EventKind::Dropped => {
                if event.before.is_some_and(|state| !state.is_terminal()) {
                    Self::increment(&mut self.abandoned, &mut self.saturated);
                }
                &mut self.dropped
            }
            _ => match (event.before, event.after) {
                (before, Some(after)) if before != Some(after) => match after {
                    TaskState::Succeeded => &mut self.succeeded,
                    TaskState::Failed => &mut self.failed,
                    TaskState::Cancelled => &mut self.cancelled,
                    _ => return,
                },
                _ => return,
            },
        };
        Self::increment(counter, &mut self.saturated);
    }
}

/// Typed events contain no caller-provided labels, payloads, or error strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EventKind {
    Created,
    StartAccepted,
    AdmissionRejected { reason: AdmissionError },
    CancelRequested,
    Finished,
    InvalidTransition { operation: &'static str },
    Dropped,
}

/// Events are ordered by the monitor's lock, not by wall-clock time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ExecutionEvent {
    pub task_id: u64,
    pub before: Option<TaskState>,
    pub after: Option<TaskState>,
    pub event: EventKind,
}

/// Actual usage is explicitly unavailable; reservation totals are not samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum MeasurementStatus {
    NotCollected,
}

/// An internally consistent, output-only snapshot of a single monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ExecutionReport {
    pub schema_version: u32,
    pub created_tasks: u64,
    pub live_states: StateCounts,
    pub history: HistoryCounts,
    pub declared_limits: ResourceLimits,
    pub declared_reservations: ResourceUsage,
    pub measurement_status: MeasurementStatus,
    pub recent_events: Vec<ExecutionEvent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum MonitorError {
    #[error("monitor task identifier space exhausted")]
    TaskIdsExhausted,
}

#[derive(Debug)]
struct MonitorState {
    pool: ResourcePool,
    created: u64,
    live: StateCounts,
    history: HistoryCounts,
    events: VecDeque<ExecutionEvent>,
}

impl MonitorState {
    fn record(&mut self, event: ExecutionEvent) {
        self.history.record(event);
        if self.events.len() == JOURNAL_CAPACITY {
            self.events.pop_front();
            HistoryCounts::increment(
                &mut self.history.evicted_events,
                &mut self.history.saturated,
            );
        }
        self.events.push_back(event);
    }
}

/// A private resource pool and coherent task/event ledger shared by clones.
///
/// Only tasks created through this monitor contribute to its reports.
#[derive(Debug, Clone)]
pub struct ExecutionMonitor(Arc<Mutex<MonitorState>>);

impl ExecutionMonitor {
    pub fn new(limits: ResourceLimits) -> Self {
        Self(Arc::new(Mutex::new(MonitorState {
            pool: ResourcePool::new(limits),
            created: 0,
            live: StateCounts::default(),
            history: HistoryCounts::default(),
            events: VecDeque::with_capacity(JOURNAL_CAPACITY),
        })))
    }

    fn lock(&self) -> MutexGuard<'_, MonitorState> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Create a pending task with a monitor-local, never reused identifier.
    pub fn create_task(&self) -> Result<ObservedTask, MonitorError> {
        let mut state = self.lock();
        let id = state
            .created
            .checked_add(1)
            .ok_or(MonitorError::TaskIdsExhausted)?;
        state.created = id;
        state.live.pending += 1;
        state.record(ExecutionEvent {
            task_id: id,
            before: None,
            after: Some(TaskState::Pending),
            event: EventKind::Created,
        });
        Ok(ObservedTask {
            monitor: self.clone(),
            id,
            task: TaskLifecycle::new(),
        })
    }

    /// Snapshot state, reservations and events under one lock.
    pub fn snapshot(&self) -> ExecutionReport {
        let state = self.lock();
        ExecutionReport {
            schema_version: REPORT_SCHEMA_VERSION,
            created_tasks: state.created,
            live_states: state.live,
            history: state.history,
            declared_limits: state.pool.limits(),
            declared_reservations: state.pool.usage(),
            measurement_status: MeasurementStatus::NotCollected,
            recent_events: state.events.iter().copied().collect(),
        }
    }
}

/// A non-cloneable monitored lifecycle. It does not own or supervise a worker.
#[derive(Debug)]
pub struct ObservedTask {
    monitor: ExecutionMonitor,
    id: u64,
    task: TaskLifecycle,
}

impl ObservedTask {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn state(&self) -> TaskState {
        self.task.state()
    }

    pub fn start(&mut self, request: ResourceRequest) -> Result<(), LifecycleError> {
        self.apply(EventKind::StartAccepted, |task, pool| {
            task.start(pool, request)
        })
    }

    pub fn request_cancel(&mut self) -> Result<(), LifecycleError> {
        self.apply(EventKind::CancelRequested, |task, _| task.request_cancel())
    }

    pub fn finish(&mut self, outcome: TaskOutcome) -> Result<(), LifecycleError> {
        self.apply(EventKind::Finished, |task, _| task.finish(outcome))
    }

    fn apply(
        &mut self,
        accepted: EventKind,
        action: impl FnOnce(&mut TaskLifecycle, &ResourcePool) -> Result<(), LifecycleError>,
    ) -> Result<(), LifecycleError> {
        let mut state = self.monitor.lock();
        let before = self.task.state();
        let result = action(&mut self.task, &state.pool);
        let after = self.task.state();
        let kind = match result {
            Ok(()) => accepted,
            Err(LifecycleError::Admission(reason)) => EventKind::AdmissionRejected { reason },
            Err(LifecycleError::InvalidTransition { operation, .. }) => {
                EventKind::InvalidTransition { operation }
            }
        };
        state.live.transition(before, after);
        state.record(ExecutionEvent {
            task_id: self.id,
            before: Some(before),
            after: Some(after),
            event: kind,
        });
        result
    }
}

impl Drop for ObservedTask {
    fn drop(&mut self) {
        let mut state = self.monitor.lock();
        let before = self.task.state();
        // Release the lease before allowing another snapshot of the ledger.
        drop(std::mem::take(&mut self.task));
        *state.live.slot(before) -= 1;
        state.record(ExecutionEvent {
            task_id: self.id,
            before: Some(before),
            after: None,
            event: EventKind::Dropped,
        });
    }
}
