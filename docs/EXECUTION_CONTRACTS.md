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

## Execution observability (tranche 3)

The opt-in `execution::observability::ExecutionMonitor` owns a private
resource pool and a shared ledger. Create tasks through `create_task`,
then call `start`, `request_cancel` and `finish` on each non-cloneable
`ObservedTask`. The original lifecycle and pool interfaces remain available.

A report is a versioned, serializable output DTO (schema version 1).
The optional `schema` feature supplies a Schemars JSON Schema for the
report and its nested types. No report ingestion or trust validation is
provided. Identifiers are monitor-local, start at 1, and are not reused;
creation fails on exhaustion. All counters and the declared pool usage
are captured under one monitor lock. No caller callbacks run under it.

Live state counts include retained terminal handles. The sum of running
and cancellation-requested handles equals the reserved task count.
Created tasks equal live handles plus dropped handles. Admission refusals
are counted by the first failing dimension (tasks, memory, disk), even
when a task later retries successfully. Invalid transitions are logged
without changing state or reservations. Repeated cancellation requests
are journaled but do not increment terminal outcomes. Dropping a
nonterminal handle counts as abandonment, not as completion; a pending
cancellation counts as a terminal cancellation without admission.
Lifetime counters saturate and disclose saturation. Each task handle
still requires caller-side cleanup before completion or drop.

The bounded in-memory journal retains the most recent 128 events in
monitor-lock order. Evictions are counted; this is not a durable audit
log. No timestamps, caller labels, arbitrary error text, external
callbacks or physical-model data are recorded. Snapshot allocation is
bounded by journal capacity, not cumulative task count. The monitor
uses a mutex and is not lock-free.

Declared limits and reservations are distinct from measured OS usage.
The report explicitly sets measurement_status to not_collected; no
CPU, RSS, disk measurements, OS quotas or process supervision are
implemented. Existing raw pools, lifecycles, CLI and simulation flows
are unchanged and not automatically monitored.

```bash
cargo test --locked --test execution_observability
cargo test --locked --no-default-features --test execution_observability
```
