//! Bounded numerical reference evidence; not a scientific certification authority.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::provenance::BuildProvenance;
use crate::{Result, SimError};

pub mod domain;

pub const MAX_REFERENCE_CASES: usize = 256;
pub const REPORT_SCHEMA_VERSION: u32 = 1;
const MAX_TEXT_BYTES: usize = 1024;
const MAX_ID_BYTES: usize = 96;

/// Declared reference type, not independently verified by the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ReferenceKind {
    Analytical,
    IndependentImplementation,
    PublishedDataset,
    Measurement,
}

/// A symmetric absolute error threshold relative to the reference magnitude.
/// The effective threshold is max(absolute, relative * abs(expected)).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Tolerance {
    pub absolute: f64,
    pub relative: f64,
}

impl Tolerance {
    fn validate(self) -> Result<()> {
        if !self.absolute.is_finite()
            || self.absolute < 0.0
            || !self.relative.is_finite()
            || !(0.0..=1.0).contains(&self.relative)
        {
            return Err(invalid("invalid reference tolerance"));
        }
        Ok(())
    }

    fn threshold(self, expected: f64) -> f64 {
        self.absolute.max(self.relative * expected.abs())
    }
}

/// One scalar observable and the reference assumptions under which it is valid.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReferenceCase {
    pub id: String,
    pub unit: String,
    pub source: String,
    pub assumptions: String,
    pub kind: ReferenceKind,
    pub expected: f64,
    pub tolerance: Tolerance,
}

fn invalid(message: &str) -> SimError {
    SimError::InvalidArgument(message.into())
}

fn valid_text(value: &str) -> bool {
    value.len() <= MAX_TEXT_BYTES && !value.trim().is_empty() && !value.contains(char::is_control)
}

impl ReferenceCase {
    fn validate(&self) -> Result<()> {
        if self.id.is_empty()
            || self.id.len() > MAX_ID_BYTES
            || !self.id.as_bytes()[0].is_ascii_alphanumeric()
            || !self
                .id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
            || ![&self.unit, &self.source, &self.assumptions]
                .iter()
                .all(|value| valid_text(value))
        {
            return Err(invalid("invalid reference identity or metadata"));
        }
        if !self.expected.is_finite() {
            return Err(SimError::NonFinite);
        }
        self.tolerance.validate()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Pass,
    Fail,
    Missing,
    InvalidObservation,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReferenceResult {
    pub reference: ReferenceCase,
    pub observed: Option<f64>,
    pub absolute_error: Option<f64>,
    pub threshold: f64,
    pub status: CheckStatus,
}

/// A deterministic, output-only report; the build context is informational.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScientificValidationReport {
    pub schema_version: u32,
    pub build: BuildProvenance,
    pub passed: bool,
    pub results: Vec<ReferenceResult>,
}

/// Bounded catalogue of immutable, validated reference definitions.
#[derive(Debug, Default)]
pub struct ReferenceRegistry {
    cases: BTreeMap<String, ReferenceCase>,
}

impl ReferenceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Repeating an identical definition is idempotent; conflicts are rejected.
    pub fn register(&mut self, case: ReferenceCase) -> Result<()> {
        case.validate()?;
        if let Some(existing) = self.cases.get(&case.id) {
            return if existing == &case {
                Ok(())
            } else {
                Err(invalid("conflicting reference case"))
            };
        }
        if self.cases.len() == MAX_REFERENCE_CASES {
            return Err(SimError::DimensionLimit {
                actual: MAX_REFERENCE_CASES + 1,
                max: MAX_REFERENCE_CASES,
            });
        }
        self.cases.insert(case.id.clone(), case);
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.cases.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cases.is_empty()
    }

    /// Evaluate observations keyed by case ID, already expressed in its unit.
    /// Missing, non-finite and unrepresentable errors cannot pass. Unknown or
    /// duplicate IDs are malformed input, not silently discarded observations.
    /// Results are sorted by ID, regardless of registration/observation order.
    pub fn evaluate(&self, observations: &[(&str, f64)]) -> Result<ScientificValidationReport> {
        if self.is_empty() {
            return Err(invalid("empty reference registry"));
        }
        if observations.len() > MAX_REFERENCE_CASES {
            return Err(SimError::DimensionLimit {
                actual: observations.len(),
                max: MAX_REFERENCE_CASES,
            });
        }
        let mut values = BTreeMap::new();
        for &(id, value) in observations {
            if id.len() > MAX_ID_BYTES || !self.cases.contains_key(id) {
                return Err(invalid("unknown observation ID"));
            }
            if values.insert(id, value).is_some() {
                return Err(invalid("duplicate observation ID"));
            }
        }
        let results: Vec<_> = self
            .cases
            .values()
            .map(|case| check(case, values.get(case.id.as_str()).copied()))
            .collect();
        Ok(ScientificValidationReport {
            schema_version: REPORT_SCHEMA_VERSION,
            build: BuildProvenance::current(),
            passed: results
                .iter()
                .all(|result| result.status == CheckStatus::Pass),
            results,
        })
    }
}

fn check(case: &ReferenceCase, value: Option<f64>) -> ReferenceResult {
    let threshold = case.tolerance.threshold(case.expected);
    let observed = value.filter(|value| value.is_finite());
    let absolute_error = observed
        .map(|actual| (actual - case.expected).abs())
        .filter(|error| error.is_finite());
    let status = match (value, absolute_error) {
        (None, _) => CheckStatus::Missing,
        (Some(_), None) => CheckStatus::InvalidObservation,
        (Some(_), Some(error)) if error <= threshold => CheckStatus::Pass,
        (Some(_), Some(_)) => CheckStatus::Fail,
    };
    ReferenceResult {
        reference: case.clone(),
        observed,
        absolute_error,
        threshold,
        status,
    }
}
