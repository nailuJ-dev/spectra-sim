# Release gates

`spectra-sim` is released only after the exact source tree intended for the tag passes all gates below.

## Rust correctness

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --all-features --no-deps
```

## Supply-chain and dependency policy

```bash
cargo audit --deny warnings
cargo deny check
```

`scripts/release_check.sh` runs both. The CI `supply-chain` job runs `cargo-deny-action` and `cargo audit --deny warnings` (prebuilt `cargo-audit` via `taiki-e/install-action`, because `rustsec/audit-check` builds it with the repository's pinned 1.85.0 toolchain, which the latest `cargo-audit` no longer supports). Both therefore fail on any new advisory, including unmaintained crates.

Documented exception (maintainer-approved): RUSTSEC-2026-0543 (`chrono` 0.4.45 unmaintained; informational, not a vulnerability) is ignored in `.cargo/audit.toml` and `deny.toml` because `chrono` is a mandatory dependency of `sgp4 =2.4.0` (the latest release) with no upgrade path. Keep the two entries in sync and revisit when `sgp4` drops or replaces `chrono`; any other advisory still fails `cargo audit --deny warnings`.

The release tree must not contain private registries, path dependencies outside the repository, or mandatory network services.

## Continuous-integration gates

Besides the checks above, `.github/workflows/ci.yml` runs:

| Job | Gate |
| --- | --- |
| `python-bindings` | `maturin develop --locked -m bindings/python/Cargo.toml` and `pytest bindings/python/tests` |
| `orekit-sidecar` | `mvn -q -B -f orekit-sidecar/pom.xml package` |
| `coverage` | `cargo llvm-cov --all-features --fail-under-lines 76` (line-coverage floor of the root crate; raise it when coverage grows) |
| `semver` | `cargo-semver-checks` against the baseline commit named in the job. Blocking against the 1.0 freeze commit `7bdcd05ec93a28fd89a96d855e538ff8820bfe54` with `release-type: minor`, so any breaking change fails. Keep that commit reachable: merge its pull request with a merge commit, not a squash. After tagging `v1.0.0`, the tag may replace the SHA |
| `fuzz-smoke` | pull requests, weekly, and manual dispatch: 30 s of each of the 11 `cargo fuzz` targets in `fuzz/` |

Fuzzing explicitly selects `x86_64-unknown-linux-gnu` with the nightly toolchain so AddressSanitizer is not accidentally used with static musl libc. A passing run requires all eleven fuzz jobs to complete; compilation failures do not count as executed campaigns.

The root crate's `Cargo.lock` is checked with `cargo build --release --locked`; `fuzz/Cargo.lock` is committed separately because `fuzz/` is not a workspace member.

## Release workflow

`.github/workflows/release.yml` runs only when a tag `vX.Y.Z` (or `vX.Y.Z-rc.N`) is pushed. Its `verify-tag` job must pass before anything is built: the tag has to equal `v` + the root `Cargo.toml` package version and `v` + the `<version>` in `orekit-sidecar/pom.xml`. The binaries (Linux, macOS, Windows), the sidecar JAR and the GHCR image are then built from that tag, and the GitHub Release is created only after all of them succeed. The test `provenance_versions_agree` (in `tests/sdk_contracts.rs`) checks before tagging that the crate, sidecar pom, sidecar JAR name (`scripts/release_check.sh`, `orekit-sidecar/README.md`) and Python bindings versions agree.

## Physics reference checks

```bash
python3 tools/reference_check.py
python3 -m py_compile \
  adapters/gazebo/state_snapshot_to_scenario.py \
  adapters/sionna_rt/export_cir.py \
  adapters/sionna_rt/simulate_iq_from_cir.py \
  adapters/5g_lena/trace_to_isac_config.py
```

When the optional high-fidelity dependencies are available, additionally execute the Sionna RT, Gazebo Harmonic, and 5G-LENA integration examples described in `docs/HIGH_FIDELITY_BACKENDS.md`.

## Golden path

```bash
./scripts/run_golden_path.sh
```

The command must create deterministic SIGINT and C-UAS outputs and the reference physics check must pass.

## Reproducibility

Run the same scenario twice with the same seed and compare the emitted replay manifests and output hashes. They must be byte-identical. Run with a changed seed and verify that a randomized scenario changes while remaining schema-valid.

## Validation boundary

Passing these gates demonstrates software correctness against the implemented analytical models and fixtures. It does not substitute for hardware-in-the-loop or field validation. Claims about real-world accuracy require an independently held-out real dataset or instrumented field campaign.

## Release integrity and provenance

All external actions in the two workflows are pinned to immutable commit SHAs.
Rust toolchain names are passed explicitly. CI tests the release verifier and
runs library smoke tests on macOS and Windows. The tag workflow repeats Rust
correctness checks, verifies the exact four asset/checksum pairs before pushing
the container and again before publishing the release, and requests GitHub
artifact provenance attestations for the verified assets. The Docker build
requests BuildKit SBOM and provenance attestations and passes the source revision
into the build. The source revision remains a declaration in the binary; the
signed artifact attestation is separate. Verify public release artifacts using
`gh attestation verify <asset> --repo nailuJ-dev/spectra-sim` after publication.
The release workflow still requires a real tagged execution to demonstrate these
gates. Container SBOMs do not cover standalone JARs or Python packages.

## Package qualification

CI builds and verifies the Rust source package using `cargo package --locked -p spectra-sim`, builds a local Python wheel and checks its distribution metadata and native-extension presence. These jobs do not publish to registries. The Cargo dependency inventory is an intermediate metadata artifact, not a standardized SBOM. The package checks do not replace the runtime binding tests or signed release verification. All checks must pass on the final source revision before tagging; no release should be inferred from a version bump alone.

## Finite delivery program

The fixed version and tranche acceptance boundaries are defined in
[DELIVERY_ROADMAP.md](DELIVERY_ROADMAP.md). A successful build alone does
not close a release; the required evidence must be observed and recorded.

## Generic execution resilience

The numeric-benchmarks job also runs the fixed artifact pipeline benchmark
and uploads its measured JSON report. See [EXECUTION_BENCHMARK.md](EXECUTION_BENCHMARK.md).

## Distribution smoke checks (0.6.0)

Before tagging, CI installs the verified Rust source package in a fresh root,
installs the built wheel in a separate Python environment, starts the shaded
JAR against an empty local data directory for its health protocol, and builds
and runs a local container with networking disabled. The tag workflow also
extracts and executes each packaged CLI binary and tests the packaged JAR.
These are distribution and startup checks, not scientific validation or
registry publication. Do not tag until the complete pre-tag CI succeeds.
