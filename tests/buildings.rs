//! The `buildings` propagation model inside scenarios.

use spectra_sim::{
    run_cuas, scenario_validity_ledger, Building, BuildingMaterial, ItmPolarization,
    PropagationModel, Scenario, Vec3,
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
