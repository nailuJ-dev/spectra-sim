//! Time-stepped scenes checked against the single-link functions and by hand.

use spectra_sim::{
    run_scene, simulate_iq, thermal_noise_dbm, EntityKind, Scenario, Scene, SceneCaptureSpec,
    Trajectory, Vec3, Waveform, Waypoint,
};

fn example() -> Scenario {
    serde_json::from_str(include_str!("../examples/scenarios/scene_two_drones.json")).unwrap()
}

fn close(a: f64, b: f64, tolerance: f64) {
    assert!((a - b).abs() <= tolerance, "{a} differs from {b}");
}

fn point(t_s: f64, x: f64, y: f64) -> Waypoint {
    Waypoint {
        t_s,
        position_enu_m: Vec3 { x, y, z: 0.0 },
    }
}

#[test]
fn waypoints_give_position_velocity_and_heading() {
    let scenario = example();
    let initial = scenario.targets[0].state;
    let scene = Scene {
        duration_s: 30.0,
        step_s: 1.0,
        trajectories: vec![Trajectory {
            kind: EntityKind::Target,
            id: "drone-01".into(),
            waypoints: vec![point(10.0, 0.0, 0.0), point(20.0, 100.0, 0.0)],
        }],
        radar: None,
        capture: None,
    };
    let at = |t| scene.state_at(EntityKind::Target, "drone-01", initial, t);
    assert_eq!(at(0.0).position_enu_m.x, 0.0);
    assert_eq!(at(0.0).velocity_enu_mps.x, 0.0);
    close(at(15.0).position_enu_m.x, 50.0, 1e-12);
    close(at(15.0).velocity_enu_mps.x, 10.0, 1e-12);
    // Due East is a heading of 90 degrees.
    close(at(15.0).yaw_deg, 90.0, 1e-12);
    assert_eq!(at(25.0).position_enu_m.x, 100.0);
    assert_eq!(at(25.0).velocity_enu_mps.x, 0.0);
}

#[test]
fn an_entity_without_trajectory_keeps_its_velocity() {
    let run = run_scene(&example()).unwrap();
    assert_eq!(run.steps.len(), 11);
    let last = run.steps.last().unwrap();
    let drone = last.entities.iter().find(|v| v.id == "drone-02").unwrap();
    // Start (-200, 300) m, velocity (6, -4) m/s, 20 s.
    close(drone.state.position_enu_m.x, -80.0, 1e-9);
    close(drone.state.position_enu_m.y, 220.0, 1e-9);
}

#[test]
fn a_single_link_matches_the_capture_simulation() {
    let mut scenario = example();
    scenario.emitters.truncate(1);
    scenario.targets.clear();
    scenario.scene = Some(Scene {
        duration_s: 0.0,
        step_s: 1.0,
        trajectories: Vec::new(),
        radar: None,
        capture: None,
    });
    let link = &run_scene(&scenario).unwrap().steps[0].links[0];
    let capture = simulate_iq(
        &scenario.emitters[0],
        &scenario.receivers[0],
        scenario.environment,
        scenario.propagation,
        scenario.timestamp_ms,
        64,
        scenario.seed,
    )
    .unwrap();
    close(
        link.received_power_dbm,
        capture.truth.received_power_dbm,
        1e-9,
    );
    close(link.snr_db, capture.truth.snr_db, 1e-9);
    close(link.doppler_hz, capture.truth.doppler_hz, 1e-9);
    // No other emitter, so no interference.
    close(link.sinr_db, link.snr_db, 1e-9);
}

#[test]
fn interference_adds_in_linear_power_over_the_shared_band() {
    let scenario = example();
    let step = &run_scene(&scenario).unwrap().steps[0];
    let [wanted, other] = [&step.links[0], &step.links[1]];
    let noise_dbm = thermal_noise_dbm(
        20.0e6,
        scenario.environment.temperature_k,
        scenario.receivers[0].noise_figure_db,
    )
    .unwrap();
    // 2440 and 2437 MHz with 20 MHz each share 17 MHz: 85 % of the interferer.
    let total_mw =
        10f64.powf(noise_dbm / 10.0) + 0.85 * 10f64.powf(other.received_power_dbm / 10.0);
    close(
        wanted.sinr_db,
        wanted.received_power_dbm - 10.0 * total_mw.log10(),
        1e-9,
    );
    close(wanted.delay_s, wanted.distance_m / 299_792_458.0, 1e-15);
}

#[test]
fn every_sensor_measures_every_target_at_every_step() {
    let run = run_scene(&example()).unwrap();
    for step in &run.steps {
        assert_eq!(step.detections.len(), 2);
    }
    // Distance from (0, 0, 10) to (400, 100, 60) m.
    let range = (400.0f64 * 400.0 + 100.0 * 100.0 + 50.0 * 50.0).sqrt();
    close(run.steps[0].detections[0].truth.range_m, range, 1e-9);
    assert_eq!(run.manifest, run_scene(&example()).unwrap().manifest);
}

/// Two tones, no receiver defect, sampled for 4096 samples at 40 MHz.
fn two_tones() -> Scenario {
    let mut scenario = example();
    scenario.targets.clear();
    let receiver = &mut scenario.receivers[0];
    receiver.adc_bits = 16;
    receiver.oscillator_ppm = 0.0;
    receiver.phase_noise_rad_std = 0.0;
    receiver.iq_gain_imbalance_db = 0.0;
    receiver.iq_phase_imbalance_deg = 0.0;
    for emitter in &mut scenario.emitters {
        emitter.waveform = Waveform::ContinuousTone { offset_hz: 0.0 };
        emitter.bandwidth_hz = 1.0e6;
    }
    scenario.scene = Some(Scene {
        duration_s: 0.0,
        step_s: 1.0,
        trajectories: Vec::new(),
        radar: None,
        capture: Some(SceneCaptureSpec {
            receiver_id: "site-01".into(),
            center_frequency_hz: 2.4385e9,
            samples: 4096,
        }),
    });
    scenario
}

#[test]
fn a_capture_holds_each_emitter_at_its_frequency_and_relative_power() {
    let run = run_scene(&two_tones()).unwrap();
    let capture = run.steps[0].capture.as_ref().unwrap();
    assert_eq!(capture.signals.len(), 2);
    let rate = capture.iq.sample_rate_hz;
    // Power of the sample sequence at one baseband frequency.
    let power_at = |frequency_hz: f64| {
        let (mut re, mut im) = (0.0, 0.0);
        for (n, v) in capture.iq.samples.iter().enumerate() {
            let phase = -std::f64::consts::TAU * frequency_hz * n as f64 / rate;
            let (sin, cos) = phase.sin_cos();
            re += f64::from(v.i) * cos - f64::from(v.q) * sin;
            im += f64::from(v.i) * sin + f64::from(v.q) * cos;
        }
        (re * re + im * im) / (capture.iq.samples.len() as f64).powi(2)
    };
    let [a, b] = [&capture.signals[0], &capture.signals[1]];
    close(a.frequency_offset_hz, 1.5e6, 1e-6);
    close(b.frequency_offset_hz, -1.5e6, 1e-6);
    let measured_db = 10.0 * (power_at(a.frequency_offset_hz) / power_at(-1.5e6)).log10();
    close(
        measured_db,
        a.received_power_dbm - b.received_power_dbm,
        0.3,
    );
    // The AGC keeps the total at the target RMS.
    let mean = capture
        .iq
        .samples
        .iter()
        .map(|v| f64::from(v.i * v.i + v.q * v.q))
        .sum::<f64>()
        / 4096.0;
    close(mean.sqrt(), 0.25, 0.01);
}

#[test]
fn emitters_outside_the_captured_band_are_left_out() {
    let mut scenario = two_tones();
    scenario.emitters[1].center_frequency_hz = 5.8e9;
    let run = run_scene(&scenario).unwrap();
    assert_eq!(run.steps[0].capture.as_ref().unwrap().signals.len(), 1);
    // A carrier beyond the Nyquist limit with a band that still reaches inside.
    scenario.emitters[1].center_frequency_hz = 2.4385e9 + 20.2e6;
    assert!(run_scene(&scenario).is_err());
}

#[test]
fn invalid_scenes_are_rejected() {
    let base = example();
    let mut bad = base.clone();
    bad.scene.as_mut().unwrap().step_s = 0.0;
    assert!(bad.validate().is_err());
    let mut bad = base.clone();
    bad.scene.as_mut().unwrap().duration_s = 1.0e9;
    assert!(bad.validate().is_err());
    let mut bad = base.clone();
    bad.scene.as_mut().unwrap().trajectories[0].id = "absent".into();
    assert!(bad.validate().is_err());
    let mut bad = base.clone();
    bad.scene.as_mut().unwrap().trajectories[0]
        .waypoints
        .reverse();
    assert!(bad.validate().is_err());
    let mut bad = base;
    bad.scene = None;
    assert!(run_scene(&bad).is_err());
}
