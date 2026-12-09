# Validation strategy

A credible simulation program uses a validation ladder:

1. **closed-form unit checks** — Friis, kTB, Doppler and radar equation;
2. **deterministic replay** — same scenario + seed produces identical bytes and digests;
3. **cross-model comparison** — analytical versus ray-traced path loss / delay / Doppler;
4. **hardware-in-the-loop** — inject generated I/Q / measurement frames through representative acquisition software;
5. **measurement calibration** — fit materials, RCS, receiver impairments and clutter to controlled measurements;
6. **field holdout** — assess models on recordings never used for simulator calibration.

Synthetic-only metrics must always be labeled synthetic. A simulator may demonstrate software correctness, robustness trends and controlled failure modes; it cannot by itself establish field detection/classification accuracy.

## Numerical verification contract

The deterministic regression suite in `tests/numeric_invariants.rs` exercises
complex square-root identities across scales and quadrants, small-loss
attenuation, lossless skin depth, invalid input handling and representability.
The tolerances test mathematical identities, not agreement with measurements.

An infinite skin depth is intentional for an exactly lossless medium. For
nonzero attenuation, an unrepresentable reciprocal is an error. Numerical
changes can alter results at floating-point precision; replay hashes should
not be assumed portable across builds or versions. The current layer-stack
model is a simplified sequential transmission model, not a full multilayer
scattering solver (multiple internal reflections and angle tracking are not
validated by these tests).

## Model metadata registry

`ValidityLedger::register_model` validates explicit metadata and finite ordered intervals, deduplicates identical model versions and rejects conflicting definitions. Scenario validity reports now use this API for their model catalogue; model-specific ledgers and domain evaluation still require migration. Metadata validation does not establish a model's scientific domain independently, and registration alone does not check whether a scenario lies in that domain.

## General numerical benchmarks (v1)

Run from the root of the repository:

```bash
cargo build --release --locked --example numeric_benchmark
python3 tools/numeric_benchmark.py --binary target/release/examples/numeric_benchmark --out artifacts/numeric-benchmark.json
```

The example emits a bounded workload: 23 complex square-root cases across
scales, a 16-word integer RNG reference sequence, 100,000 samples per
distribution and five timed batches of 100,000 square roots after warm-up.
The independent Python checker compares components with `cmath.sqrt`
(relative tolerance 2e-12), checks the integer sequence exactly, and checks
fixed-seed uniform and normal sample moments against broad analytical
tolerances plus a uniform histogram chi-square limit. These are smoke tests,
not statistical certification or field validation. The checker records
compiler/target provenance, timings, wall time and Linux child CPU/RSS.
Timing and memory are diagnostic only; shared runners do not support reliable
absolute performance regression gates. Cross-platform measurements should
be collected on comparable hardware and compiler configurations. No change
to the simulator's physical models, replay format or RNG algorithm is made.

## Scientific validation engine (0.7 development)

The additive `scientific_validation` module provides a bounded reference
registry (256 scalar cases, IDs up to 96 ASCII bytes, metadata fields up to
1024 bytes), validated reference definitions, explicit units and assumptions,
and versioned JSON reports with build context. It does not replace the
existing model maturity ledger. Reference type and provenance are declared
by the caller, not authenticated by the registry.

For finite expected and observed values, the inclusive acceptance threshold
is max(absolute tolerance, relative tolerance * abs(expected)). Relative
tolerance must be in [0, 1]; absolute tolerance is finite and nonnegative.
Missing or non-finite observations and unrepresentable absolute errors never
pass. Non-finite values/errors are encoded as null with an explicit status.
Empty registries, unknown IDs, duplicates and conflicting definitions fail
closed; reports are sorted by reference ID. Observations must already use
the reference unit; no unit conversion or uncertainty inference is performed.

```bash
mkdir -p artifacts
cargo run --release --locked --example scientific_validation > artifacts/scientific-validation.json
python3 tools/scientific_validation_check.py artifacts/scientific-validation.json
cargo test --locked --test scientific_validation_contracts
```

The example verifies six scalar observables of an ideal lossless homogeneous
dielectric (relative permittivity 4, permeability 1, 1 MHz, zero conductivity
and dielectric loss). The Python standard-library checker independently
reproduces the dimensionless ratios using Decimal square root and checks
the zero-loss identities, exact case set, fixed tolerances, reported values
and verdicts. This is analytical verification of the existing numerical
implementation, not a laboratory measurement or validation outside the
declared assumptions. The CI job uploads the machine-readable report;
a passing result is evidence only for the actual tested revision.

## Scoped applicability and published SI reference

`scientific_validation::domain::ScopedReferenceRegistry` adds a common
campaign domain with up to eight named scalar axes. All bounds are finite
and inclusive; point domains are permitted. Observation and condition units
must match exactly. Unknown and duplicate identifiers, invalid definitions
and unit mismatches reject evaluation. Missing, non-finite and out-of-range
conditions produce explicit non-passing statuses, even when every numerical
comparison passes. The nested numerical result is diagnostic only; consumers
must use the top-level `passed` verdict. This additive contract leaves the
original numerical report unchanged.

The new example checks the phase velocity computed by the existing ideal
vacuum material model at 1 MHz against the exact SI defining constant
299792458 m/s (BIPM: https://www.bipm.org/en/si-base-units/metre;
NIST: https://physics.nist.gov/cuu/Constants/Value/c.html).
The 0.001 m/s absolute tolerance is a software acceptance threshold for
rounded material constants and floating-point arithmetic, not measurement
uncertainty. The fixed 1 MHz point is a test domain, not a claim about
the entire model validity range. No physical model equations are changed.

```bash
mkdir -p artifacts
cargo run --release --locked --example scientific_domain > artifacts/scientific-domain.json
python3 tools/scientific_domain_check.py artifacts/scientific-domain.json
cargo test --locked --test scientific_domain_contracts
```

The Python checker independently checks the published constant, exact
domain, units, source, assumptions, thresholds and verdict. Tests cover
positive and negative conditions, malformed evidence and unit mismatch.
The registry verifies declared conditions, not their physical truth or
provenance; coupled constraints, uncertainty budgets and laboratory
validation are not implied. No runtime network access is required.
