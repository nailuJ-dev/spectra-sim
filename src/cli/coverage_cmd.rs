//! `coverage` subcommand: compute a map and write its files.

use std::fs;
use std::path::Path;

use spectra_sim::{
    coverage_csv, coverage_geotiff, coverage_kml, run_coverage, CoveragePoint, Result, SimError,
};

use super::io::{ensure_dir, io_with_path, load_scenario, write_validity_report};

pub fn run(scenario_path: &Path, out: &Path) -> Result<()> {
    let scenario = load_scenario(scenario_path)?;
    let map = run_coverage(&scenario)?;
    let spec = scenario
        .coverage
        .as_ref()
        .ok_or_else(|| SimError::InvalidArgument("scenario has no coverage block".into()))?;
    ensure_dir(out)?;
    let write = |name: &str, bytes: &[u8]| {
        let path = out.join(name);
        fs::write(&path, bytes).map_err(|error| io_with_path(error, &path))
    };
    write("coverage.csv", coverage_csv(&map).as_bytes())?;
    write(
        "coverage.kml",
        coverage_kml(&scenario.origin, spec, &map)?.as_bytes(),
    )?;
    type Value = fn(&CoveragePoint) -> f64;
    let layers: [(&str, Value); 3] = [
        ("received_power_dbm.tif", |p| p.received_power_dbm),
        ("snr_db.tif", |p| p.snr_db),
        ("sinr_db.tif", |p| p.sinr_db),
    ];
    for (name, value) in layers {
        write(
            name,
            &coverage_geotiff(&scenario.origin, spec, &map, value)?,
        )?;
    }
    write_validity_report(out, &scenario)
}
