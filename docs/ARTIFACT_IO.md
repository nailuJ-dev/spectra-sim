# Bounded artifact I/O — 0.6 tranche 4

The generic `artifact_io` module provides bounded in-memory transfers for
civilian scientific metadata and artifacts, independent of any physical model.
The existing CLI input helper now rejects non-regular files before opening
them, as well as after opening, while preserving its 32 MiB limit and
trusted-symlink behavior. This prevents stable FIFO/device inputs from
blocking or exhausting the input reader; it is not a timeout or race-proof
filesystem sandbox.

`ArtifactDirectory` accepts a caller-controlled existing directory and
portable single-component names of at most 128 ASCII bytes. Names must start
with an alphanumeric character; only ASCII letters, digits, dot, underscore
and hyphen are accepted. Trailing dots, Windows device names and all
separators are rejected. Leaf symlinks and non-regular inputs are rejected.
The root is canonicalized once. The caller must ensure that the directory,
its ancestors and their entries cannot be changed by hostile local writers.

`publish_new` is a no-overwrite publication operation. A same-directory
temporary file is created exclusively, written, synced, closed and linked
to the final name. The destination becomes visible only after complete
content has been written. Existing entries, including symlinks, are never
replaced. Filesystems without hard-link support fail closed. Unix temporary
file permissions are 0600; Windows inherits the trusted directory ACL.
Temporary-name attempts are bounded; failure cleanup is best effort. A
successful publication reports whether its initial temporary cleanup
succeeded. Abrupt process termination may leave temporary entries behind.

No directory fsync, power-loss durability, multi-file transaction, malicious
local writer isolation, hard OS resource quota or timeout is claimed. The
existing CLI output overwrite behavior is intentionally unchanged. The new
API is for callers that require single-artifact publication without
replacement. The transfer cap is 32 MiB, configurable downward by callers;
larger scientific datasets need a separate bounded streaming contract.

Qualification commands:

```bash
cargo test --locked --test artifact_io_contracts
cargo test --locked --no-default-features --test artifact_io_contracts
```

Tests cover path validation, empty and exact-sized files, rejected transfers,
existing destinations, concurrent publishers, directories, symlinks and
Unix sockets. Run the tests on Linux, macOS and Windows; Unix-specific
tests are only enabled where supported.
