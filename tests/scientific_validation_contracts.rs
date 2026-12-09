use spectra_sim::scientific_validation::{
    CheckStatus, ReferenceCase, ReferenceKind, ReferenceRegistry, Tolerance, MAX_REFERENCE_CASES,
};
use spectra_sim::SimError;

fn case(id: &str, expected: f64) -> ReferenceCase {
    ReferenceCase {
        id: id.into(),
        unit: "1".into(),
        source: "Analytical fixture".into(),
        assumptions: "Dimensionless finite scalar".into(),
        kind: ReferenceKind::Analytical,
        expected,
        tolerance: Tolerance {
            absolute: 0.125,
            relative: 0.0625,
        },
    }
}

#[test]
fn tolerance_boundaries_and_negative_reference() {
    let mut registry = ReferenceRegistry::new();
    registry.register(case("small", 0.0)).unwrap();
    registry.register(case("large", -16.0)).unwrap();
    let report = registry
        .evaluate(&[("small", 0.125), ("large", -15.0)])
        .unwrap();
    assert!(report.passed);
    assert_eq!(report.results[0].threshold, 1.0);
    let report = registry
        .evaluate(&[("small", 0.126), ("large", -14.999)])
        .unwrap();
    assert!(!report.passed);
    assert!(report
        .results
        .iter()
        .all(|row| row.status == CheckStatus::Fail));
}

#[test]
fn missing_nonfinite_and_overflow_never_pass_or_serialize_nonfinite() {
    let mut registry = ReferenceRegistry::new();
    registry.register(case("missing", 0.0)).unwrap();
    registry.register(case("nan", 0.0)).unwrap();
    registry.register(case("overflow", f64::MAX)).unwrap();
    let report = registry
        .evaluate(&[("nan", f64::NAN), ("overflow", -f64::MAX)])
        .unwrap();
    assert!(!report.passed);
    assert_eq!(report.results[0].status, CheckStatus::Missing);
    assert_eq!(report.results[1].status, CheckStatus::InvalidObservation);
    assert_eq!(report.results[1].observed, None);
    assert_eq!(report.results[2].status, CheckStatus::InvalidObservation);
    assert_eq!(report.results[2].absolute_error, None);
    let json = serde_json::to_value(&report).unwrap();
    assert!(json["results"][1]["observed"].is_null());
    assert!(json["results"][2]["absolute_error"].is_null());
}

#[test]
fn identity_conflict_and_order_contract() {
    let mut registry = ReferenceRegistry::new();
    registry.register(case("b", 2.0)).unwrap();
    registry.register(case("a", 1.0)).unwrap();
    registry.register(case("a", 1.0)).unwrap();
    assert_eq!(registry.len(), 2);
    assert!(registry.register(case("a", 9.0)).is_err());
    let first = registry.evaluate(&[("b", 2.0), ("a", 1.0)]).unwrap();
    let second = registry.evaluate(&[("a", 1.0), ("b", 2.0)]).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.results[0].reference.id, "a");
}

#[test]
fn invalid_reference_metadata_and_tolerance_are_rejected() {
    let mut registry = ReferenceRegistry::new();
    for id in ["", "../bad", "bad name", "bad\nname"] {
        assert!(registry.register(case(id, 0.0)).is_err());
    }
    assert!(registry.register(case("nan", f64::NAN)).is_err());
    for relative in [-1.0, 1.1, f64::INFINITY] {
        let mut reference = case("bad", 1.0);
        reference.tolerance.relative = relative;
        assert!(registry.register(reference).is_err());
    }
    let mut reference = case("bad", 1.0);
    reference.tolerance.absolute = -1.0;
    assert!(registry.register(reference).is_err());
    let mut reference = case("bad", 1.0);
    reference.assumptions = "x".repeat(1025);
    assert!(registry.register(reference).is_err());
    assert!(registry.is_empty());
}

#[test]
fn bounded_registry_and_observations() {
    let mut registry = ReferenceRegistry::new();
    for index in 0..MAX_REFERENCE_CASES {
        registry
            .register(case(&format!("case-{index}"), 1.0))
            .unwrap();
    }
    assert!(matches!(
        registry.register(case("overflow", 1.0)),
        Err(SimError::DimensionLimit { .. })
    ));
    registry.register(case("case-0", 1.0)).unwrap();
    let observations = vec![("case-0", 1.0); MAX_REFERENCE_CASES + 1];
    assert!(matches!(
        registry.evaluate(&observations),
        Err(SimError::DimensionLimit { .. })
    ));
    assert_eq!(registry.len(), MAX_REFERENCE_CASES);
}

#[test]
fn malformed_observations_and_empty_registry_fail_closed() {
    let mut registry = ReferenceRegistry::new();
    assert!(registry.evaluate(&[]).is_err());
    registry.register(case("a", 1.0)).unwrap();
    assert!(registry.evaluate(&[("unknown", 1.0)]).is_err());
    assert!(registry.evaluate(&[("a", 1.0), ("a", 1.0)]).is_err());
    assert!(!registry.evaluate(&[]).unwrap().passed);
}

#[cfg(feature = "schema")]
#[test]
fn report_has_versioned_json_schema() {
    use spectra_sim::scientific_validation::ScientificValidationReport;
    let schema = schemars::schema_for!(ScientificValidationReport);
    let value = serde_json::to_value(schema).unwrap();
    assert!(value["properties"]["schema_version"].is_object());
    assert!(value["properties"]["results"].is_object());
}
