//! Deterministic numerical regression checks for public mathematical APIs.

use spectra_sim::{
    propagate_stack, propagation_constant, Complex64, MaterialProperties, MediumLayer, MediumStack,
    Polarization, ValidityLedger, Vec3,
};

fn dielectric(loss: f64) -> MaterialProperties {
    MaterialProperties {
        relative_permittivity: Complex64::new(4.0, -loss),
        relative_permeability: 1.0,
        conductivity_s_per_m: 0.0,
        validity: ValidityLedger::default(),
    }
}

#[test]
fn complex_sqrt_preserves_small_loss_terms() {
    for loss in [1.0e-8, 1.0e-12, 1.0e-20, 1.0e-100] {
        let root = Complex64::new(4.0, -loss).sqrt();
        assert!(root.im < 0.0);
        assert!((root.re - 2.0).abs() < 1.0e-12);
        assert!((2.0 * root.re * root.im / -loss - 1.0).abs() < 1.0e-12);
    }
}

#[test]
fn complex_sqrt_is_stable_across_scales_and_quadrants() {
    for scale in [1.0e-300, 1.0, 1.0e300] {
        for (x, y) in [(0.8, 0.6), (-0.8, 0.6), (-0.8, -0.6), (0.8, -0.6)] {
            let root = Complex64::new(scale * x, scale * y).sqrt();
            let normalized = root.scale(1.0 / scale.sqrt());
            let squared = normalized * normalized;
            assert!(root.re >= 0.0);
            assert!((squared.re - x).abs() < 1.0e-12);
            assert!((squared.im - y).abs() < 1.0e-12);
        }
    }
    assert_eq!(Complex64::ZERO.sqrt(), Complex64::ZERO);
    let extreme = Complex64::new(f64::MAX, f64::MAX).sqrt();
    assert!(extreme.re.is_finite() && extreme.im.is_finite());
}

#[test]
fn normalization_rejects_invalid_or_overflowing_vectors() {
    for x in [f64::NAN, f64::INFINITY, f64::MAX] {
        assert!(Vec3 { x, y: 1.0, z: 1.0 }.normalized().is_err());
    }
}

#[test]
fn small_material_loss_has_finite_skin_depth() {
    let result = propagation_constant(1.0e6, &dielectric(1.0e-20)).unwrap();
    assert!(result.alpha_np_per_m > 0.0);
    assert!(result.skin_depth_m.is_finite());
    assert!((result.alpha_np_per_m * result.skin_depth_m - 1.0).abs() < 1.0e-12);
    let lossless = propagation_constant(1.0e6, &dielectric(0.0)).unwrap();
    assert_eq!(lossless.alpha_np_per_m, 0.0);
    assert!(lossless.skin_depth_m.is_infinite());
}

#[test]
fn material_api_rejects_unrepresentable_extremes() {
    assert!(propagation_constant(f64::MAX, &dielectric(0.0)).is_err());
    assert!(propagation_constant(f64::MIN_POSITIVE, &dielectric(0.0)).is_err());
}

#[test]
fn zero_thickness_stack_still_validates_all_inputs() {
    let stack = MediumStack::new(vec![MediumLayer::new(Some(0.0), dielectric(0.0)).unwrap()])
        .unwrap();
    assert!(propagate_stack(&stack, 0.0, 0.0, Polarization::Te).is_err());
    assert!(propagate_stack(&stack, 1.0e6, f64::NAN, Polarization::Te).is_err());
    let result = propagate_stack(&stack, 1.0e6, 0.0, Polarization::Te).unwrap();
    assert_eq!(result.complex_gain, Complex64::new(1.0, 0.0));
}

#[test]
fn stack_revalidates_public_fields() {
    let invalid = MediumLayer {
        thickness_m: Some(-1.0),
        material: dielectric(0.0),
    };
    assert!(MediumStack::new(vec![invalid.clone()]).is_err());
    let bypass = MediumStack {
        layers: vec![invalid],
    };
    assert!(propagate_stack(&bypass, 1.0e6, 0.0, Polarization::Te).is_err());
    let invalid_material = MediumStack {
        layers: vec![MediumLayer {
            thickness_m: None,
            material: dielectric(-1.0),
        }],
    };
    assert!(propagate_stack(&invalid_material, 1.0e6, 0.0, Polarization::Te).is_err());
}
