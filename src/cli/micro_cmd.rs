//! `micro-doppler` subcommand: signal, truth and spectrogram of one dwell.

use std::fs;
use std::path::Path;

use spectra_sim::formats::iq_to_npy_bytes;
use spectra_sim::viz::spectrogram_svg;
use spectra_sim::{simulate_micro_doppler, MicroDopplerConfig, Result};

use super::io::{ensure_dir, io_with_path, read_json, write_json};

/// Spectrogram window limits, in samples.
const FFT_MIN: usize = 32;
const FFT_MAX: usize = 256;

pub fn run(config_path: &Path, out: &Path) -> Result<()> {
    let config: MicroDopplerConfig = read_json(config_path)?;
    let signal = simulate_micro_doppler(&config)?;
    let capture = signal.to_capture(&config);
    ensure_dir(out)?;
    write_json(&out.join("truth.json"), &signal.truth)?;
    let write = |name: &str, bytes: &[u8]| {
        let path = out.join(name);
        fs::write(&path, bytes).map_err(|error| io_with_path(error, &path))
    };
    write("signal.npy", &iq_to_npy_bytes(&capture))?;
    // A window of about an eighth of the blade or wing period keeps its motion
    // visible in time.
    let target = config.sample_rate_hz / (8.0 * signal.truth.modulation_rate_hz);
    let fft = (target.clamp(FFT_MIN as f64, FFT_MAX as f64) as usize)
        .next_power_of_two()
        .min((capture.samples.len() + 1).next_power_of_two() / 2);
    if fft >= 2 {
        let svg = spectrogram_svg(&capture, fft, (fft / 8).max(1), 65_536)?;
        write("spectrogram.svg", svg.as_bytes())?;
    }
    Ok(())
}
