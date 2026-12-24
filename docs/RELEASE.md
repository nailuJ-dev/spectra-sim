# Publishing a release

Pushing a tag `vX.Y.Z` runs `.github/workflows/release.yml`. It checks that the
tag matches `Cargo.toml` and the sidecar `pom.xml`, runs the tests, then builds
and publishes:

- CLI binaries for Linux, macOS and Windows, and the Orekit sidecar JAR;
- the Docker image `ghcr.io/nailuj-dev/spectra-sim:X.Y.Z`;
- Python wheels (Linux x86_64 and aarch64, macOS arm64 and x86_64, Windows
  x86_64) and the source distribution, after clean installs;
- the scientific validation reports;
- a GitHub Release holding these files, each with a signed build provenance
  attestation. Binaries, JAR and reports also have `.sha256` files.

The Python package is uploaded to PyPI only once the setup below is done.

## One-time PyPI setup

1. Sign in to https://pypi.org and open **Your account → Publishing**.
2. Add a pending publisher with these values:
   - PyPI project name: `spectra-sim`
   - Owner: `nailuJ-dev`
   - Repository name: `spectra-sim`
   - Workflow name: `release.yml`
   - Environment name: `pypi`
3. In the repository, open **Settings → Environments** and create `pypi`.
   Adding yourself as a required reviewer makes each upload wait for your
   approval.
4. Open **Settings → Secrets and variables → Actions → Variables** and add
   `PYPI_PUBLISH` with the value `true`.

No token or password is stored: PyPI trusts the workflow identity.

## Releasing

```bash
git switch main
git pull
git tag v1.0.0
git push origin v1.0.0
```

A published version cannot be replaced on PyPI. To fix a release, publish a new
version. A tag with a suffix (`v1.0.0-rc.1`) makes a GitHub pre-release and is
never uploaded to PyPI.

## Checking a download

```bash
gh attestation verify <file> --repo nailuJ-dev/spectra-sim
```
