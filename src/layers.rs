use serde::{Deserialize, Serialize};

use crate::materials::Complex64;
use crate::{propagation_constant, MaterialProperties, Polarization, Result, SimError};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediumLayer {
    pub thickness_m: Option<f64>,
    pub material: MaterialProperties,
}

impl MediumLayer {
    pub fn new(thickness_m: Option<f64>, material: MaterialProperties) -> Result<Self> {
        let layer = Self {
            thickness_m,
            material,
        };
        layer.validate()?;
        Ok(layer)
    }

    /// Validate even when construction bypassed `new` (e.g. deserialization).
    pub fn validate(&self) -> Result<()> {
        self.material.validate()?;
        if let Some(value) = self.thickness_m {
            if !value.is_finite() || value < 0.0 {
                return Err(SimError::InvalidArgument(
                    "layer thickness must be finite and non-negative".into(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediumStack {
    pub layers: Vec<MediumLayer>,
}

impl MediumStack {
    pub fn new(layers: Vec<MediumLayer>) -> Result<Self> {
        let stack = Self { layers };
        stack.validate()?;
        Ok(stack)
    }

    pub fn validate(&self) -> Result<()> {
        if self.layers.is_empty() {
            return Err(SimError::InvalidArgument(
                "medium stack requires at least one layer".into(),
            ));
        }
        for layer in &self.layers {
            layer.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LayerPathResult {
    pub complex_gain: Complex64,
    pub attenuation_db: f64,
    pub phase_rad: f64,
}

/// Normal (z) component of the wavenumber and relative permeability of a layer.
struct LayerWave {
    wavenumber: Complex64,
    normal: Complex64,
    relative_permeability: f64,
}

impl LayerWave {
    /// Wave admittance for the tangential fields, up to a factor common to all
    /// layers: kz/mu_r for TE, k^2/(mu_r kz) for TM.
    fn admittance(&self, polarization: Polarization) -> Result<Complex64> {
        let value = match polarization {
            Polarization::Te => self.normal,
            Polarization::Tm => {
                if self.normal.abs() <= f64::MIN_POSITIVE {
                    return Err(SimError::InvalidArgument(
                        "degenerate grazing geometry in layer stack".into(),
                    ));
                }
                self.wavenumber * self.wavenumber / self.normal
            }
        };
        Ok(value.scale(1.0 / self.relative_permeability))
    }

    /// One-way phase and attenuation factor exp(-j kz d).
    fn advance(&self, distance_m: f64) -> Complex64 {
        if distance_m > 0.0 {
            Complex64::new(self.normal.im * distance_m, -self.normal.re * distance_m).exp()
        } else {
            Complex64::new(1.0, 0.0)
        }
    }
}

/// Coherent plane-wave transmission through a planar layer stack.
///
/// The first layer is the incident medium and the last one the exit medium,
/// both semi-infinite. Their `thickness_m` is the distance from the reference
/// plane to the first interface, and from the last interface to the observation
/// plane. Interior layers are finite slabs (`None` means zero thickness). All
/// multiple reflections are included.
///
/// `complex_gain` is the ratio of the transmitted to the incident E-field
/// amplitude (not a power ratio), under the `exp(+j omega t)` convention. It can
/// exceed one when entering a medium of higher wave impedance.
///
/// Snell's law keeps the tangential wavenumber `kx = Re(k0) sin(incidence)` in
/// every layer, and `kz = sqrt(k^2 - kx^2)` takes the decaying branch
/// `Im(kz) <= 0`.
pub fn propagate_stack(
    stack: &MediumStack,
    frequency_hz: f64,
    incidence_rad: f64,
    polarization: Polarization,
) -> Result<LayerPathResult> {
    stack.validate()?;
    if !frequency_hz.is_finite() || frequency_hz <= 0.0 {
        return Err(SimError::InvalidArgument(
            "frequency_hz must be finite and positive".into(),
        ));
    }
    if !incidence_rad.is_finite() || incidence_rad.abs() >= std::f64::consts::FRAC_PI_2 {
        return Err(SimError::InvalidArgument(
            "incidence angle must be finite and within (-pi/2, pi/2)".into(),
        ));
    }

    let mut waves = Vec::with_capacity(stack.layers.len());
    let mut tangential = 0.0_f64;
    for (index, layer) in stack.layers.iter().enumerate() {
        let gamma = propagation_constant(frequency_hz, &layer.material)?;
        let wavenumber = Complex64::new(gamma.beta_rad_per_m, -gamma.alpha_np_per_m);
        if index == 0 {
            tangential = gamma.beta_rad_per_m * incidence_rad.sin();
        }
        let mut normal =
            (wavenumber * wavenumber - Complex64::new(tangential * tangential, 0.0)).sqrt();
        if normal.im > 0.0 {
            normal = normal.scale(-1.0);
        }
        waves.push(LayerWave {
            wavenumber,
            normal,
            relative_permeability: layer.material.relative_permeability,
        });
    }
    let thickness = |index: usize| stack.layers[index].thickness_m.unwrap_or(0.0);

    // Airy recursion from the exit side towards the incident side. Only decaying
    // exponentials appear, so thick lossy slabs cannot overflow.
    let last = waves.len() - 1;
    let one = Complex64::new(1.0, 0.0);
    let mut reflection = Complex64::ZERO;
    let mut transmission = one;
    for index in (0..last).rev() {
        let near = waves[index].admittance(polarization)?;
        let far = waves[index + 1].admittance(polarization)?;
        let sum = near + far;
        if sum.abs() <= f64::MIN_POSITIVE {
            return Err(SimError::InvalidArgument(
                "degenerate interface in layer stack".into(),
            ));
        }
        let step = (near - far) / sum;
        let slab = if index + 1 == last {
            one
        } else {
            waves[index + 1].advance(thickness(index + 1))
        };
        let returned = reflection * slab * slab;
        let denominator = one + step * returned;
        if denominator.abs() <= f64::MIN_POSITIVE {
            return Err(SimError::InvalidArgument(
                "degenerate resonance in layer stack".into(),
            ));
        }
        transmission = (one + step) * slab * transmission / denominator;
        reflection = (step + returned) / denominator;
    }

    // For TM the recursion carries the tangential E component; convert it to the
    // total field amplitude with cos(theta) = kz / k.
    if polarization == Polarization::Tm && last > 0 {
        let cos_in = waves[0].normal / waves[0].wavenumber;
        let cos_out = waves[last].normal / waves[last].wavenumber;
        transmission = transmission * cos_in / cos_out;
    }

    let mut gain = transmission * waves[0].advance(thickness(0));
    if last > 0 {
        gain = gain * waves[last].advance(thickness(last));
    }
    if !gain.re.is_finite() || !gain.im.is_finite() || !gain.abs().is_finite() {
        return Err(SimError::NonFinite);
    }
    let amplitude = gain.abs().max(f64::MIN_POSITIVE);
    Ok(LayerPathResult {
        complex_gain: gain,
        attenuation_db: -20.0 * amplitude.log10(),
        phase_rad: gain.arg(),
    })
}
