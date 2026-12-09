//! Explicit applicability checks for a common reference campaign domain.

use std::collections::BTreeMap;

use serde::Serialize;

use super::{
    invalid, valid_text, ReferenceCase, ReferenceRegistry, ScientificValidationReport,
    MAX_ID_BYTES, MAX_REFERENCE_CASES,
};
use crate::{Result, SimError};

pub const MAX_DOMAIN_AXES: usize = 8;
pub const DOMAIN_REPORT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DomainAxis {
    pub id: String,
    pub unit: String,
    pub minimum: f64,
    pub maximum: f64,
}

impl DomainAxis {
    fn validate(&self) -> Result<()> {
        if self.id.is_empty()
            || self.id.len() > MAX_ID_BYTES
            || !self.id.as_bytes()[0].is_ascii_alphanumeric()
            || !self
                .id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
            || !valid_text(&self.unit)
            || !self.minimum.is_finite()
            || !self.maximum.is_finite()
            || self.minimum > self.maximum
        {
            return Err(invalid("invalid domain axis"));
        }
        Ok(())
    }
}

/// A caller-supplied scalar in its explicitly declared unit.
#[derive(Debug, Clone, Copy)]
pub struct Quantity<'a> {
    pub id: &'a str,
    pub unit: &'a str,
    pub value: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DomainStatus {
    InDomain,
    OutsideDomain,
    Missing,
    Invalid,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AxisResult {
    pub axis: DomainAxis,
    pub observed: Option<f64>,
    pub status: DomainStatus,
}

/// A successful numerical comparison is insufficient if any axis is invalid.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScopedValidationReport {
    pub schema_version: u32,
    pub passed: bool,
    pub in_domain: bool,
    pub axes: Vec<AxisResult>,
    pub numerical: ScientificValidationReport,
}

/// A bounded campaign with one shared, explicit applicability domain.
/// Neither the declared domain nor the provenance is authenticated here.
#[derive(Debug)]
pub struct ScopedReferenceRegistry {
    axes: BTreeMap<String, DomainAxis>,
    registry: ReferenceRegistry,
}

impl ScopedReferenceRegistry {
    pub fn new(axes: Vec<DomainAxis>) -> Result<Self> {
        if axes.is_empty() {
            return Err(invalid("empty applicability domain"));
        }
        if axes.len() > MAX_DOMAIN_AXES {
            return Err(SimError::DimensionLimit {
                actual: axes.len(),
                max: MAX_DOMAIN_AXES,
            });
        }
        let mut map = BTreeMap::new();
        for axis in axes {
            axis.validate()?;
            if map.insert(axis.id.clone(), axis).is_some() {
                return Err(invalid("duplicate domain axis"));
            }
        }
        Ok(Self {
            axes: map,
            registry: ReferenceRegistry::new(),
        })
    }

    pub fn register(&mut self, case: ReferenceCase) -> Result<()> {
        self.registry.register(case)
    }

    /// Units must match exactly; no implicit unit conversion is performed.
    /// Unknown or duplicate IDs and mismatched units reject the evaluation.
    /// Missing and non-finite conditions produce explicit non-passing results.
    pub fn evaluate(
        &self,
        conditions: &[Quantity<'_>],
        observations: &[Quantity<'_>],
    ) -> Result<ScopedValidationReport> {
        if conditions.len() > MAX_DOMAIN_AXES {
            return Err(SimError::DimensionLimit {
                actual: conditions.len(),
                max: MAX_DOMAIN_AXES,
            });
        }
        if observations.len() > MAX_REFERENCE_CASES {
            return Err(SimError::DimensionLimit {
                actual: observations.len(),
                max: MAX_REFERENCE_CASES,
            });
        }
        let mut values = BTreeMap::new();
        for quantity in conditions {
            let axis = self
                .axes
                .get(quantity.id)
                .ok_or_else(|| invalid("unknown condition ID"))?;
            if quantity.unit != axis.unit {
                return Err(invalid("condition unit mismatch"));
            }
            if values.insert(quantity.id, quantity.value).is_some() {
                return Err(invalid("duplicate condition ID"));
            }
        }
        let mut numerical_values = Vec::with_capacity(observations.len());
        for quantity in observations {
            let case = self
                .registry
                .cases
                .get(quantity.id)
                .ok_or_else(|| invalid("unknown observation ID"))?;
            if quantity.unit != case.unit {
                return Err(invalid("observation unit mismatch"));
            }
            numerical_values.push((quantity.id, quantity.value));
        }
        let numerical = self.registry.evaluate(&numerical_values)?;
        let axes: Vec<_> = self
            .axes
            .values()
            .map(|axis| assess(axis, values.get(axis.id.as_str()).copied()))
            .collect();
        let in_domain = axes
            .iter()
            .all(|axis| axis.status == DomainStatus::InDomain);
        Ok(ScopedValidationReport {
            schema_version: DOMAIN_REPORT_VERSION,
            passed: in_domain && numerical.passed,
            in_domain,
            axes,
            numerical,
        })
    }
}

fn assess(axis: &DomainAxis, value: Option<f64>) -> AxisResult {
    let status = match value {
        None => DomainStatus::Missing,
        Some(value) if !value.is_finite() => DomainStatus::Invalid,
        Some(value) if value < axis.minimum || value > axis.maximum => DomainStatus::OutsideDomain,
        Some(_) => DomainStatus::InDomain,
    };
    AxisResult {
        axis: axis.clone(),
        observed: value.filter(|value| value.is_finite()),
        status,
    }
}
