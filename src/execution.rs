//! Generic accounting for application-side resource reservations.
//!
//! Reservations describe declared demand, not measured operating-system usage.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::Serialize;
use thiserror::Error;

pub mod artifact_job;
pub mod observability;

/// Maximum simultaneous reservations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ResourceLimits {
    pub tasks: usize,
    pub memory_bytes: u64,
    pub disk_bytes: u64,
}

/// Declared resource demand for one task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceRequest {
    pub memory_bytes: u64,
    pub disk_bytes: u64,
}

/// Current aggregate reservations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ResourceUsage {
    pub tasks: usize,
    pub memory_bytes: u64,
    pub disk_bytes: u64,
}

/// Rejection reason, without changing the pool's reservations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AdmissionError {
    #[error("active task reservation limit reached")]
    Tasks,
    #[error("memory reservation limit reached")]
    Memory,
    #[error("disk reservation limit reached")]
    Disk,
}

#[derive(Debug)]
struct PoolState {
    limits: ResourceLimits,
    usage: Mutex<ResourceUsage>,
}

impl PoolState {
    fn lock(&self) -> MutexGuard<'_, ResourceUsage> {
        // Only internal arithmetic is performed while holding the lock.
        // No user callbacks are invoked.
        self.usage
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// A shared, non-blocking admission controller.
#[derive(Debug, Clone)]
pub struct ResourcePool(Arc<PoolState>);

impl ResourcePool {
    pub fn new(limits: ResourceLimits) -> Self {
        Self(Arc::new(PoolState {
            limits,
            usage: Mutex::new(ResourceUsage::default()),
        }))
    }

    pub fn limits(&self) -> ResourceLimits {
        self.0.limits
    }

    pub fn usage(&self) -> ResourceUsage {
        *self.0.lock()
    }

    /// Check all dimensions atomically. A failed admission changes nothing.
    /// No waiting, scheduling or allocation of the requested resources occurs.
    pub fn try_reserve(&self, request: ResourceRequest) -> Result<ResourceLease, AdmissionError> {
        let limits = self.0.limits;
        let mut usage = self.0.lock();
        if usage.tasks >= limits.tasks {
            return Err(AdmissionError::Tasks);
        }
        if request.memory_bytes > limits.memory_bytes - usage.memory_bytes {
            return Err(AdmissionError::Memory);
        }
        if request.disk_bytes > limits.disk_bytes - usage.disk_bytes {
            return Err(AdmissionError::Disk);
        }
        usage.tasks += 1;
        usage.memory_bytes += request.memory_bytes;
        usage.disk_bytes += request.disk_bytes;
        Ok(ResourceLease {
            pool: Arc::clone(&self.0),
            request,
        })
    }
}

/// A reservation released automatically when dropped, including on unwind.
/// It is deliberately not cloneable.
#[derive(Debug)]
pub struct ResourceLease {
    pool: Arc<PoolState>,
    request: ResourceRequest,
}

impl Drop for ResourceLease {
    fn drop(&mut self) {
        let mut usage = self.pool.lock();
        usage.tasks -= 1;
        usage.memory_bytes -= self.request.memory_bytes;
        usage.disk_bytes -= self.request.disk_bytes;
    }
}

/// Shared, one-way cooperative cancellation signal.
/// Cancelling does not stop threads or release a reservation.
#[derive(Debug, Clone, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// State of an application-owned task. Terminal states never transition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    #[default]
    Pending,
    Running,
    CancellationRequested,
    Succeeded,
    Failed,
    Cancelled,
}

impl TaskState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }
}

/// Outcome reported by the caller after the task has stopped and cleaned up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskOutcome {
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum LifecycleError {
    #[error(transparent)]
    Admission(#[from] AdmissionError),
    #[error("cannot {operation} task in state {state:?}")]
    InvalidTransition {
        operation: &'static str,
        state: TaskState,
    },
}

/// Single-owner task lifecycle with an optional live resource reservation.
///
/// This is a state contract, not a worker, queue or process supervisor.
/// The caller must report completion only after work and cleanup have stopped.
/// Dropping the owner releases the reservation but cannot stop external work.
#[derive(Debug, Default)]
pub struct TaskLifecycle {
    state: TaskState,
    lease: Option<ResourceLease>,
}

impl TaskLifecycle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> TaskState {
        self.state
    }

    /// Failed admission leaves the task pending and permits a later retry.
    pub fn start(
        &mut self,
        pool: &ResourcePool,
        request: ResourceRequest,
    ) -> Result<(), LifecycleError> {
        if self.state != TaskState::Pending {
            return Err(self.invalid("start"));
        }
        let lease = pool.try_reserve(request)?;
        self.lease = Some(lease);
        self.state = TaskState::Running;
        Ok(())
    }

    /// Pending tasks cancel immediately. Running tasks retain their lease
    /// until the caller explicitly reports a terminal outcome.
    /// Repeated cancellation of an already requested or cancelled task is safe.
    pub fn request_cancel(&mut self) -> Result<(), LifecycleError> {
        self.state = match self.state {
            TaskState::Pending => TaskState::Cancelled,
            TaskState::Running => TaskState::CancellationRequested,
            TaskState::CancellationRequested | TaskState::Cancelled => self.state,
            _ => return Err(self.invalid("cancel")),
        };
        Ok(())
    }

    /// A requested cancellation may race with real completion. Record the
    /// actual outcome, not the request. Cancellation without a request fails.
    pub fn finish(&mut self, outcome: TaskOutcome) -> Result<(), LifecycleError> {
        let next = match (self.state, outcome) {
            (TaskState::Running | TaskState::CancellationRequested, TaskOutcome::Succeeded) => {
                TaskState::Succeeded
            }
            (TaskState::Running | TaskState::CancellationRequested, TaskOutcome::Failed) => {
                TaskState::Failed
            }
            (TaskState::CancellationRequested, TaskOutcome::Cancelled) => TaskState::Cancelled,
            _ => return Err(self.invalid("finish")),
        };
        self.lease = None;
        self.state = next;
        Ok(())
    }

    fn invalid(&self, operation: &'static str) -> LifecycleError {
        LifecycleError::InvalidTransition {
            operation,
            state: self.state,
        }
    }
}
