//! `ber` subcommand: OFDM bit error rate curves.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use spectra_sim::{simulate_ofdm_ber, Modulation, Result, SimError};

use super::io::{ensure_dir, io_with_path};

/// Highest accepted `--max-eb-n0-db`.
const MAX_EB_N0_DB: u8 = 40;

pub fn run(out: &Path, max_eb_n0_db: u8, bits: usize, seed: u64) -> Result<()> {
    if max_eb_n0_db > MAX_EB_N0_DB {
        return Err(SimError::InvalidArgument(
            "--max-eb-n0-db must not exceed 40".into(),
        ));
    }
    let mut csv = String::from("modulation,eb_n0_db,bits,errors,simulated_ber,theoretical_ber\n");
    for modulation in Modulation::ALL {
        for eb_n0_db in (0..=max_eb_n0_db).step_by(2) {
            let p = simulate_ofdm_ber(modulation, f64::from(eb_n0_db), bits, seed)?;
            // Writing to a string cannot fail.
            let _ = writeln!(
                csv,
                "{},{},{},{},{:e},{:e}",
                modulation.name(),
                eb_n0_db,
                p.bits,
                p.errors,
                p.simulated,
                p.theoretical
            );
        }
    }
    ensure_dir(out)?;
    let path = out.join("ber.csv");
    fs::write(&path, csv).map_err(|error| io_with_path(error, &path))?;
    Ok(())
}
