//! Bounded generic artifact pipeline benchmark; one process per worker count.

use std::error::Error;
use std::path::Path;
use std::time::Instant;

use serde_json::json;
use spectra_sim::artifact_io::ArtifactDirectory;
use spectra_sim::execution::artifact_job::ArtifactJob;
use spectra_sim::execution::observability::ExecutionMonitor;
use spectra_sim::execution::{CancellationToken, ResourceLimits};

const PAYLOAD: usize = 64 * 1024;
const JOBS: usize = 256;

fn run_worker(
    worker: usize,
    workers: usize,
    root: &Path,
    store: &ArtifactDirectory,
    monitor: &ExecutionMonitor,
) -> Result<Vec<u64>, Box<dyn Error + Send + Sync>> {
    let mut samples = Vec::with_capacity(JOBS / workers);
    let token = CancellationToken::default();
    for index in 0..JOBS / workers {
        let name = format!("output-{worker}-{index}.bin");
        let job = ArtifactJob::new("input.bin", &name, PAYLOAD, PAYLOAD)?;
        let start = Instant::now();
        let published = job.execute(monitor, store, &token, |input, output, _| {
            output[..input.len()].copy_from_slice(input);
            Ok(input.len())
        })?;
        let ns = u64::try_from(start.elapsed().as_nanos())?;
        samples.push(ns.max(1));
        if !published.temporary_removed {
            return Err("temporary cleanup failed".into());
        }
        let bytes = store.read(&name, PAYLOAD)?;
        if bytes.len() != PAYLOAD || bytes.iter().any(|&byte| byte != 0x5a) {
            return Err("artifact content mismatch".into());
        }
        std::fs::remove_file(root.join(name))?;
    }
    Ok(samples)
}

fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    let mut args = std::env::args_os().skip(1);
    let root = args.next().ok_or("expected existing empty directory")?;
    let workers: usize = args
        .next()
        .ok_or("expected worker count")?
        .to_str()
        .ok_or("invalid worker count")?
        .parse()?;
    if args.next().is_some() || !matches!(workers, 1 | 2 | 4 | 8) {
        return Err("worker count must be 1, 2, 4 or 8".into());
    }
    let root = Path::new(&root);
    let store = ArtifactDirectory::open(root)?;
    let input = vec![0x5a; PAYLOAD];
    store.publish_new("input.bin", &input, PAYLOAD)?;
    drop(input);
    let monitor = ExecutionMonitor::new(ResourceLimits {
        tasks: workers,
        memory_bytes: (workers * (2 * PAYLOAD + 1)) as u64,
        disk_bytes: (workers * PAYLOAD) as u64,
    });
    let start = Instant::now();
    let mut samples = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for worker in 0..workers {
            let store = &store;
            let monitor = &monitor;
            handles.push(scope.spawn(move || run_worker(worker, workers, root, store, monitor)));
        }
        let mut samples = Vec::with_capacity(JOBS);
        for handle in handles {
            samples.extend(handle.join().map_err(|_| "worker panicked")??);
        }
        Ok::<_, Box<dyn Error + Send + Sync>>(samples)
    })?;
    let elapsed = start.elapsed().as_secs_f64();
    let report = monitor.snapshot();
    if samples.len() != JOBS
        || report.history.succeeded != JOBS as u64
        || report.history.admitted != JOBS as u64
        || report.declared_reservations.tasks != 0
        || report.declared_reservations.memory_bytes != 0
        || report.declared_reservations.disk_bytes != 0
        || std::fs::read_dir(root)?.count() != 1
    {
        return Err("benchmark accounting or cleanup mismatch".into());
    }
    samples.sort_unstable();
    println!(
        "{}",
        json!({
            "workers": workers,
            "jobs": JOBS,
            "payload_bytes": PAYLOAD,
            "wall_seconds": elapsed,
            "jobs_per_second": JOBS as f64 / elapsed,
            "p50_ns": samples[JOBS / 2 - 1],
            "p95_ns": samples[(JOBS * 95).div_ceil(100) - 1],
            "p99_ns": samples[(JOBS * 99).div_ceil(100) - 1],
            "max_ns": samples[JOBS - 1],
            "history": report.history,
            "declared_reservations": report.declared_reservations,
            "journal_entries": report.recent_events.len()
        })
    );
    Ok(())
}
