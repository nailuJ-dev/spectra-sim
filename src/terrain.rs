//! Terrain under a scenario and the Irregular Terrain Model on its links.

use serde::{Deserialize, Serialize};

use crate::buildings::{building_excess_loss_db, inside_building, material_range_issues, Ground};
use crate::validity::ValidityIssue;
use crate::{
    enu_to_geo, itm_point_to_point, Building, ItmLink, ItmPolarization, ItmPrediction,
    ItmStatistics, Polarization, PropagationModel, Result, Scenario, SimError, TerrainProfile,
    Vec3,
};

/// Largest accepted grid, 2000 by 2000 posts.
const MAX_TERRAIN_POSTS: usize = 4_000_000;

/// Ground heights on a regular grid in the local East-North plane.
///
/// Heights use the same vertical datum as `Origin::altitude_m`. Rows run from
/// south to north and each row from west to east.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainGrid {
    /// East coordinate of the south-west post.
    pub west_m: f64,
    /// North coordinate of the south-west post.
    pub south_m: f64,
    /// Distance between neighbouring posts, East and North.
    pub spacing_m: f64,
    pub columns: usize,
    pub rows: usize,
    pub elevations_m: Vec<f64>,
}

fn invalid(message: &str) -> SimError {
    SimError::InvalidArgument(format!("terrain: {message}"))
}

impl TerrainGrid {
    pub fn validate(&self) -> Result<()> {
        if !(self.west_m.is_finite() && self.south_m.is_finite()) {
            return Err(SimError::NonFinite);
        }
        if !(self.spacing_m.is_finite() && self.spacing_m > 0.0) {
            return Err(invalid("spacing_m must be positive"));
        }
        if self.columns < 2 || self.rows < 2 {
            return Err(invalid("at least 2 columns and 2 rows are needed"));
        }
        let posts = self.columns.checked_mul(self.rows);
        if posts.is_none_or(|n| n > MAX_TERRAIN_POSTS) {
            return Err(invalid("the grid is limited to 4000000 posts"));
        }
        if posts != Some(self.elevations_m.len()) {
            return Err(invalid("elevations_m must hold columns x rows values"));
        }
        if self.elevations_m.iter().any(|h| !h.is_finite()) {
            return Err(SimError::NonFinite);
        }
        Ok(())
    }

    /// Ground height at a point, by bilinear interpolation between posts.
    pub fn elevation_m(&self, east_m: f64, north_m: f64) -> Result<f64> {
        self.validate()?;
        self.interpolate(east_m, north_m)
    }

    pub(crate) fn interpolate(&self, east_m: f64, north_m: f64) -> Result<f64> {
        let x = (east_m - self.west_m) / self.spacing_m;
        let y = (north_m - self.south_m) / self.spacing_m;
        let inside = |v: f64, posts: usize| (0.0..=(posts - 1) as f64).contains(&v);
        if !(inside(x, self.columns) && inside(y, self.rows)) {
            return Err(invalid("a link leaves the terrain grid"));
        }
        // The last cell also covers its upper edge.
        let i = (x as usize).min(self.columns - 2);
        let j = (y as usize).min(self.rows - 2);
        let (fx, fy) = (x - i as f64, y - j as f64);
        let at = |i: usize, j: usize| self.elevations_m[j * self.columns + i];
        let south = at(i, j) * (1.0 - fx) + at(i + 1, j) * fx;
        let north = at(i, j + 1) * (1.0 - fx) + at(i + 1, j + 1) * fx;
        Ok(south * (1.0 - fy) + north * fy)
    }

    /// Ground profile under the straight line from one point to another,
    /// sampled at most `spacing_m` apart.
    pub fn profile(&self, from_enu_m: Vec3, to_enu_m: Vec3) -> Result<TerrainProfile> {
        self.validate()?;
        from_enu_m.validate()?;
        to_enu_m.validate()?;
        self.profile_of_checked(from_enu_m, to_enu_m)
    }

    /// [`TerrainGrid::profile`] for a grid and ends already validated, without
    /// going through every post again on each link.
    pub(crate) fn profile_of_checked(
        &self,
        from_enu_m: Vec3,
        to_enu_m: Vec3,
    ) -> Result<TerrainProfile> {
        let (east, north) = (to_enu_m.x - from_enu_m.x, to_enu_m.y - from_enu_m.y);
        let distance = east.hypot(north);
        if distance <= 0.0 {
            return Err(invalid("the two ends of a link share the same position"));
        }
        // ITM needs at least 3 points.
        let intervals = (distance / self.spacing_m).ceil().clamp(2.0, 100_000.0) as usize;
        let elevations_m = (0..=intervals)
            .map(|k| {
                let t = k as f64 / intervals as f64;
                self.interpolate(from_enu_m.x + t * east, from_enu_m.y + t * north)
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(TerrainProfile {
            spacing_m: distance / intervals as f64,
            elevations_m,
        })
    }
}

impl Scenario {
    /// Irregular Terrain Model prediction for one link of a scenario that
    /// selects the `itm` propagation model, `None` for the other models.
    ///
    /// Antenna heights above ground are the geodetic heights of the two ENU
    /// positions minus the terrain below them.
    pub fn itm_link(
        &self,
        from_enu_m: Vec3,
        to_enu_m: Vec3,
        frequency_hz: f64,
    ) -> Result<Option<ItmPrediction>> {
        let PropagationModel::Itm {
            polarization,
            climate,
            surface_refractivity,
            ground_permittivity,
            ground_conductivity_s_per_m,
            variability_mode,
            time_percent,
            location_percent,
            situation_percent,
        } = self.propagation
        else {
            return Ok(None);
        };
        let terrain = self
            .terrain
            .as_ref()
            .ok_or_else(|| invalid("the itm model needs a terrain grid"))?;
        let profile = terrain.profile(from_enu_m, to_enu_m)?;
        let height = |p: Vec3, ground: Option<&f64>| -> Result<f64> {
            let ground = ground.ok_or_else(|| invalid("empty profile"))?;
            Ok(enu_to_geo(&self.origin, p)?.altitude_m - ground)
        };
        let link = ItmLink {
            tx_height_m: height(from_enu_m, profile.elevations_m.first())?,
            rx_height_m: height(to_enu_m, profile.elevations_m.last())?,
            frequency_hz,
            polarization,
            climate,
            surface_refractivity,
            ground_permittivity,
            ground_conductivity_s_per_m,
        };
        let statistics = ItmStatistics {
            mode: variability_mode,
            eliminate_location_variability: false,
            eliminate_situation_variability: false,
            time_percent,
            location_percent,
            situation_percent,
        };
        itm_point_to_point(&profile, &link, &statistics).map(Some)
    }

    /// The buildings with `height_m` turned into roof altitudes: the mean
    /// ground altitude below the footprint corners plus the height.
    pub(crate) fn buildings_on(&self, terrain: &TerrainGrid) -> Result<Vec<Building>> {
        self.buildings
            .iter()
            .map(|building| {
                let mut lifted = building.clone();
                let mut ground_m = 0.0;
                for &[east, north] in &building.footprint_enu_m {
                    ground_m += terrain.interpolate(east, north)?;
                }
                lifted.height_m += ground_m / building.footprint_enu_m.len() as f64;
                Ok(lifted)
            })
            .collect()
    }

    /// `position` with `z` replaced by its altitude.
    fn with_altitude(&self, position: Vec3) -> Result<Vec3> {
        Ok(Vec3 {
            z: enu_to_geo(&self.origin, position)?.altitude_m,
            ..position
        })
    }

    /// Whether a position is below the roof of the building it stands in, for
    /// `buildings` as returned by [`Scenario::buildings_on`] or, without
    /// terrain, as written in the scenario.
    pub(crate) fn indoors(&self, buildings: &[Building], position: Vec3) -> Result<bool> {
        let position = match self.terrain {
            Some(_) => self.with_altitude(position)?,
            None => position,
        };
        Ok(inside_building(buildings, position))
    }

    /// Propagation model to apply to one link. The `itm` model becomes the
    /// loss it predicts, relative to free space, over the terrain of this link;
    /// the other models are returned unchanged.
    pub fn link_propagation(
        &self,
        from_enu_m: Vec3,
        to_enu_m: Vec3,
        frequency_hz: f64,
    ) -> Result<PropagationModel> {
        if let PropagationModel::Buildings {
            polarization,
            reflections,
        } = self.propagation
        {
            // Walls are vertical: a vertical field is perpendicular to the
            // horizontal plane of incidence.
            let polarization = match polarization {
                ItmPolarization::Vertical => Polarization::Te,
                ItmPolarization::Horizontal => Polarization::Tm,
            };
            let loss = |buildings: &[Building], ground: Option<&Ground>, from, to| {
                building_excess_loss_db(
                    buildings,
                    ground,
                    from,
                    to,
                    frequency_hz,
                    polarization,
                    reflections,
                )
            };
            let excess_loss_db = match &self.terrain {
                Some(terrain) => loss(
                    &self.buildings_on(terrain)?,
                    Some(&Ground(terrain)),
                    self.with_altitude(from_enu_m)?,
                    self.with_altitude(to_enu_m)?,
                )?,
                None => loss(&self.buildings, None, from_enu_m, to_enu_m)?,
            };
            return Ok(PropagationModel::FixedExcess { excess_loss_db });
        }
        Ok(match self.itm_link(from_enu_m, to_enu_m, frequency_hz)? {
            Some(prediction) => PropagationModel::FixedExcess {
                excess_loss_db: prediction.basic_transmission_loss_db
                    - prediction.free_space_loss_db,
            },
            None => self.propagation,
        })
    }

    /// ITM warnings and failures of the links used by the jobs.
    pub(crate) fn terrain_link_issues(&self) -> Vec<ValidityIssue> {
        let mut links = Vec::new();
        if let Some(job) = &self.sigint_job {
            if let (Ok(emitter), Ok(receiver)) = (
                self.emitter(&job.emitter_id),
                self.receiver(&job.receiver_id),
            ) {
                links.push((
                    emitter.state.position_enu_m,
                    receiver.state.position_enu_m,
                    emitter.center_frequency_hz,
                ));
            }
        }
        if let Some(job) = &self.cuas_job {
            if let (Ok(sensor), Ok(target)) =
                (self.receiver(&job.sensor_id), self.target(&job.target_id))
            {
                let ends = (sensor.state.position_enu_m, target.state.position_enu_m);
                links.push((ends.0, ends.1, job.radar.carrier_frequency_hz));
                if let Some(isac) = &job.isac {
                    links.push((ends.0, ends.1, isac.carrier_frequency_hz));
                }
                if let Some(frequency_hz) = target.rf_center_frequency_hz {
                    links.push((ends.1, ends.0, frequency_hz));
                }
            }
        }
        let mut issues = Vec::new();
        for (from, to, frequency_hz) in links {
            if matches!(self.propagation, PropagationModel::Buildings { .. }) {
                let mut found = material_range_issues(&self.buildings, frequency_hz);
                if let Err(error) = self.link_propagation(from, to, frequency_hz) {
                    found.push(ValidityIssue::invalid("propagation", error.to_string()));
                }
                for issue in found {
                    if !issues.contains(&issue) {
                        issues.push(issue);
                    }
                }
                continue;
            }
            match self.itm_link(from, to, frequency_hz) {
                Ok(Some(prediction)) => {
                    for warning in prediction.warnings {
                        let issue = ValidityIssue::warning(
                            "propagation",
                            format!("ITM warning at {frequency_hz} Hz: {warning:?}"),
                        );
                        // Radar and ISAC often share one link.
                        if !issues.contains(&issue) {
                            issues.push(issue);
                        }
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    issues.push(ValidityIssue::invalid("propagation", error.to_string()));
                }
            }
        }
        issues
    }
}
