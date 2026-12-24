//! Closed-form checks of the noise level and AGC of the generated I/Q samples.

use spectra_sim::{simulate_iq, Complex64, Scenario, SigintSimulation, Vec3, Waveform};

const BOLTZMANN_J_PER_K: f64 = 1.380_649e-23;
const SAMPLES: usize = 16_384;
const TONE_HZ: f64 = 31_250.0;

/// Static, impairment-free urban link carrying a continuous tone.
fn capture(tx_power_dbm: f64) -> (Scenario, SigintSimulation) {
    let mut scenario: Scenario =
        serde_json::from_str(include_str!("../examples/scenarios/sigint_urban.json")).unwrap();
    for emitter in &mut scenario.emitters {
        emitter.tx_power_dbm = tx_power_dbm;
        emitter.waveform = Waveform::ContinuousTone { offset_hz: TONE_HZ };
        emitter.state.velocity_enu_mps = Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
    }
    for receiver in &mut scenario.receivers {
        receiver.state.velocity_enu_mps = Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        receiver.oscillator_ppm = 0.0;
        receiver.phase_noise_rad_std = 0.0;
        receiver.iq_gain_imbalance_db = 0.0;
        receiver.iq_phase_imbalance_deg = 0.0;
        receiver.adc_bits = 16;
    }
    let simulation = simulate_iq(
        scenario.emitter("emitter-alpha").unwrap(),
        scenario.receiver("sensor-1").unwrap(),
        scenario.environment,
        scenario.propagation,
        0,
        SAMPLES,
        7,
    )
    .unwrap();
    (scenario, simulation)
}

/// Splits the capture into (tone power, residual noise power) by projecting on
/// the known tone.
fn tone_and_noise_power(simulation: &SigintSimulation) -> (f64, f64) {
    let fs = simulation.capture.sample_rate_hz;
    let samples: Vec<Complex64> = simulation
        .capture
        .samples
        .iter()
        .map(|s| Complex64::new(f64::from(s.i), f64::from(s.q)))
        .collect();
    let reference =
        |n: usize| Complex64::from_polar(1.0, std::f64::consts::TAU * TONE_HZ * n as f64 / fs);
    let mut sum = Complex64::ZERO;
    let mut total = 0.0;
    for (n, &x) in samples.iter().enumerate() {
        let r = reference(n);
        sum = sum + x * Complex64::new(r.re, -r.im);
        total += x.magnitude_squared();
    }
    let count = samples.len() as f64;
    let tone = sum.scale(1.0 / count).magnitude_squared();
    (tone, total / count - tone)
}

/// Transmit power giving `snr_db` over the full sampled bandwidth.
fn tx_power_for_sampled_snr(snr_db: f64) -> f64 {
    let (scenario, probe) = capture(0.0);
    let receiver = scenario.receiver("sensor-1").unwrap();
    let noise_dbm = 10.0
        * (BOLTZMANN_J_PER_K
            * scenario.environment.temperature_k
            * receiver.sample_rate_hz
            * 1_000.0)
            .log10()
        + receiver.noise_figure_db;
    snr_db - (probe.truth.received_power_dbm - noise_dbm)
}

#[test]
fn injected_noise_power_is_ktbf_over_the_sampled_bandwidth() {
    let (scenario, simulation) = capture(tx_power_for_sampled_snr(3.0));
    let (tone, noise) = tone_and_noise_power(&simulation);
    let measured_db = 10.0 * (tone / noise).log10();
    assert!((measured_db - 3.0).abs() < 0.2, "measured {measured_db} dB");

    // The exported SNR stays referred to the occupied bandwidth.
    let emitter = scenario.emitter("emitter-alpha").unwrap();
    let fs = simulation.capture.sample_rate_hz;
    assert!(emitter.bandwidth_hz < fs);
    let in_band = 3.0 + 10.0 * (fs / emitter.bandwidth_hz).log10();
    assert!(
        (simulation.truth.snr_db - in_band).abs() < 1e-9,
        "snr_db {} expected {in_band}",
        simulation.truth.snr_db
    );
}

#[test]
fn agc_levels_the_total_signal_plus_noise_power() {
    for snr_db in [-30.0, -10.0, 0.0, 20.0] {
        let (scenario, simulation) = capture(tx_power_for_sampled_snr(snr_db));
        let target = scenario.receiver("sensor-1").unwrap().agc_target_rms;
        let (tone, noise) = tone_and_noise_power(&simulation);
        let error_db = 10.0 * ((tone + noise) / (target * target)).log10();
        assert!(
            error_db.abs() < 0.2,
            "snr {snr_db}: rms error {error_db} dB"
        );
        assert!(
            simulation.truth.clipped_sample_fraction < 0.001,
            "snr {snr_db}: clipped {}",
            simulation.truth.clipped_sample_fraction
        );
    }
}

#[test]
fn a_carrier_beyond_the_nyquist_frequency_is_rejected() {
    let (mut scenario, _) = capture(30.0);
    let fs = scenario.receiver("sensor-1").unwrap().sample_rate_hz;
    let ofdm = |spacing_hz| Waveform::Ofdm {
        subcarriers: 3,
        subcarrier_spacing_hz: spacing_hz,
    };
    for (waveform, accepted) in [
        (
            Waveform::ContinuousTone {
                offset_hz: 0.49 * fs,
            },
            true,
        ),
        (
            Waveform::ContinuousTone {
                offset_hz: 0.51 * fs,
            },
            false,
        ),
        (
            Waveform::ContinuousTone {
                offset_hz: -2.5 * fs,
            },
            false,
        ),
        (ofdm(0.49 * fs), true),
        (ofdm(0.51 * fs), false),
    ] {
        for emitter in &mut scenario.emitters {
            emitter.waveform = waveform.clone();
            emitter.bandwidth_hz = 2.0 * fs;
        }
        let result = simulate_iq(
            scenario.emitter("emitter-alpha").unwrap(),
            scenario.receiver("sensor-1").unwrap(),
            scenario.environment,
            scenario.propagation,
            0,
            64,
            7,
        );
        assert_eq!(result.is_ok(), accepted, "{waveform:?}");
    }
}
