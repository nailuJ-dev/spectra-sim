//! `import-tracks` subcommand: recorded ADS-B or Remote ID positions to a scene.

use std::fs;
use std::path::Path;

use spectra_sim::{import_tracks, Result, SimError, TrackSource};

use super::io::{io_with_path, load_scenario, write_json};

/// Largest track file read.
const MAX_CSV_BYTES: u64 = 32 << 20;

pub fn run(
    csv_path: &Path,
    scenario_path: &Path,
    source: TrackSource,
    template: Option<&str>,
    out: &Path,
) -> Result<()> {
    let length = fs::metadata(csv_path)
        .map_err(|error| io_with_path(error, csv_path))?
        .len();
    if length > MAX_CSV_BYTES {
        return Err(SimError::InvalidArgument(
            "track file is larger than 32 MiB".into(),
        ));
    }
    let csv = fs::read_to_string(csv_path).map_err(|error| io_with_path(error, csv_path))?;
    let base = load_scenario(scenario_path)?;
    let (scenario, summary) = import_tracks(&base, &csv, source, template)?;
    write_json(out, &scenario)?;
    println!(
        "{} tracks, {} positions, {} rows skipped, start at Unix time {} -> {}",
        summary.tracks,
        summary.points,
        summary.skipped_rows,
        summary.start_unix_s,
        out.display()
    );
    Ok(())
}
