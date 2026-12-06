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
