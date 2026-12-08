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

## Task lifecycle (tranche 2)

`TaskLifecycle` is a single-owner state machine that owns the resource lease.
It is intentionally independent of worker implementation and transport.

| State | Operation | Next state |
| --- | --- | --- |
| Pending | start (admitted) | Running |
| Pending | start (rejected) | Pending |
| Pending | request_cancel | Cancelled |
| Running | request_cancel | CancellationRequested |
| Running | finish(success/failure) | Succeeded/Failed |
| CancellationRequested | finish(actual outcome) | Succeeded/Failed/Cancelled |

Repeated requests in CancellationRequested or Cancelled are idempotent.
Other illegal transitions fail without changing state or accounting. A running
task cannot report Cancelled unless cancellation was requested. Successful
and failed terminal outcomes remain immutable. A cancellation request never
releases a running task's lease. Completion releases the lease exactly once.

The caller is responsible for coordinating any external CancellationToken,
stopping work, and completing cleanup before finish. The lifecycle does not
automatically link to a token or supervise a worker. Dropping the lifecycle
releases accounting but does not stop work. Do not drop it while external
work is still active. No actual OS quotas, scheduler, task registry, or
simulation integration is added in this tranche.

```bash
cargo test --locked --test task_lifecycle
```
