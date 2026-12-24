# spectra-sim

**Physics-based RF sensing simulation for terrestrial, maritime, underwater and space environments.**

[Website](https://nailuj-dev.github.io/spectra-sim/) and [documentation](https://nailuj-dev.github.io/spectra-sim/documentation.html).

`spectra-sim` is an open-source simulation framework for generating realistic RF, radar and sensing scenarios.

The project is designed for engineers and researchers working on wireless systems, RF machine learning, radar, SIGINT, 5G/ISAC, satellite communications and electromagnetic sensing.

Its goal is simple: provide reproducible RF environments that are realistic enough to develop, benchmark and stress-test sensing algorithms before field deployment.

| Need | What it gives | Section |
| --- | --- | --- |
| Signal data | I/Q captures with truth, SigMF annotations, spectrograms, OFDM bit error rates | [Formats](#formats), [Spectrograms](#spectrograms) |
| Drone detection | Radar and ISAC measurements, CFAR and detection probability, micro-Doppler, recorded ADS-B and Remote ID tracks | [Scenes over time](#scenes-over-time), [Micro-Doppler signals](#micro-doppler-signals) |
| Radio coverage | Emission and reception maps in 2D and 3D, terrain and buildings, GeoTIFF and KML | [Coverage maps](#coverage-maps), [Real obstacles](#real-obstacles) |
| Space links | Satellite passes, Doppler, atmospheric losses | [Satellite pass prediction](#satellite-pass-prediction) |

The interfaces that 1.x versions keep are listed in [`docs/STABILITY.md`](docs/STABILITY.md).

## Quickstart

### Install

* **Release binaries and Docker image.** Pushing a version tag runs the release workflow (`.github/workflows/release.yml`), which is set up to attach `spectra-sim` binaries for Linux, macOS and Windows (with `.sha256` files), the Orekit sidecar JAR, the Python wheels and the scientific validation reports to the GitHub Release, with signed build provenance, and to publish a Docker image `ghcr.io/nailuj-dev/spectra-sim:<tag>` (run it with `docker run --rm ghcr.io/nailuj-dev/spectra-sim:<tag> examples list`). These only exist for tags that have been pushed; until a release is published, use one of the options below.
* **From source.** `cargo build --release --locked` produces `target/release/spectra-sim`; `cargo run --release -- <command>` runs it directly. The commands below assume `spectra-sim` is on your `PATH`; otherwise substitute `cargo run --release --`.
* **Python.** There is no `pip install spectra-sim` yet: publishing to PyPI needs a one-time setup described in [`docs/RELEASE.md`](docs/RELEASE.md). Build the bindings from source with maturin, see [`bindings/python/README.md`](bindings/python/README.md).

### First run

```bash
spectra-sim examples list                              # embedded examples (`randomization` is a config for `randomize`, not a scenario)
spectra-sim examples show sigint_urban > sigint_urban.json
spectra-sim validate sigint_urban.json                 # check the file without simulating (--json for machines)

spectra-sim sigint sigint_urban.json --out out --also npy,sigmf
spectra-sim plot out/iq_capture.json --out out/plots   # constellation, spectrum, spectrogram SVGs
spectra-sim replay sigint_urban.json out/replay_manifest.json --kind sigint   # prints MATCH

# Monte Carlo: one run per seed 0..15 (half-open range, at most 100000 seeds)
spectra-sim sweep sigint_urban.json --kind sigint --seeds 0..16 --out out/sweep
```

`examples list` also shows `randomization`: that is a randomization config (use it with `randomize` or `sweep --randomization`), not a scenario, so `validate` rejects it. `sigint` writes `iq_capture.json`, `truth.json`, `sigint_scenario.json`, `replay_manifest.json` and `validity_report.md` into `--out`; `sweep` writes one `seed_<n>/` directory per seed plus a `sweep_manifest.json` index of per-seed output hashes. `replay` exits 2 and names the reason when the scenario, simulator version, output schema or output hash differs from the manifest. Exit codes: 0 success, 2 invalid input, 3 I/O error. See [`docs/SDK_INTEGRATION.md`](docs/SDK_INTEGRATION.md) for the file contracts and JSON Schemas.

### Spectra Studio

`spectra-sim studio` serves a local web page to edit, run and inspect scenarios:

```bash
spectra-sim studio              # http://127.0.0.1:8787
spectra-sim studio --port 0     # pick a free port
```

![Spectra Studio showing the counter-UAS drone scenario on the 3D map](docs/images/spectra-studio.png)

* Load an embedded example or a scenario file, edit the JSON, and drag emitters, receivers and targets on the map.
* Switch between a plan view and a 3D view with relief and buildings, and add your own building footprints from a GeoJSON file to the scenario.
* Run the scenario: signal truth with constellation, spectrum and spectrograms; the radar measurement next to the truth; scenes played step by step; coverage drawn on the map in 2D or as a 3D volume.
* Add the buildings and relief of the map to the scenario with **Use map obstacles** (see [Real obstacles](#real-obstacles)).
* Read the validity report of the models the scenario uses, and save the edited scenario.

The page calls the same library functions as the command line. The server listens on the loopback interface only, refuses requests from other hosts or web pages, and keeps nothing on disk. Studio runs are limited to 1048576 samples and request bodies to 1 MiB.

The map uses [MapLibre GL JS](https://github.com/maplibre/maplibre-gl-js) (BSD-3-Clause, shipped with the program) and needs WebGL 2. While **Online background** is ticked, the browser downloads streets and buildings from [OpenFreeMap](https://openfreemap.org) (OpenStreetMap data) and elevations from [Terrain Tiles](https://registry.opendata.aws/terrain-tiles/), so those services see the area you look at. Untick it for sensitive locations or offline use: a metric grid replaces the background and nothing is loaded from the internet.

The buildings and relief of the online background are for orientation only: the simulation uses the `buildings` and `terrain` of the scenario (see [Real obstacles](#real-obstacles)). In the 3D view objects are drawn on the ground; their height is written in their label.

### Formats

| Format | Files | Content |
| --- | --- | --- |
| JSON (always) | `iq_capture.json` | `samples[]` of `{i, q}` (`f32`) plus `sample_rate_hz`, `center_frequency_hz` |
| NumPy (`--also npy`) | `iq_capture.npy` | `complex64` (`<c8`), shape `(N,)` |
| SigMF (`--also sigmf`) | `iq_capture.sigmf-data`, `iq_capture.sigmf-meta` | interleaved little-endian `f32` I/Q (`cf32_le`); metadata with sample rate, centre frequency and time-frequency annotations |

```python
import numpy as np
iq = np.load("out/iq_capture.npy")            # complex64 array
```

Or run the simulator from Python (after building the bindings, see above):

```python
import spectra_sim

scenario = open("examples/scenarios/sigint_urban.json").read()
result = spectra_sim.run_sigint(scenario)     # result.iq is a numpy complex64 array
print(result.iq.shape, result.sample_rate_hz)
print(spectra_sim.verify_replay(scenario, result.manifest_json, "sigint"))   # "match"
```

### Models and validation status

Each `sigint` / `cuas` run also writes `validity_report.md`. It lists, once each, every model the scenario's jobs exercise, with a maturity label, its reference and its caveats, and always states that the data is synthetic and not field-validated (see [`docs/VALIDATION.md`](docs/VALIDATION.md) for the validation ladder). Maturity labels describe documented model assumptions, not measurement campaigns.

| Model | Used by | Status in the validity report | Basis / caveat |
| --- | --- | --- | --- |
| `free_space` propagation | all jobs | validated reference | closed-form Friis equation |
| `two_ray`, `rician` propagation | all jobs | validated with warnings | idealised, not calibrated against measurements |
| waveform synthesis (tone, pulse train, OFDM) | SIGINT | validated reference | analytic complex baseband |
| `thermal_noise_ktb` | SIGINT | validated reference | `k (T + 290 K (F - 1)) B`, noise figure defined at 290 K |
| `receiver_impairments` | SIGINT | validated with warnings | behavioural CFO, phase noise, IQ imbalance, AGC, ADC; not calibrated against hardware |
| antenna patterns | all jobs | isotropic: validated reference; Gaussian, elliptical, tabulated: validated with warnings | analytic main-lobe approximations / user-supplied tables |
| `monostatic_radar_equation`, `array_angle_resolution` | C-UAS | validated reference | closed form |
| `rcs_constant` | C-UAS | validated with warnings | Swerling I in the sensor frame only, no aspect dependence |
| 3GPP sensing target RCS (`SensingTargetModel`) | `cuas`, with `sensing_model` on the target | validated reference | TR 38.901 clause 7.9.2 as implemented by Sionna RT 2.2.1 |
| Irregular Terrain Model (`itm_point_to_point`) | `sigint` and `cuas`, with `"kind": "itm"` | validated reference | NTIA ITM, point-to-point mode; matches the reference C++ results |
| `micro_doppler_index` | C-UAS with rotor targets | experimental research | heuristic normalisation; makes the overall quality `EXPERIMENTAL` |
| `ofdm_isac_resolution` | C-UAS with ISAC | validated reference | c/2B and c/(2Δf) relations |
| `buildings` propagation | all jobs | validated with warnings | ITU-R P.526 diffraction over roofs and terrain, P.2040 wall reflections |

The CFAR detector, the micro-Doppler time signal and coverage maps are checked by closed-form tests but do not write a validity report of their own.

### OFDM and bit error rates

```bash
spectra-sim ber --out out/ber --max-eb-n0-db 16   # out/ber/ber.csv
```

The `ofdm_qam` waveform is CP-OFDM with random BPSK, QPSK, 16QAM, 64QAM or 256QAM data (constellations of 3GPP TS 38.211 clause 5.1, real BPSK). `spectra-sim examples show sigint_ofdm_qam` prints a scenario using it. `ber` runs samples, white noise, prefix removal, transform and hard decisions, and writes the measured error rate next to the exact one. Synchronization is ideal and the channel is flat: no multipath, frequency offset or channel coding.

### Scenes over time

A scenario with a `scene` block describes several objects that move. `spectra-sim examples show scene_two_drones` prints a complete one.

```bash
spectra-sim examples show scene_two_drones > scene.json
spectra-sim scene scene.json --out out/scene
```

* `duration_s` and `step_s` set the time samples (at most 10,000 steps, both ends included).
* `trajectories` give waypoints (`t_s`, `position_enu_m`) for an `emitter`, `receiver` or `target`, joined by straight segments at constant speed. A moving object turns its heading along its track. Objects without a trajectory keep their initial velocity.
* Each step holds one link per emitter and receiver: received power, SNR, SINR, Doppler and delay. The interference of the other emitters adds in linear power, in proportion to the part of their band that falls in the wanted band (flat spectrum assumed).
* `radar` lists the receivers that also act as monostatic radars. Each measures every target: noise-free `truth` and one simulated dwell in `measured`. With `detection` (`pfa`, `reference_cells`), each dwell also goes through a cell-averaging CFAR detector: `detected`, the integrated SNR and, for Swerling I targets, the exact probability of detection `pd_swerling1`. `measured` is reported even when not detected. There is no clutter.
* `capture` (`receiver_id`, `center_frequency_hz`, `samples`) takes an I/Q snapshot at every step holding every emitter of the band, at its own frequency and power, plus thermal noise. Emitters fully outside the band are left out, and one that crosses its edge is rejected. Snapshots are independent of each other. The samples are in `scene.json`.
* Spectra Studio plays a scene: objects move on the map, with the tables and the spectrum of each step.
* Shadowing and fading draws stay fixed for each pair during the run. Measurement noise is new at every step.

### Coverage maps

A scenario with a `coverage` block evaluates every emitter on a grid of receiver positions.

```bash
spectra-sim examples show coverage_urban > coverage.json
spectra-sim coverage coverage.json --out out/coverage
```

* Emission coverage: a copy of `receiver_id` (antenna, noise figure, sample rate) is moved over the grid and each point holds the best server.
* Reception coverage: set `emitter_id`; `receiver_id` stays where it is and that emitter is moved over the grid (`coverage_reception` example).
* `west_m`, `south_m`, `spacing_m`, `columns` and `rows` set the grid; `height_m` is the antenna height above the terrain grid, or above `z = 0` without one. `upper_heights_m` adds higher layers for a volume.
* Spectra Studio draws the coverage on the map: a flat layer for the chosen height in the plan view, and in the 3D view the volume of the cells at or above a threshold, with the scenario buildings.
* Each point holds a power (dBm), SNR and SINR (dB). A point equals the single link budget at that position.
* Points within 1 m of an emitter, or inside a building, have no value.
* Outputs: `coverage.csv`, `coverage.kml` (power from -120 to -50 dBm, one folder per height), and `received_power_dbm.tif`, `snr_db.tif`, `sinr_db.tif` (with a `_<height>m` suffix when there are several heights) (32-bit float GeoTIFF, transverse Mercator on WGS 84 centred on the scenario origin, no value = NaN).
* Random propagation (`rician`) is rejected. The grid is limited to 200,000 points times heights times emitters.

### Micro-Doppler signals

`micro-doppler` simulates the slow-time radar echo of a rotor drone or a flapping bird over one dwell.

```bash
spectra-sim examples show micro_doppler_quadcopter > drone.json
spectra-sim micro-doppler drone.json --out out/drone   # signal.npy, truth.json, spectrogram.svg
```

* The target is a body of magnitude 1, plus rotor blades (thin rods) or two wings (five scatterers each, rough surface). `part_to_body_db` sets their relative level: it is an input, not a predicted radar cross section.
* Geometry: `elevation_deg`, `azimuth_deg` (bird only) and `radial_velocity_mps` (positive when receding). Noise: `snr_db`, body over noise per sample.
* `truth.json` gives the body Doppler, the largest blade or wing tip shift and the flash or wing beat rate. A configuration that would alias is rejected.
* Not modelled: blade shape and pitch, hub and arm echoes, occlusion, multipath. No classifier is included.

### Spectrograms

`plot` and Spectra Studio draw a calibrated spectrogram (Hann window, power spectral density in dBFS/Hz, frequency offset from the carrier, window-centre times, peaks kept when cells are merged) and a reassigned spectrogram, which locates isolated tones, pulse edges and chirps more sharply than the window resolution. The window still limits how close two components can be and be told apart.

### Real obstacles

To have the buildings and relief you see on the map enter the results, add them to the scenario.

```bash
spectra-sim examples show coverage_urban > base.json
spectra-sim import-buildings examples/obstacles/buildings_synthetic.geojson --scenario base.json --out built.json
spectra-sim import-terrain examples/obstacles/ground_synthetic.asc --scenario built.json --spacing 10 --out site.json
spectra-sim coverage site.json --out out/site
```

* `import-buildings` reads GeoJSON polygons in longitude and latitude, such as an OpenStreetMap export. The height comes from `height` (metres), else `building:levels` x 3 m, else `--default-height` (6 m). Holes are ignored. The buildings of the scenario are replaced.
* `import-terrain` reads an ESRI ASCII grid in longitude and latitude, such as an SRTM or Copernicus tile converted with `gdal_translate -of AAIGrid`, and resamples the area of the scenario. `origin.altitude_m` must use the same vertical datum as the file.
* A scenario in free space or two-ray propagation switches to the `buildings` model, which covers both. `itm` uses the terrain only.
* Spectra Studio adds a loaded GeoJSON file to the scenario, and the map legend says which obstacles the coverage accounts for.
* **Use map obstacles** in Spectra Studio does it in one click with the buildings and relief of the online background, around the objects and the coverage grid (at most 4 km). Positions keep their height above the ground, and `origin.altitude_m` becomes the ground height at the origin. Read the heights with care: the map gives 5 m to a building whose height OpenStreetMap does not have, and 3.66 m per storey when only the storey count is known. The relief comes from [Terrain Tiles](https://github.com/tilezen/joerd/blob/master/docs/attribution.md) and may include roofs and tree canopy. The buildings are OpenStreetMap data (ODbL): credit OpenStreetMap, and check the licence before distributing a scenario that holds them.
* The sample files are synthetic.

### Recorded ADS-B and Remote ID tracks

`import-tracks` turns decoded positions into scene targets, so a scenario's sensors observe real flights.

```bash
spectra-sim examples show scene_two_drones > base.json
spectra-sim import-tracks examples/tracks/remote_id_synthetic.csv --scenario base.json --source remote-id --out tracks.json
spectra-sim scene tracks.json --out out/tracks
```

* The CSV needs a header with `time` (Unix seconds), `icao24` or `uas_id`, `lat`, `lon` (degrees) and `geoaltitude` or `altitude_m` (metres above the WGS 84 ellipsoid). OpenSky state vectors have these columns. Barometric altitude is not accepted.
* Each identifier becomes a target copied from `--template` (or the first target), with its cooperative identity set; the targets of the base scenario are replaced. The scene duration becomes the span of the data.
* Rows without a time, identifier or position, or repeating a time, are skipped and counted.
* Raw Mode S or Remote ID frames are not decoded. The sample file is synthetic.

### Terrain and sensing targets in scenarios

`spectra-sim examples show cuas_uav_terrain` prints a complete scenario: a small UAV behind a ridge.

* `"propagation": {"kind": "itm", ...}` computes each link with the Irregular Terrain Model. The radar applies the loss on both legs.
* `"terrain"` is a regular grid of ground heights in the East-North plane: `west_m` and `south_m` of the south-west post, `spacing_m`, `columns`, `rows` and `elevations_m` (row by row from the south, each row from the west). Heights use the same datum as `origin.altitude_m`.
* Antenna heights above ground come from the positions and the terrain, curvature of the Earth included. They must be 0.5 m to 3000 m, and every link must stay inside the grid.
* `"sensing_model"` on a target is `uav_small`, `uav_large`, `human`, `human_directional`, `vehicle` or `agv`. The radar truth uses the mean RCS for the sensor direction, and the simulated dwell draws the standard's log-normal fluctuation instead of Swerling I. `rcs_m2` must still be present and is ignored.
* `"kind": "fixed_excess"` with `excess_loss_db` applies a one-way loss relative to free space that you measured or computed elsewhere.

#### Buildings

`"propagation": {"kind": "buildings", "polarization": "vertical", "reflections": true}` uses the `buildings` list of the scenario: vertical prisms with `footprint_enu_m`, `height_m` and `material` (`concrete`, `brick`, `glass`, `wood`, `metal`). Each link gets diffraction over the roofs (Bullington construction of ITU-R P.526) and one reflection off each visible wall (ITU-R P.2040 materials), summed with their phases. `spectra-sim examples show cuas_uav_urban` prints a complete scenario.

With a `terrain` grid the ground profile below the link diffracts too and the buildings stand on it; without one the ground is flat at z = 0 and does not obstruct. Limits: no ground reflection, no path around or through a building, and no second order reflection. Antenna patterns use the direct direction only.

ITM is not intended for paths shorter than 1 km or for very close horizons. The validity report repeats its warnings, so read it before using a result.

### Sensing target RCS (3GPP TR 38.901)

The library gives the radar cross-section of the single scattering point targets of TR 38.901 clause 7.9.2: small and large UAV, human (both RCS models), vehicle and AGV. Directions are in the target body frame (`x` forward, `y` left, `z` up) and point away from the target, so monostatic and bistatic geometries use the same call.

```rust
use spectra_sim::{DeterministicRng, SensingTargetModel, Vec3};

let front = Vec3 { x: 1.0, y: 0.0, z: 0.0 };
let mean_dbsm = SensingTargetModel::Vehicle.mean_rcs_dbsm(front, front)?;
let mut rng = DeterministicRng::new(42);
let rcs_dbsm = mean_dbsm + SensingTargetModel::Vehicle.draw_fluctuation_db(&mut rng)?;
```

`monostatic_rcs_dbsm` takes the target attitude (`KinematicState`) and a sensor position in ENU. In a scenario file, set `sensing_model` on a target to use these models instead of `rcs_m2`. Multiple scattering points, the cross-polarisation terms and the sensing channel itself are not modelled.

### Terrain propagation (Irregular Terrain Model)

`itm_point_to_point` computes the basic transmission loss over a terrain profile with the NTIA Irregular Terrain Model (Longley-Rice), from 20 MHz to 20 GHz.

```rust
use spectra_sim::{
    itm_point_to_point, ItmClimate, ItmLink, ItmPolarization, ItmStatistics,
    ItmVariabilityMode, TerrainProfile,
};

// Heights above sea level every 100 m, with a 60 m ridge in the middle.
let mut elevations_m = vec![50.0; 101];
elevations_m[50] = 110.0;
let profile = TerrainProfile { spacing_m: 100.0, elevations_m };
let link = ItmLink {
    tx_height_m: 30.0,
    rx_height_m: 2.0,
    frequency_hz: 450.0e6,
    polarization: ItmPolarization::Vertical,
    climate: ItmClimate::ContinentalTemperate,
    surface_refractivity: 301.0,
    ground_permittivity: 15.0,
    ground_conductivity_s_per_m: 0.005,
};
let median = ItmStatistics {
    mode: ItmVariabilityMode::Accidental,
    eliminate_location_variability: false,
    eliminate_situation_variability: false,
    time_percent: 50.0,
    location_percent: 50.0,
    situation_percent: 50.0,
};
let prediction = itm_point_to_point(&profile, &link, &median)?;
println!("{:.1} dB ({:?})", prediction.basic_transmission_loss_db, prediction.mode);
```

The library does not download terrain: you provide the profile. The area mode is not included. Check `warnings` in the result before using it.

This is a modified version (Rust translation, 2026-12-24) of the [ITM software](https://github.com/NTIA/itm) created by the National Telecommunications and Information Administration (NTIA). NTIA provides it "as is", without warranty.

### Satellite pass prediction

`spectra-sim space-pass <config.json>` propagates a TLE with SGP4 and writes `pass.json` (azimuth, elevation, range, range rate, one-way Doppler, Doppler rate and light time on a fixed time grid, plus the visibility windows above the station's elevation mask), `elevation.svg` and `doppler.svg`:

```bash
spectra-sim space-pass examples/space/vanguard1_pass.json --out out/pass
```

The config names the TLE, the ground station (WGS-84 latitude, longitude, height, elevation mask), `start_utc`, `duration_s`, `step_s` (at most 100000 samples), `carrier_frequency_hz` and an EOP file (`finals2000a` or `c04_20u24`, path relative to the config); `spectra-sim schema pass-config` and `schema pass-result` print the JSON Schemas of the config and of `pass.json`. The observables are **light-time corrected**: the transmit epoch is solved iteratively and the geometry is evaluated in the quasi-inertial TEME frame, so the Earth's rotation during the signal flight (Sagnac) is included; the result agrees with the library's generic `solve_absolute_one_way_link` (GCRF ephemerides) to under 1 m in range and 0.05 Hz in Doppler on the example. Nothing is downloaded: the example ships a four-day excerpt of the official IERS EOP 20 C04 series (`examples/space/eop_c04_2000-06.txt`, with its source); for other dates point `eop.path` at the full IERS `eopc04` or `finals2000A` file. For dates beyond the observed data, add `--eop-predictions` to use the `finals2000A` prediction rows.

Replace the `tle` object with `"omm": {"path": "satellite.json"}` (`.json`, `.kvn` or `.xml`) to propagate a CCSDS OMM, which also covers catalog numbers above 99999.

## What's new in 1.0.0

First stable release of the interfaces, not yet published.

* Scenes with several moving objects, and import of recorded ADS-B and Remote ID tracks.
* Coverage maps of emission and reception, in 2D and 3D, over terrain and buildings, including those shown on the map.
* CP-OFDM with QAM and bit error rates, calibrated and reassigned spectrograms, SigMF annotations.
* Micro-Doppler time signals and CFAR detection.
* Spectra Studio, 3GPP sensing targets and the Irregular Terrain Model in scenarios.
* Physics fixes since 0.6.0 (sampled noise level, AGC, layered media, Fresnel refraction, Nyquist checks, UT1-UTC across leap seconds): numeric outputs differ from 0.6.0.

See [`CHANGELOG.md`](CHANGELOG.md) for details, including what Rust code must change.

## What's new in 0.6.0

Generic execution contracts, bounded artifact I/O, a monitored synchronous SDK pipeline and concurrent performance qualification. See [SDK integration](docs/SDK_INTEGRATION.md), [artifact I/O](docs/ARTIFACT_IO.md) and [execution benchmarks](docs/EXECUTION_BENCHMARK.md). These APIs are for trusted application directories and cooperative callbacks; declared reservations are not OS quotas. Release availability is determined by the actual successful tag workflow.

## What's new in 0.5.1

Consolidation of numerical robustness, replay envelope validation, build provenance, release integrity, parser fuzzing and general numerical benchmarks. Package versions are synchronized; the release candidate is not a published release until the release workflow succeeds. See [`CHANGELOG.md`](CHANGELOG.md) for behavioral changes and [`docs/RELEASE_GATES.md`](docs/RELEASE_GATES.md) for qualification.

## What's new in 0.5.0

Command-line `validate`, `examples`, `replay`, `sweep`, `plot` and `schema`; `.npy` / SigMF export; SVG plots; a validity report; published JSON Schemas; a native Doppler-rate observable; Python bindings; a tag-driven release workflow; and fuzzing, coverage and semver CI gates. Output hashes are unchanged from 0.4.1. Breaking and behavioural changes (I/O errors now exit 3, `#[non_exhaustive]` on `RunKind` / `ReplayVerdict`, a 32 MiB input cap, calendar years limited to -4799..=9999) are listed in [`CHANGELOG.md`](CHANGELOG.md).

### Known limitations

* The validity report's maturity labels are judgment calls based on each model's documented assumptions; no model has been calibrated against field measurements.
* `space-pass` reads the EOP file you provide and downloads nothing; its Doppler is first order (no relativistic terms) and SGP4 accuracy limits the absolute geometry.
* Release binaries are built on GitHub's `ubuntu-latest`, `macos-latest` (Apple silicon, so no Intel macOS binary) and `windows-latest` runners; the Linux binary links the runner's glibc.
* The `sigint-run` / `cuas-run` JSON Schemas describe in-memory run results, not a single file written by the CLI.
* C-UAS estimation errors follow the Cramer-Rao style law `resolution / sqrt(2 SNR)`. At high integrated SNR they are far smaller than the biases, clutter and calibration errors of a real radar, which are not modelled. A detection threshold is applied only to scene dwells with a `detection` block.
* Buildings are not diffracted around or through, and there is no ground reflection with them. No drone or bird classifier is included.
* The Python package is not published to PyPI; build it from source (see above).

## What it does

`spectra-sim` models the physical environment between emitters, propagation media, sensors and receivers.

Core capabilities include:

* RF signal and I/Q scenario generation
* radar and RF sensing simulation, with CFAR detection and micro-Doppler
* moving scenes, recorded tracks and coverage maps over terrain and buildings
* 5G / ISAC scenarios
* multipath and propagation effects
* deterministic simulation and replay
* synthetic truth generation
* configurable receiver and channel impairments
* scenario randomization and Monte Carlo workflows
* structured JSON export for external ML and sensing pipelines

## Multi-medium RF physics

### Terrestrial

Model wireless and radar propagation through configurable environments with path loss, multipath, channel effects and receiver impairments. The same explicit `free_space`, `two_ray` or seeded `rician` propagation model is consumed by the SIGINT, radar and ISAC paths. Directional antenna patterns can be attached to emitters, receivers, radar and ISAC configurations; their gain is evaluated from the platform `roll_deg` / `pitch_deg` / `yaw_deg` attitude and the instantaneous line of sight.

### Underwater and maritime

The v0.2 physics layer introduces RF propagation through conductive and dielectric media.

Supported concepts include:

* freshwater and seawater
* temperature and salinity dependent electrical properties
* complex permittivity
* conductivity
* attenuation and phase constants
* skin depth
* phase velocity
* lossy-medium propagation
* stratified water columns
* air/water and water/seabed interfaces
* complex Fresnel TE/TM reflection and transmission
* seabed and material layers

This makes it possible to model scenarios such as:

```text
air
──────────── sea surface
seawater
──────────── thermocline
deep water
──────────── seabed
```

without reducing underwater propagation to a simple free-space path-loss correction.

### Space and NTN simulation

`spectra-sim` is designed to consume professional orbital state information rather than relying on simplified satellite trajectories.

The space RF layer supports the architecture required for:

* TLE / OMM propagation through SGP4-compatible backends
* CCSDS ephemerides
* authoritative position and velocity states
* orbital reference frames
* precise link geometry
* iterative light-time computation
* slant range
* line-of-sight range rate
* one-way Doppler shift (its rate is available via `doppler_rate_hz_per_s`, a central difference)
* Earth-space RF links
* antenna pointing and geometry

The Rust core remains independent from Java, while the optional Orekit sidecar acts as a precision/reference oracle. It can propagate TLEs, transform states, and return full Cartesian state histories parsed from OEM and OCM so native results can be compared against an independent implementation.

`spectra-sim` 0.5.0 provides a deterministic space-link stack for research and engineering workflows:

* TLE/OMM + SGP4/SDP4 propagation;
* CCSDS OEM/OCM KVN/XML ingestion;
* IERS EOP-backed TEME/GCRF/ITRF transformations;
* absolute UTC/TAI/TT/UT1/GPS time handling;
* ITU-R P.676-13 gaseous and P.840-9 cloud attenuation;
* explicit rain/scintillation inputs for P.618/P.838 workflows;
* first-order ionospheric delay, phase advance and Faraday rotation;
* WGS-84 ground geometry, antenna pointing and link budgets;
* optional Orekit 13.1.8 precision/reference backend using a pinned local `orekit-data` snapshot, including detailed OEM/OCM Cartesian oracle output.

The library does not silently download EOP, climatology or Orekit data, and does not substitute missing precision inputs with invented defaults.

## Scientific validity

A simulator should not silently produce numbers outside the validity range of its physical models.

`spectra-sim` therefore introduces an explicit physics validity layer.

Models can expose:

```text
VALIDATED
VALIDATED_WITH_WARNINGS
EXTRAPOLATED
EXPERIMENTAL
INVALID
```

along with information about:

* physical model used
* reference
* validity range
* missing environmental data
* extrapolation
* model maturity

The long-term objective is to make simulation provenance as important as the simulated data itself.

## Example applications

`spectra-sim` can be used to develop and evaluate:

* RF signal classifiers
* specific emitter identification
* spectrum monitoring
* interference detection
* radar perception
* C-UAS sensing
* maritime sensing
* satellite communication algorithms
* NTN signal processing
* RF anomaly detection
* synthetic datasets for RF ML
* sim-to-real evaluation pipelines

## Architecture

```text
Scenario
   ↓
World / geometry
   ↓
Propagation media
   ↓
Interfaces and multipath
   ↓
Antenna
   ↓
Receiver
   ↓
I/Q + sensor observations
   ↓
Truth + metadata + validity
```

The simulator is deliberately modular so higher-fidelity propagation or astrodynamics backends can be integrated without changing downstream sensing APIs.

## Build from source

```bash
git clone https://github.com/nailuJ-dev/spectra-sim.git
cd spectra-sim

cargo build --release --locked
cargo test --all-targets --all-features
cargo clippy --all-targets --all-features -- -D warnings
```

Explore the CLI:

```bash
cargo run --bin spectra-sim -- --help
```

Example scenarios are available in the repository and embedded in the binary (`spectra-sim examples list`).

## Design principles

`spectra-sim` prioritizes:

* physics over visual plausibility
* reproducibility over hidden randomness
* explicit uncertainty over false precision
* composable models over monolithic simulation
* documented validity over silent approximation
* interoperability over vendor lock-in

It is not intended to pretend that analytical models replace full-wave solvers or field measurements.

Where higher fidelity is required, the architecture is designed to connect to specialized simulation backends.

## Open-source boundary

This repository focuses on physical simulation and reproducible sensing data.

It deliberately does not contain proprietary persistent electromagnetic world models, global emitter identity systems, customer-specific calibration corpora or private learned propagation models.

## Contributing

Contributions are welcome, especially around:

* RF propagation models
* underwater electromagnetics
* atmospheric and ionospheric propagation
* orbital mechanics integration
* radar and ISAC
* reference datasets
* validation against measurements
* numerical benchmarks

If you find a physical assumption that can be improved, open an issue with a reference, measurement or reproducible test case.

## Support the project

If `spectra-sim` is useful to your work:

* star the repository
* use it in experiments and prototypes
* report unrealistic behavior
* contribute reference scenarios
* cite or link the project when publishing results
* share it with RF, radar and wireless engineers

Adoption and external validation are the most valuable forms of support at this stage.

## About

`spectra-sim` is developed as part of the open-source RF and electromagnetic sensing work initiated by **Julian Buzaré**.

The broader objective is to improve the software infrastructure available for machines that need to observe, model and understand the electromagnetic environment.

## License

See the repository `LICENSE` file.
