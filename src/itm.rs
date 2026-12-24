//! Irregular Terrain Model (Longley-Rice), point-to-point mode.
//!
//! This is a Rust translation of the reference implementation published by the
//! National Telecommunications and Information Administration (NTIA),
//! <https://github.com/NTIA/itm>, which NTIA created. It is a modified work:
//! translated from C++ on 2026-12-24, with inputs in SI units, typed
//! enumerations, and checks on the terrain profile. The area mode is not
//! included. The equations, constants and their order of evaluation follow the
//! original.

use crate::{Complex64, Result, SimError};

const ACTUAL_EARTH_RADIUS_M: f64 = 6370.0e3;
const EARTH_RADIUS_9000_M: f64 = 9000.0e3;
const THIRD: f64 = 1.0 / 3.0;
/// Largest accepted number of profile points.
const MAX_PROFILE_POINTS: usize = 1_000_000;

/// Radio climate of the path.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItmClimate {
    Equatorial,
    ContinentalSubtropical,
    MaritimeSubtropical,
    Desert,
    ContinentalTemperate,
    MaritimeTemperateOverLand,
    MaritimeTemperateOverSea,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItmPolarization {
    Horizontal,
    Vertical,
}

/// How time, location and situation variability are combined.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItmVariabilityMode {
    SingleMessage,
    Accidental,
    Mobile,
    Broadcast,
}

/// Regime that produced the reference attenuation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItmPropagationMode {
    LineOfSight,
    Diffraction,
    Troposcatter,
}

/// Conditions under which the result must be used with care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ItmWarning {
    TxHeight,
    RxHeight,
    Frequency,
    PathVeryLong,
    PathExtremelyLong,
    PathShorterThanHeightDifferenceAllows,
    PathShorterThanOneKilometre,
    TxHorizonAngle,
    RxHorizonAngle,
    TxHorizonVeryClose,
    RxHorizonVeryClose,
    TxHorizonVeryFar,
    RxHorizonVeryFar,
    ExtremeVariability,
    LowSurfaceRefractivity,
}

/// Terrain heights above mean sea level, evenly spaced from the transmitter
/// (first) to the receiver (last).
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainProfile {
    pub spacing_m: f64,
    pub elevations_m: Vec<f64>,
}

/// Terminals, ground and atmosphere of a point-to-point link.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ItmLink {
    /// Antenna heights above ground, 0.5 m to 3000 m.
    pub tx_height_m: f64,
    pub rx_height_m: f64,
    /// 20 MHz to 20 GHz.
    pub frequency_hz: f64,
    pub polarization: ItmPolarization,
    pub climate: ItmClimate,
    /// Sea level surface refractivity, 250 to 400 N-units (typically 301).
    pub surface_refractivity: f64,
    /// Relative permittivity of the ground (typically 15).
    pub ground_permittivity: f64,
    /// Ground conductivity (typically 0.005 S/m).
    pub ground_conductivity_s_per_m: f64,
}

/// Statistics requested from the model. Percentages lie strictly between 0
/// and 100 and give the fraction for which the loss is not exceeded.
///
/// The confidence/reliability form of the model is `time_percent =
/// reliability`, `location_percent = 50`, `situation_percent = confidence`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ItmStatistics {
    pub mode: ItmVariabilityMode,
    /// Removes location variability (`mdvar + 10`).
    pub eliminate_location_variability: bool,
    /// Removes direct situation variability (`mdvar + 20`).
    pub eliminate_situation_variability: bool,
    pub time_percent: f64,
    pub location_percent: f64,
    pub situation_percent: f64,
}

/// Result of [`itm_point_to_point`].
#[derive(Debug, Clone, PartialEq)]
pub struct ItmPrediction {
    /// Basic transmission loss: free space loss plus terrain attenuation and
    /// variability, between isotropic antennas.
    pub basic_transmission_loss_db: f64,
    pub free_space_loss_db: f64,
    /// Median attenuation relative to free space before variability.
    pub reference_attenuation_db: f64,
    pub mode: ItmPropagationMode,
    pub warnings: Vec<ItmWarning>,
    pub distance_m: f64,
    /// Terrain irregularity parameter.
    pub delta_h_m: f64,
    pub surface_refractivity: f64,
    /// Transmitter and receiver horizon angles, distances and effective heights.
    pub horizon_angle_rad: [f64; 2],
    pub horizon_distance_m: [f64; 2],
    pub effective_height_m: [f64; 2],
}

/// Geometry derived from the terrain profile.
struct Path {
    distance_m: f64,
    a_e_m: f64,
    h_m: [f64; 2],
    h_e_m: [f64; 2],
    theta_hzn: [f64; 2],
    d_hzn_m: [f64; 2],
    delta_h_m: f64,
    n_s: f64,
    f_mhz: f64,
    z_g: Complex64,
}

fn invalid(message: &str) -> SimError {
    SimError::InvalidArgument(format!("ITM: {message}"))
}

/// Positive difference.
fn dim(x: f64, y: f64) -> f64 {
    (x - y).max(0.0)
}

fn check_inputs(
    profile: &TerrainProfile,
    link: &ItmLink,
    statistics: &ItmStatistics,
    warnings: &mut Vec<ItmWarning>,
) -> Result<()> {
    let points = profile.elevations_m.len();
    if !(3..=MAX_PROFILE_POINTS).contains(&points) {
        return Err(invalid("the profile needs 3 to 1000000 points"));
    }
    if !(profile.spacing_m.is_finite() && profile.spacing_m > 0.0) {
        return Err(invalid("profile spacing must be finite and positive"));
    }
    if profile.elevations_m.iter().any(|h| !h.is_finite()) {
        return Err(SimError::NonFinite);
    }
    for (height, warning) in [
        (link.tx_height_m, ItmWarning::TxHeight),
        (link.rx_height_m, ItmWarning::RxHeight),
    ] {
        if !(0.5..=3000.0).contains(&height) {
            return Err(invalid("antenna height must be 0.5 m to 3000 m"));
        }
        if !(1.0..=1000.0).contains(&height) {
            warnings.push(warning);
        }
    }
    if !(250.0..=400.0).contains(&link.surface_refractivity) {
        return Err(invalid("surface refractivity must be 250 to 400 N-units"));
    }
    if !(20.0e6..=20.0e9).contains(&link.frequency_hz) {
        return Err(invalid("frequency must be 20 MHz to 20 GHz"));
    }
    if !(40.0e6..=10.0e9).contains(&link.frequency_hz) {
        warnings.push(ItmWarning::Frequency);
    }
    if !(link.ground_permittivity.is_finite() && link.ground_permittivity >= 1.0) {
        return Err(invalid("ground permittivity must be at least 1"));
    }
    if !(link.ground_conductivity_s_per_m.is_finite() && link.ground_conductivity_s_per_m > 0.0) {
        return Err(invalid("ground conductivity must be positive"));
    }
    for percent in [
        statistics.situation_percent,
        statistics.time_percent,
        statistics.location_percent,
    ] {
        if !(percent > 0.0 && percent < 100.0) {
            return Err(invalid("percentages must lie between 0 and 100"));
        }
    }
    Ok(())
}

/// Least squares line through the profile between two distances, returned as
/// its heights at both ends of the whole profile.
fn linear_fit(z: &[f64], spacing: f64, d_start: f64, d_end: f64) -> (f64, f64) {
    let np = z.len() - 1;
    let np_f = np as f64;
    let mut i_start = dim(d_start / spacing, 0.0) as i64;
    let mut i_end = np as i64 - dim(np_f, d_end / spacing) as i64;
    if i_end <= i_start {
        i_start = dim(i_start as f64, 1.0) as i64;
        i_end = np as i64 - dim(np_f, i_end as f64 + 1.0) as i64;
    }
    let at = |i: i64| z[i.clamp(0, np as i64) as usize];

    let x_length = (i_end - i_start) as f64;
    let mut mid_shifted_index = -0.5 * x_length;
    let mid_shifted_end = i_end as f64 + mid_shifted_index;
    let mut sum_y = 0.5 * (at(i_start) + at(i_end));
    let mut scaled_sum_y = 0.5 * (at(i_start) - at(i_end)) * mid_shifted_index;
    for i in i_start + 1..i_end {
        mid_shifted_index += 1.0;
        sum_y += at(i);
        scaled_sum_y += at(i) * mid_shifted_index;
    }
    sum_y /= x_length;
    scaled_sum_y = scaled_sum_y * 12.0 / ((x_length * x_length + 2.0) * x_length);
    (
        sum_y - scaled_sum_y * mid_shifted_end,
        sum_y + scaled_sum_y * (np_f - mid_shifted_end),
    )
}

/// Terrain irregularity parameter `delta h` between two distances.
fn delta_h(z: &[f64], spacing: f64, d_start: f64, d_end: f64) -> f64 {
    let np = z.len() - 1;
    let mut x_start = d_start / spacing;
    let mut x_end = d_end / spacing;
    if x_end - x_start < 2.0 {
        return 0.0;
    }
    let p10 = ((0.1 * (x_end - x_start + 8.0)) as usize).clamp(4, 25);
    let n = 10 * p10 - 5;
    let p90 = n - p10;
    let np_s = (n - 1) as f64;

    x_end = (x_end - x_start) / np_s;
    let mut i = x_start as usize;
    x_start -= (i + 1) as f64;
    let mut samples = Vec::with_capacity(n);
    for _ in 0..n {
        while x_start > 0.0 && i + 1 < np {
            x_start -= 1.0;
            i += 1;
        }
        let here = i.min(np - 1);
        samples.push(z[here + 1] + (z[here + 1] - z[here]) * x_start);
        x_start += x_end;
    }

    let (mut fit, last) = linear_fit(&samples, 1.0, 0.0, np_s);
    let step = (last - fit) / np_s;
    for sample in &mut samples {
        *sample -= fit;
        fit += step;
    }
    // Descending order.
    samples.sort_unstable_by(|a, b| b.total_cmp(a));
    let spread = samples[p10 - 1] - samples[p90];
    spread / (1.0 - 0.8 * (-(d_end - d_start) / 50.0e3).exp())
}

fn find_horizons(z: &[f64], spacing: f64, a_e: f64, h: [f64; 2]) -> ([f64; 2], [f64; 2]) {
    let np = z.len() - 1;
    let d = np as f64 * spacing;
    let z_tx = z[0] + h[0];
    let z_rx = z[np] + h[1];
    let mut theta = [
        (z_rx - z_tx) / d - d / (2.0 * a_e),
        -(z_rx - z_tx) / d - d / (2.0 * a_e),
    ];
    let mut distance = [d, d];
    let mut d_tx = 0.0;
    let mut d_rx = d;
    for &ground in &z[1..np] {
        d_tx += spacing;
        d_rx -= spacing;
        let theta_tx = (ground - z_tx) / d_tx - d_tx / (2.0 * a_e);
        let theta_rx = -(z_rx - ground) / d_rx - d_rx / (2.0 * a_e);
        if theta_tx > theta[0] {
            theta[0] = theta_tx;
            distance[0] = d_tx;
        }
        if theta_rx > theta[1] {
            theta[1] = theta_rx;
            distance[1] = d_rx;
        }
    }
    (theta, distance)
}

/// Horizons, effective heights and `delta h` from the profile.
fn analyse_profile(profile: &TerrainProfile, link: &ItmLink) -> Path {
    let z = profile.elevations_m.as_slice();
    let spacing = profile.spacing_m;
    let np = z.len() - 1;
    let f_mhz = link.frequency_hz / 1.0e6;

    // Mean height of the central 80 % of the path.
    let p10 = (0.1 * np as f64) as usize;
    let h_sys = z[p10..=np - p10].iter().sum::<f64>() / (np - 2 * p10 + 1) as f64;

    let n_s = if h_sys == 0.0 {
        link.surface_refractivity
    } else {
        link.surface_refractivity * (-h_sys / 9460.0).exp()
    };
    let gamma_e = 157.0e-9 * (1.0 - 0.04665 * (n_s / 179.3).exp());
    let permittivity = Complex64::new(
        link.ground_permittivity,
        18000.0 * link.ground_conductivity_s_per_m / f_mhz,
    );
    let mut z_g = (permittivity - Complex64::new(1.0, 0.0)).sqrt();
    if link.polarization == ItmPolarization::Vertical {
        z_g = z_g / permittivity;
    }

    let a_e = 1.0 / gamma_e;
    let h = [link.tx_height_m, link.rx_height_m];
    let d = np as f64 * spacing;
    let (mut theta, mut d_hzn) = find_horizons(z, spacing, a_e, h);

    let d_start = (15.0 * h[0]).min(0.1 * d_hzn[0]);
    let d_end = d - (15.0 * h[1]).min(0.1 * d_hzn[1]);
    let delta = delta_h(z, spacing, d_start, d_end);
    let mut h_e;

    if d_hzn[0] + d_hzn[1] > 1.5 * d {
        let (fit_tx, fit_rx) = linear_fit(z, spacing, d_start, d_end);
        h_e = [h[0] + dim(z[0], fit_tx), h[1] + dim(z[np], fit_rx)];
        let horizon = |height: f64| {
            (2.0 * height * a_e).sqrt() * (-0.07 * (delta / height.max(5.0)).sqrt()).exp()
        };
        d_hzn = h_e.map(horizon);
        let combined = d_hzn[0] + d_hzn[1];
        if combined <= d {
            let q = (d / combined).powi(2);
            h_e = h_e.map(|height| height * q);
            d_hzn = h_e.map(horizon);
        }
        for i in 0..2 {
            let q = (2.0 * h_e[i] * a_e).sqrt();
            theta[i] = (0.65 * delta * (q / d_hzn[i] - 1.0) - 2.0 * h_e[i]) / q;
        }
    } else {
        let (fit_tx, _) = linear_fit(z, spacing, d_start, 0.9 * d_hzn[0]);
        let (_, fit_rx) = linear_fit(z, spacing, d - 0.9 * d_hzn[1], d_end);
        h_e = [h[0] + dim(z[0], fit_tx), h[1] + dim(z[np], fit_rx)];
    }

    Path {
        distance_m: d,
        a_e_m: a_e,
        h_m: h,
        h_e_m: h_e,
        theta_hzn: theta,
        d_hzn_m: d_hzn,
        delta_h_m: delta,
        n_s,
        f_mhz,
        z_g,
    }
}

fn terrain_roughness(distance_m: f64, delta_h_m: f64) -> f64 {
    delta_h_m * (1.0 - 0.8 * (-distance_m / 50.0e3).exp())
}

fn sigma_h(delta_h_m: f64) -> f64 {
    0.78 * delta_h_m * (-0.5 * delta_h_m.powf(0.25)).exp()
}

/// Knife edge attenuation as a function of `v^2`.
fn fresnel_integral(v2: f64) -> f64 {
    if v2 < 5.76 {
        6.02 + 9.11 * v2.sqrt() - 1.27 * v2
    } else {
        12.953 + 10.0 * v2.log10()
    }
}

fn knife_edge(path: &Path, d: f64, theta_los: f64) -> f64 {
    let d_ml = path.d_hzn_m[0] + path.d_hzn_m[1];
    let theta_nlos = d / path.a_e_m - theta_los;
    let d_nlos = d - d_ml;
    let v = |d_hzn: f64| {
        0.0795775 * (path.f_mhz / 47.7) * theta_nlos.powi(2) * d_hzn * d_nlos / (d_nlos + d_hzn)
    };
    fresnel_integral(v(path.d_hzn_m[0])) + fresnel_integral(v(path.d_hzn_m[1]))
}

/// Height gain function of the three radii method.
fn height_function(x_km: f64, k: f64) -> f64 {
    if x_km < 200.0 {
        let w = -k.ln();
        if k < 1.0e-5 || x_km * w.powi(3) > 5495.0 {
            if x_km > 1.0 {
                17.372 * x_km.ln() - 117.0
            } else {
                -117.0
            }
        } else {
            2.5e-5 * x_km.powi(2) / k - 8.686 * w - 15.0
        }
    } else {
        let mut result = 0.05751 * x_km - 4.343 * x_km.ln();
        if x_km < 2000.0 {
            let w = 0.0134 * x_km * (-0.005 * x_km).exp();
            result = (1.0 - w) * result + w * (17.372 * x_km.ln() - 117.0);
        }
        result
    }
}

fn smooth_earth(path: &Path, d: f64, theta_los: f64) -> f64 {
    let d_ml = path.d_hzn_m[0] + path.d_hzn_m[1];
    let theta_nlos = d / path.a_e_m - theta_los;
    let radii = [
        (d - d_ml) / theta_nlos,
        0.5 * path.d_hzn_m[0].powi(2) / path.h_e_m[0],
        0.5 * path.d_hzn_m[1].powi(2) / path.h_e_m[1],
    ];
    let distances_km = [
        radii[0] * theta_nlos / 1000.0,
        path.d_hzn_m[0] / 1000.0,
        path.d_hzn_m[1] / 1000.0,
    ];
    let c0 = radii.map(|a| ((4.0 / 3.0) * ACTUAL_EARTH_RADIUS_M / a).powf(THIRD));
    let k = c0.map(|c| 0.017778 * c * path.f_mhz.powf(-THIRD) / path.z_g.abs());
    let x = |i: usize| (1.607 - k[i]) * c0[i].powi(2) * path.f_mhz.powf(THIRD) * distances_km[i];
    let x1 = x(1);
    let x2 = x(2);
    let x0 = x(0) + x1 + x2;
    let gain = 0.05751 * x0 - 10.0 * x0.log10();
    gain - height_function(x1, k[1]) - height_function(x2, k[2]) - 20.0
}

/// Diffraction attenuation at distance `d`.
fn diffraction(path: &Path, d: f64, theta_los: f64, d_sml: f64) -> f64 {
    let a_k = knife_edge(path, d, theta_los);
    let a_se = smooth_earth(path, d, theta_los);
    let sigma = sigma_h(terrain_roughness(d_sml, path.delta_h_m));
    let a_fo =
        (5.0 * (1.0 + 1.0e-5 * path.h_m[0] * path.h_m[1] * path.f_mhz * sigma).log10()).min(15.0);
    let delta_h_d = terrain_roughness(d, path.delta_h_m);
    let mut q = path.h_m[0] * path.h_m[1];
    let qk = path.h_e_m[0] * path.h_e_m[1] - q;
    // Point-to-point adjustment.
    q += 10.0;
    let term1 = (1.0 + qk / q).sqrt();
    let d_ml = path.d_hzn_m[0] + path.d_hzn_m[1];
    q = (term1 + (-theta_los * path.a_e_m + d_ml) / d)
        * (delta_h_d * path.f_mhz / 47.7).min(6283.2);
    let w = 25.1 / (25.1 + q.sqrt());
    w * a_se + (1.0 - w) * a_k + a_fo
}

fn line_of_sight(path: &Path, d: f64, m_d: f64, a_d0: f64, d_sml: f64) -> f64 {
    let sigma = sigma_h(terrain_roughness(d, path.delta_h_m));
    let wn = path.f_mhz / 47.7;
    let heights = path.h_e_m[0] + path.h_e_m[1];
    let sin_psi = heights / (d.powi(2) + heights.powi(2)).sqrt();
    let s = Complex64::new(sin_psi, 0.0);
    let mut reflection =
        ((s - path.z_g) / (s + path.z_g)).scale((-(wn * sigma * sin_psi).min(10.0)).exp());
    let q = reflection.re.powi(2) + reflection.im.powi(2);
    if q < 0.25 || q < sin_psi {
        reflection = reflection.scale((sin_psi / q).sqrt());
    }
    let mut delta_phi = wn * 2.0 * path.h_e_m[0] * path.h_e_m[1] / d;
    let half_pi = std::f64::consts::FRAC_PI_2;
    if delta_phi > half_pi {
        delta_phi = std::f64::consts::PI - half_pi.powi(2) / delta_phi;
    }
    let ray = Complex64::new(delta_phi.cos(), -delta_phi.sin()) + reflection;
    let a_t = -10.0 * (ray.re.powi(2) + ray.im.powi(2)).log10();
    let a_d = m_d * d + a_d0;
    let w = 1.0 / (1.0 + path.f_mhz * path.delta_h_m / d_sml.max(10.0e3));
    w * a_t + (1.0 - w) * a_d
}

/// `F(theta d)` of the troposcatter formula.
fn troposcatter_f(td: f64) -> f64 {
    let (a, b, c) = if td <= 10.0e3 {
        (133.4, 0.332e-3, -10.0)
    } else if td <= 70.0e3 {
        (104.6, 0.212e-3, -2.5)
    } else {
        (71.8, 0.157e-3, 5.0)
    };
    a + b * td + c * td.log10()
}

/// Frequency gain function `H0`, interpolated over the scattering efficiency.
fn h0_function(r: f64, eta_s: f64) -> f64 {
    const A: [f64; 5] = [25.0, 80.0, 177.0, 395.0, 705.0];
    const B: [f64; 5] = [24.0, 45.0, 68.0, 80.0, 105.0];
    let curve =
        |j: usize| 10.0 * (1.0 + A[j] * (1.0 / r).powi(4) + B[j] * (1.0 / r).powi(2)).log10();
    let eta = eta_s.clamp(1.0, 5.0);
    let i = eta as usize;
    let q = eta - i as f64;
    let mut result = curve(i - 1);
    if q != 0.0 {
        result = (1.0 - q) * result + q * curve(i);
    }
    result
}

/// Troposcatter attenuation at distance `d`. `h0` carries the frequency gain
/// from one call to the next.
fn troposcatter(path: &Path, d: f64, theta_los: f64, h0: &mut f64) -> f64 {
    let wn = path.f_mhz / 47.7;
    let gain = if *h0 > 15.0 {
        *h0
    } else {
        let mut ad = path.d_hzn_m[0] - path.d_hzn_m[1];
        let mut rr = path.h_e_m[1] / path.h_e_m[0];
        if ad < 0.0 {
            ad = -ad;
            rr = 1.0 / rr;
        }
        let theta = path.theta_hzn[0] + path.theta_hzn[1] + d / path.a_e_m;
        let r1 = 2.0 * wn * theta * path.h_e_m[0];
        let r2 = 2.0 * wn * theta * path.h_e_m[1];
        if r1 < 0.2 && r2 < 0.2 {
            // The scatter function is undefined here.
            return 1001.0;
        }
        let mut s = (d - ad) / (d + ad);
        let q = (rr / s).clamp(0.1, 10.0);
        s = s.max(0.1);
        let cross_over = (d - ad) * (d + ad) * theta * 0.25 / d;
        let eta_s = (cross_over / 1.7556e3)
            * (1.0
                + (0.031 - path.n_s * 2.32e-3 + path.n_s.powi(2) * 5.67e-6)
                    * (-(cross_over / 8.0e3).min(1.7).powi(6)).exp());
        let h00 = (h0_function(r1, eta_s) + h0_function(r2, eta_s)) / 2.0;
        let correction = h00.min(6.0 * (0.6 - eta_s.max(1.0).log10()) * s.log10() * q.log10());
        let mut gain = (h00 + correction).max(0.0);
        if eta_s < 1.0 {
            let root2 = std::f64::consts::SQRT_2;
            gain = eta_s * gain
                + (1.0 - eta_s)
                    * 10.0
                    * (((1.0 + root2 / r1) * (1.0 + root2 / r2)).powi(2) * (r1 + r2)
                        / (r1 + r2 + 2.0 * root2))
                        .log10();
        }
        if gain > 15.0 && *h0 >= 0.0 {
            gain = *h0;
        }
        gain
    };
    *h0 = gain;
    let th = d / path.a_e_m - theta_los;
    troposcatter_f(th * d) + 10.0 * (wn * 47.7 * th.powi(4)).log10()
        - 0.1 * (path.n_s - 301.0) * (-th * d / 40.0e3).exp()
        + gain
}

/// Median reference attenuation and its regime.
fn longley_rice(path: &Path, warnings: &mut Vec<ItmWarning>) -> Result<(f64, ItmPropagationMode)> {
    let a_e = path.a_e_m;
    let d = path.distance_m;
    let smooth_horizons = path.h_e_m.map(|height| (2.0 * height * a_e).sqrt());
    let d_sml = smooth_horizons[0] + smooth_horizons[1];
    let d_ml = path.d_hzn_m[0] + path.d_hzn_m[1];
    let theta_los = -(path.theta_hzn[0] + path.theta_hzn[1]).max(-d_ml / a_e);

    let terminal_warnings = [
        (
            ItmWarning::TxHorizonAngle,
            ItmWarning::TxHorizonVeryClose,
            ItmWarning::TxHorizonVeryFar,
        ),
        (
            ItmWarning::RxHorizonAngle,
            ItmWarning::RxHorizonVeryClose,
            ItmWarning::RxHorizonVeryFar,
        ),
    ];
    for (i, (angle, close, far)) in terminal_warnings.into_iter().enumerate() {
        if path.theta_hzn[i].abs() > 200.0e-3 {
            warnings.push(angle);
        }
        if path.d_hzn_m[i] < 0.1 * smooth_horizons[i] {
            warnings.push(close);
        }
        if path.d_hzn_m[i] > 3.0 * smooth_horizons[i] {
            warnings.push(far);
        }
    }

    if !(150.0..=400.0).contains(&path.n_s) {
        return Err(invalid(
            "surface refractivity at the path height is outside 150 to 400 N-units",
        ));
    }
    if path.n_s < 250.0 {
        warnings.push(ItmWarning::LowSurfaceRefractivity);
    }
    if !(4_000_000.0..=13_333_333.0).contains(&a_e) {
        return Err(invalid("effective earth radius is out of range"));
    }
    if path.z_g.re <= path.z_g.im.abs() {
        return Err(invalid("ground impedance has a dominant imaginary part"));
    }

    let scale = (a_e.powi(2) / path.f_mhz).powf(1.0 / 3.0);
    let d3 = d_sml.max(d_ml + 5.0 * scale);
    let d4 = d3 + 10.0 * scale;
    let a3 = diffraction(path, d3, theta_los, d_sml);
    let a4 = diffraction(path, d4, theta_los, d_sml);
    // Diffraction line `a_d0 + m_d * d`.
    let m_d = (a4 - a3) / (d4 - d3);
    let a_d0 = a3 - m_d * d3;

    if d < (path.h_e_m[0] - path.h_e_m[1]).abs() / 200.0e-3 {
        warnings.push(ItmWarning::PathShorterThanHeightDifferenceAllows);
    }
    if d < 1.0e3 {
        warnings.push(ItmWarning::PathShorterThanOneKilometre);
    }
    if d > 1000.0e3 {
        warnings.push(ItmWarning::PathVeryLong);
    }
    if d > 2000.0e3 {
        warnings.push(ItmWarning::PathExtremelyLong);
    }

    let (attenuation, mode) = if d < d_sml {
        let a_sml = d_sml * m_d + a_d0;
        let mut d0 = 0.04 * path.f_mhz * path.h_e_m[0] * path.h_e_m[1];
        let d1 = if a_d0 >= 0.0 {
            d0 = d0.min(0.5 * d_ml);
            d0 + 0.25 * (d_ml - d0)
        } else {
            (-a_d0 / m_d).max(0.25 * d_ml)
        };
        let a1 = line_of_sight(path, d1, m_d, a_d0, d_sml);
        let mut fitted = None;
        if d0 < d1 {
            let a0 = line_of_sight(path, d0, m_d, a_d0, d_sml);
            let q = (d_sml / d0).ln();
            let mut k2 = (((d_sml - d0) * (a1 - a0) - (d1 - d0) * (a_sml - a0))
                / ((d_sml - d0) * (d1 / d0).ln() - (d1 - d0) * q))
                .max(0.0);
            if a_d0 > 0.0 || k2 > 0.0 {
                let mut k1 = (a_sml - a0 - k2 * q) / (d_sml - d0);
                if k1 < 0.0 {
                    k1 = 0.0;
                    k2 = dim(a_sml, a0) / q;
                    if k2 == 0.0 {
                        k1 = m_d;
                    }
                }
                fitted = Some((k1, k2));
            }
        }
        let (k1, k2) = fitted.unwrap_or_else(|| {
            let k1 = dim(a_sml, a1) / (d_sml - d1);
            (if k1 == 0.0 { m_d } else { k1 }, 0.0)
        });
        let intercept = a_sml - k1 * d_sml - k2 * d_sml.ln();
        (
            intercept + k1 * d + k2 * d.ln(),
            ItmPropagationMode::LineOfSight,
        )
    } else {
        // Two points far in the troposcatter region; the order matters because
        // of the shared frequency gain.
        let d5 = d_ml + 200.0e3;
        let d6 = d_ml + 400.0e3;
        let mut h0 = -1.0;
        let a6 = troposcatter(path, d6, theta_los, &mut h0);
        let a5 = troposcatter(path, d5, theta_los, &mut h0);
        let (m_s, a_s0, d_x) = if a5 < 1000.0 {
            let m_s = (a6 - a5) / 200.0e3;
            let d_x = d_sml
                .max(d_ml + 1.088 * scale * path.f_mhz.ln())
                .max((a5 - a_d0 - m_s * d5) / (m_d - m_s));
            (m_s, (m_d - m_s) * d_x + a_d0, d_x)
        } else {
            (m_d, a_d0, 10.0e6)
        };
        if d > d_x {
            (m_s * d + a_s0, ItmPropagationMode::Troposcatter)
        } else {
            (m_d * d + a_d0, ItmPropagationMode::Diffraction)
        }
    };
    Ok((attenuation.max(0.0), mode))
}

/// Standard normal deviate exceeded with probability `q` (Abramowitz and
/// Stegun 26.2.23).
fn inverse_ccdf(q: f64) -> f64 {
    let x = if q > 0.5 { 1.0 - q } else { q };
    let t = (-2.0 * x.ln()).sqrt();
    let zeta = ((0.010328 * t + 0.802853) * t + 2.515516)
        / (((0.001308 * t + 0.189269) * t + 1.432788) * t + 1.0);
    let result = t - zeta;
    if q > 0.5 {
        -result
    } else {
        result
    }
}

/// Climate dependent coefficients of the variability model.
struct Climate {
    /// `c1, c2, x1, x2, x3` of the median curve.
    median: [f64; 5],
    /// `c1, c2, x1, x2, x3` of the time deviation below and above the median.
    sigma_minus: [f64; 5],
    sigma_plus: [f64; 5],
    c_d: f64,
    z_d: f64,
    g_minus: [f64; 3],
    g_plus: [f64; 3],
}

#[rustfmt::skip]
fn climate_table(climate: ItmClimate) -> Climate {
    let (median, sigma_minus, sigma_plus, c_d, z_d, g_minus, g_plus) = match climate {
        ItmClimate::Equatorial => (
            [-9.67, 12.7, 144.9e3, 190.3e3, 133.8e3],
            [2.13, 159.5, 762.2e3, 123.6e3, 94.5e3],
            [2.11, 102.3, 636.9e3, 134.8e3, 95.6e3],
            1.224, 1.282, [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ItmClimate::ContinentalSubtropical => (
            [-0.62, 9.19, 228.9e3, 205.2e3, 143.6e3],
            [2.66, 7.67, 100.4e3, 172.5e3, 136.4e3],
            [6.87, 15.53, 138.7e3, 143.7e3, 98.6e3],
            0.801, 2.161, [1.0, 0.0, 0.0], [0.93, 0.31, 2.00]),
        ItmClimate::MaritimeSubtropical => (
            [1.26, 15.5, 262.6e3, 185.2e3, 99.8e3],
            [6.11, 6.65, 138.2e3, 242.2e3, 178.6e3],
            [10.08, 9.60, 165.3e3, 225.7e3, 129.7e3],
            1.380, 1.282, [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ItmClimate::Desert => (
            [-9.21, 9.05, 84.1e3, 101.1e3, 98.6e3],
            [1.98, 13.11, 139.1e3, 132.7e3, 193.5e3],
            [3.68, 159.3, 464.4e3, 93.1e3, 94.2e3],
            1.000, 20.0, [1.0, 0.0, 0.0], [0.93, 0.19, 1.79]),
        ItmClimate::ContinentalTemperate => (
            [-0.62, 9.19, 228.9e3, 205.2e3, 143.6e3],
            [2.68, 7.16, 93.7e3, 186.8e3, 133.5e3],
            [4.75, 8.12, 93.2e3, 135.9e3, 113.4e3],
            1.224, 1.282, [0.92, 0.25, 1.77], [0.93, 0.31, 2.00]),
        ItmClimate::MaritimeTemperateOverLand => (
            [-0.39, 2.86, 141.7e3, 315.9e3, 167.4e3],
            [6.86, 10.38, 187.8e3, 169.6e3, 108.9e3],
            [8.58, 13.97, 216.0e3, 152.0e3, 122.7e3],
            1.518, 1.282, [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ItmClimate::MaritimeTemperateOverSea => (
            [3.15, 857.9, 2222.0e3, 164.8e3, 116.3e3],
            [8.51, 169.8, 609.8e3, 119.9e3, 106.6e3],
            [8.43, 8.19, 136.2e3, 188.5e3, 122.9e3],
            1.518, 1.282, [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
    };
    Climate { median, sigma_minus, sigma_plus, c_d, z_d, g_minus, g_plus }
}

fn curve([c1, c2, x1, x2, x3]: [f64; 5], d_e: f64) -> f64 {
    (c1 + c2 / (1.0 + ((d_e - x2) / x3).powi(2))) * (d_e / x1).powi(2) / (1.0 + (d_e / x1).powi(2))
}

/// Attenuation relative to free space including variability.
fn variability(
    path: &Path,
    link: &ItmLink,
    statistics: &ItmStatistics,
    a_ref: f64,
    warnings: &mut Vec<ItmWarning>,
) -> f64 {
    let mut z_t = inverse_ccdf(statistics.time_percent / 100.0);
    let mut z_l = inverse_ccdf(statistics.location_percent / 100.0);
    let z_s = inverse_ccdf(statistics.situation_percent / 100.0);
    let climate = climate_table(link.climate);
    let wn = path.f_mhz / 47.7;
    let d_ex = (2.0 * EARTH_RADIUS_9000_M * path.h_e_m[0]).sqrt()
        + (2.0 * EARTH_RADIUS_9000_M * path.h_e_m[1]).sqrt()
        + (575.7e12 / wn).powf(THIRD);
    let d = path.distance_m;
    // Effective distance.
    let d_e = if d < d_ex {
        130.0e3 * d / d_ex
    } else {
        130.0e3 + d - d_ex
    };

    let sigma_s = if statistics.eliminate_situation_variability {
        0.0
    } else {
        5.0 + 3.0 * (-d_e / 100.0e3).exp()
    };
    let v_med = curve(climate.median, d_e);

    match statistics.mode {
        ItmVariabilityMode::SingleMessage => {
            z_t = z_s;
            z_l = z_s;
        }
        ItmVariabilityMode::Accidental => z_l = z_s,
        ItmVariabilityMode::Mobile => z_l = z_t,
        ItmVariabilityMode::Broadcast => {}
    }
    if z_t.abs() > 3.10 || z_l.abs() > 3.10 || z_s.abs() > 3.10 {
        warnings.push(ItmWarning::ExtremeVariability);
    }

    let sigma_l = if statistics.eliminate_location_variability {
        0.0
    } else {
        let delta_h_d = terrain_roughness(d, path.delta_h_m);
        10.0 * wn * delta_h_d / (wn * delta_h_d + 13.0)
    };
    let y_l = sigma_l * z_l;

    let q = (0.133 * wn).ln();
    let g = |[b1, b2, b3]: [f64; 3]| b1 + b2 / ((b3 * q).powi(2) + 1.0);
    let sigma_t_minus = curve(climate.sigma_minus, d_e) * g(climate.g_minus);
    let sigma_t_plus = curve(climate.sigma_plus, d_e) * g(climate.g_plus);
    let sigma_td = climate.c_d * sigma_t_plus;
    let tgtd = (sigma_t_plus - sigma_td) * climate.z_d;
    let sigma_t = if z_t < 0.0 {
        sigma_t_minus
    } else if z_t <= climate.z_d {
        sigma_t_plus
    } else {
        sigma_td + tgtd / z_t
    };
    let y_t = sigma_t * z_t;

    let y_s_temp =
        sigma_s.powi(2) + y_t.powi(2) / (7.8 + z_s.powi(2)) + y_l.powi(2) / (24.0 + z_s.powi(2));
    let (y_r, y_s) = match statistics.mode {
        ItmVariabilityMode::SingleMessage => (
            0.0,
            (sigma_t.powi(2) + sigma_l.powi(2) + y_s_temp).sqrt() * z_s,
        ),
        ItmVariabilityMode::Accidental => (y_t, (sigma_l.powi(2) + y_s_temp).sqrt() * z_s),
        ItmVariabilityMode::Mobile => (
            (sigma_t.powi(2) + sigma_l.powi(2)).sqrt() * z_t,
            y_s_temp.sqrt() * z_s,
        ),
        ItmVariabilityMode::Broadcast => (y_t + y_l, y_s_temp.sqrt() * z_s),
    };

    let result = a_ref - v_med - y_r - y_s;
    if result < 0.0 {
        result * (29.0 - result) / (29.0 - 10.0 * result)
    } else {
        result
    }
}

/// Basic transmission loss of a terrain path with the Irregular Terrain Model.
pub fn itm_point_to_point(
    profile: &TerrainProfile,
    link: &ItmLink,
    statistics: &ItmStatistics,
) -> Result<ItmPrediction> {
    let mut warnings = Vec::new();
    check_inputs(profile, link, statistics, &mut warnings)?;
    let path = analyse_profile(profile, link);
    let (a_ref, mode) = longley_rice(&path, &mut warnings)?;
    let free_space = 32.45 + 20.0 * path.f_mhz.log10() + 20.0 * (path.distance_m / 1000.0).log10();
    let loss = variability(&path, link, statistics, a_ref, &mut warnings) + free_space;
    if !loss.is_finite() {
        return Err(SimError::NonFinite);
    }
    Ok(ItmPrediction {
        basic_transmission_loss_db: loss,
        free_space_loss_db: free_space,
        reference_attenuation_db: a_ref,
        mode,
        warnings,
        distance_m: path.distance_m,
        delta_h_m: path.delta_h_m,
        surface_refractivity: path.n_s,
        horizon_angle_rad: path.theta_hzn,
        horizon_distance_m: path.d_hzn_m,
        effective_height_m: path.h_e_m,
    })
}
