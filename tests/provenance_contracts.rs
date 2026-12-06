use spectra_sim::provenance::BuildProvenance;
use spectra_sim::{ModelMaturity, ModelMetadata, ReplayManifest, ValidityLedger};

fn model() -> ModelMetadata {
    ModelMetadata {
        name: "reference-model".into(),
        version: "1".into(),
        reference: "Analytical reference".into(),
        maturity: ModelMaturity::ValidatedWithWarnings,
        valid_frequency_hz: Some((1.0, 10.0)),
        valid_temperature_c: None,
        valid_salinity_psu: None,
    }
}

#[test]
fn build_context_is_stable_and_serializable() {
    let a = BuildProvenance::current();
    assert_eq!(a, BuildProvenance::current());
    assert_eq!(a.package_version, env!("CARGO_PKG_VERSION"));
    assert!(a.target.is_some());
    assert!(a.profile.is_some());
    let json = serde_json::to_string(&a).unwrap();
    let b: BuildProvenance = serde_json::from_str(&json).unwrap();
    assert_eq!(a, b);
}

#[test]
fn registry_is_idempotent_and_rejects_conflicts() {
    let mut ledger = ValidityLedger::default();
    let m = model();
    ledger.register_model(m.clone()).unwrap();
    ledger.register_model(m.clone()).unwrap();
    assert_eq!(ledger.models().len(), 1);
    assert_eq!(ledger.issues().len(), 1);
    let mut conflict = m;
    conflict.reference = "Different reference".into();
    assert!(ledger.register_model(conflict).is_err());
    assert_eq!(ledger.models().len(), 1);
}

#[test]
fn registry_rejects_invalid_ranges_without_mutation() {
    let mut ledger = ValidityLedger::default();
    for interval in [(10.0, 1.0), (-1.0, 1.0), (0.0, f64::INFINITY)] {
        let mut m = model();
        m.valid_frequency_hz = Some(interval);
        assert!(ledger.register_model(m).is_err());
    }
    assert!(ledger.models().is_empty());
    assert!(ledger.issues().is_empty());
}

fn manifest() -> ReplayManifest {
    ReplayManifest {
        schema_version: "spectra-sim-replay-v1".into(),
        seed: 1,
        scenario_sha256: "a".repeat(64),
        output_sha256: "b".repeat(64),
        simulator_version: "0.5.0".into(),
        output_schema_version: "unversioned".into(),
    }
}

#[test]
fn replay_envelope_validates_legacy_and_rejects_bad_hashes() {
    let mut m = manifest();
    assert!(m.validate().is_ok());
    for bad in ["abc".into(), "G".repeat(64), "A".repeat(64)] {
        m.output_sha256 = bad;
        assert!(m.validate().is_err());
    }
}

#[test]
fn replay_envelope_rejects_unknown_schema_and_control_chars() {
    let mut m = manifest();
    m.schema_version = "unknown".into();
    assert!(m.validate().is_err());
    m = manifest();
    m.simulator_version = "invalid\nversion".into();
    assert!(m.validate().is_err());
}

#[test]
fn replay_rejects_inconsistent_seed_before_running() {
    use spectra_sim::{canonical_sha256, verify_replay, RunKind, Scenario};

    let mut scenario: Scenario =
        serde_json::from_str(include_str!("../examples/scenarios/sigint_urban.json")).unwrap();
    // No simulation job: the envelope must be rejected before dispatch.
    scenario.sigint_job = None;
    scenario.cuas_job = None;
    let mut m = manifest();
    m.scenario_sha256 = canonical_sha256(&scenario).unwrap();
    m.seed = scenario.seed.wrapping_add(1);
    let error = verify_replay(&scenario, &m, RunKind::Sigint).unwrap_err();
    assert!(error.to_string().contains("seed does not match"));
}
