# Finite delivery roadmap and definition of done

This is a fixed-scope delivery program through 1.0.0. A tranche is an
increment, not a release. Do not create additional feature tranches or
extend the scope after the final gate. Correct defects within the current
tranche. A blocked tranche remains blocked, not complete. A release must
be independently installable, documented, versioned and qualified.

## Tranche closure (all mandatory)

1. The declared feature has executable acceptance tests, negative tests
   where relevant, and a documented public contract and limitations.
2. The exact PR head and merge-base combination passes every applicable
   required CI job, including formatting, Clippy, tests, coverage,
   SemVer, supply chain, packaging and fuzzing. No new advisory waivers,
   skipped mandatory tests or weakened gates to obtain a green result.
3. Changed resource limits have adversarial boundary tests. Concurrent
   contracts have race/invariant tests. Affected platform contracts have
   smoke or integration tests on supported operating systems.
4. Existing interfaces and documented behavior remain compatible or a
   reviewed migration is supplied. Numerical/physical claims remain
   separate from software qualification.
5. The change is committed, reviewed in its PR and associated with
   observed evidence. If CI has not completed, use implemented/unqualified.
   Do not merge or publish without maintainer authorization.

## Release boundaries

| Version | Fixed deliverable | Exit condition in addition to tranche closure |
| --- | --- | --- |
| 0.5.1 | Consolidated existing CLI, Rust/Python packages and Java sidecar | Existing release gates, clean installation and tagged release verification; no added feature scope |
| 0.6.0 | Generic resource, lifecycle, diagnostics, I/O and integration contracts | Seven tranches below; documented end-to-end generic SDK example, bounded resources under concurrent stress, package and deployment smoke tests |
| 0.7.0 | Scientific validation engine for civilian models | Reference registry, explicit tolerances and assumptions, independently reproduced reference tests and machine-readable validation report |
| 0.8.0 | Civilian scientific dataset qualification and reproducible experiments | Versioned provenance, checksum and uncertainty contracts; deterministic replay and invalid-input tests using representative fixtures |
| 0.9.0 | Spectra Studio and developer experience | Working documented Studio demo for civilian examples, interactive documentation, installation and end-to-end user smoke tests |
| 1.0.0 | Industrial distribution and stable public interfaces | All release gates, clean install on supported platforms, container runtime smoke, package verification, security review, performance evidence, operator documentation and explicit scientific limitations |

## 0.6.0 fixed tranche boundaries

| Tranche | Acceptance endpoint |
| --- | --- |
| 1 Resource Management | Atomic resource admission and RAII release tested at capacity and overflow boundaries |
| 2 Task Lifecycle | Explicit transitions, cancellation and terminal accounting tested, including illegal transitions |
| 3 Observability | Coherent concurrent snapshots, typed diagnostics, bounded journal and versioned report tests |
| 4 I/O safety | Bounded regular-file reads, portable flat names, no-overwrite publication and concurrent writer/invalid-path tests |
| 5 Integration contracts | One documented generic end-to-end example exercising admission, execution, cancellation, report and artifact publication; no physical model changes |
| 6 Resilience | Failure injection, contention and bounded-memory stress tests; record workload, runner, throughput, latency, peak memory and limitations |
| 7 Release qualification | Freeze features, synchronize versions and verify existing release gates plus clean-install and runtime smoke evidence |

## Evidence and scope

Use the existing RELEASE_GATES.md as the mandatory technical baseline.
The acceptance record must identify the commit, actual command/job,
environment, result and artifact/checksum if applicable. Scalability claims
require recorded workload and measured results, not assumed linear
scaling. Reproducible scientific outputs are distinct from bit-identical
builds; only claim what was independently checked. For 1.0.0, every
supported distribution must be smoke-tested from its delivered artifact,
and known vulnerabilities, deployment constraints and scientific validation
limits must be disclosed. Do not claim experimental field validation from
analytical or synthetic checks.

After 1.0.0, stop this initial development program. Subsequent work is
maintenance and vulnerability remediation unless a maintainer separately
approves a new product scope.

## Approved extensions

The maintainer extended the scope on 2026-12-24. Each item is delivered as its own change, under the tranche closure rules above.

1. Spectra Studio: local server, scenario editor, 2D and 3D map, runs, plots, validity report.
2. Coverage and link budget: received power and SNR over an area, with the calculation detail.
3. 3GPP TR 38.901 sensing targets with angle-dependent radar cross-section.
4. ITM terrain model, checked against the NTIA reference cases, with terrain profiles.
5. Radar detection: range-Doppler map, CFAR, probability of detection.
6. Buildings from GeoJSON: single reflection and knife-edge diffraction.
7. OFDM with QAM and cyclic prefix, bit error rate curves.
8. Studies: interference, parameter sweeps, comparison with measurements, hashed reports.

## Order of the next releases

Target users: drone detection, radio data for machine learning, radio coverage.

| Release | Content |
|---|---|
| 0.7.0 | 3GPP targets, ITM terrain and buildings in scenario calculations |
| 0.8.0 | Common base: scenes with several objects over time, published releases, PyPI, Docker |
| 0.9.0 | Coverage maps and annotated ground truth (SigMF, OFDM with QAM and cyclic prefix) |
| 0.10.0 | Drone detection: CFAR, Pd/Pfa, site survey, sensor data sheets |
| 1.0.0 | SAPIENT output and frozen interfaces; calibration on measurements as soon as some exist |
