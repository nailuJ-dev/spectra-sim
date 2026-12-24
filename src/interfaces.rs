use serde::{Deserialize, Serialize};

use crate::materials::Complex64;
use crate::{propagation_constant, MaterialProperties, Result, SimError};

/// Field polarization relative to the plane of incidence.
///
/// * [`Polarization::Te`] (transverse electric, s/perpendicular): **E** is
///   perpendicular to the plane of incidence.
/// * [`Polarization::Tm`] (transverse magnetic, p/parallel): **H** is
///   perpendicular to the plane of incidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Polarization {
    Te,
    Tm,
}

/// Fresnel electric-field coefficients at a planar interface.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FresnelCoefficients {
    pub reflection: Complex64,
    pub transmission: Complex64,
    pub transmitted_angle_rad: Complex64,
}

pub fn fresnel_coefficients(
    frequency_hz: f64,
    medium1: &MaterialProperties,
    medium2: &MaterialProperties,
    incidence_rad: f64,
    polarization: Polarization,
) -> Result<FresnelCoefficients> {
    if !incidence_rad.is_finite() || incidence_rad.abs() >= std::f64::consts::FRAC_PI_2 {
        return Err(SimError::InvalidArgument(
            "incidence angle must be finite and within (-pi/2, pi/2)".into(),
        ));
    }

    let wave1 = propagation_constant(frequency_hz, medium1)?;
    let wave2 = propagation_constant(frequency_hz, medium2)?;
    let eta1 = wave1.intrinsic_impedance_ohm;
    let eta2 = wave2.intrinsic_impedance_ohm;
    // Complex wavenumbers include conductivity. Snell's law keeps the
    // tangential component kx = Re(k1) sin(i), as in `propagate_stack`.
    let k1 = Complex64::new(wave1.beta_rad_per_m, -wave1.alpha_np_per_m);
    let k2 = Complex64::new(wave2.beta_rad_per_m, -wave2.alpha_np_per_m);
    let kx = wave1.beta_rad_per_m * incidence_rad.sin();
    let sin_t = Complex64::new(kx, 0.0) / k2;
    let cos_i = normal_wavenumber(k1, kx) / k1;
    let cos_t = normal_wavenumber(k2, kx) / k2;

    let (reflection, transmission) = match polarization {
        Polarization::Te => {
            // TE: Gamma = (eta2 cos(i) - eta1 cos(t)) /
            //             (eta2 cos(i) + eta1 cos(t))
            let numerator = eta2 * cos_i - eta1 * cos_t;
            let denominator = eta2 * cos_i + eta1 * cos_t;
            if denominator.abs() <= f64::MIN_POSITIVE {
                return Err(SimError::InvalidArgument(
                    "degenerate TE Fresnel denominator".into(),
                ));
            }
            let reflection = numerator / denominator;
            let transmission = Complex64::new(1.0, 0.0) + reflection;
            (reflection, transmission)
        }
        Polarization::Tm => {
            // TM: Gamma = (eta2 cos(t) - eta1 cos(i)) /
            //             (eta2 cos(t) + eta1 cos(i))
            let numerator = eta2 * cos_t - eta1 * cos_i;
            let denominator = eta2 * cos_t + eta1 * cos_i;
            if denominator.abs() <= f64::MIN_POSITIVE || cos_t.abs() <= f64::MIN_POSITIVE {
                return Err(SimError::InvalidArgument(
                    "degenerate TM Fresnel geometry".into(),
                ));
            }
            let reflection = numerator / denominator;
            // Tangential-E continuity for the total E-field magnitude.
            let transmission = (Complex64::new(1.0, 0.0) + reflection) * cos_i / cos_t;
            (reflection, transmission)
        }
    };

    Ok(FresnelCoefficients {
        reflection,
        transmission,
        transmitted_angle_rad: complex_angle(sin_t, cos_t)?,
    })
}

/// `kz = sqrt(k^2 - kx^2)` on the decaying branch `Im(kz) <= 0`.
pub(crate) fn normal_wavenumber(k: Complex64, kx: f64) -> Complex64 {
    let root = (k * k - Complex64::new(kx * kx, 0.0)).sqrt();
    if root.im > 0.0 {
        root.scale(-1.0)
    } else {
        root
    }
}

/// Angle with the given sine and cosine: `theta = -j ln(cos + j sin)`.
fn complex_angle(sin: Complex64, cos: Complex64) -> Result<Complex64> {
    let value = cos + Complex64::new(-sin.im, sin.re);
    let magnitude = value.abs();
    if !magnitude.is_finite() || magnitude <= f64::MIN_POSITIVE {
        return Err(SimError::InvalidArgument(
            "complex refraction angle reached a logarithmic singularity".into(),
        ));
    }
    Ok(Complex64::new(value.arg(), -magnitude.ln()))
}
