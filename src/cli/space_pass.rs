//! `space-pass` subcommand: ground-station pass prediction from a TLE or an OMM.

use std::fs;
use std::path::{Path, PathBuf};

use spectra_sim::viz::timeline_svg;
use spectra_sim::{
    compute_pass, compute_pass_from_omm, parse_eop, EopFormat, EopTable, OmmMessage, OmmPassConfig,
    PassConfig, PassEopInput, PassResult, Result, SimError,
};

use super::io::{ensure_dir, io_with_path, read_json, read_text};

/// Runs the pass computation and writes `pass.json` plus SVG timelines.
pub fn run(config_path: &Path, out: &Path, eop_predictions: bool) -> Result<()> {
    let raw: serde_json::Value = read_json(config_path)?;
    let result = if raw.get("omm").is_some() {
        let config: OmmPassConfig = read_json(config_path)?;
        let omm = load_omm(&resolve_relative(config_path, &config.omm.path))?;
        let eop = load_eop(config_path, &config.eop, eop_predictions)?;
        compute_pass_from_omm(&config, &omm, &eop)?
    } else {
        let config: PassConfig = read_json(config_path)?;
        let eop = load_eop(config_path, &config.eop, eop_predictions)?;
        compute_pass(&config, &eop)?
    };
    ensure_dir(out)?;
    super::io::write_json(&out.join("pass.json"), &result)?;
    write_svg(&out.join("elevation.svg"), &elevation_svg(&result))?;
    write_svg(&out.join("doppler.svg"), &doppler_svg(&result))?;
    println!(
        "{} samples, {} visible window(s)",
        result.samples.len(),
        result.windows.len()
    );
    for window in &result.windows {
        println!(
            "  t = {:.0} s .. {:.0} s, max elevation {:.1} deg at t = {:.0} s",
            window.start_s, window.end_s, window.max_elevation_deg, window.max_elevation_t_s
        );
    }
    Ok(())
}

fn load_eop(config_path: &Path, input: &PassEopInput, predictions: bool) -> Result<EopTable> {
    let path = resolve_relative(config_path, &input.path);
    let text = read_text(&path)?;
    let table = match input.format {
        EopFormat::Finals2000a if predictions => EopTable::from_finals2000a_with_predictions(&text),
        format => parse_eop(format, &text),
    };
    table.map_err(|error| match error {
        SimError::InvalidArgument(message) => {
            SimError::InvalidArgument(format!("{}: {message}", path.display()))
        }
        other => other,
    })
}

/// Reads an OMM in the encoding named by the file extension. A JSON array, as
/// served by catalog providers, must hold exactly one message.
fn load_omm(path: &Path) -> Result<OmmMessage> {
    let text = read_text(path)?;
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("kvn") => OmmMessage::from_kvn(&text),
        Some("xml") => OmmMessage::from_xml(&text),
        Some("json") => match serde_json::from_str::<serde_json::Value>(&text)? {
            serde_json::Value::Array(items) if items.len() == 1 => {
                OmmMessage::from_json(&items[0].to_string())
            }
            _ => OmmMessage::from_json(&text),
        },
        _ => Err(SimError::InvalidArgument(format!(
            "{}: OMM files must end in .kvn, .xml or .json",
            path.display()
        ))),
    }
}

/// Resolves `path` against the directory of `config_path` when it is relative.
fn resolve_relative(config_path: &Path, path: &str) -> PathBuf {
    let candidate = Path::new(path);
    if candidate.is_absolute() {
        return candidate.to_path_buf();
    }
    config_path
        .parent()
        .map_or_else(|| candidate.to_path_buf(), |dir| dir.join(candidate))
}

fn elevation_svg(result: &PassResult) -> String {
    let series: Vec<(f64, f64)> = result
        .samples
        .iter()
        .map(|s| (s.t_s, s.elevation_deg))
        .collect();
    timeline_svg(
        &format!("Elevation — {}", result.station),
        "elevation (deg)",
        &series,
    )
}

fn doppler_svg(result: &PassResult) -> String {
    let series: Vec<(f64, f64)> = result
        .samples
        .iter()
        .map(|s| (s.t_s, s.doppler_hz))
        .collect();
    timeline_svg(
        &format!(
            "One-way Doppler (all samples; windows in pass.json) — {:.3} MHz",
            result.carrier_frequency_hz / 1e6
        ),
        "Doppler (Hz)",
        &series,
    )
}

fn write_svg(path: &Path, svg: &str) -> Result<()> {
    fs::write(path, svg).map_err(|error| io_with_path(error, path))
}
