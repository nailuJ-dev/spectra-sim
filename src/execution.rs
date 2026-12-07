//! Generic accounting for application-side resource reservations.
//!
//! Reservations describe declared demand, not measured operating-system usage.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use thiserror::Error;

/// Maximum simultaneous reservations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResourceUsage {
    pub tasks: usize,
    pub memory_bytes: u64,
    pub disk_bytes: u64,
}

/// Rejection reason, without changing the pool's reservations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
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
