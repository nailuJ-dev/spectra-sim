//! The C-UAS sensor frame must be a measurement, not a copy of the truth.

use spectra_sim::{run_cuas, GoldenCuasSourceOut, Scenario};

fn scenario() -> Scenario {
    serde_json::from_str(include_str!("../examples/scenarios/cuas_drone_isac.json"))
        .expect("example scenario")
}

fn frame(scenario: &Scenario) -> (f64, f64, f64) {
    let run = run_cuas(scenario).expect("run");
    let GoldenCuasSourceOut::Recorded { frame } = run.recorded_scenario.source else {
        panic!("recorded source expected");
    };
    let truth = run.radar_measurement;
    (
        frame.measurements.range_m - truth.range_m,
        f64::from(frame.measurements.rcs_proxy) / truth.rcs_m2,
        truth.range_resolution_m,
    )
}

#[test]
fn sensor_frame_has_bounded_errors_and_swerling_rcs() {
    let mut scenario = scenario();
    let draws = 4_000_u32;
    let mut ratio_sum = 0.0;
    let mut below_mean = 0_u32;
    for seed in 0..draws {
        scenario.seed = u64::from(seed);
        let (range_error, rcs_ratio, resolution) = frame(&scenario);
        // Errors are at most 1/sqrt(2) of a cell in standard deviation.
        assert!(range_error.abs() < 4.0 * resolution);
        ratio_sum += rcs_ratio;
        below_mean += u32::from(rcs_ratio < 1.0);
    }
    // Exponential distribution: unit mean and P(x < 1) = 1 - 1/e.
    let mean = ratio_sum / f64::from(draws);
    assert!((mean - 1.0).abs() < 0.06, "mean ratio {mean}");
    let fraction = f64::from(below_mean) / f64::from(draws);
    assert!((fraction - 0.632_12).abs() < 0.03, "fraction {fraction}");
}

#[test]
fn sensor_frame_is_reproducible() {
    let scenario = scenario();
    assert_eq!(frame(&scenario), frame(&scenario));
}
