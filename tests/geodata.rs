//! Import of building footprints and ground heights.

use spectra_sim::{
    buildings_from_geojson, enu_to_geo, run_coverage, terrain_from_ascii_grid, BuildingMaterial,
    PropagationModel, Scenario, TerrainGrid, Vec3,
};

const GEOJSON: &str = include_str!("../examples/obstacles/buildings_synthetic.geojson");
const GROUND: &str = include_str!("../examples/obstacles/ground_synthetic.asc");

fn scenario() -> Scenario {
    serde_json::from_str(include_str!("../examples/scenarios/coverage_urban.json")).unwrap()
}

#[test]
fn footprints_land_where_the_file_puts_them() {
    let origin = scenario().origin;
    let imported = buildings_from_geojson(&origin, GEOJSON, 6.0, BuildingMaterial::Brick).unwrap();
    assert_eq!(
        (
            imported.buildings.len(),
            imported.default_heights,
            imported.skipped
        ),
        (3, 1, 0)
    );
    let heights: Vec<f64> = imported.buildings.iter().map(|b| b.height_m).collect();
    assert_eq!(heights, [60.0, 45.0, 6.0]);
    // First corner of the first polygon, converted back to geodetic.
    let [east, north] = imported.buildings[0].footprint_enu_m[0];
    let geo = enu_to_geo(
        &origin,
        Vec3 {
            x: east,
            y: north,
            z: 0.0,
        },
    )
    .unwrap();
    let data: serde_json::Value = serde_json::from_str(GEOJSON).unwrap();
    let corner = &data["features"][0]["geometry"]["coordinates"][0][0];
    assert!((geo.longitude_deg - corner[0].as_f64().unwrap()).abs() < 1e-7);
    assert!((geo.latitude_deg - corner[1].as_f64().unwrap()).abs() < 1e-7);
    assert!(buildings_from_geojson(&origin, "{}", 6.0, BuildingMaterial::Brick).is_err());
}

#[test]
fn ground_is_interpolated_between_cell_centres() {
    let origin = scenario().origin;
    // A plane in longitude: 10 m at the western centres, 30 m at the eastern.
    let west = origin.longitude_deg - 0.01;
    let south = origin.latitude_deg - 0.01;
    let text = format!(
        "ncols 2\nnrows 2\nxllcenter {west}\nyllcenter {south}\ncellsize 0.02\n10 30\n10 30\n"
    );
    let grid = terrain_from_ascii_grid(&origin, &text, -50.0, -50.0, 50.0, 3, 3).unwrap();
    assert!((grid.elevations_m[4] - 20.0).abs() < 1e-6);
    // 50 m east is about 0.000673 degrees at this latitude.
    let east = grid.elevations_m[5];
    let lon = enu_to_geo(
        &origin,
        Vec3 {
            x: 50.0,
            y: 0.0,
            z: 0.0,
        },
    )
    .unwrap()
    .longitude_deg;
    assert!(
        (east - (10.0 + 1000.0 * (lon - west))).abs() < 1e-6,
        "{east}"
    );
    assert!(terrain_from_ascii_grid(&origin, &text, -5000.0, 0.0, 50.0, 3, 3).is_err());
}

#[test]
fn imported_obstacles_lower_the_coverage_behind_them() {
    let mut open = scenario();
    open.buildings.clear();
    open.propagation = PropagationModel::FreeSpace;
    let spec = open.coverage.as_mut().unwrap();
    spec.upper_heights_m.clear();

    let mut built = open.clone();
    built.buildings =
        buildings_from_geojson(&built.origin, GEOJSON, 6.0, BuildingMaterial::Concrete)
            .unwrap()
            .buildings;
    built.terrain =
        Some(terrain_from_ascii_grid(&built.origin, GROUND, -80.0, -130.0, 10.0, 38, 29).unwrap());
    assert!(built.use_obstacles());

    let free = run_coverage(&open).unwrap();
    let real = run_coverage(&built).unwrap();
    let drop = free
        .points
        .iter()
        .zip(&real.points)
        .filter_map(|(a, b)| Some(a.as_ref()?.received_power_dbm - b.as_ref()?.received_power_dbm))
        .fold(0.0_f64, f64::max);
    assert!(drop > 20.0, "{drop}");
    // Indoor points have no value.
    assert!(
        real.points.iter().filter(|p| p.is_none()).count()
            > free.points.iter().filter(|p| p.is_none()).count()
    );
}

#[test]
fn the_terrain_example_runs() {
    let scenario: Scenario =
        serde_json::from_str(include_str!("../examples/scenarios/coverage_terrain.json")).unwrap();
    assert!(run_coverage(&scenario).is_ok());
}

#[test]
fn draping_keeps_heights_above_the_ground() {
    let flat = scenario();
    let mut draped = flat.clone();
    // Ground rising 1 m every 10 m East, 100 m high at the origin.
    let grid = TerrainGrid {
        west_m: -300.0,
        south_m: -300.0,
        spacing_m: 600.0,
        columns: 2,
        rows: 2,
        elevations_m: vec![70.0, 130.0, 70.0, 130.0],
    };
    draped.drape_on_terrain(grid).unwrap();
    assert_eq!(draped.origin.altitude_m, 100.0);
    for (before, after) in flat.emitters.iter().zip(&draped.emitters) {
        let p = after.state.position_enu_m;
        let ground = 100.0 + p.x / 10.0;
        let altitude = enu_to_geo(&draped.origin, p).unwrap().altitude_m;
        assert!((altitude - ground - before.state.position_enu_m.z).abs() < 1e-3);
    }
}
