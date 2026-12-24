//! File helpers shared by every CLI subcommand.

use std::fs;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde::Serialize;
use spectra_sim::artifact_io::{read_regular_bounded, MAX_TRANSFER_BYTES};
use spectra_sim::formats::{iq_to_npy_bytes, sigmf_annotations, sigmf_data_bytes, sigmf_meta_json};
use spectra_sim::report::{scenario_validity_ledger, validity_report_markdown};
use spectra_sim::{
    sigint_golden_scenario, CuasRun, Result, Scenario, SceneRun, SigintRun, SimError,
};

use super::ExtraFormat;

/// Read regular inputs within the existing 32 MiB CLI contract.
fn read_bounded(path: &Path) -> Result<Vec<u8>> {
    read_regular_bounded(path, MAX_TRANSFER_BYTES)
}

/// Reads a bounded UTF-8 text file; invalid UTF-8 is an input error naming the file.
pub fn read_text(path: &Path) -> Result<String> {
    let bytes = read_bounded(path)?;
    String::from_utf8(bytes).map_err(|_| {
        SimError::InvalidArgument(format!("{}: file is not valid UTF-8", path.display()))
    })
}

/// Parses JSON bytes read from `path`; errors name the file.
fn parse_json<T: DeserializeOwned>(bytes: &[u8], path: &Path) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|error| {
        SimError::Json(<serde_json::Error as serde::de::Error>::custom(format!(
            "{}: {error}",
            path.display()
        )))
    })
}

/// Reads, parses and validates a scenario file.
pub fn load_scenario(path: &Path) -> Result<Scenario> {
    let scenario: Scenario = parse_json(&read_bounded(path)?, path)?;
    scenario.validate()?;
    Ok(scenario)
}

/// Reads and parses a JSON file (size-capped, no further validation).
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    parse_json(&read_bounded(path)?, path)
}

/// Writes pretty-printed JSON to `path`. Does not create parent directories.
pub fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)
        .map_err(|error| io_with_path(error, path))?;
    Ok(())
}

/// Creates `path` and any missing parents.
pub fn ensure_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path).map_err(|error| io_with_path(error, path))?;
    Ok(())
}

/// Writes the artifacts of a SIGINT run into `dir` (created if missing).
pub fn write_sigint_outputs(dir: &Path, scenario: &Scenario, run: &SigintRun) -> Result<()> {
    ensure_dir(dir)?;
    write_json(&dir.join("iq_capture.json"), &run.simulation.capture)?;
    let sdk_scenario = sigint_golden_scenario(scenario, &run.simulation.capture)?;
    write_json(&dir.join("sigint_scenario.json"), &sdk_scenario)?;
    write_json(&dir.join("truth.json"), &run.simulation.truth)?;
    write_json(&dir.join("replay_manifest.json"), &run.manifest)?;
    Ok(())
}

/// Writes the optional I/Q interchange files next to `iq_capture.json`.
/// Duplicate formats are written once. `dir` must already exist.
pub fn write_iq_extras(
    dir: &Path,
    scenario: &Scenario,
    run: &SigintRun,
    formats: &[ExtraFormat],
) -> Result<()> {
    let capture = &run.simulation.capture;
    if formats.contains(&ExtraFormat::Npy) {
        let path = dir.join("iq_capture.npy");
        fs::write(&path, iq_to_npy_bytes(capture)).map_err(|error| io_with_path(error, &path))?;
    }
    if formats.contains(&ExtraFormat::Sigmf) {
        let data_name = "iq_capture.sigmf-data";
        let data_path = dir.join(data_name);
        fs::write(&data_path, sigmf_data_bytes(capture))
            .map_err(|error| io_with_path(error, &data_path))?;
        let mut meta = sigmf_meta_json(capture, data_name);
        let truth = &run.simulation.truth;
        let emitter = scenario.emitter(&truth.emitter_id)?;
        meta["annotations"] = sigmf_annotations(capture, emitter, truth).into();
        write_json(&dir.join("iq_capture.sigmf-meta"), &meta)?;
    }
    Ok(())
}

/// Writes the artifacts of a C-UAS run into `dir` (created if missing).
pub fn write_cuas_outputs(dir: &Path, run: &CuasRun) -> Result<()> {
    ensure_dir(dir)?;
    write_json(&dir.join("radar_truth.json"), &run.radar_measurement)?;
    write_json(&dir.join("cuas_scenario.json"), &run.recorded_scenario)?;
    if let Some(value) = &run.isac_measurement {
        write_json(&dir.join("isac_truth.json"), value)?;
    }
    if let Some(value) = &run.isac_scenario {
        write_json(&dir.join("cuas_isac_scenario.json"), value)?;
    }
    write_json(&dir.join("replay_manifest.json"), &run.manifest)?;
    Ok(())
}

/// Writes the artifacts of a scene run into `dir` (created if missing).
pub fn write_scene_outputs(dir: &Path, run: &SceneRun) -> Result<()> {
    ensure_dir(dir)?;
    write_json(&dir.join("scene.json"), &run.steps)?;
    write_json(&dir.join("replay_manifest.json"), &run.manifest)?;
    Ok(())
}

/// Writes `validity_report.md` for `scenario` into `dir` (created if missing).
pub fn write_validity_report(dir: &Path, scenario: &Scenario) -> Result<()> {
    ensure_dir(dir)?;
    let path = dir.join("validity_report.md");
    let report = validity_report_markdown(&scenario_validity_ledger(scenario));
    fs::write(&path, report).map_err(|error| io_with_path(error, &path))?;
    Ok(())
}

/// Re-wraps an I/O error so the message names the offending path.
pub(super) fn io_with_path(error: std::io::Error, path: &Path) -> SimError {
    SimError::Io(std::io::Error::new(
        error.kind(),
        format!("{}: {error}", path.display()),
    ))
}
