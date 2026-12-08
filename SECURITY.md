# Security

The Rust core is offline by design. It performs no network requests, dynamic code loading or shell execution.

Security controls:

- `#![forbid(unsafe_code)]`;
- bounded entity, file, sample and array dimensions;
- finite-number validation before simulation;
- deterministic seeded randomness;
- JSON schemas reject unknown fields on core contracts;
- high-fidelity adapters are optional, separate processes;
- simulator truth and model-consumable outputs are separated to reduce accidental label leakage.

Please report vulnerabilities privately to the repository maintainer before public disclosure.

Release workflows pin external actions by commit SHA and verify asset checksums before publication. Artifact attestations and container SBOM/provenance are configured but must be verified on a real release. Run the CLI only with trusted output directories; current file operations are not a sandbox against concurrent hostile filesystem changes.

Directory provenance hashes stream regular files in bounded memory, reject symlinks and special files, and cap depth (64), entries (100,000), and total file bytes (16 GiB). The directory must be trusted and immutable during hashing: this is not protection against all filesystem races or same-size concurrent writes.

The generic artifact I/O API is documented in [ARTIFACT_IO.md](docs/ARTIFACT_IO.md).
Its bounded reads and no-overwrite publication are for trusted directories;
it is not a security boundary against hostile concurrent local filesystem
writers. The CLI preflights regular inputs but retains trusted symlink support.
