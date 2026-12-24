//! Micro-Doppler signals checked against numerical integration and kinematics.

use spectra_sim::{
    rod_echo, simulate_micro_doppler, Complex64, MicroDopplerConfig, MicroMotion,
    SPEED_OF_LIGHT_MPS,
};

fn quadcopter() -> MicroDopplerConfig {
    serde_json::from_str(include_str!(
        "../examples/micro_doppler/micro_doppler_quadcopter.json"
    ))
    .unwrap()
}

fn bird() -> MicroDopplerConfig {
    serde_json::from_str(include_str!(
        "../examples/micro_doppler/micro_doppler_bird.json"
    ))
    .unwrap()
}

/// Share of the spectrum power within `limit_hz` of `center_hz`, by a direct
/// DFT with a Hann window.
fn share_within(samples: &[Complex64], rate_hz: f64, center_hz: f64, limit_hz: f64) -> f64 {
    let n = samples.len();
    let (mut inside, mut total) = (0.0, 0.0);
    for bin in 0..n {
        let hz = (bin as f64 - (n / 2) as f64) * rate_hz / n as f64;
        let mut sum = Complex64::ZERO;
        for (i, s) in samples.iter().enumerate() {
            let window = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n as f64).cos();
            let phase = -std::f64::consts::TAU * hz * i as f64 / rate_hz;
            sum = sum + *s * Complex64::from_polar(window, phase);
        }
        let power = sum.magnitude_squared();
        total += power;
        if (hz - center_hz).abs() <= limit_hz {
            inside += power;
        }
    }
    inside / total
}

#[test]
fn rod_echo_is_the_integral_along_the_rod() {
    for (k, q, l1, l2) in [
        (419.0, 0.7, 0.02, 0.12),
        (419.0, -1.0, 0.0, 0.3),
        (50.0, 0.0, 0.1, 0.2),
    ] {
        let n = 20_000;
        let mut sum = Complex64::ZERO;
        for i in 0..n {
            let l = l1 + (i as f64 + 0.5) * (l2 - l1) / n as f64;
            sum = sum + Complex64::from_polar(1.0 / n as f64, k * q * l);
        }
        let exact = rod_echo(k, q, l1, l2);
        assert!((sum.re - exact.re).abs() < 1e-6 && (sum.im - exact.im).abs() < 1e-6);
    }
}

#[test]
fn truth_follows_the_kinematics() {
    let config = quadcopter();
    let truth = simulate_micro_doppler(&config).unwrap().truth;
    let wavelength = SPEED_OF_LIGHT_MPS / 10.0e9;
    // Approaching at 8 m/s raises the frequency by 2 v / lambda.
    assert!((truth.body_doppler_hz - 16.0 / wavelength).abs() < 1e-9);
    let tip_mps = std::f64::consts::TAU * 0.12 * 100.0 * 1.05;
    let expected = 2.0 * tip_mps * 15.0_f64.to_radians().cos() / wavelength;
    assert!((truth.max_micro_doppler_hz - expected).abs() < 1e-9);
    // Two blades at 100 turns per second flash 200 times per second.
    assert!((truth.modulation_rate_hz - 200.0).abs() < 1e-12);
}

#[test]
fn energy_stays_within_the_tip_doppler() {
    for mut config in [quadcopter(), bird()] {
        config.snr_db = None;
        config.samples = 2000;
        let signal = simulate_micro_doppler(&config).unwrap();
        let truth = signal.truth;
        // A margin for the window and the modulation sidebands.
        let limit = truth.max_micro_doppler_hz + 0.05 * truth.max_micro_doppler_hz + 50.0;
        let share = share_within(
            &signal.samples,
            config.sample_rate_hz,
            truth.body_doppler_hz,
            limit,
        );
        assert!(share > 0.99, "{share}");
    }
}

#[test]
fn a_single_rotor_repeats_with_its_blade_passing_period() {
    let mut config = quadcopter();
    config.snr_db = None;
    config.radial_velocity_mps = 0.0;
    if let MicroMotion::Rotorcraft {
        rotors,
        rpm_spread_fraction,
        arm_length_m,
        ..
    } = &mut config.motion
    {
        (*rotors, *rpm_spread_fraction, *arm_length_m) = (1, 0.0, 0.0);
    }
    let signal = simulate_micro_doppler(&config).unwrap();
    // 2 blades at 100 Hz: the rotor looks the same every 5 ms, 200 samples.
    for i in 0..400 {
        let d = signal.samples[i] - signal.samples[i + 200];
        assert!(d.magnitude_squared() < 1e-18);
    }
}

#[test]
fn a_bird_seen_head_on_shows_no_wing_doppler() {
    let mut config = bird();
    config.snr_db = None;
    config.elevation_deg = 0.0;
    config.azimuth_deg = 0.0;
    config.radial_velocity_mps = 0.0;
    let signal = simulate_micro_doppler(&config).unwrap();
    assert!(signal.truth.max_micro_doppler_hz.abs() < 1e-12);
    for s in &signal.samples {
        let d = *s - signal.samples[0];
        assert!(d.magnitude_squared() < 1e-20);
    }
}

#[test]
fn noise_level_and_aliasing() {
    let mut config = quadcopter();
    let noisy = simulate_micro_doppler(&config).unwrap();
    config.snr_db = None;
    let clean = simulate_micro_doppler(&config).unwrap();
    let noise: f64 = noisy
        .samples
        .iter()
        .zip(&clean.samples)
        .map(|(a, b)| (*a - *b).magnitude_squared())
        .sum::<f64>()
        / noisy.samples.len() as f64;
    // 20 dB below a body of power 1.
    assert!((noise - 0.01).abs() < 0.001, "{noise}");
    config.sample_rate_hz = 8000.0;
    assert!(simulate_micro_doppler(&config).is_err());
}
