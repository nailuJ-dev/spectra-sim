//! CFAR probabilities checked against closed forms and Monte Carlo runs.

use spectra_sim::{ca_cfar, run_scene, CfarSpec, DeterministicRng, Scenario};

#[test]
fn closed_forms() {
    let detector = CfarSpec {
        pfa: 1.0e-4,
        reference_cells: 16,
    };
    let alpha = detector.threshold_factor();
    assert!(((1.0 + alpha / 16.0).powi(-16) - 1.0e-4).abs() < 1e-15);
    // Without a target the detection probability is the false alarm one.
    assert!((detector.pd_swerling1(0.0) - 1.0e-4).abs() < 1e-15);
    // Many reference cells approach the known-noise value pfa^(1/(1+snr)).
    let large = CfarSpec {
        pfa: 1.0e-4,
        reference_cells: 1024,
    };
    let ideal = 1.0e-4_f64.powf(1.0 / 21.0);
    assert!((large.pd_swerling1(20.0) - ideal).abs() < 0.005);
}

#[test]
fn false_alarm_rate_of_the_profile_detector() {
    let mut rng = DeterministicRng::new(7);
    let power: Vec<f64> = (0..400_000).map(|_| -(1.0 - rng.unit_f64()).ln()).collect();
    let rate = ca_cfar(&power, 2, 8, 0.01).unwrap().len() as f64 / power.len() as f64;
    assert!((rate - 0.01).abs() < 0.001, "{rate}");
    // A strong cell is found, also at the ends.
    let mut profile = vec![1.0; 64];
    profile[0] = 1000.0;
    profile[40] = 1000.0;
    assert_eq!(ca_cfar(&profile, 1, 8, 1.0e-4).unwrap(), vec![0, 40]);
    assert!(ca_cfar(&profile, 1, 0, 1.0e-4).is_err());
}

#[test]
fn scene_dwells_follow_the_detection_probability() {
    let text = include_str!("../examples/scenarios/scene_two_drones.json");
    let mut scenario: Scenario = serde_json::from_str(text).unwrap();
    let scene = scenario.scene.as_mut().unwrap();
    // Many dwells of static targets.
    scene.trajectories.clear();
    scene.capture = None;
    scene.duration_s = 3999.0;
    scene.step_s = 1.0;
    scenario.emitters.truncate(1);
    scenario.receivers.truncate(1);
    scene.radar.as_mut().unwrap().sensor_ids = vec![scenario.receivers[0].id.clone()];
    scenario.targets.truncate(1);
    for t in &mut scenario.targets {
        t.state.velocity_enu_mps = spectra_sim::Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        t.sensing_model = None;
    }
    // A target weak enough to be missed often.
    let pd_of = |scenario: &Scenario| {
        let run = run_scene(scenario).unwrap();
        let outcomes: Vec<_> = run
            .steps
            .iter()
            .map(|s| s.detections[0].detection.clone().unwrap())
            .collect();
        let rate = outcomes.iter().filter(|o| o.detected).count() as f64 / outcomes.len() as f64;
        (rate, outcomes[0].pd_swerling1.unwrap())
    };
    let (_, pd) = pd_of(&scenario);
    // Scale the cross section so that the mean integrated SNR is about 15 dB.
    let run = run_scene(&scenario).unwrap();
    let truth = &run.steps[0].detections[0].truth;
    let config = &scenario
        .scene
        .as_ref()
        .unwrap()
        .radar
        .as_ref()
        .unwrap()
        .config;
    let mean_db =
        f64::from(truth.snr_db) + 10.0 * (config.bandwidth_hz * config.coherent_time_s).log10();
    scenario.targets[0].rcs_m2 *= 10.0_f64.powf((15.0 - mean_db) / 10.0);
    let (rate, expected) = pd_of(&scenario);
    assert!(expected > 0.3 && expected < 0.9 && pd >= expected);
    // Four standard deviations of 4000 trials.
    assert!((rate - expected).abs() < 0.032, "{rate} {expected}");
}
