# Execution resilience and performance — tranche 6

The fixed generic artifact workload uses 256 jobs per process, each copying
64 KiB of deterministic bytes, at 1, 2, 4 and 8 worker threads. Each job
validates admission, bounded read, fixed output buffer, synchronized
no-overwrite publication, readback and cleanup. Outputs are removed between
jobs; only one immutable input remains. No scheduling or physical model
is added.

Run on Linux with GNU time and Rust 1.85:

```bash
cargo build --release --locked --example artifact_benchmark
python3 tools/artifact_benchmark.py --binary target/release/examples/artifact_benchmark --out artifacts/artifact-benchmark.json
cargo test --locked --test artifact_job_contracts
```

The report records the compiler, runner, source revision declaration,
binary SHA-256, workload, wall throughput, p50/p95/p99/max execute latency,
and maximum resident set size (KiB) measured by GNU time for a fresh
process per worker count. Each run has a 120-second subprocess timeout.
The workload is fixed, not a deterministic timing result; repeat on the
same hardware and filesystem for comparisons. Latency includes admission,
reading, copying, sync and publication; throughput also includes readback,
cleanup and thread management. The p50 is the lower median; other percentiles
use nearest rank. No cross-run performance floor is asserted on shared CI.
The benchmark is intentionally small and does not establish a production
SLA, hard OS resource quota, hostile filesystem isolation or large dataset
streaming capability.

The benchmark fails on incorrect bytes, incomplete work, retained temporary
outputs, any unexpected failure/refusal, invalid measurements, journal
accounting discrepancies or leaked reservations. Test coverage also exercises
deterministic admission contention and recovery, callback unwind recovery
(debug/unwind builds), and repeated transform failures with bounded journal
eviction. Release builds use panic=abort; process restart is the recovery
boundary for aborts. The API does not claim recovery within an aborted
process or power-loss durability. The CI artifact is evidence only after
the corresponding job has actually passed.
