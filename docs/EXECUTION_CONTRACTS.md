# Execution contracts — development tranche 0.6

The `execution` module provides generic application-side resource accounting.
It has no dependency on a simulation model, file format or transport.

- `ResourcePool` shares a single reservation ledger across clones.
- `try_reserve` atomically checks task slots, declared memory and declared disk.
- Rejection does not change any counter. There is no waiting queue or scheduler.
- A non-cloneable `ResourceLease` releases its reservation on drop.
- `CancellationToken` provides a shared cooperative flag. Cancellation alone
  never releases an active reservation or terminates a worker.

All limits are explicit caller-supplied values. Zero disables admission in
that dimension (zero-byte requests remain valid for memory and disk).
Reservation counters are not measured CPU, memory, or filesystem consumption.
No hard operating-system quotas, timeouts, process isolation, or cancellation
enforcement are provided. Callers must retain leases for the lifetime of their
work and release them only after cleanup. Process abort bypasses destructors.

This is an isolated library contract; existing CLI and simulation flows are
unchanged. The version remains 0.5.1 during stacked development until the
prior release is qualified and a 0.6 development baseline is established.

Run the contract tests with:

```bash
cargo test --locked --test execution_contracts
```
