//! Coverage maps: link budgets over a grid, at one or several heights.
//!
//! Emission coverage moves a copy of a template receiver over the grid and
//! reports the best server. Reception coverage keeps the receiver fixed and
//! moves one emitter over the grid. Every value equals the isolated link budget
//! at that position.

use serde::{Deserialize, Serialize};

use crate::export::enu_to_geo;
use crate::scene::{band_overlap, budget};
use crate::{
    db_to_linear, linear_to_db, thermal_noise_dbm, Building, Emitter, PropagationModel, Receiver,
    Result, Scenario, SimError, Vec3,
};

const MAX_EVALUATIONS: usize = 200_000;
const MAX_UPPER_HEIGHTS: usize = 15;

/// Grid of receiver positions in the East-North plane.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct CoverageSpec {
    /// Emission coverage: receiver whose antenna, orientation, noise figure
    /// and sample rate are used at every point. Reception coverage: the fixed
    /// receiver.
    pub receiver_id: String,
    /// When set, the map is the reception coverage of `receiver_id`: this
    /// emitter is moved over the grid, the others stay where they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emitter_id: Option<String>,
    /// East coordinate of the western column of points.
    pub west_m: f64,
    /// North coordinate of the southern row of points.
    pub south_m: f64,
    pub spacing_m: f64,
    pub columns: usize,
    pub rows: usize,
    /// Antenna height above the terrain grid, or above `z = 0` without one.
    pub height_m: f64,
    /// Further heights, increasing and above `height_m`, for a volume.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upper_heights_m: Vec<f64>,
}

/// Best server at one point.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct CoveragePoint {
    pub position_enu_m: Vec3,
    pub latitude_deg: f64,
    pub longitude_deg: f64,
    /// Emitter received with the highest power.
    pub best_emitter_id: String,
    pub received_power_dbm: f64,
    /// Against thermal noise in the occupied bandwidth.
    pub snr_db: f64,
    /// Against thermal noise plus the in-band power of the other emitters.
    pub sinr_db: f64,
}

/// A computed map: one layer per height, each row by row from the south, each
/// row from the west. A point within 1 m of the other end of the link, or
/// inside a building, has no value.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct CoverageMap {
    pub columns: usize,
    pub rows: usize,
    pub heights_m: Vec<f64>,
    pub points: Vec<Option<CoveragePoint>>,
}

impl CoverageMap {
    /// Points of one height, `None` past the last one.
    pub fn layer(&self, index: usize) -> Option<&[Option<CoveragePoint>]> {
        let size = self.columns * self.rows;
        (index < self.heights_m.len())
            .then(|| self.points.get(index * size..(index + 1) * size))
            .flatten()
    }
}

fn invalid(message: &str) -> SimError {
    SimError::InvalidArgument(format!("coverage: {message}"))
}

impl CoverageSpec {
    /// Antenna heights of the layers, increasing.
    pub fn heights_m(&self) -> Vec<f64> {
        let mut heights = vec![self.height_m];
        heights.extend_from_slice(&self.upper_heights_m);
        heights
    }

    pub(crate) fn validate(&self, scenario: &Scenario) -> Result<()> {
        scenario.receiver(&self.receiver_id)?;
        if let Some(id) = &self.emitter_id {
            scenario.emitter(id)?;
        }
        if scenario.emitters.is_empty() {
            return Err(invalid("at least one emitter is needed"));
        }
        let heights = self.heights_m();
        if !(self.west_m.is_finite()
            && self.south_m.is_finite()
            && heights.iter().all(|h| h.is_finite()))
        {
            return Err(SimError::NonFinite);
        }
        if self.upper_heights_m.len() > MAX_UPPER_HEIGHTS
            || heights.windows(2).any(|h| h[1] <= h[0])
        {
            return Err(invalid(
                "upper_heights_m must hold at most 15 increasing values above height_m",
            ));
        }
        if !(self.spacing_m.is_finite() && self.spacing_m > 0.0) {
            return Err(invalid("spacing_m must be positive"));
        }
        let cells = self.columns.saturating_mul(self.rows);
        let evaluations = cells
            .saturating_mul(heights.len())
            .saturating_mul(scenario.emitters.len());
        if cells == 0 || evaluations > MAX_EVALUATIONS {
            return Err(invalid(
                "columns x rows x heights x emitters must be 1 to 200000",
            ));
        }
        if matches!(scenario.propagation, PropagationModel::Rician { .. }) {
            return Err(invalid(
                "a map needs a deterministic propagation model, not random fading",
            ));
        }
        Ok(())
    }

    /// Position of a point; `z` puts the antenna `height_m` above the ground.
    fn position(
        &self,
        scenario: &Scenario,
        column: usize,
        row: usize,
        height_m: f64,
    ) -> Result<Vec3> {
        let mut position = Vec3 {
            x: self.west_m + column as f64 * self.spacing_m,
            y: self.south_m + row as f64 * self.spacing_m,
            z: height_m,
        };
        if let Some(terrain) = &scenario.terrain {
            let altitude_m = terrain.elevation_m(position.x, position.y)? + height_m;
            // The East-North plane leaves the curved Earth, so correct z by the
            // height error it gives.
            position.z = altitude_m - scenario.origin.altitude_m;
            position.z += altitude_m - enu_to_geo(&scenario.origin, position)?.altitude_m;
        }
        Ok(position)
    }
}

/// Whether the map has no value at a position whose link starts or ends at
/// `other`.
fn hidden(
    scenario: &Scenario,
    buildings: &[Building],
    position: Vec3,
    other: Vec3,
) -> Result<bool> {
    Ok(other.sub_vec(position).norm() < 1.0
        // Indoor reception is not modelled.
        || (matches!(scenario.propagation, PropagationModel::Buildings { .. })
            && scenario.indoors(buildings, position)?))
}

/// Power received at the point from the best emitter, and the point values.
fn point(
    scenario: &Scenario,
    receiver: &Receiver,
    position: Vec3,
    best: usize,
    powers: &[f64],
) -> Result<CoveragePoint> {
    let wanted = &scenario.emitters[best];
    let power_dbm = powers[best];
    let bandwidth_hz = wanted.bandwidth_hz.min(receiver.sample_rate_hz);
    let noise_dbm = thermal_noise_dbm(
        bandwidth_hz,
        scenario.environment.temperature_k,
        receiver.noise_figure_db,
    )?;
    let interference_mw: f64 = scenario
        .emitters
        .iter()
        .zip(powers)
        .enumerate()
        .filter(|(k, _)| *k != best)
        .map(|(_, (other, power))| {
            db_to_linear(*power)
                * band_overlap(
                    (wanted.center_frequency_hz, bandwidth_hz),
                    (other.center_frequency_hz, other.bandwidth_hz),
                )
        })
        .sum();
    let geo = enu_to_geo(&scenario.origin, position)?;
    Ok(CoveragePoint {
        position_enu_m: position,
        latitude_deg: geo.latitude_deg,
        longitude_deg: geo.longitude_deg,
        best_emitter_id: wanted.id.clone(),
        received_power_dbm: power_dbm,
        snr_db: power_dbm - noise_dbm,
        sinr_db: power_dbm - linear_to_db(db_to_linear(noise_dbm) + interference_mw),
    })
}

/// Computes the `coverage` block of a scenario.
pub fn run_coverage(scenario: &Scenario) -> Result<CoverageMap> {
    scenario.validate()?;
    let spec = scenario
        .coverage
        .as_ref()
        .ok_or_else(|| invalid("the scenario has no coverage block"))?;
    let mut receiver = scenario.receiver(&spec.receiver_id)?.clone();
    let link = |emitter: &Emitter, receiver: &Receiver, i: usize| -> Result<f64> {
        Ok(budget(scenario, emitter, receiver, i, 0)?.received_power_dbm)
    };
    // Reception: the moved emitter, and the power of every emitter at rest.
    let mut moved = match &spec.emitter_id {
        Some(id) => {
            let index = scenario.emitters.iter().position(|e| &e.id == id);
            let index = index.ok_or_else(|| invalid("unknown emitter_id"))?;
            let at_rest = scenario
                .emitters
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    if i == index {
                        Ok(0.0)
                    } else {
                        link(e, &receiver, i)
                    }
                })
                .collect::<Result<Vec<_>>>()?;
            Some((index, scenario.emitters[index].clone(), at_rest))
        }
        None => None,
    };
    let buildings = match &scenario.terrain {
        Some(terrain) => scenario.buildings_on(terrain)?,
        None => scenario.buildings.clone(),
    };
    let heights_m = spec.heights_m();
    let mut points = Vec::with_capacity(spec.columns * spec.rows * heights_m.len());
    for &height_m in &heights_m {
        for row in 0..spec.rows {
            for column in 0..spec.columns {
                let position = spec.position(scenario, column, row, height_m)?;
                points.push(match &mut moved {
                    Some((index, emitter, powers)) => {
                        if hidden(
                            scenario,
                            &buildings,
                            position,
                            receiver.state.position_enu_m,
                        )? {
                            None
                        } else {
                            emitter.state.position_enu_m = position;
                            powers[*index] = link(emitter, &receiver, *index)?;
                            Some(point(scenario, &receiver, position, *index, powers)?)
                        }
                    }
                    None => {
                        let mut skip = false;
                        for e in &scenario.emitters {
                            skip |= hidden(scenario, &buildings, position, e.state.position_enu_m)?;
                        }
                        if skip {
                            None
                        } else {
                            receiver.state.position_enu_m = position;
                            let powers = scenario
                                .emitters
                                .iter()
                                .enumerate()
                                .map(|(i, e)| link(e, &receiver, i))
                                .collect::<Result<Vec<_>>>()?;
                            let best = powers
                                .iter()
                                .enumerate()
                                .max_by(|a, b| a.1.total_cmp(b.1))
                                .map(|(i, _)| i)
                                .ok_or_else(|| invalid("at least one emitter is needed"))?;
                            Some(point(scenario, &receiver, position, best, &powers)?)
                        }
                    }
                });
            }
        }
    }
    Ok(CoverageMap {
        columns: spec.columns,
        rows: spec.rows,
        heights_m,
        points,
    })
}
