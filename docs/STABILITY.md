# Stability of the interfaces

From 1.0.0, spectra-sim follows [Semantic Versioning](https://semver.org). Within
1.x the following stay compatible; a change that breaks one of them needs 2.0.0.

| Interface | Kept | May change in a 1.x version |
| --- | --- | --- |
| Scenario files (`spectra-sim-scenario-v1`, `schemas/scenario.schema.json`) | A file accepted by 1.x.y is accepted by later 1.x versions with the same meaning | New optional fields and new kinds. Unknown fields are rejected, so a file using them needs the version that added them |
| Command line | Command names, their options, exit codes 0, 2 and 3, output file names and formats | New commands, options and output files; new columns at the end of CSV files |
| Python package | Functions and result attributes | New functions and attributes |
| Rust API | Public items and their signatures | New items; new fields of `#[non_exhaustive]` structs and new variants of `#[non_exhaustive]` enums |
| Minimum Rust version | 1.85 | A later version, in a minor release, listed in the changelog |

## Numerical results

Results are reproducible for the same version, input and seed, on the same build.
A later version may give different numbers when a physical model is corrected or
refined; the changelog says so. A replay manifest records the version that made
it, and `replay` refuses another one.

## Not covered

- The HTTP interface between Spectra Studio and its page, and the look of the page.
- The external adapters and the Orekit sidecar protocol, which follow the tools they connect to.
- Human-readable messages, report wording and plot appearance.
- The content of third-party data (map tiles, terrain, catalogues).

## How it is checked

CI compares the public Rust API with the state at the freeze using
`cargo-semver-checks` and fails on a breaking change. Schema, command line and
scenario tests cover the other interfaces only in part: a change to them is also
a matter for review.
