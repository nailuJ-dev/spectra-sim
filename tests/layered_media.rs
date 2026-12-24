use spectra_sim::{
    fresnel_coefficients, propagate_stack, water_properties, MaterialProperties, MediumLayer,
    MediumStack, Polarization, ValidityLedger, WaterPermittivityModel, WaterState,
};

use spectra_sim::materials::Complex64;

fn air() -> MaterialProperties {
    MaterialProperties {
        relative_permittivity: Complex64::new(1.0006, 0.0),
        relative_permeability: 1.0,
        conductivity_s_per_m: 0.0,
        validity: ValidityLedger::default(),
    }
}

#[test]
fn identical_media_have_negligible_reflection() {
    let f = fresnel_coefficients(1.0e9, &air(), &air(), 0.0, Polarization::Te).unwrap();
    assert!(f.reflection.abs() < 1e-9);
    assert!((f.transmission.abs() - 1.0).abs() < 1e-9);
}

#[test]
fn a_seawater_layer_reduces_complex_amplitude() {
    let sea = water_properties(
        100_000.0,
        &WaterState::new(15.0, 35.0).unwrap(),
        WaterPermittivityModel::ConductiveLowFrequency,
    )
    .unwrap();
    let stack = MediumStack::new(vec![
        MediumLayer::new(Some(0.0), air()).unwrap(),
        MediumLayer::new(Some(5.0), sea).unwrap(),
    ])
    .unwrap();
    let out = propagate_stack(&stack, 100_000.0, 0.0, Polarization::Te).unwrap();
    assert!(out.complex_gain.abs() < 1.0);
    assert!(out.attenuation_db > 0.0);
}

const C_MPS: f64 = 299_792_458.0;

fn dielectric(relative_permittivity: f64) -> MaterialProperties {
    MaterialProperties {
        relative_permittivity: Complex64::new(relative_permittivity, 0.0),
        relative_permeability: 1.0,
        conductivity_s_per_m: 0.0,
        validity: ValidityLedger::default(),
    }
}

fn stack(layers: &[(Option<f64>, MaterialProperties)]) -> MediumStack {
    MediumStack::new(
        layers
            .iter()
            .map(|(d, m)| MediumLayer::new(*d, m.clone()).unwrap())
            .collect(),
    )
    .unwrap()
}

/// Vacuum wavenumber consistent with the crate's mu0 and eps0 constants.
fn k0(frequency_hz: f64) -> f64 {
    std::f64::consts::TAU * frequency_hz / C_MPS
}

#[test]
fn quarter_wave_matching_layer_transmits_all_power() {
    let f = 1.0e9;
    let d = C_MPS / f / (4.0 * 2.0);
    let s = stack(&[
        (None, dielectric(1.0)),
        (Some(d), dielectric(4.0)),
        (None, dielectric(16.0)),
    ]);
    let out = propagate_stack(&s, f, 0.0, Polarization::Te).unwrap();
    // Matched: n_exit |t|^2 = n_incident, so |t| = sqrt(1/4).
    assert!((out.complex_gain.abs() - 0.5).abs() < 1e-8);
}

#[test]
fn half_wave_slab_is_transparent_with_inverted_phase() {
    let f = 1.0e9;
    let d = C_MPS / f / (2.0 * 2.0);
    let s = stack(&[
        (None, dielectric(1.0)),
        (Some(d), dielectric(4.0)),
        (None, dielectric(1.0)),
    ]);
    let out = propagate_stack(&s, f, 0.0, Polarization::Te).unwrap();
    assert!((out.complex_gain.re + 1.0).abs() < 1e-8);
    assert!(out.complex_gain.im.abs() < 1e-8);
}

#[test]
fn oblique_slab_matches_the_airy_formula_at_the_refracted_angle() {
    let (f, d, theta) = (1.0e9, 0.2_f64, 60.0_f64.to_radians());
    let s = stack(&[
        (None, dielectric(1.0)),
        (Some(d), dielectric(4.0)),
        (None, dielectric(1.0)),
    ]);
    let cos_i = theta.cos();
    let cos_t = (1.0 - (theta.sin() / 2.0).powi(2)).sqrt();
    let phase = k0(f) * 2.0 * d * cos_t;
    // Interface reflection seen from air, for tangential E.
    let r_te = (cos_i - 2.0 * cos_t) / (cos_i + 2.0 * cos_t);
    let r_tm = (cos_t - 2.0 * cos_i) / (cos_t + 2.0 * cos_i);
    for (polarization, r) in [(Polarization::Te, r_te), (Polarization::Tm, r_tm)] {
        let out = propagate_stack(&s, f, theta, polarization).unwrap();
        // t = (1 - r^2) e^{-j phase} / (1 - r^2 e^{-2j phase})
        let num = Complex64::from_polar(1.0 - r * r, -phase);
        let den = Complex64::new(1.0, 0.0) - Complex64::from_polar(r * r, -2.0 * phase);
        let expected = num / den;
        assert!(
            (out.complex_gain - expected).abs() < 1e-8,
            "{polarization:?}: {:?} expected {expected:?}",
            out.complex_gain
        );
    }
}

#[test]
fn single_interface_matches_fresnel_transmission() {
    let (a, b) = (dielectric(1.0), dielectric(2.25));
    let s = stack(&[(None, a.clone()), (None, b.clone())]);
    for polarization in [Polarization::Te, Polarization::Tm] {
        let theta = 50.0_f64.to_radians();
        let out = propagate_stack(&s, 1.0e9, theta, polarization).unwrap();
        let fresnel = fresnel_coefficients(1.0e9, &a, &b, theta, polarization).unwrap();
        assert!((out.complex_gain - fresnel.transmission).abs() < 1e-12);
    }
}

#[test]
fn refracted_phase_advance_uses_the_normal_wavenumber() {
    let (f, theta) = (1.0e9, 60.0_f64.to_radians());
    let gain = |depth: f64| {
        let s = stack(&[(None, dielectric(1.0)), (Some(depth), dielectric(81.0))]);
        propagate_stack(&s, f, theta, Polarization::Te)
            .unwrap()
            .complex_gain
    };
    let kz = k0(f) * (81.0 - theta.sin().powi(2)).sqrt();
    let ratio = gain(2.0) / gain(1.0);
    assert!((ratio - Complex64::from_polar(1.0, -kz)).abs() < 1e-7);
}

#[test]
fn field_beyond_the_critical_angle_is_evanescent() {
    let (f, theta) = (1.0e9, 45.0_f64.to_radians());
    let gain = |depth: f64| {
        let s = stack(&[(None, dielectric(4.0)), (Some(depth), dielectric(1.0))]);
        propagate_stack(&s, f, theta, Polarization::Te)
            .unwrap()
            .complex_gain
            .abs()
    };
    let decay = k0(f) * (4.0 * theta.sin().powi(2) - 1.0).sqrt();
    assert!((gain(0.2) / gain(0.1) - (-decay * 0.1).exp()).abs() < 1e-8);
}

#[test]
fn a_very_thick_lossy_slab_stays_finite() {
    let mut lossy = dielectric(80.0);
    lossy.conductivity_s_per_m = 4.0;
    let s = stack(&[
        (None, dielectric(1.0)),
        (Some(1_000.0), lossy),
        (None, dielectric(1.0)),
    ]);
    let out = propagate_stack(&s, 1.0e9, 0.3, Polarization::Tm).unwrap();
    assert!(out.complex_gain.abs() < 1e-100);
    assert!(out.attenuation_db.is_finite());
}

#[test]
fn conductivity_enters_the_refraction_angle() {
    // Seawater at 1 MHz, 80 deg from air: the wave refracts close to the normal.
    let mut sea = dielectric(80.0);
    sea.conductivity_s_per_m = 4.0;
    let theta = 80.0_f64.to_radians();
    let out = fresnel_coefficients(1.0e6, &dielectric(1.0), &sea, theta, Polarization::Te).unwrap();
    let loss = 4.0 / (std::f64::consts::TAU * 1.0e6 * 8.854_187_812_8e-12);
    let index = Complex64::new(80.0, -loss).sqrt();
    let sin_t = Complex64::new(theta.sin(), 0.0) / index;
    assert!((out.transmitted_angle_rad.re.to_degrees() - 0.149).abs() < 0.001);
    assert!((out.transmitted_angle_rad.re - sin_t.re.asin()).abs() < 1e-6);
}

#[test]
fn total_internal_reflection_phase_follows_the_decaying_wave() {
    let (glass, air) = (dielectric(4.0), dielectric(1.0));
    let theta = 45.0_f64.to_radians();
    let root = (theta.sin().powi(2) - 0.25).sqrt();
    // exp(+j omega t): the phases are positive for TE.
    for (polarization, expected) in [
        (Polarization::Te, 2.0 * (root / theta.cos()).atan()),
        (Polarization::Tm, -2.0 * (0.25 * theta.cos() / root).atan()),
    ] {
        let out = fresnel_coefficients(1.0e9, &glass, &air, theta, polarization).unwrap();
        assert!((out.reflection.abs() - 1.0).abs() < 1e-12);
        assert!(
            (out.reflection.arg() - expected).abs() < 1e-9,
            "{polarization:?}: {} expected {expected}",
            out.reflection.arg()
        );
    }
}

#[test]
fn single_interface_matches_the_stack_for_a_conductor() {
    let mut soil = dielectric(15.0);
    soil.conductivity_s_per_m = 0.1;
    let air = dielectric(1.0);
    let s = stack(&[(None, air.clone()), (None, soil.clone())]);
    for polarization in [Polarization::Te, Polarization::Tm] {
        let out = propagate_stack(&s, 1.0e8, 1.0, polarization).unwrap();
        let fresnel = fresnel_coefficients(1.0e8, &air, &soil, 1.0, polarization).unwrap();
        assert!((out.complex_gain - fresnel.transmission).abs() < 1e-12);
    }
}
