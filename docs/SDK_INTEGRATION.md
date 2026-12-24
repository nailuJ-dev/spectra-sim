# SDK integration

`spectra-sim` communicates with downstream consumers through JSON only.

## SIGINT

```bash
cargo run --release -- sigint examples/scenarios/sigint_urban.json --out artifacts/sigint
```

Use `artifacts/sigint/iq_capture.json` as the raw I/Q capture. It contains exactly:

- `id`
- `timestamp_ms`
- `sample_rate_hz`
- `center_frequency_hz`
- `samples[]` with `i` and `q`

`truth.json` is intentionally separate and must not be fed to the model during normal inference.

## C-UAS recorded sensing

```bash
cargo run --release -- cuas examples/scenarios/cuas_drone_isac.json --out artifacts/cuas
```

`cuas_scenario.json` contains a simulated sensor measurement (with fluctuation and estimation errors, see `PHYSICS.md`), candidate kinematics derived from that measurement, optional cooperative identity and expected class label.

## C-UAS recorded ISAC

The same run emits `cuas_isac_scenario.json` with the 13-dimensional public reference feature vector and an explicit simulated authorization/configuration token.

These tokens are simulation metadata only. They do not authorize use of a real network or active transmitter.


## Direct Golden Path handoff

`spectra-sim sigint ...` writes both `iq_capture.json` and `sigint_scenario.json`. The latter is the complete public wrapper consumed by `sigint-golden-demo --scenario`, so no repository dependency or conversion script is required.

## Output files

| Command | Files written to `--out` |
| --- | --- |
| `sigint` | `iq_capture.json`, `truth.json`, `sigint_scenario.json`, `replay_manifest.json`, `validity_report.md`; with `--also`: `iq_capture.npy`, `iq_capture.sigmf-data`, `iq_capture.sigmf-meta` |
| `cuas` | `radar_truth.json`, `cuas_scenario.json`, `replay_manifest.json`, `validity_report.md`; with an ISAC configuration also `isac_truth.json` and `cuas_isac_scenario.json` |
| `plot` | `constellation.svg`, `spectrum.svg`, `spectrogram.svg` |
| `sweep` | `sweep_manifest.json` and one `seed_<n>/` directory per seed with that seed's run files (no per-seed effective scenario: reproduce it with `randomize --seed N`) |

## I/Q file layouts

`iq_capture.json` is the canonical capture. `sigint --also npy,sigmf` additionally writes the same samples in two ML-friendly layouts:

- **NumPy** (`iq_capture.npy`): NumPy format 1.0, dtype `<c8` (`complex64`, little-endian), shape `(N,)`. Load with `numpy.load`.
- **SigMF** (`iq_capture.sigmf-data` and `iq_capture.sigmf-meta`): the data file is the raw interleaved little-endian `f32` stream `I0 Q0 I1 Q1 ...` (SigMF datatype `cf32_le`). The metadata file has `global` (`core:version`, `core:datatype`, `core:sample_rate`, `core:dataset` naming the data file) and one `captures` segment (`core:sample_start` 0, `core:frequency` = the centre frequency). The optional checksum field is not written.

Samples are `f32` in all three layouts, so the three files carry identical values.

## JSON Schemas

The `schemas/` directory holds JSON Schemas generated from the Rust types and kept in sync by a test (`tests/schema_contracts.rs`):

| File | Describes |
| --- | --- |
| `schemas/scenario.schema.json` | the scenario input file accepted by every command |
| `schemas/sigint_run.schema.json` | the in-memory `SigintRun` aggregate returned by `run_sigint` |
| `schemas/cuas_run.schema.json` | the in-memory `CuasRun` aggregate returned by `run_cuas` |

`spectra-sim schema scenario|sigint-run|cuas-run|pass-config|pass-result` prints the same documents (the `schema` Cargo feature, on by default). The two run schemas describe the Rust return values (simulation result plus manifest), not a file the CLI writes: the CLI splits that data into the separate files listed above, so do not validate `iq_capture.json` or `truth.json` against them.

To regenerate after changing a type: `cargo run -q -- schema scenario > schemas/scenario.schema.json` (likewise `sigint-run` and `cuas-run`).

## Replay manifest and `output_schema_version`

`replay_manifest.json` records `schema_version` (`spectra-sim-replay-v1`), `seed`, `scenario_sha256`, `output_sha256`, `simulator_version` and `output_schema_version`. `output_schema_version` (currently `spectra-sim-output-v1`) names the version of the serialized output contract that `output_sha256` covers; it is bumped when that serialization changes. Manifests written before 0.5.0 have no such field and are read with the value `unversioned`. `simulator_version` is informational: it is part of the manifest but not of `output_sha256`, so a new simulator version that produces identical output still matches.

`spectra-sim replay <scenario> <manifest> --kind sigint|cuas` (library: `verify_replay`) decides in this order:

1. Validate the manifest envelope (supported manifest schema, lowercase SHA-256 digests, bounded version identifiers). Invalid envelopes are input errors. `ScenarioMismatch`: the hash of the scenario differs from `scenario_sha256`. Nothing is re-run.
2. Reject a manifest seed inconsistent with the matching scenario. The scenario is then re-run. If the new output hash equals `output_sha256` the result is `Match` (printed as `MATCH`, exit 0), whatever the manifest's version or schema tag.
3. Otherwise `VersionMismatch` if `simulator_version` differs from the running simulator,
4. else `SchemaMismatch` if `output_schema_version` differs from the current one (this includes `unversioned` legacy manifests),
5. else `OutputMismatch`: same simulator and schema, different output, i.e. a determinism or regression problem.

Any verdict other than `Match` is reported on stderr and exits with code 2. `ReplayVerdict` and `RunKind` are `#[non_exhaustive]`; library code must keep a wildcard arm.

## Limits and exit codes

Every JSON input the CLI reads (scenario, randomization config, replay manifest, I/Q capture for `plot`) is capped at 32 MiB; a larger file is rejected with exit code 2. The Python bindings apply the same cap to scenario strings.

| Exit code | Meaning |
| --- | --- |
| 0 | success (`replay`: `MATCH`) |
| 2 | invalid input or usage: bad arguments, invalid or oversized scenario, malformed JSON, replay mismatch |
| 3 | I/O error: a file cannot be read, created or written |

Exit code 3 is new in 0.5.0; earlier versions exited with 2 for I/O errors as well.


## Satellite pass prediction (`space-pass`)

`spectra-sim space-pass <config.json> --out DIR` reads a `PassConfig` (TLE, ground station, `start_utc`, `duration_s`, `step_s`, `carrier_frequency_hz`, `eop {format, path}`; schema `schemas/pass_config.schema.json`) and writes `pass.json` (`PassResult`, `schema_version` `spectra-sim-pass-v1`, `geometry` `light_time_corrected`; schema `schemas/pass_result.schema.json`), `elevation.svg` and `doppler.svg`. Samples carry `t_s`, `azimuth_deg`, `elevation_deg` (apparent, light-time corrected), `range_m`, `range_rate_m_per_s` (`(v_station(t) - v_sat(t - tau)) . u`), `doppler_hz` (one-way, first order, `-range_rate * f / c`), `doppler_rate_hz_per_s` (central difference, ±0.5 s), `light_time_s` and `visible`; `windows` lists contiguous visible runs at sample resolution. The transmit epoch is solved iteratively (tolerance 1e-12 s) in the TEME frame, which is quasi-inertial over the signal flight, so Earth rotation during the flight is included. EOP must cover the whole time grid; epochs outside the table are rejected, not extrapolated. Exit codes follow the table above (missing EOP file: 3; invalid config: 2).

## Build context

`provenance::BuildProvenance::current()` is an additive Rust API for recording compiler, target, profile, package version, RNG contract and an optional declared source revision. To set the revision, build with `SPECTRA_SOURCE_REVISION` set to the lowercase full commit hash. The declaration is not verified against a checkout. Missing metadata stays null. This does not change legacy replay JSON or output hashes, and is not an artifact signature or a guarantee of cross-platform equality. `canonical_sha256` hashes the crate's serde JSON representation, not an independent canonicalization standard.

Directory provenance accepts regular files only and bounds the scan to 16 GiB, 100,000 entries and depth 64. File bytes are hashed incrementally with the existing length-prefixed representation. Use an immutable, trusted directory snapshot; same-size concurrent mutations are not guaranteed to be detected.

## Generic bounded artifact pipeline (0.6 tranche 5)

`execution::artifact_job::ArtifactJob` combines the execution monitor,
admission controller, task lifecycle, cooperative cancellation and bounded
artifact store. It runs synchronously on the caller thread. Construct it
with distinct portable input/output names and explicit byte caps.
The resource request is input cap + output cap + one overflow probe byte
for logical memory payload and output cap for temporary disk payload.
Neither is an OS quota: allocator capacity, metadata, callback allocations,
filesystem blocks and retained outputs are not measured or enforced.

The callback receives a read-only input slice, a zero-initialized fixed-size
output slice and the cancellation token. It returns the number of bytes to
publish. Returned lengths above the cap fail without publishing. No monitor
lock is held while reading, transforming or publishing. The callback must
be synchronous, cooperative and must not retain resources or start detached
work. Callback errors are recorded as failures; a panic during unwinding
releases the lease and records abandonment. Abort cannot run destructors.
Pre-cancelled jobs never reserve or read. Cancellation observed at the
pre-publication checkpoint produces no output; once publication starts,
the actual I/O result determines the outcome. A callback error or invalid
returned length takes precedence over cancellation.

The task is terminal and its payload buffers released before the function
returns on ordinary success, cancellation or I/O/transform failure. Admission
rejection remains a recorded refusal and abandoned pending handle, not a
terminal execution failure. Report snapshots can be published separately;
they are not part of an atomic multi-file transaction or the job reservation.
See [ARTIFACT_IO.md](ARTIFACT_IO.md) for trusted-directory limitations.

Run this example in a fresh existing directory on a hard-link-capable
filesystem:

```bash
mkdir -p artifacts/sdk-example
cargo run --locked --example artifact_pipeline -- artifacts/sdk-example
```

The example writes a text input, deterministic normalized output and a
versioned JSON execution report. It also exercises cancellation without
creating the cancelled output. Re-running in the same directory fails
closed rather than overwriting prior artifacts.

```bash
cargo test --locked --test artifact_job_contracts
cargo test --locked --no-default-features --test artifact_job_contracts
```
