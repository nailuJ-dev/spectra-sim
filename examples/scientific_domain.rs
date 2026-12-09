//! Verify a vacuum material phase velocity against the exact SI reference.

use std::error::Error;

use spectra_sim::scientific_validation::domain::{DomainAxis, Quantity, ScopedReferenceRegistry};
use spectra_sim::scientific_validation::{ReferenceCase, ReferenceKind, Tolerance};
use spectra_sim::{propagation_constant, Complex64, MaterialProperties, ValidityLedger};

fn main() -> Result<(), Box<dyn Error>> {
    let mut registry = ScopedReferenceRegistry::new(vec![DomainAxis {
        id: "frequency".into(),
        unit: "Hz".into(),
        minimum: 1.0e6,
        maximum: 1.0e6,
    }])?;
    registry.register(ReferenceCase {
        id: "vacuum.phase_velocity".into(),
        unit: "m/s".into(),
        source: "https://www.bipm.org/en/si-base-units/metre".into(),
        assumptions: "Ideal vacuum; 1 MHz; relative permittivity and permeability 1; zero conductivity and dielectric loss".into(),
        kind: ReferenceKind::Analytical,
        expected: 299_792_458.0,
        tolerance: Tolerance {
            absolute: 0.001,
            relative: 0.0,
        },
    })?;
    let material = MaterialProperties {
        relative_permittivity: Complex64::new(1.0, 0.0),
        relative_permeability: 1.0,
        conductivity_s_per_m: 0.0,
        validity: ValidityLedger::default(),
    };
    let observed = propagation_constant(1.0e6, &material)?;
    let report = registry.evaluate(
        &[Quantity {
            id: "frequency",
            unit: "Hz",
            value: 1.0e6,
        }],
        &[Quantity {
            id: "vacuum.phase_velocity",
            unit: "m/s",
            value: observed.phase_velocity_m_per_s,
        }],
    )?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    if !report.passed {
        return Err("SI reference verification failed".into());
    }
    Ok(())
}
