//! Analytical verification of ideal lossless dielectric material observables.

use std::error::Error;

use spectra_sim::scientific_validation::{
    ReferenceCase, ReferenceKind, ReferenceRegistry, Tolerance,
};
use spectra_sim::{propagation_constant, Complex64, MaterialProperties, ValidityLedger};

fn main() -> Result<(), Box<dyn Error>> {
    let mut material = MaterialProperties {
        relative_permittivity: Complex64::new(1.0, 0.0),
        relative_permeability: 1.0,
        conductivity_s_per_m: 0.0,
        validity: ValidityLedger::default(),
    };
    let vacuum = propagation_constant(1.0e6, &material)?;
    material.relative_permittivity = Complex64::new(4.0, 0.0);
    let medium = propagation_constant(1.0e6, &material)?;
    let cases = [
        ("lossless.attenuation", "Np/m", 0.0, medium.alpha_np_per_m),
        (
            "lossless.beta_ratio",
            "1",
            2.0,
            medium.beta_rad_per_m / vacuum.beta_rad_per_m,
        ),
        (
            "lossless.impedance_imag",
            "ohm",
            0.0,
            medium.intrinsic_impedance_ohm.im,
        ),
        (
            "lossless.impedance_ratio",
            "1",
            0.5,
            medium.intrinsic_impedance_ohm.re / vacuum.intrinsic_impedance_ohm.re,
        ),
        (
            "lossless.velocity_ratio",
            "1",
            0.5,
            medium.phase_velocity_m_per_s / vacuum.phase_velocity_m_per_s,
        ),
        (
            "lossless.wavelength_ratio",
            "1",
            0.5,
            medium.wavelength_m / vacuum.wavelength_m,
        ),
    ];
    let mut registry = ReferenceRegistry::new();
    let mut observations = Vec::new();
    for (id, unit, expected, actual) in cases {
        registry.register(ReferenceCase {
            id: id.into(),
            unit: unit.into(),
            source: "Closed-form lossless homogeneous dielectric identities".into(),
            assumptions: "1 MHz; relative permittivity 4; relative permeability 1; zero conductivity and dielectric loss; ratios to vacuum".into(),
            kind: ReferenceKind::Analytical,
            expected,
            tolerance: Tolerance {
                absolute: 1.0e-12,
                relative: 1.0e-12,
            },
        })?;
        observations.push((id, actual));
    }
    let report = registry.evaluate(&observations)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    if !report.passed {
        return Err("analytical reference mismatch".into());
    }
    Ok(())
}
