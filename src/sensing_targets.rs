//! Radar cross-section of sensing targets, after 3GPP TR 38.901 V19, clause
//! 7.9.2 (single scattering point models).
//!
//! The RCS is `sigma_M * sigma_D * sigma_S`: a mean value, an aspect
//! dependent part and a log-normal fluctuation of unit linear mean. Directions
//! are expressed in the target body frame of the standard: `x` forward, `y`
//! left, `z` up, with the zenith angle measured from `+z` and the azimuth from
//! `+x` towards `+y`. Both directions point away from the target; a monostatic
//! radar passes the same one twice.

use crate::space::body_axes;
use crate::{DeterministicRng, KinematicState, Result, SimError, Vec3};

/// Target types and RCS models of the standard that use one scattering point.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SensingTargetModel {
    /// Small UAV (0.3 m x 0.4 m x 0.2 m), aspect independent.
    UavSmall,
    /// Large UAV (1.6 m x 1.5 m x 0.7 m), aspect dependent.
    UavLarge,
    /// Adult human, aspect independent (RCS model 1).
    Human,
    /// Adult human, aspect dependent (RCS model 2).
    HumanDirectional,
    /// Passenger vehicle, single scattering point.
    Vehicle,
    /// Automated guided vehicle, single scattering point.
    Agv,
}

/// One row of Tables 7.9.2.1-2 to 7.9.2.1-7. Angles are in degrees.
struct Lobe {
    /// `(center, 3 dB width)` in azimuth; `None` for roof and bottom lobes.
    azimuth: Option<(f64, f64)>,
    theta_center: f64,
    theta_3db: f64,
    g_max_dbsm: f64,
    sigma_max_db: f64,
    theta_range: (f64, f64),
    /// `(start, width)` in azimuth.
    phi_range: (f64, f64),
}

#[allow(clippy::too_many_arguments)]
const fn side(
    center: f64,
    width: f64,
    theta_center: f64,
    theta_3db: f64,
    g_max_dbsm: f64,
    sigma_max_db: f64,
    theta_range: (f64, f64),
    phi_range: (f64, f64),
) -> Lobe {
    Lobe {
        azimuth: Some((center, width)),
        theta_center,
        theta_3db,
        g_max_dbsm,
        sigma_max_db,
        theta_range,
        phi_range,
    }
}

const fn cap(
    theta_center: f64,
    theta_3db: f64,
    g_max_dbsm: f64,
    sigma_max_db: f64,
    theta_range: (f64, f64),
) -> Lobe {
    Lobe {
        azimuth: None,
        theta_center,
        theta_3db,
        g_max_dbsm,
        sigma_max_db,
        theta_range,
        phi_range: (0.0, 360.0),
    }
}

const FRONT: (f64, f64) = (-45.0, 90.0);
const LEFT: (f64, f64) = (45.0, 90.0);
const BACK: (f64, f64) = (135.0, 90.0);
const RIGHT: (f64, f64) = (225.0, 90.0);

/// Table 7.9.2.1-2.
#[rustfmt::skip]
const UAV_LARGE: &[Lobe] = &[
    side(90.0, 7.13, 90.0, 8.68, 7.43, 14.30, (45.0, 135.0), LEFT),
    side(180.0, 10.09, 90.0, 11.43, 3.99, 10.86, (45.0, 135.0), BACK),
    side(270.0, 7.13, 90.0, 8.68, 7.43, 14.30, (45.0, 135.0), RIGHT),
    side(0.0, 14.19, 90.0, 16.53, 1.02, 7.89, (45.0, 135.0), FRONT),
    cap(180.0, 4.93, 13.55, 20.42, (135.0, 180.0)),
    cap(0.0, 4.93, 13.55, 20.42, (0.0, 45.0)),
];

/// Table 7.9.2.1-3.
#[rustfmt::skip]
const HUMAN: &[Lobe] = &[
    side(0.0, 216.65, 90.0, 55.7, 2.14, 7.7, (0.0, 180.0), (-90.0, 180.0)),
    side(180.0, 216.65, 90.0, 55.7, 2.14, 7.7, (0.0, 180.0), (90.0, 180.0)),
];

/// Table 7.9.2.1-4.
#[rustfmt::skip]
const VEHICLE: &[Lobe] = &[
    side(90.0, 26.90, 79.70, 44.42, 20.75, 13.68, (30.0, 180.0), LEFT),
    side(180.0, 36.32, 79.65, 36.73, 14.56, 7.50, (30.0, 180.0), BACK),
    side(270.0, 26.90, 79.70, 44.42, 20.75, 13.68, (30.0, 180.0), RIGHT),
    side(0.0, 40.54, 71.75, 29.13, 15.52, 8.45, (30.0, 180.0), FRONT),
    cap(0.0, 18.13, 21.26, 14.19, (0.0, 30.0)),
];

/// Table 7.9.2.1-6.
#[rustfmt::skip]
const AGV: &[Lobe] = &[
    side(0.0, 13.68, 90.0, 13.68, 13.02, 23.29, (30.0, 180.0), FRONT),
    side(90.0, 15.53, 75.0, 20.03, 7.33, 17.60, (30.0, 180.0), LEFT),
    side(180.0, 12.49, 90.0, 11.89, 11.01, 21.28, (30.0, 180.0), BACK),
    side(270.0, 15.53, 75.0, 20.03, 7.33, 17.60, (30.0, 180.0), RIGHT),
    cap(0.0, 11.44, 11.79, 22.06, (0.0, 30.0)),
];

struct Parameters {
    /// Empty for the aspect independent model.
    lobes: &'static [Lobe],
    /// `k1` and `k2` of eq. 7.9.2-3.
    k: (f64, f64),
    sigma_m_dbsm: f64,
    sigma_s_std_db: f64,
}

fn wrap_360(angle_deg: f64) -> f64 {
    angle_deg.rem_euclid(360.0)
}

fn wrap_180(angle_deg: f64) -> f64 {
    wrap_360(angle_deg + 180.0) - 180.0
}

impl Lobe {
    fn covers(&self, theta: f64, phi: f64) -> bool {
        let (low, high) = self.theta_range;
        // The last zenith range includes its upper end.
        let in_theta = theta >= low && (theta < high || high >= 180.0);
        let (start, width) = self.phi_range;
        in_theta && (width >= 360.0 || wrap_360(phi - start) < width)
    }

    /// `10 lg(sigma_M sigma_D)` for a monostatic aspect `(theta, phi)`.
    fn value_dbsm(&self, theta: f64, phi: f64) -> f64 {
        let vertical =
            (12.0 * ((theta - self.theta_center) / self.theta_3db).powi(2)).min(self.sigma_max_db);
        let horizontal = self.azimuth.map_or(0.0, |(center, width)| {
            (12.0 * (wrap_180(phi - center) / width).powi(2)).min(self.sigma_max_db)
        });
        self.g_max_dbsm - (vertical + horizontal).min(self.sigma_max_db)
    }
}

impl SensingTargetModel {
    fn parameters(self) -> Parameters {
        let (lobes, k, sigma_m_dbsm, sigma_s_std_db): (&[Lobe], _, _, _) = match self {
            // Table 7.9.2.1-1.
            Self::UavSmall => (&[], (0.0, 0.0), -12.81, 3.74),
            Self::Human => (&[], (0.0, 0.0), -1.37, 3.94),
            Self::UavLarge => (UAV_LARGE, (6.05, 1.33), -5.85, 2.50),
            Self::HumanDirectional => (HUMAN, (0.5714, 0.1), -1.37, 3.94),
            Self::Vehicle => (VEHICLE, (6.0, 1.65), 11.25, 3.41),
            Self::Agv => (AGV, (12.0, 1.45), -4.25, 2.51),
        };
        Parameters {
            lobes,
            k,
            sigma_m_dbsm,
            sigma_s_std_db,
        }
    }

    /// `10 lg(sigma_M sigma_D)` in dBsm for the directions from the target to
    /// the transmitter and to the receiver, in the target body frame.
    pub fn mean_rcs_dbsm(self, to_transmitter: Vec3, to_receiver: Vec3) -> Result<f64> {
        let to_tx = to_transmitter.normalized()?;
        let to_rx = to_receiver.normalized()?;
        // atan2 keeps its accuracy near the monostatic peak.
        let beta = to_tx.cross(to_rx).norm().atan2(to_tx.dot(to_rx));
        let parameters = self.parameters();
        if parameters.lobes.is_empty() {
            // Eq. 7.9.2-2.
            return Ok(parameters.sigma_m_dbsm - 3.0 * (0.5 * beta).sin());
        }

        // The bisector selects the lobe. It vanishes in forward scattering,
        // where the floor governs and any direction will do.
        let bisector = to_tx.add_vec(to_rx);
        let bisector = if bisector.norm() > 1.0e-12 {
            bisector.normalized()?
        } else {
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            }
        };
        let theta = bisector.z.clamp(-1.0, 1.0).acos().to_degrees();
        let phi = bisector.y.atan2(bisector.x).to_degrees();
        let lobe = parameters
            .lobes
            .iter()
            .rev()
            .find(|lobe| lobe.covers(theta, phi))
            .ok_or_else(|| SimError::InvalidArgument("no RCS lobe for this aspect".into()))?;

        // Eq. 7.9.2-3.
        let (k1, k2) = parameters.k;
        let bistatic =
            -k1 * (0.5 * k2 * beta).sin() + 5.0 * (0.5 * beta).cos().max(1.0e-12).log10();
        Ok((lobe.value_dbsm(theta, phi) + bistatic).max(lobe.g_max_dbsm - lobe.sigma_max_db))
    }

    /// Standard deviation of `10 lg(sigma_S)` in dB.
    pub fn fluctuation_std_db(self) -> f64 {
        self.parameters().sigma_s_std_db
    }

    /// Draws `10 lg(sigma_S)`: Gaussian with the mean that gives `sigma_S` a
    /// unit linear mean (eq. 7.9.2-1), truncated three standard deviations
    /// above it (eq. 7.9.4-1).
    pub fn draw_fluctuation_db(self, rng: &mut DeterministicRng) -> Result<f64> {
        let std = self.fluctuation_std_db();
        let mean = -std::f64::consts::LN_10 / 20.0 * std * std;
        Ok(rng.normal(mean, std)?.min(mean + 3.0 * std))
    }

    /// Monostatic `10 lg(sigma_M sigma_D)` of a target seen from a sensor
    /// position, using the target attitude (yaw clockwise from North).
    pub fn monostatic_rcs_dbsm(
        self,
        target: KinematicState,
        sensor_position_enu_m: Vec3,
    ) -> Result<f64> {
        target.validate()?;
        sensor_position_enu_m.validate()?;
        let line = sensor_position_enu_m.sub_vec(target.position_enu_m);
        let (forward, right, up) = body_axes(target)?;
        let local = Vec3 {
            x: line.dot(forward),
            y: -line.dot(right),
            z: line.dot(up),
        };
        self.mean_rcs_dbsm(local, local)
    }
}
