//! Synchronous integration of bounded artifact I/O and execution contracts.

use thiserror::Error;

use crate::artifact_io::{check_limit, validate_name, ArtifactDirectory, PublishOutcome};
use crate::{Result, SimError};

use super::observability::{ExecutionMonitor, MonitorError};
use super::{CancellationToken, LifecycleError, ResourceRequest, TaskOutcome};

/// A validated single-input, single-output artifact transformation.
///
/// Limits describe logical payload bytes, not total process allocations.
/// Names are owned and validated before admission.
#[derive(Debug, Clone)]
pub struct ArtifactJob {
    input: String,
    output: String,
    input_max: usize,
    output_max: usize,
}

#[derive(Debug, Error)]
pub enum ArtifactJobError {
    #[error(transparent)]
    Monitor(#[from] MonitorError),
    #[error(transparent)]
    Lifecycle(#[from] LifecycleError),
    #[error("artifact job cancelled before publication")]
    Cancelled,
    #[error("artifact input: {0}")]
    Input(#[source] SimError),
    #[error("artifact transformation: {0}")]
    Transform(#[source] SimError),
    #[error("artifact output: {0}")]
    Output(#[source] SimError),
}

impl ArtifactJob {
    pub fn new(input: &str, output: &str, input_max: usize, output_max: usize) -> Result<Self> {
        validate_name(input)?;
        validate_name(output)?;
        check_limit(input_max)?;
        check_limit(output_max)?;
        if input.eq_ignore_ascii_case(output) {
            return Err(SimError::InvalidArgument(
                "input and output names must be distinct".into(),
            ));
        }
        Ok(Self {
            input: input.into(),
            output: output.into(),
            input_max,
            output_max,
        })
    }

    /// Declared input and output payloads plus the input overflow probe byte.
    /// Disk reservation covers the temporary output payload, not retained files.
    pub fn request(&self) -> ResourceRequest {
        ResourceRequest {
            memory_bytes: self.input_max as u64 + self.output_max as u64 + 1,
            disk_bytes: self.output_max as u64,
        }
    }

    /// Run synchronously on the caller's thread, without a monitor lock during I/O
    /// or transformation. The callback receives a fixed-size output slice and
    /// returns the initialized prefix length. It must not retain resources,
    /// spawn detached work, or rely on reservations as process quotas.
    ///
    /// Cancellation is checked before admission, after admission, after reading
    /// and immediately before publication. Once publication starts, its actual
    /// result wins over a concurrent cancellation request. No output is replaced.
    pub fn execute(
        &self,
        monitor: &ExecutionMonitor,
        directory: &ArtifactDirectory,
        token: &CancellationToken,
        transform: impl FnOnce(&[u8], &mut [u8], &CancellationToken) -> Result<usize>,
    ) -> std::result::Result<PublishOutcome, ArtifactJobError> {
        let mut task = monitor.create_task()?;
        if token.is_cancelled() {
            task.request_cancel()?;
            return Err(ArtifactJobError::Cancelled);
        }
        task.start(self.request())?;
        // process owns the buffers; they are dropped before the lease is released.
        let result = self.process(directory, token, transform);
        match &result {
            Ok(_) => task.finish(TaskOutcome::Succeeded)?,
            Err(ArtifactJobError::Cancelled) => {
                task.request_cancel()?;
                task.finish(TaskOutcome::Cancelled)?;
            }
            Err(_) => task.finish(TaskOutcome::Failed)?,
        }
        result
    }

    fn process(
        &self,
        directory: &ArtifactDirectory,
        token: &CancellationToken,
        transform: impl FnOnce(&[u8], &mut [u8], &CancellationToken) -> Result<usize>,
    ) -> std::result::Result<PublishOutcome, ArtifactJobError> {
        check_cancel(token)?;
        let input = directory
            .read(&self.input, self.input_max)
            .map_err(ArtifactJobError::Input)?;
        check_cancel(token)?;
        let mut output = Vec::new();
        output
            .try_reserve_exact(self.output_max)
            .map_err(|error| {
                ArtifactJobError::Transform(SimError::Io(std::io::Error::other(error)))
            })?;
        output.resize(self.output_max, 0);
        let length = transform(&input, &mut output, token).map_err(ArtifactJobError::Transform)?;
        if length > output.len() {
            return Err(ArtifactJobError::Transform(SimError::DimensionLimit {
                actual: length,
                max: output.len(),
            }));
        }
        check_cancel(token)?;
        directory
            .publish_new(&self.output, &output[..length], self.output_max)
            .map_err(ArtifactJobError::Output)
    }
}

fn check_cancel(token: &CancellationToken) -> std::result::Result<(), ArtifactJobError> {
    if token.is_cancelled() {
        Err(ArtifactJobError::Cancelled)
    } else {
        Ok(())
    }
}
