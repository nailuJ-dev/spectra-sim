use serde::{Deserialize, Serialize};

use crate::materials::Complex64;
use crate::{
    fresnel_coefficients, propagation_constant, MaterialProperties, Polarization, Result, SimError,
};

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
    let mut gain = Complex64::new(1.0, 0.0);
    for (index, layer) in stack.layers.iter().enumerate() {
        if index > 0 {
            let previous = &stack.layers[index - 1];
            let interface = fresnel_coefficients(
                frequency_hz,
                &previous.material,
                &layer.material,
                incidence_rad,
                polarization,
            )?;
            gain = gain * interface.transmission;
        }
        if let Some(distance_m) = layer.thickness_m {
            if distance_m > 0.0 {
                let gamma = propagation_constant(frequency_hz, &layer.material)?;
                let propagation = Complex64::new(
                    -gamma.alpha_np_per_m * distance_m,
                    -gamma.beta_rad_per_m * distance_m,
                )
                .exp();
                gain = gain * propagation;
            }
        }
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
