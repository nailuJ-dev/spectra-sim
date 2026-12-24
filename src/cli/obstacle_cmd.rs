//! `import-buildings` and `import-terrain` subcommands.

use std::fs;
use std::path::Path;

use spectra_sim::{
    buildings_from_geojson, terrain_from_ascii_grid, BuildingMaterial, Result, Scenario, SimError,
};

use super::io::{io_with_path, load_scenario, write_json};

/// Largest obstacle file read.
const MAX_FILE_BYTES: u64 = 256 << 20;

fn read(path: &Path) -> Result<String> {
    let length = fs::metadata(path)
        .map_err(|error| io_with_path(error, path))?
        .len();
    if length > MAX_FILE_BYTES {
        return Err(SimError::InvalidArgument(
            "obstacle file is larger than 256 MiB".into(),
        ));
    }
    fs::read_to_string(path).map_err(|error| io_with_path(error, path))
}

fn save(mut scenario: Scenario, out: &Path) -> Result<()> {
    if !scenario.use_obstacles() {
        eprintln!("warning: the propagation model of this scenario ignores these obstacles");
    }
    scenario.validate()?;
    write_json(out, &scenario)
}

pub fn buildings(
    geojson: &Path,
    scenario_path: &Path,
    default_height_m: f64,
    material: BuildingMaterial,
    out: &Path,
) -> Result<()> {
    let mut scenario = load_scenario(scenario_path)?;
    let imported = buildings_from_geojson(
        &scenario.origin,
        &read(geojson)?,
        default_height_m,
        material,
    )?;
    println!(
        "{} buildings ({} with the default height), {} polygons skipped -> {}",
        imported.buildings.len(),
        imported.default_heights,
        imported.skipped,
        out.display()
    );
    scenario.buildings = imported.buildings;
    save(scenario, out)
}

/// East-North box around everything the scenario places.
fn extent(scenario: &Scenario) -> [f64; 4] {
    let mut points: Vec<[f64; 2]> = Vec::new();
    let states = scenario
        .emitters
        .iter()
        .map(|e| e.state)
        .chain(scenario.receivers.iter().map(|r| r.state))
        .chain(scenario.targets.iter().map(|t| t.state));
    points.extend(states.map(|s| [s.position_enu_m.x, s.position_enu_m.y]));
    points.extend(
        scenario
            .buildings
            .iter()
            .flat_map(|b| b.footprint_enu_m.iter().copied()),
    );
    if let Some(scene) = &scenario.scene {
        points.extend(
            scene
                .trajectories
                .iter()
                .flat_map(|t| &t.waypoints)
                .map(|w| [w.position_enu_m.x, w.position_enu_m.y]),
        );
    }
    if let Some(map) = &scenario.coverage {
        points.push([map.west_m, map.south_m]);
        points.push([
            map.west_m + map.spacing_m * map.columns.saturating_sub(1) as f64,
            map.south_m + map.spacing_m * map.rows.saturating_sub(1) as f64,
        ]);
    }
    points
        .iter()
        .fold([0.0_f64, 0.0, 0.0, 0.0], |[west, south, east, north], p| {
            [
                west.min(p[0]),
                south.min(p[1]),
                east.max(p[0]),
                north.max(p[1]),
            ]
        })
}

pub fn terrain(grid: &Path, scenario_path: &Path, spacing_m: f64, out: &Path) -> Result<()> {
    let mut scenario = load_scenario(scenario_path)?;
    if !(spacing_m.is_finite() && spacing_m >= 1.0) {
        return Err(SimError::InvalidArgument(
            "--spacing must be at least 1 m".into(),
        ));
    }
    let [west, south, east, north] = extent(&scenario);
    // One post beyond the box on every side.
    let west = (west / spacing_m).floor() * spacing_m - spacing_m;
    let south = (south / spacing_m).floor() * spacing_m - spacing_m;
    let columns = ((east - west) / spacing_m).ceil() as usize + 2;
    let rows = ((north - south) / spacing_m).ceil() as usize + 2;
    let terrain = terrain_from_ascii_grid(
        &scenario.origin,
        &read(grid)?,
        west,
        south,
        spacing_m,
        columns,
        rows,
    )?;
    let (low, high) = terrain
        .elevations_m
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &h| {
            (a.min(h), b.max(h))
        });
    println!(
        "{columns} x {rows} posts, ground from {low:.1} to {high:.1} m (origin altitude {} m) -> {}",
        scenario.origin.altitude_m,
        out.display()
    );
    scenario.terrain = Some(terrain);
    save(scenario, out)
}
