//! OFDM and QAM checked against TS 38.211 values and closed-form error rates.

use spectra_sim::{q_function, simulate_ofdm_ber, Complex64, Modulation, OfdmSignal};

fn close(a: f64, b: f64, tolerance: f64) {
    assert!((a - b).abs() <= tolerance, "{a} differs from {b}");
}

#[test]
fn q_function_matches_tabulated_values() {
    close(q_function(0.0), 0.5, 1e-7);
    close(q_function(1.0), 0.158_655_253_931_457, 1e-7);
    close(q_function(3.0), 1.349_898_031_630_09e-3, 2e-10);
    close(q_function(-1.0), 0.841_344_746_068_543, 1e-7);
}

#[test]
fn constellations_have_unit_power_and_gray_mapping() {
    for modulation in Modulation::ALL {
        let size = 1_u32 << modulation.bits_per_symbol();
        let points: Vec<_> = (0..size).map(|b| modulation.symbol(b)).collect();
        let power = points.iter().map(|p| p.magnitude_squared()).sum::<f64>() / f64::from(size);
        close(power, 1.0, 1e-12);
        let spacing = points
            .iter()
            .skip(1)
            .map(|p| (*p - points[0]).magnitude_squared().sqrt())
            .fold(f64::INFINITY, f64::min);
        for (a, p) in points.iter().enumerate() {
            assert_eq!(modulation.hard_decision(*p), a as u32);
            for (b, other) in points.iter().enumerate() {
                let near = (*p - *other).magnitude_squared().sqrt();
                if a != b && near < spacing * 1.001 {
                    assert_eq!((a ^ b).count_ones(), 1, "{modulation:?} {a} {b}");
                }
            }
        }
    }
    // TS 38.211: bits 0000 of 16QAM map to (1 + j) / sqrt(10), and b0..b3 = 0011
    // (value 0b1100 here, bit 0 first) to (3 + 3j) / sqrt(10).
    let r = 10f64.sqrt();
    close(Modulation::Qam16.symbol(0).re, 1.0 / r, 1e-12);
    close(Modulation::Qam16.symbol(0b1100).re, 3.0 / r, 1e-12);
    close(Modulation::Qam16.symbol(0b1100).im, 3.0 / r, 1e-12);
}

#[test]
fn theoretical_ber_matches_closed_forms() {
    for eb_n0_db in [0.0, 4.0, 8.0] {
        let g = 10f64.powf(eb_n0_db / 10.0);
        let bpsk = q_function((2.0 * g).sqrt());
        close(
            Modulation::Bpsk.theoretical_ber(eb_n0_db).unwrap(),
            bpsk,
            1e-6 * bpsk,
        );
        close(
            Modulation::Qpsk.theoretical_ber(eb_n0_db).unwrap(),
            bpsk,
            1e-6 * bpsk,
        );
        // Exact Gray 16QAM: (3 Q(a) + 2 Q(3a) - Q(5a)) / 4, a = sqrt(0.8 g).
        let a = (0.8 * g).sqrt();
        let qam16 = 0.75 * q_function(a) + 0.5 * q_function(3.0 * a) - 0.25 * q_function(5.0 * a);
        close(
            Modulation::Qam16.theoretical_ber(eb_n0_db).unwrap(),
            qam16,
            1e-6 * qam16,
        );
    }
}

#[test]
fn simulated_ber_follows_theory() {
    for (modulation, eb_n0_db) in [
        (Modulation::Bpsk, 4.0),
        (Modulation::Qpsk, 4.0),
        (Modulation::Qam16, 8.0),
        (Modulation::Qam64, 12.0),
        (Modulation::Qam256, 16.0),
    ] {
        let point = simulate_ofdm_ber(modulation, eb_n0_db, 200_000, 7).unwrap();
        // Four standard deviations of the error count.
        let expected = point.theoretical * point.bits as f64;
        close(point.errors as f64, expected, 4.0 * expected.sqrt() + 1.0);
    }
    assert!(simulate_ofdm_ber(Modulation::Qpsk, 4.0, 0, 1).is_err());
}

#[test]
fn the_prefix_is_cyclic_and_the_symbol_demodulates() {
    let signal = OfdmSignal {
        subcarriers: 12,
        subcarrier_spacing_hz: 15_000.0,
        cyclic_prefix_fraction: 0.25,
        modulation: Modulation::Qam16,
        data_seed: 3,
    };
    // 64 samples per useful symbol, 16 of prefix.
    let rate = 64.0 * 15_000.0;
    let samples: Vec<Complex64> = (0..160)
        .map(|n| signal.sample(f64::from(n) / rate))
        .collect();
    for start in [0, 80] {
        for n in 0..16 {
            let difference = samples[start + n] - samples[start + n + 64];
            close(difference.magnitude_squared(), 0.0, 1e-16);
        }
    }
    for m in 0..2 {
        let useful = &samples[m * 80 + 16..(m + 1) * 80];
        let decided: Vec<u32> = signal
            .demodulate(useful)
            .unwrap()
            .into_iter()
            .map(|v| signal.modulation.hard_decision(v))
            .collect();
        assert_eq!(decided, signal.bits(m as u64));
    }
}
