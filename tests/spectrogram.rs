//! Spectrogram levels and positions checked against closed forms.

use spectra_sim::viz::{reassigned_spectrogram, spectrogram, spectrogram_svg};
use spectra_sim::{DeterministicRng, IqCaptureOut, IqSampleOut};

const FS: f64 = 1.0e6;

fn capture(samples: Vec<IqSampleOut>) -> IqCaptureOut {
    IqCaptureOut {
        id: "test".into(),
        timestamp_ms: 0,
        sample_rate_hz: FS,
        center_frequency_hz: 915.0e6,
        full_scale_v: 1.0,
        adc_bits: 16,
        samples,
    }
}

fn tone(amplitude: f64, offset_hz: f64, count: usize) -> IqCaptureOut {
    capture(
        (0..count)
            .map(|n| {
                let phase = std::f64::consts::TAU * offset_hz * n as f64 / FS;
                IqSampleOut {
                    i: (amplitude * phase.cos()) as f32,
                    q: (amplitude * phase.sin()) as f32,
                }
            })
            .collect(),
    )
}

#[test]
fn tone_level_frequency_and_time_axes() {
    // Bin 32 of 256.
    let data = spectrogram(&tone(0.5, FS / 8.0, 1024), 256, 128).unwrap();
    assert_eq!(data.times_s.len(), 7);
    assert!((data.times_s[0] - 128.0 / FS).abs() < 1e-15);
    assert!((data.times_s[6] - 896.0 / FS).abs() < 1e-15);
    assert!((data.offsets_hz[160] - FS / 8.0).abs() < 1e-9);
    // Hann: equivalent noise bandwidth of 1.5 bins.
    assert!((data.noise_bandwidth_hz - 1.5 * FS / 256.0).abs() < 1e-6);
    // A tone of amplitude A reads A^2 / noise bandwidth at its bin.
    let expected = 10.0 * (0.25 / data.noise_bandwidth_hz).log10();
    for row in &data.psd_dbfs_per_hz {
        assert!(
            (row[160] - expected).abs() < 1e-4,
            "{} {expected}",
            row[160]
        );
    }
}

#[test]
fn white_noise_density_is_variance_over_sample_rate() {
    let mut rng = DeterministicRng::new(3);
    let sigma: f64 = 0.1;
    let samples = (0..1 << 16)
        .map(|_| IqSampleOut {
            i: rng.normal(0.0, sigma / 2.0_f64.sqrt()).unwrap() as f32,
            q: rng.normal(0.0, sigma / 2.0_f64.sqrt()).unwrap() as f32,
        })
        .collect();
    let data = spectrogram(&capture(samples), 256, 256).unwrap();
    let mut mean = 0.0;
    for row in &data.psd_dbfs_per_hz {
        mean += row.iter().map(|db| 10.0_f64.powf(db / 10.0)).sum::<f64>();
    }
    mean /= (data.psd_dbfs_per_hz.len() * 256) as f64;
    assert!((mean * FS / (sigma * sigma) - 1.0).abs() < 0.02);
}

#[test]
fn a_short_pulse_survives_the_cell_limit() {
    let mut pulse = tone(0.0, 0.0, 8192);
    for sample in &mut pulse.samples[5000..5016] {
        sample.i = 0.9;
    }
    // Far more frames than rows: the peak must still be drawn in yellow.
    let svg = spectrogram_svg(&pulse, 64, 8, 2048).unwrap();
    assert!(svg.contains("#fde725"));
}

#[test]
fn reassignment_locates_a_tone_between_bins_and_an_impulse() {
    // 10.37 bins of 256.
    let offset = 10.37 * FS / 256.0;
    let points = reassigned_spectrogram(&tone(0.5, offset, 2048), 256, 64).unwrap();
    let strong = points.iter().map(|p| p.power).fold(0.0, f64::max);
    let strong: Vec<_> = points.iter().filter(|p| p.power > 0.01 * strong).collect();
    assert!(!strong.is_empty());
    for p in strong {
        // Within a thousandth of the 3.9 kHz bin.
        assert!((p.offset_hz - offset).abs() < 4.0, "{}", p.offset_hz);
    }

    let mut impulse = tone(0.0, 0.0, 2048);
    impulse.samples[700].i = 1.0;
    let points = reassigned_spectrogram(&impulse, 256, 64).unwrap();
    assert!(!points.is_empty());
    for p in &points {
        assert!((p.time_s - 700.0 / FS).abs() < 1e-9, "{}", p.time_s);
    }
}
