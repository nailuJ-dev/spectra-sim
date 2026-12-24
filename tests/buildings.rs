//! The `buildings` propagation model inside scenarios.

use spectra_sim::{
    run_cuas, scenario_validity_ledger, Building, BuildingMaterial, ItmPolarization,
    PropagationModel, Scenario, TerrainGrid, Vec3,
};

fn scenario(buildings: Vec<Building>, reflections: bool) -> Scenario {
    let mut scenario: Scenario =
        serde_json::from_str(include_str!("../examples/scenarios/cuas_drone_isac.json"))
            .expect("example parses");
    scenario.propagation = PropagationModel::Buildings {
        polarization: ItmPolarization::Vertical,
        reflections,
    };
    scenario.buildings = buildings;
    scenario
}

fn block(west: f64, south: f64, east: f64, north: f64, height_m: f64) -> Building {
    Building {
        footprint_enu_m: vec![[west, south], [east, south], [east, north], [west, north]],
        height_m,
        material: BuildingMaterial::Metal,
    }
}

fn point(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3 { x, y, z }
}

fn loss_db(scenario: &Scenario, from: Vec3, to: Vec3, frequency_hz: f64) -> f64 {
    match scenario
        .link_propagation(from, to, frequency_hz)
        .expect("link")
    {
        PropagationModel::FixedExcess { excess_loss_db } => excess_loss_db,
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn an_empty_city_is_free_space() {
    let empty = scenario(Vec::new(), true);
    let loss = loss_db(
        &empty,
        point(0.0, 0.0, 10.0),
        point(100.0, 0.0, 10.0),
        2.4e9,
    );
    assert!(loss.abs() < 1e-9);
}

#[test]
fn roofs_shadow_the_link_and_loss_grows_with_height() {
    let ends = (point(0.0, 0.0, 10.0), point(200.0, 0.0, 10.0));
    let loss = |height| {
        loss_db(
            &scenario(vec![block(90.0, -20.0, 110.0, 20.0, height)], false),
            ends.0,
            ends.1,
            2.4e9,
        )
    };
    // Far below the line of sight nothing happens.
    assert_eq!(loss(1.0), 0.0);
    assert!(loss(10.0) > 6.0);
    assert!(loss(20.0) > loss(10.0) + 10.0);
}

#[test]
fn a_metal_wall_adds_the_image_ray() {
    // A wall 30 m north of the link, long enough to hold the specular point.
    let wall = vec![block(0.0, 30.0, 200.0, 31.0, 40.0)];
    let (from, to) = (point(20.0, 0.0, 10.0), point(180.0, 0.0, 10.0));
    let frequency_hz = 2.4e9;
    let lambda = 299_792_458.0 / frequency_hz;
    let direct = 160.0_f64;
    let reflected = direct.hypot(60.0);
    let phase = -std::f64::consts::TAU * (reflected - direct) / lambda;
    // A metal reflects with a coefficient close to -1.
    let re = 1.0 - direct / reflected * phase.cos();
    let im = -direct / reflected * phase.sin();
    let expected = -10.0 * (re * re + im * im).log10();
    let loss = loss_db(&scenario(wall, true), from, to, frequency_hz);
    assert!((loss - expected).abs() < 0.05, "{loss} {expected}");
}

#[test]
fn radar_uses_the_buildings_on_both_legs() {
    let mut blocked = scenario(vec![block(60.0, 20.0, 120.0, 110.0, 80.0)], false);
    blocked.environment.extra_loss_db = 0.0;
    let sensor = blocked.receivers[0].state.position_enu_m;
    let target = blocked.targets[0].state.position_enu_m;
    let carrier_hz = blocked
        .cuas_job
        .as_ref()
        .expect("job")
        .radar
        .carrier_frequency_hz;
    let one_way = loss_db(&blocked, sensor, target, carrier_hz);
    assert!(one_way > 6.0);
    let measurement = run_cuas(&blocked).expect("run").radar_measurement;
    assert!((measurement.propagation_excess_loss_db - 2.0 * one_way).abs() < 1e-9);
}

#[test]
fn terminals_inside_a_building_are_rejected() {
    let city = scenario(vec![block(-10.0, -10.0, 10.0, 10.0, 30.0)], true);
    assert!(run_cuas(&city).is_err());
}

#[test]
fn extrapolated_materials_are_reported() {
    let mut city = scenario(Vec::new(), true);
    city.buildings = vec![Building {
        material: BuildingMaterial::Concrete,
        ..block(500.0, 500.0, 510.0, 510.0, 5.0)
    }];
    city.cuas_job
        .as_mut()
        .expect("job")
        .radar
        .carrier_frequency_hz = 0.9e9;
    let ledger = scenario_validity_ledger(&city);
    assert!(ledger
        .issues()
        .iter()
        .any(|issue| issue.message.contains("extrapolated")));
}

/// Ground of `scenario` as a grid of 10 m posts around the link, at `height`
/// metres above the origin altitude as a function of the East coordinate.
fn with_ground(mut scenario: Scenario, height: impl Fn(f64) -> f64) -> Scenario {
    let (columns, rows) = (31, 11);
    let elevations_m = (0..rows)
        .flat_map(|_| 0..columns)
        .map(|i| scenario.origin.altitude_m + height(-50.0 + 10.0 * i as f64))
        .collect();
    scenario.terrain = Some(TerrainGrid {
        west_m: -50.0,
        south_m: -50.0,
        spacing_m: 10.0,
        columns,
        rows,
        elevations_m,
    });
    scenario
}

#[test]
fn a_ridge_diffracts_like_a_knife_edge() {
    let flat = with_ground(scenario(Vec::new(), false), |_| 0.0);
    let ends = (point(0.0, 0.0, 10.0), point(200.0, 0.0, 10.0));
    assert!(loss_db(&flat, ends.0, ends.1, 2.4e9).abs() < 1e-9);

    // A crest 25 m high at mid path: P.526 eq. 31 and clause 4.5.1.
    let ridge = with_ground(scenario(Vec::new(), false), |x| {
        (25.0 - 2.5 * (x - 100.0).abs()).max(0.0)
    });
    let lambda = 299_792_458.0 / 2.4e9;
    let v: f64 = 15.0 * (2.0 * 200.0 / (lambda * 100.0 * 100.0_f64)).sqrt();
    let edge = 6.9 + 20.0 * (((v - 0.1).powi(2) + 1.0).sqrt() + v - 0.1).log10();
    let expected = edge + (1.0 - (-edge / 6.0).exp()) * (10.0 + 0.02 * 0.2);
    let loss = loss_db(&ridge, ends.0, ends.1, 2.4e9);
    assert!((loss - expected).abs() < 0.05, "{loss} {expected}");
}

#[test]
fn buildings_stand_on_the_terrain() {
    let block = || vec![block(90.0, -20.0, 110.0, 20.0, 25.0)];
    let flat = scenario(block(), true);
    let raised = with_ground(scenario(block(), true), |_| 50.0);
    let expected = loss_db(&flat, point(0.0, 0.0, 10.0), point(200.0, 0.0, 10.0), 2.4e9);
    let loss = loss_db(
        &raised,
        point(0.0, 0.0, 60.0),
        point(200.0, 0.0, 60.0),
        2.4e9,
    );
    assert!(expected > 20.0);
    assert!((loss - expected).abs() < 0.05, "{loss} {expected}");
    // Under the raised ground is not a place for an antenna.
    assert!(raised
        .link_propagation(point(0.0, 0.0, 10.0), point(200.0, 0.0, 60.0), 2.4e9)
        .is_err());
}
