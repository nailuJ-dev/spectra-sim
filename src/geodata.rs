//! Import of real obstacles: building footprints (GeoJSON) and ground heights
//! (ESRI ASCII grid), both in WGS 84 longitude and latitude.

use serde_json::Value;

use crate::track_import::to_enu;
use crate::{
    enu_to_geo, Building, BuildingMaterial, ItmPolarization, Origin, PropagationModel, Result,
    Scenario, SimError, TerrainGrid, Vec3,
};

/// Height per storey used when a footprint only gives `building:levels`.
const STOREY_M: f64 = 3.0;
/// Largest number of cells of an ASCII grid.
const MAX_GRID_CELLS: usize = 16_000_000;

fn invalid(message: impl std::fmt::Display) -> SimError {
    SimError::InvalidArgument(format!("obstacle import: {message}"))
}

/// Buildings read from a GeoJSON file.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ImportedBuildings {
    pub buildings: Vec<Building>,
    /// Buildings that had no height and got the default.
    pub default_heights: usize,
    /// Polygons left out because their ring is not a usable footprint.
    pub skipped: usize,
}

/// A positive number given as a JSON number or as text such as `"12"` or
/// `"12 m"`.
fn metres(value: Option<&Value>) -> Option<f64> {
    let value = value?;
    value
        .as_f64()
        .or_else(|| {
            let text = value.as_str()?.trim();
            text.strip_suffix('m')
                .unwrap_or(text)
                .trim_end()
                .parse()
                .ok()
        })
        .filter(|v: &f64| v.is_finite() && *v > 0.0)
}

/// Footprint from the outer ring of a GeoJSON polygon.
fn footprint(origin: &Origin, polygon: &Value) -> Option<Vec<[f64; 2]>> {
    let ring = polygon.get(0)?.as_array()?;
    let mut corners: Vec<[f64; 2]> = Vec::with_capacity(ring.len());
    for position in ring {
        let lon = position.get(0)?.as_f64().filter(|v| v.abs() <= 180.0)?;
        let lat = position.get(1)?.as_f64().filter(|v| v.abs() <= 90.0)?;
        let p = to_enu(origin, lat, lon, origin.altitude_m);
        if corners.last() != Some(&[p.x, p.y]) {
            corners.push([p.x, p.y]);
        }
    }
    // GeoJSON repeats the first corner at the end.
    if corners.first() == corners.last() {
        corners.pop();
    }
    Some(corners)
}

/// Reads the polygons of a GeoJSON feature collection as buildings around
/// `origin`. The height of each comes from its `height` property, else
/// `building:levels` times 3 m, else `default_height_m`. Holes are ignored.
pub fn buildings_from_geojson(
    origin: &Origin,
    geojson: &str,
    default_height_m: f64,
    material: BuildingMaterial,
) -> Result<ImportedBuildings> {
    let data: Value = serde_json::from_str(geojson)?;
    let features: Vec<&Value> = match data.get("features").and_then(Value::as_array) {
        Some(features) => features.iter().collect(),
        None => vec![&data],
    };
    let mut imported = ImportedBuildings {
        buildings: Vec::new(),
        default_heights: 0,
        skipped: 0,
    };
    for feature in features {
        let geometry = &feature["geometry"];
        let coordinates = &geometry["coordinates"];
        let polygons: Vec<&Value> = match geometry["type"].as_str() {
            Some("Polygon") => vec![coordinates],
            Some("MultiPolygon") => coordinates.as_array().into_iter().flatten().collect(),
            _ => continue,
        };
        let properties = &feature["properties"];
        let height = metres(properties.get("height"))
            .or_else(|| metres(properties.get("building:levels")).map(|n| n * STOREY_M));
        for polygon in polygons {
            let building = footprint(origin, polygon).map(|footprint_enu_m| Building {
                footprint_enu_m,
                height_m: height.unwrap_or(default_height_m),
                material,
            });
            match building {
                Some(building) if building.validate().is_ok() => {
                    imported.default_heights += usize::from(height.is_none());
                    imported.buildings.push(building);
                }
                _ => imported.skipped += 1,
            }
        }
    }
    if imported.buildings.is_empty() {
        return Err(invalid("no usable polygon in the GeoJSON file"));
    }
    Ok(imported)
}

/// An ESRI ASCII grid in degrees. Values apply at cell centres.
struct AsciiGrid {
    columns: usize,
    rows: usize,
    /// Longitude and latitude of the centre of the south-west cell.
    west: f64,
    south: f64,
    cell: f64,
    /// Rows from north to south, as in the file.
    values: Vec<f64>,
    nodata: Option<f64>,
}

impl AsciiGrid {
    fn parse(text: &str) -> Result<Self> {
        let mut header = std::collections::HashMap::new();
        let mut tokens = text.split_ascii_whitespace().peekable();
        while tokens
            .peek()
            .is_some_and(|t| t.starts_with(|c: char| c.is_ascii_alphabetic()))
        {
            let key = tokens.next().unwrap_or_default().to_ascii_lowercase();
            let value: f64 = tokens
                .next()
                .and_then(|v| v.parse().ok())
                .filter(|v: &f64| v.is_finite())
                .ok_or_else(|| invalid(format!("no number after {key}")))?;
            header.insert(key, value);
        }
        let need = |key: &str| {
            header
                .get(key)
                .copied()
                .ok_or_else(|| invalid(format!("the grid has no {key}")))
        };
        let (columns, rows) = (need("ncols")? as usize, need("nrows")? as usize);
        let cell = need("cellsize")?;
        let corner = |centre: &str, corner: &str| {
            header
                .get(centre)
                .copied()
                .map_or_else(|| need(corner).map(|v| v + 0.5 * cell), Ok)
        };
        let west = corner("xllcenter", "xllcorner")?;
        let south = corner("yllcenter", "yllcorner")?;
        let cells = columns.saturating_mul(rows);
        if columns < 2 || rows < 2 || cells > MAX_GRID_CELLS || cell <= 0.0 {
            return Err(invalid("the grid needs 2 x 2 to 16000000 cells"));
        }
        if west.abs() > 180.0 || south.abs() > 90.0 {
            return Err(invalid("the grid must be in longitude and latitude"));
        }
        let values: Vec<f64> = tokens
            .take(cells + 1)
            .map(|t| t.parse().map_err(|_| invalid("a height is not a number")))
            .collect::<Result<_>>()?;
        if values.len() != cells {
            return Err(invalid("the grid must hold ncols x nrows heights"));
        }
        Ok(Self {
            columns,
            rows,
            west,
            south,
            cell,
            values,
            nodata: header.get("nodata_value").copied(),
        })
    }

    /// Bilinear height at a longitude and latitude.
    fn height_m(&self, lon: f64, lat: f64) -> Result<f64> {
        let x = (lon - self.west) / self.cell;
        let y = (lat - self.south) / self.cell;
        let inside = |v: f64, n: usize| (0.0..=(n - 1) as f64).contains(&v);
        if !(inside(x, self.columns) && inside(y, self.rows)) {
            return Err(invalid(format!(
                "the grid does not reach {lat:.6} N, {lon:.6} E"
            )));
        }
        let i = (x as usize).min(self.columns - 2);
        let j = (y as usize).min(self.rows - 2);
        let (fx, fy) = (x - i as f64, y - j as f64);
        let at = |i: usize, j: usize| {
            let value = self.values[(self.rows - 1 - j) * self.columns + i];
            if value.is_finite() && self.nodata != Some(value) {
                Ok(value)
            } else {
                Err(invalid("the area has cells without a height"))
            }
        };
        let south = at(i, j)? * (1.0 - fx) + at(i + 1, j)? * fx;
        let north = at(i, j + 1)? * (1.0 - fx) + at(i + 1, j + 1)? * fx;
        Ok(south * (1.0 - fy) + north * fy)
    }
}

/// Resamples an ESRI ASCII grid in longitude and latitude onto the local grid
/// whose south-west post is at (`west_m`, `south_m`). Heights keep the vertical
/// datum of the file, which `Origin::altitude_m` must share.
pub fn terrain_from_ascii_grid(
    origin: &Origin,
    text: &str,
    west_m: f64,
    south_m: f64,
    spacing_m: f64,
    columns: usize,
    rows: usize,
) -> Result<TerrainGrid> {
    let source = AsciiGrid::parse(text)?;
    let mut grid = TerrainGrid {
        west_m,
        south_m,
        spacing_m,
        columns,
        rows,
        elevations_m: Vec::new(),
    };
    if columns.saturating_mul(rows) > 4_000_000 || !(spacing_m.is_finite() && spacing_m > 0.0) {
        return Err(invalid("the local grid is limited to 4000000 posts"));
    }
    for row in 0..rows {
        for column in 0..columns {
            let geo = enu_to_geo(
                origin,
                Vec3 {
                    x: west_m + column as f64 * spacing_m,
                    y: south_m + row as f64 * spacing_m,
                    z: 0.0,
                },
            )?;
            grid.elevations_m
                .push(source.height_m(geo.longitude_deg, geo.latitude_deg)?);
        }
    }
    grid.validate()?;
    Ok(grid)
}

impl Scenario {
    /// Puts a scenario written for flat ground onto `terrain`: every position
    /// keeps its height above the ground, and `origin.altitude_m` becomes the
    /// ground height at the origin. A scenario that already has terrain only
    /// gets the new grid.
    pub fn drape_on_terrain(&mut self, terrain: TerrainGrid) -> Result<()> {
        terrain.validate()?;
        if self.terrain.is_none() {
            let origin_ground_m = terrain.elevation_m(0.0, 0.0)?;
            let mut origin = self.origin.clone();
            origin.altitude_m = origin_ground_m;
            let lift = |position: &mut Vec3| -> Result<()> {
                let altitude_m = terrain.elevation_m(position.x, position.y)? + position.z;
                // The East-North plane leaves the curved Earth, so correct z
                // by the height error it gives.
                position.z = altitude_m - origin.altitude_m;
                position.z += altitude_m - enu_to_geo(&origin, *position)?.altitude_m;
                Ok(())
            };
            for emitter in &mut self.emitters {
                lift(&mut emitter.state.position_enu_m)?;
            }
            for receiver in &mut self.receivers {
                lift(&mut receiver.state.position_enu_m)?;
            }
            for target in &mut self.targets {
                lift(&mut target.state.position_enu_m)?;
            }
            if let Some(scene) = &mut self.scene {
                for waypoint in scene.trajectories.iter_mut().flat_map(|t| &mut t.waypoints) {
                    lift(&mut waypoint.position_enu_m)?;
                }
            }
            self.origin = origin;
        }
        self.terrain = Some(terrain);
        Ok(())
    }

    /// Makes imported obstacles count: a scenario in free space or two-ray
    /// propagation switches to the `buildings` model, which covers buildings
    /// and terrain. Returns whether the propagation model accounts for them.
    pub fn use_obstacles(&mut self) -> bool {
        match self.propagation {
            PropagationModel::FreeSpace | PropagationModel::TwoRay => {
                self.propagation = PropagationModel::Buildings {
                    polarization: ItmPolarization::Vertical,
                    reflections: true,
                };
                true
            }
            PropagationModel::Buildings { .. } => true,
            // ITM accounts for the terrain only.
            PropagationModel::Itm { .. } => self.buildings.is_empty(),
            PropagationModel::Rician { .. } | PropagationModel::FixedExcess { .. } => false,
        }
    }
}
