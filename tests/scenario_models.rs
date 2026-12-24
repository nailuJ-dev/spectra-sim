//! The ITM terrain model and the 3GPP sensing targets inside scenarios.

use spectra_sim::{
    itm_point_to_point, run_cuas, scenario_validity_ledger, ItmClimate, ItmLink, ItmPolarization,
    ItmStatistics, ItmVariabilityMode, PropagationModel, Scenario, SensingTargetModel, TerrainGrid,
    TerrainProfile, Vec3,
};

fn example() -> Scenario {
    serde_json::from_str(include_str!("../examples/scenarios/cuas_uav_terrain.json"))
        .expect("example parses")
}

fn flat(mut scenario: Scenario) -> Scenario {
    let terrain = scenario.terrain.as_mut().expect("terrain");
    terrain.elevations_m.iter_mut().for_each(|h| *h = 35.0);
    scenario
}

fn ends(scenario: &Scenario) -> (Vec3, Vec3) {
    (
        scenario.receivers[0].state.position_enu_m,
        scenario.targets[0].state.position_enu_m,
    )
}

#[test]
fn grid_is_interpolated_and_profiled() {
    let grid = TerrainGrid {
        west_m: 0.0,
        south_m: 0.0,
        spacing_m: 10.0,
        columns: 3,
        rows: 2,
        elevations_m: vec![0.0, 10.0, 20.0, 100.0, 110.0, 120.0],
    };
    let at = |x, y| grid.elevation_m(x, y).expect("inside");
    assert_eq!(at(0.0, 0.0), 0.0);
    assert_eq!(at(20.0, 10.0), 120.0);
    assert!((at(5.0, 5.0) - 55.0).abs() < 1e-12);
    assert!(grid.elevation_m(20.1, 0.0).is_err());

    let from = Vec3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    let to = Vec3 {
        x: 20.0,
        y: 0.0,
        z: 0.0,
    };
    let profile = grid.profile(from, to).expect("profile");
    assert_eq!(profile.spacing_m, 10.0);
    assert_eq!(profile.elevations_m, vec![0.0, 10.0, 20.0]);
}

#[test]
fn scenario_link_matches_a_direct_itm_call() {
    let scenario = flat(example());
    let (sensor, target) = ends(&scenario);
    let prediction = scenario
        .itm_link(sensor, target, 3.5e9)
        .expect("valid link")
        .expect("itm scenario");

    let distance = (target.x - sensor.x).hypot(target.y - sensor.y);
    assert!((prediction.distance_m - distance).abs() < 1e-6);
    // The geodetic height exceeds the tangent plane height by d^2 / 2R.
    let drop_m = |p: Vec3| (p.x * p.x + p.y * p.y) / (2.0 * 6_371_000.0);
    let intervals = (distance / 100.0).ceil() as usize;
    let direct = itm_point_to_point(
        &TerrainProfile {
            spacing_m: distance / intervals as f64,
            elevations_m: vec![35.0; intervals + 1],
        },
        &ItmLink {
            tx_height_m: sensor.z + drop_m(sensor),
            rx_height_m: target.z + drop_m(target),
            frequency_hz: 3.5e9,
            polarization: ItmPolarization::Vertical,
            climate: ItmClimate::ContinentalTemperate,
            surface_refractivity: 301.0,
            ground_permittivity: 15.0,
            ground_conductivity_s_per_m: 0.005,
        },
        &ItmStatistics {
            mode: ItmVariabilityMode::Accidental,
            eliminate_location_variability: false,
            eliminate_situation_variability: false,
            time_percent: 50.0,
            location_percent: 50.0,
            situation_percent: 50.0,
        },
    )
    .expect("direct call");
    assert!(
        (prediction.basic_transmission_loss_db - direct.basic_transmission_loss_db).abs() < 0.01
    );
}

#[test]
fn radar_applies_the_terrain_loss_on_both_legs() {
    let scenario = example();
    let (sensor, target) = ends(&scenario);
    let prediction = scenario
        .itm_link(sensor, target, 3.5e9)
        .expect("valid link")
        .expect("itm scenario");
    let one_way = prediction.basic_transmission_loss_db - prediction.free_space_loss_db;
    let run = run_cuas(&scenario).expect("run");
    let expected = 2.0 * (one_way + scenario.environment.extra_loss_db);
    assert!((run.radar_measurement.propagation_excess_loss_db - expected).abs() < 1e-9);
}

#[test]
fn a_ridge_weakens_a_low_target() {
    let mut scenario = example();
    scenario.targets[0].state.position_enu_m.z = 2.0;
    let behind_ridge = run_cuas(&scenario).expect("ridge").radar_measurement;
    let over_flat = run_cuas(&flat(scenario)).expect("flat").radar_measurement;
    assert!(behind_ridge.snr_db < over_flat.snr_db - 6.0);
}

#[test]
fn missing_or_short_terrain_is_rejected() {
    let mut scenario = example();
    scenario.terrain = None;
    assert!(scenario.validate().is_err());

    let mut scenario = example();
    scenario.targets[0].state.position_enu_m.x = 5_000.0;
    assert!(run_cuas(&scenario).is_err());
}

#[test]
fn sensing_model_replaces_the_constant_rcs() {
    let mut scenario = example();
    let (sensor, _) = ends(&scenario);
    let dbsm = SensingTargetModel::UavSmall
        .monostatic_rcs_dbsm(scenario.targets[0].state, sensor)
        .expect("rcs");
    let measurement = run_cuas(&scenario).expect("run").radar_measurement;
    assert!((10.0 * measurement.rcs_m2.log10() - dbsm).abs() < 1e-12);

    scenario.targets[0].rcs_m2 = 1_000.0;
    let again = run_cuas(&scenario).expect("run").radar_measurement;
    assert_eq!(again.snr_db, measurement.snr_db);

    let ledger = scenario_validity_ledger(&scenario);
    let names: Vec<_> = ledger.models().iter().map(|m| m.name.as_str()).collect();
    assert!(names.contains(&"rcs_3gpp_38901"));
    assert!(names.contains(&"itm_point_to_point"));
    assert!(!names.contains(&"rcs_constant"));
}

#[test]
fn fixed_excess_loss_is_applied_as_given() {
    let mut scenario = example();
    scenario.terrain = None;
    scenario.propagation = PropagationModel::FixedExcess {
        excess_loss_db: 7.5,
    };
    let measurement = run_cuas(&scenario).expect("run").radar_measurement;
    let expected = 2.0 * (7.5 + scenario.environment.extra_loss_db);
    assert!((measurement.propagation_excess_loss_db - expected).abs() < 1e-12);
}

#[test]
fn scenarios_without_the_new_fields_are_unchanged() {
    let text = include_str!("../examples/scenarios/cuas_drone_isac.json");
    let scenario: Scenario = serde_json::from_str(text).expect("parses");
    let written = serde_json::to_string(&scenario).expect("serializes");
    assert!(!written.contains("sensing_model"));
    assert!(!written.contains("terrain"));
}
