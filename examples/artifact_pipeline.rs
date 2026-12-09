//! Run in an existing empty, trusted directory: artifact_pipeline <directory>.

use std::error::Error;
use std::path::Path;

use spectra_sim::artifact_io::ArtifactDirectory;
use spectra_sim::execution::artifact_job::{ArtifactJob, ArtifactJobError};
use spectra_sim::execution::observability::ExecutionMonitor;
use spectra_sim::execution::{CancellationToken, ResourceLimits};

fn main() -> Result<(), Box<dyn Error>> {
    let root = std::env::args_os()
        .nth(1)
        .ok_or("expected output directory")?;
    let store = ArtifactDirectory::open(Path::new(&root))?;
    store.publish_new("input.txt", b"laboratory sample\n", 64)?;
    let monitor = ExecutionMonitor::new(ResourceLimits {
        tasks: 1,
        memory_bytes: 129,
        disk_bytes: 64,
    });
    let job = ArtifactJob::new("input.txt", "normalized.txt", 64, 64)?;
    let token = CancellationToken::default();
    job.execute(&monitor, &store, &token, |input, output, _| {
        for (destination, source) in output.iter_mut().zip(input) {
            *destination = source.to_ascii_uppercase();
        }
        Ok(input.len())
    })?;
    let cancelled = ArtifactJob::new("input.txt", "cancelled.txt", 64, 64)?;
    token.cancel();
    if !matches!(
        cancelled.execute(&monitor, &store, &token, |_, _, _| Ok(0)),
        Err(ArtifactJobError::Cancelled)
    ) {
        return Err("expected cancellation".into());
    }
    let report = monitor.snapshot();
    let json = serde_json::to_vec_pretty(&report)?;
    store.publish_new("execution-report.json", &json, 32768)?;
    Ok(())
}
