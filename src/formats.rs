//! Hand-written exporters for common I/Q interchange formats: NumPy `.npy`
//! (format 1.0, `complex64`) and SigMF (`cf32_le`).
//!
//! All formats store each sample as the little-endian `f32` pair `i`, `q`.

use serde_json::{json, Value};

use crate::rf::{IqCaptureOut, SigintTruth};
use crate::world::{Emitter, Waveform};

const NPY_MAGIC: &[u8] = b"\x93NUMPY\x01\x00";
/// NPY 1.0 pads magic (8) + header length field (2) + header to a multiple of this.
const NPY_ALIGNMENT: usize = 64;

/// Interleaved little-endian `f32` payload shared by `.npy` and `.sigmf-data`.
fn iq_payload(capture: &IqCaptureOut) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(capture.samples.len().saturating_mul(8));
    for sample in &capture.samples {
        bytes.extend_from_slice(&sample.i.to_le_bytes());
        bytes.extend_from_slice(&sample.q.to_le_bytes());
    }
    bytes
}

/// Serializes the capture as a NumPy `.npy` file (format 1.0, `<c8`, shape `(N,)`).
pub fn iq_to_npy_bytes(capture: &IqCaptureOut) -> Vec<u8> {
    let mut header = format!(
        "{{'descr': '<c8', 'fortran_order': False, 'shape': ({},), }}",
        capture.samples.len()
    );
    // magic + length field + header + trailing newline must be 64-aligned.
    let unpadded = NPY_MAGIC.len() + 2 + header.len() + 1;
    let padding = (NPY_ALIGNMENT - unpadded % NPY_ALIGNMENT) % NPY_ALIGNMENT;
    header.extend(std::iter::repeat_n(' ', padding));
    header.push('\n');

    let mut bytes = Vec::with_capacity(
        NPY_MAGIC.len() + 2 + header.len() + capture.samples.len().saturating_mul(8),
    );
    bytes.extend_from_slice(NPY_MAGIC);
    // The header is a few dozen bytes; saturate rather than panic if that ever changes.
    let header_len = u16::try_from(header.len()).unwrap_or(u16::MAX);
    bytes.extend_from_slice(&header_len.to_le_bytes());
    bytes.extend_from_slice(header.as_bytes());
    bytes.extend_from_slice(&iq_payload(capture));
    bytes
}

/// Serializes the capture as a SigMF `cf32_le` dataset (`.sigmf-data`).
pub fn sigmf_data_bytes(capture: &IqCaptureOut) -> Vec<u8> {
    iq_payload(capture)
}

/// Lowest and highest baseband frequency the waveform occupies around
/// `shift_hz`, before clipping to the captured band.
fn occupied_edges_hz(waveform: &Waveform, shift_hz: f64, resolution_hz: f64) -> (f64, f64) {
    match *waveform {
        // A tone has no width: one DFT bin of the capture.
        Waveform::ContinuousTone { offset_hz } => (
            offset_hz + shift_hz - 0.5 * resolution_hz,
            offset_hz + shift_hz + 0.5 * resolution_hz,
        ),
        // Main lobe of the pulse spectrum: first nulls at plus and minus 1/tau.
        Waveform::PulseTrain {
            offset_hz,
            pulse_repetition_hz,
            duty_cycle,
        } => {
            let half_hz = pulse_repetition_hz / duty_cycle;
            (
                offset_hz + shift_hz - half_hz,
                offset_hz + shift_hz + half_hz,
            )
        }
        Waveform::Ofdm {
            subcarriers,
            subcarrier_spacing_hz,
        } => {
            let half_hz = 0.5 * subcarriers as f64 * subcarrier_spacing_hz;
            (shift_hz - half_hz, shift_hz + half_hz)
        }
        // Subcarriers run from -floor(N/2) to N - 1 - floor(N/2).
        Waveform::OfdmQam {
            subcarriers,
            subcarrier_spacing_hz,
            ..
        } => {
            let first = -((subcarriers / 2) as f64);
            (
                shift_hz + (first - 0.5) * subcarrier_spacing_hz,
                shift_hz + (first + subcarriers as f64 - 0.5) * subcarrier_spacing_hz,
            )
        }
    }
}

/// SigMF annotations of a single-emitter capture: one time-frequency box per
/// pulse of a pulse train, otherwise one box over the whole capture, ordered by
/// `core:sample_start`. Frequency edges are radio frequencies, clipped to the
/// captured band.
pub fn sigmf_annotations(
    capture: &IqCaptureOut,
    emitter: &Emitter,
    truth: &SigintTruth,
) -> Vec<Value> {
    let count = capture.samples.len();
    if count == 0 {
        return Vec::new();
    }
    let shift_hz = truth.doppler_hz + truth.oscillator_offset_hz;
    let half_band_hz = 0.5 * capture.sample_rate_hz;
    let (low, high) = occupied_edges_hz(
        &emitter.waveform,
        shift_hz,
        capture.sample_rate_hz / count as f64,
    );
    let low_hz = capture.center_frequency_hz + low.max(-half_band_hz);
    let high_hz = capture.center_frequency_hz + high.min(half_band_hz);

    // Runs of samples in which the emitter transmits, as (start, length).
    let mut runs: Vec<(usize, usize)> = Vec::new();
    if let Waveform::PulseTrain {
        pulse_repetition_hz,
        duty_cycle,
        ..
    } = emitter.waveform
    {
        let mut period = f64::NAN;
        for index in 0..count {
            // Same gate as the sample generator.
            let cycles = index as f64 / capture.sample_rate_hz * pulse_repetition_hz;
            if cycles.fract() <= duty_cycle {
                match runs.last_mut() {
                    Some(run) if period == cycles.floor() && run.0 + run.1 == index => run.1 += 1,
                    _ => runs.push((index, 1)),
                }
                period = cycles.floor();
            }
        }
    } else {
        runs.push((0, count));
    }

    runs.into_iter()
        .map(|(start, length)| {
            json!({
                "core:sample_start": start,
                "core:sample_count": length,
                "core:freq_lower_edge": low_hz,
                "core:freq_upper_edge": high_hz,
                "core:label": emitter.id
            })
        })
        .collect()
}

/// Builds the SigMF metadata (`.sigmf-meta`) for the dataset stored in
/// `data_file_name`, which is recorded as `core:dataset`. The checksum field
/// is omitted.
pub fn sigmf_meta_json(capture: &IqCaptureOut, data_file_name: &str) -> Value {
    json!({
        "global": {
            "core:datatype": "cf32_le",
            "core:sample_rate": capture.sample_rate_hz,
            "core:version": "1.0.0",
            "core:dataset": data_file_name
        },
        "captures": [{
            "core:sample_start": 0,
            "core:frequency": capture.center_frequency_hz
        }],
        "annotations": []
    })
}
