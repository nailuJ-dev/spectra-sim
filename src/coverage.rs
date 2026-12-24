//! Coverage maps: the link budget of every emitter at the points of a grid.
//!
//! Each point is computed as a single link to a copy of a template receiver, so
//! a map value equals the isolated link budget at that position.

use serde::{Deserialize, Serialize};

use crate::buildings::inside_building;
use crate::export::enu_to_geo;
use crate::scene::{band_overlap, budget};
use crate::{
    db_to_linear, linear_to_db, thermal_noise_dbm, PropagationModel, Result, Scenario, SimError,
    Vec3,
};

const MAX_EVALUATIONS: usize = 200_000;

/// Grid of receiver positions in the East-North plane.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageSpec {
    /// Receiver whose antenna, orientation, noise figure and sample rate are
    /// used at every point.
    pub receiver_id: String,
    /// East coordinate of the western column of points.
    pub west_m: f64,
    /// North coordinate of the southern row of points.
    pub south_m: f64,
    pub spacing_m: f64,
    pub columns: usize,
    pub rows: usize,
    /// Antenna height above the terrain grid, or above `z = 0` without one.
    pub height_m: f64,
}

/// Best server at one point.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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

/// A computed map, row by row from the south, each row from the west. A point
/// within 1 m of an emitter, or inside a building, has no value.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageMap {
    pub columns: usize,
    pub rows: usize,
    pub points: Vec<Option<CoveragePoint>>,
}

fn invalid(message: &str) -> SimError {
    SimError::InvalidArgument(format!("coverage: {message}"))
}

impl CoverageSpec {
    pub(crate) fn validate(&self, scenario: &Scenario) -> Result<()> {
        scenario.receiver(&self.receiver_id)?;
        if scenario.emitters.is_empty() {
            return Err(invalid("at least one emitter is needed"));
        }
        if !(self.west_m.is_finite() && self.south_m.is_finite() && self.height_m.is_finite()) {
            return Err(SimError::NonFinite);
        }
        if !(self.spacing_m.is_finite() && self.spacing_m > 0.0) {
            return Err(invalid("spacing_m must be positive"));
        }
        let cells = self.columns.saturating_mul(self.rows);
        if cells == 0 || cells.saturating_mul(scenario.emitters.len()) > MAX_EVALUATIONS {
            return Err(invalid("columns x rows x emitters must be 1 to 200000"));
        }
        if matches!(scenario.propagation, PropagationModel::Rician { .. }) {
            return Err(invalid(
                "a map needs a deterministic propagation model, not random fading",
            ));
        }
        Ok(())
    }

    /// Position of a point; `z` puts the antenna `height_m` above the ground.
    fn position(&self, scenario: &Scenario, column: usize, row: usize) -> Result<Vec3> {
        let mut position = Vec3 {
            x: self.west_m + column as f64 * self.spacing_m,
            y: self.south_m + row as f64 * self.spacing_m,
            z: self.height_m,
        };
        if let Some(terrain) = &scenario.terrain {
            let altitude_m = terrain.elevation_m(position.x, position.y)? + self.height_m;
            // The East-North plane leaves the curved Earth, so correct z by the
            // height error it gives.
            position.z = altitude_m - scenario.origin.altitude_m;
            position.z += altitude_m - enu_to_geo(&scenario.origin, position)?.altitude_m;
        }
        Ok(position)
    }
}

/// Computes the `coverage` block of a scenario.
pub fn run_coverage(scenario: &Scenario) -> Result<CoverageMap> {
    scenario.validate()?;
    let spec = scenario
        .coverage
        .as_ref()
        .ok_or_else(|| invalid("the scenario has no coverage block"))?;
    let mut receiver = scenario.receiver(&spec.receiver_id)?.clone();
    let mut points = Vec::with_capacity(spec.columns * spec.rows);
    for row in 0..spec.rows {
        for column in 0..spec.columns {
            let position = spec.position(scenario, column, row)?;
            if scenario
                .emitters
                .iter()
                .any(|e| e.state.position_enu_m.sub_vec(position).norm() < 1.0)
                // Indoor reception is not modelled.
                || (matches!(scenario.propagation, PropagationModel::Buildings { .. })
                    && inside_building(&scenario.buildings, position))
            {
                points.push(None);
                continue;
            }
            receiver.state.position_enu_m = position;
            let powers = scenario
                .emitters
                .iter()
                .enumerate()
                .map(|(i, e)| Ok(budget(scenario, e, &receiver, i, 0)?.received_power_dbm))
                .collect::<Result<Vec<_>>>()?;
            let (best, power_dbm) = powers
                .iter()
                .copied()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .ok_or_else(|| invalid("at least one emitter is needed"))?;
            let wanted = &scenario.emitters[best];
            let bandwidth_hz = wanted.bandwidth_hz.min(receiver.sample_rate_hz);
            let noise_dbm = thermal_noise_dbm(
                bandwidth_hz,
                scenario.environment.temperature_k,
                receiver.noise_figure_db,
            )?;
            let interference_mw: f64 = scenario
                .emitters
                .iter()
                .zip(&powers)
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
            points.push(Some(CoveragePoint {
                position_enu_m: position,
                latitude_deg: geo.latitude_deg,
                longitude_deg: geo.longitude_deg,
                best_emitter_id: wanted.id.clone(),
                received_power_dbm: power_dbm,
                snr_db: power_dbm - noise_dbm,
                sinr_db: power_dbm - linear_to_db(db_to_linear(noise_dbm) + interference_mw),
            }));
        }
    }
    Ok(CoverageMap {
        columns: spec.columns,
        rows: spec.rows,
        points,
    })
}
