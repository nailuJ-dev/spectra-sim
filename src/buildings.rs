//! Buildings around a link: diffraction over the roofs and reflection off the
//! walls.
//!
//! * The ground is the scenario terrain grid, or the plane `z = 0` without one.
//!   A building is a vertical prism over a polygon footprint.
//! * With terrain, heights are altitudes: the ground profile below the link and
//!   the roofs are obstacles of one diffraction construction, raised by the
//!   bulge of an effective Earth of radius 4/3 x 6371 km.
//! * Diffraction over the roofs in the vertical plane of the link, with the
//!   Bullington construction of ITU-R P.526-16 clause 4.5.1. Paths around the
//!   sides of a building and through it are not modelled.
//! * One specular reflection off each wall, with the Fresnel coefficient of the
//!   wall material (ITU-R P.2040-4, Table 3), for unobstructed wall paths.
//!
//! The direct and reflected rays are summed with their phases.

use serde::{Deserialize, Serialize};

use crate::validity::ValidityIssue;
use crate::{
    fresnel_coefficients, wavelength_m, Complex64, MaterialProperties, Polarization, Result,
    SimError, TerrainGrid, ValidityLedger, Vec3,
};

/// Largest number of buildings in a scenario.
const MAX_BUILDINGS: usize = 2_000;
/// Largest number of footprint corners of one building.
const MAX_CORNERS: usize = 200;

/// Wall materials of ITU-R P.2040.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum BuildingMaterial {
    Concrete,
    Brick,
    Glass,
    Wood,
    Metal,
}

impl BuildingMaterial {
    /// `(a, b, c, d)` of `eps' = a f^b` and `sigma = c f^d` S/m with `f` in
    /// GHz, and the frequency range of the fit in GHz.
    fn fit(self) -> ([f64; 4], (f64, f64)) {
        match self {
            Self::Concrete => ([5.24, 0.0, 0.0462, 0.7822], (1.0, 100.0)),
            Self::Brick => ([3.91, 0.0, 0.0238, 0.16], (1.0, 40.0)),
            Self::Glass => ([6.31, 0.0, 0.0036, 1.3394], (0.1, 100.0)),
            Self::Wood => ([1.99, 0.0, 0.0047, 1.0718], (0.001, 100.0)),
            Self::Metal => ([1.0, 0.0, 1.0e7, 0.0], (1.0, 100.0)),
        }
    }

    /// Frequency range in Hz over which the material fit holds.
    pub fn frequency_range_hz(self) -> (f64, f64) {
        let (_, (low, high)) = self.fit();
        (low * 1.0e9, high * 1.0e9)
    }

    /// Electromagnetic properties at `frequency_hz`. Outside
    /// [`Self::frequency_range_hz`] the fit is extrapolated.
    pub fn properties(self, frequency_hz: f64) -> Result<MaterialProperties> {
        wavelength_m(frequency_hz)?;
        let ([a, b, c, d], _) = self.fit();
        let f_ghz = frequency_hz / 1.0e9;
        Ok(MaterialProperties {
            relative_permittivity: Complex64::new(a * f_ghz.powf(b), 0.0),
            relative_permeability: 1.0,
            conductivity_s_per_m: c * f_ghz.powf(d),
            validity: ValidityLedger::default(),
        })
    }
}

/// A vertical prism standing on the ground.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Building {
    /// Corners `[east, north]` in metres, in order, without repeating the first.
    pub footprint_enu_m: Vec<[f64; 2]>,
    /// Flat roof height above the ground.
    pub height_m: f64,
    pub material: BuildingMaterial,
}

fn invalid(message: &str) -> SimError {
    SimError::InvalidArgument(format!("buildings: {message}"))
}

impl Building {
    pub fn new(footprint_enu_m: Vec<[f64; 2]>, height_m: f64, material: BuildingMaterial) -> Self {
        Self {
            footprint_enu_m,
            height_m,
            material,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if !(3..=MAX_CORNERS).contains(&self.footprint_enu_m.len()) {
            return Err(invalid("a footprint needs 3 to 200 corners"));
        }
        if self
            .footprint_enu_m
            .iter()
            .flatten()
            .any(|v| !v.is_finite())
        {
            return Err(SimError::NonFinite);
        }
        if !(self.height_m.is_finite() && self.height_m > 0.0) {
            return Err(invalid("height_m must be positive"));
        }
        if self.walls().any(|(a, b)| a == b) {
            return Err(invalid("a footprint repeats a corner"));
        }
        Ok(())
    }

    fn walls(&self) -> impl Iterator<Item = ([f64; 2], [f64; 2])> + '_ {
        let corners = &self.footprint_enu_m;
        (0..corners.len()).map(move |i| (corners[i], corners[(i + 1) % corners.len()]))
    }

    /// Ray casting test of the horizontal position.
    fn covers(&self, point: [f64; 2]) -> bool {
        self.walls()
            .filter(|(a, b)| {
                (a[1] > point[1]) != (b[1] > point[1])
                    && point[0] < a[0] + (point[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0])
            })
            .count()
            % 2
            == 1
    }
}

/// Parameters `(t, u)` of the crossing of `p + t (q - p)` with `a + u (b - a)`.
fn crossing(p: [f64; 2], q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> Option<(f64, f64)> {
    let r = [q[0] - p[0], q[1] - p[1]];
    let s = [b[0] - a[0], b[1] - a[1]];
    let det = r[0] * s[1] - r[1] * s[0];
    if det.abs() <= 1.0e-12 * r[0].hypot(r[1]) * s[0].hypot(s[1]) {
        return None;
    }
    let w = [a[0] - p[0], a[1] - p[1]];
    let t = (w[0] * s[1] - w[1] * s[0]) / det;
    let u = (w[0] * r[1] - w[1] * r[0]) / det;
    Some((t, u))
}

/// Effective Earth radius in metres for median refraction (k = 4/3).
const EFFECTIVE_EARTH_RADIUS_M: f64 = 4.0 / 3.0 * 6_371_000.0;

/// Height that the curved Earth adds to an obstacle `d` metres along a path of
/// `length` metres.
fn earth_bulge_m(d: f64, length: f64) -> f64 {
    d * (length - d) / (2.0 * EFFECTIVE_EARTH_RADIUS_M)
}

/// Ground below links, as altitudes.
pub(crate) struct Ground<'a>(pub(crate) &'a TerrainGrid);

impl Ground<'_> {
    /// Ground points strictly between the ends of a link, as `(distance from
    /// its start, altitude plus Earth bulge)`.
    fn edges(&self, from: Vec3, to: Vec3) -> Result<Vec<(f64, f64)>> {
        if (to.x - from.x).hypot(to.y - from.y) <= 0.0 {
            return Ok(Vec::new());
        }
        let profile = self.0.profile_of_checked(from, to)?;
        let last = profile.elevations_m.len() - 1;
        let length = profile.spacing_m * last as f64;
        Ok((1..last)
            .map(|k| {
                let d = profile.spacing_m * k as f64;
                (d, profile.elevations_m[k] + earth_bulge_m(d, length))
            })
            .collect())
    }
}

/// Margin that keeps a ray end which lies on a wall from counting as a hit.
const EDGE: f64 = 1.0e-9;

/// Roof edges met by the straight segment, as `(distance from its start, roof
/// height)` with the horizontal length of the segment.
fn roof_edges(buildings: &[Building], from: Vec3, to: Vec3) -> (Vec<(f64, f64)>, f64) {
    let (p, q) = ([from.x, from.y], [to.x, to.y]);
    let length = (q[0] - p[0]).hypot(q[1] - p[1]);
    let mut edges = Vec::new();
    for building in buildings {
        // A footprint wholly to one side of the segment's box cannot meet it.
        let apart = |axis: usize| {
            let corners = building.footprint_enu_m.iter().map(|c| c[axis]);
            let (low, high) = (p[axis].min(q[axis]), p[axis].max(q[axis]));
            corners.clone().all(|v| v < low - 1.0e-6) || corners.clone().all(|v| v > high + 1.0e-6)
        };
        if apart(0) || apart(1) {
            continue;
        }
        for (a, b) in building.walls() {
            if let Some((t, u)) = crossing(p, q, a, b) {
                if t > EDGE && t < 1.0 - EDGE && (0.0..1.0).contains(&u) {
                    edges.push((t * length, building.height_m));
                }
            }
        }
    }
    (edges, length)
}

/// Obstacles of the straight segment: roof edges and ground points.
fn obstacle_edges(
    buildings: &[Building],
    ground: Option<&Ground>,
    from: Vec3,
    to: Vec3,
) -> Result<(Vec<(f64, f64)>, f64)> {
    let (mut edges, length) = roof_edges(buildings, from, to);
    if let Some(ground) = ground {
        for edge in &mut edges {
            edge.1 += earth_bulge_m(edge.0, length);
        }
        edges.extend(ground.edges(from, to)?);
    }
    Ok((edges, length))
}

/// Whether a building or the ground cuts the straight segment.
fn obstructed(
    buildings: &[Building],
    ground: Option<&Ground>,
    from: Vec3,
    to: Vec3,
) -> Result<bool> {
    let (edges, length) = obstacle_edges(buildings, ground, from, to)?;
    Ok(edges
        .iter()
        .any(|&(d, height)| from.z + (to.z - from.z) * d / length < height))
}

/// Single knife edge loss `J(v)` in dB (ITU-R P.526 eq. 31).
pub(crate) fn knife_edge_loss_db(v: f64) -> f64 {
    if v <= -0.78 {
        0.0
    } else {
        6.9 + 20.0 * (((v - 0.1).powi(2) + 1.0).sqrt() + v - 0.1).log10()
    }
}

/// Bullington diffraction loss in dB of ITU-R P.526 clause 4.5.1 for edges
/// `(distance, height)` between terminals at heights `tx` and `rx`.
fn bullington_loss_db(edges: &[(f64, f64)], length: f64, tx: f64, rx: f64, lambda: f64) -> f64 {
    if edges.is_empty() {
        return 0.0;
    }
    let chord = |d: f64| (tx * (length - d) + rx * d) / length;
    let parameter = |height: f64, d: f64| {
        (height - chord(d)) * (2.0 * length / (lambda * d * (length - d))).sqrt()
    };
    let slope_tx = edges
        .iter()
        .map(|&(d, h)| (h - tx) / d)
        .fold(f64::NEG_INFINITY, f64::max);
    let slope_direct = (rx - tx) / length;
    // A grazing edge belongs to the line of sight case, which also avoids an
    // undefined intersection of two parallel horizon rays.
    let v = if slope_tx <= slope_direct {
        // Line of sight: the edge with the largest diffraction parameter.
        edges
            .iter()
            .map(|&(d, h)| parameter(h, d))
            .fold(f64::NEG_INFINITY, f64::max)
    } else {
        // Obstructed: one equivalent edge where the two horizon rays meet.
        let slope_rx = edges
            .iter()
            .map(|&(d, h)| (h - rx) / (length - d))
            .fold(f64::NEG_INFINITY, f64::max);
        let d_b = (rx - tx + slope_rx * length) / (slope_tx + slope_rx);
        parameter(tx + slope_tx * d_b, d_b)
    };
    let edge_loss = knife_edge_loss_db(v);
    edge_loss + (1.0 - (-edge_loss / 6.0).exp()) * (10.0 + 0.02 * length / 1_000.0)
}

/// Whether a point is inside a building (below its roof, within its footprint).
pub(crate) fn inside_building(buildings: &[Building], point: Vec3) -> bool {
    buildings
        .iter()
        .any(|b| point.z < b.height_m && b.covers([point.x, point.y]))
}

/// Checks that neither terminal is inside a building.
fn check_terminals(buildings: &[Building], ground: Option<&Ground>, ends: [Vec3; 2]) -> Result<()> {
    for end in ends {
        if inside_building(buildings, end) {
            return Err(invalid("a terminal is inside a building"));
        }
        let floor = match ground {
            Some(ground) => ground.0.interpolate(end.x, end.y)?,
            None => 0.0,
        };
        // A millimetre of tolerance for the frame conversions.
        if end.z < floor - 1.0e-3 {
            return Err(invalid("a terminal is below the ground"));
        }
    }
    Ok(())
}

/// Reflected rays as `(length, complex amplitude relative to the direct ray)`.
fn wall_reflections(
    buildings: &[Building],
    ground: Option<&Ground>,
    from: Vec3,
    to: Vec3,
    frequency_hz: f64,
    polarization: Polarization,
) -> Result<Vec<(f64, Complex64)>> {
    let air = MaterialProperties {
        relative_permittivity: Complex64::new(1.0, 0.0),
        relative_permeability: 1.0,
        conductivity_s_per_m: 0.0,
        validity: ValidityLedger::default(),
    };
    let direct = from.distance(to);
    let (p, q) = ([from.x, from.y], [to.x, to.y]);
    let mut rays = Vec::new();
    for building in buildings {
        let wall_material = building.material.properties(frequency_hz)?;
        for (a, b) in building.walls() {
            let along = [b[0] - a[0], b[1] - a[1]];
            let norm = along[0].hypot(along[1]);
            let normal = [-along[1] / norm, along[0] / norm];
            let side =
                |point: [f64; 2]| (point[0] - a[0]) * normal[0] + (point[1] - a[1]) * normal[1];
            let (side_from, side_to) = (side(p), side(q));
            // A specular ray needs both terminals strictly on one side.
            if side_from * side_to <= 0.0 {
                continue;
            }
            let image = [
                p[0] - 2.0 * side_from * normal[0],
                p[1] - 2.0 * side_from * normal[1],
            ];
            let Some((t, u)) = crossing(image, q, a, b) else {
                continue;
            };
            if !(t > EDGE && t < 1.0 - EDGE && (0.0..=1.0).contains(&u)) {
                continue;
            }
            let point = Vec3 {
                x: a[0] + u * along[0],
                y: a[1] + u * along[1],
                z: from.z + (to.z - from.z) * t,
            };
            // The outer face only: the wall point must be on the building and
            // neither leg may pass through any building.
            if point.z > building.height_m
                || obstructed(buildings, ground, from, point)?
                || obstructed(buildings, ground, point, to)?
            {
                continue;
            }
            let horizontal = (q[0] - image[0]).hypot(q[1] - image[1]);
            let length = horizontal.hypot(to.z - from.z);
            let cos_incidence = (side(q) - side(image)).abs() / length;
            let incidence = cos_incidence.clamp(1.0e-9, 1.0).acos();
            let coefficient =
                fresnel_coefficients(frequency_hz, &air, &wall_material, incidence, polarization)?;
            rays.push((length, coefficient.reflection.scale(direct / length)));
        }
    }
    Ok(rays)
}

/// One-way loss relative to free space in dB of the link among `buildings`.
/// With a ground, `z` of both ends and the building heights are altitudes.
pub(crate) fn building_excess_loss_db(
    buildings: &[Building],
    ground: Option<&Ground>,
    from: Vec3,
    to: Vec3,
    frequency_hz: f64,
    polarization: Polarization,
    reflections: bool,
) -> Result<f64> {
    let lambda = wavelength_m(frequency_hz)?;
    check_terminals(buildings, ground, [from, to])?;
    let direct = from.distance(to);
    let (edges, length) = obstacle_edges(buildings, ground, from, to)?;
    let diffraction_db = if length > 0.0 {
        bullington_loss_db(&edges, length, from.z, to.z, lambda)
    } else {
        0.0
    };
    let phase = |length: f64| -std::f64::consts::TAU * (length - direct) / lambda;
    let mut field = Complex64::new(10.0_f64.powf(-diffraction_db / 20.0), 0.0);
    if reflections {
        for (path, amplitude) in
            wall_reflections(buildings, ground, from, to, frequency_hz, polarization)?
        {
            field = field + amplitude * Complex64::from_polar(1.0, phase(path));
        }
    }
    // The floor keeps a perfect cancellation finite.
    Ok(-10.0 * field.magnitude_squared().max(1.0e-12).log10())
}

/// Checks the building list of a scenario.
pub(crate) fn validate_buildings(buildings: &[Building]) -> Result<()> {
    if buildings.len() > MAX_BUILDINGS {
        return Err(invalid("at most 2000 buildings"));
    }
    buildings.iter().try_for_each(Building::validate)
}

/// Warnings for materials used outside the frequency range of their fit.
pub(crate) fn material_range_issues(
    buildings: &[Building],
    frequency_hz: f64,
) -> Vec<ValidityIssue> {
    let mut issues = Vec::new();
    for building in buildings {
        let (low, high) = building.material.frequency_range_hz();
        if frequency_hz < low || frequency_hz > high {
            let issue = ValidityIssue::warning(
                "propagation",
                format!(
                    "{:?} properties are extrapolated to {frequency_hz} Hz",
                    building.material
                ),
            );
            if !issues.contains(&issue) {
                issues.push(issue);
            }
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knife_edge_reference_values() {
        // Grazing incidence halves the field: 6 dB.
        assert!((knife_edge_loss_db(0.0) - 6.033).abs() < 0.001);
        assert_eq!(knife_edge_loss_db(-0.78), 0.0);
        // Large v tends to 12.953 + 20 lg v.
        let asymptote = 12.953 + 20.0 * 100.0_f64.log10();
        assert!((knife_edge_loss_db(100.0) - asymptote).abs() < 0.05);
    }

    #[test]
    fn bullington_of_one_edge_is_that_edge() {
        let (length, lambda): (f64, f64) = (1_000.0, 0.1);
        let v: f64 = (20.0 - 10.0) * (2.0 * length / (lambda * 400.0 * 600.0)).sqrt();
        let j = knife_edge_loss_db(v);
        let expected = j + (1.0 - (-j / 6.0).exp()) * 10.02;
        let loss = bullington_loss_db(&[(400.0, 20.0)], length, 10.0, 10.0, lambda);
        assert!((loss - expected).abs() < 1.0e-9);
    }
}
