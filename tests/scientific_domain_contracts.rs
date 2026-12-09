use spectra_sim::scientific_validation::domain::{
    DomainAxis, DomainStatus, Quantity, ScopedReferenceRegistry, MAX_DOMAIN_AXES,
};
use spectra_sim::scientific_validation::{ReferenceCase, ReferenceKind, Tolerance};

fn axis() -> DomainAxis {
    DomainAxis {
        id: "temperature".into(),
        unit: "K".into(),
        minimum: 290.0,
        maximum: 300.0,
    }
}

fn registry() -> ScopedReferenceRegistry {
    let mut registry = ScopedReferenceRegistry::new(vec![axis()]).unwrap();
    registry
        .register(ReferenceCase {
            id: "sample".into(),
            unit: "1".into(),
            source: "Analytical fixture".into(),
            assumptions: "Synthetic scalar contract test".into(),
            kind: ReferenceKind::Analytical,
            expected: 2.0,
            tolerance: Tolerance {
                absolute: 0.01,
                relative: 0.0,
            },
        })
        .unwrap();
    registry
}

fn condition(value: f64) -> Quantity<'static> {
    Quantity {
        id: "temperature",
        unit: "K",
        value,
    }
}

fn observation(value: f64) -> Quantity<'static> {
    Quantity {
        id: "sample",
        unit: "1",
        value,
    }
}

#[test]
fn inclusive_domain_boundaries() {
    let registry = registry();
    for temperature in [290.0, 295.0, 300.0] {
        let report = registry
            .evaluate(&[condition(temperature)], &[observation(2.0)])
            .unwrap();
        assert!(report.passed);
        assert!(report.in_domain);
        assert_eq!(report.axes[0].status, DomainStatus::InDomain);
    }
}

#[test]
fn outside_domain_cannot_pass_even_with_exact_numerical_match() {
    let registry = registry();
    for temperature in [289.999, 300.001] {
        let report = registry
            .evaluate(&[condition(temperature)], &[observation(2.0)])
            .unwrap();
        assert!(!report.passed);
        assert!(report.numerical.passed);
        assert_eq!(report.axes[0].status, DomainStatus::OutsideDomain);
    }
}

#[test]
fn missing_and_nonfinite_conditions_are_explicit() {
    let registry = registry();
    let report = registry.evaluate(&[], &[observation(2.0)]).unwrap();
    assert!(!report.passed);
    assert_eq!(report.axes[0].status, DomainStatus::Missing);
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let report = registry
            .evaluate(&[condition(value)], &[observation(2.0)])
            .unwrap();
        assert!(!report.passed);
        assert_eq!(report.axes[0].status, DomainStatus::Invalid);
        assert!(report.axes[0].observed.is_none());
        let json = serde_json::to_value(report).unwrap();
        assert!(json["axes"][0]["observed"].is_null());
    }
}

#[test]
fn numerical_failure_and_missing_observation_do_not_pass() {
    let registry = registry();
    let report = registry
        .evaluate(&[condition(295.0)], &[observation(3.0)])
        .unwrap();
    assert!(report.in_domain);
    assert!(!report.passed);
    let report = registry.evaluate(&[condition(295.0)], &[]).unwrap();
    assert!(!report.passed);
}

#[test]
fn unknown_duplicate_and_wrong_units_fail_closed() {
    let registry = registry();
    let wrong = Quantity {
        unit: "C",
        ..condition(295.0)
    };
    assert!(registry.evaluate(&[wrong], &[observation(2.0)]).is_err());
    let wrong = Quantity {
        unit: "m",
        ..observation(2.0)
    };
    assert!(registry.evaluate(&[condition(295.0)], &[wrong]).is_err());
    let unknown = Quantity {
        id: "unknown",
        ..condition(295.0)
    };
    assert!(registry.evaluate(&[unknown], &[observation(2.0)]).is_err());
    assert!(registry
        .evaluate(&[condition(295.0), condition(295.0)], &[observation(2.0)])
        .is_err());
    assert!(registry
        .evaluate(&[condition(295.0)], &[observation(2.0), observation(2.0)])
        .is_err());
}

#[test]
fn invalid_axes_and_limits_are_rejected() {
    assert!(ScopedReferenceRegistry::new(vec![]).is_err());
    assert!(ScopedReferenceRegistry::new(vec![axis(), axis()]).is_err());
    assert!(ScopedReferenceRegistry::new(vec![axis(); MAX_DOMAIN_AXES + 1]).is_err());
    for (minimum, maximum) in [(300.0, 290.0), (f64::NAN, 300.0), (290.0, f64::INFINITY)] {
        let invalid = DomainAxis {
            minimum,
            maximum,
            ..axis()
        };
        assert!(ScopedReferenceRegistry::new(vec![invalid]).is_err());
    }
    let registry = registry();
    let conditions = vec![condition(295.0); MAX_DOMAIN_AXES + 1];
    assert!(registry.evaluate(&conditions, &[observation(2.0)]).is_err());
}

#[cfg(feature = "schema")]
#[test]
fn scoped_report_has_json_schema() {
    use spectra_sim::scientific_validation::domain::ScopedValidationReport;
    let schema = schemars::schema_for!(ScopedValidationReport);
    let value = serde_json::to_value(schema).unwrap();
    assert!(value["properties"]["in_domain"].is_object());
    assert!(value["properties"]["numerical"].is_object());
}
