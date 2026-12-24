use serde::{Deserialize, Serialize};

use crate::{Result, SimError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelMaturity {
    ValidatedReference,
    ValidatedWithWarnings,
    ExperimentalResearch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhysicsQuality {
    Validated,
    ValidatedWithWarnings,
    Extrapolated,
    Experimental,
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValiditySeverity {
    Warning,
    Extrapolation,
    Experimental,
    Invalid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ValidityIssue {
    pub component: String,
    pub message: String,
    pub severity: ValiditySeverity,
}

impl ValidityIssue {
    pub fn warning(component: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            component: component.into(),
            message: message.into(),
            severity: ValiditySeverity::Warning,
        }
    }

    pub fn extrapolation(component: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            component: component.into(),
            message: message.into(),
            severity: ValiditySeverity::Extrapolation,
        }
    }

    pub fn experimental(component: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            component: component.into(),
            message: message.into(),
            severity: ValiditySeverity::Experimental,
        }
    }

    pub fn invalid(component: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            component: component.into(),
            message: message.into(),
            severity: ValiditySeverity::Invalid,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelMetadata {
    pub name: String,
    pub version: String,
    pub reference: String,
    pub maturity: ModelMaturity,
    pub valid_frequency_hz: Option<(f64, f64)>,
    pub valid_temperature_c: Option<(f64, f64)>,
    pub valid_salinity_psu: Option<(f64, f64)>,
}

impl ModelMetadata {
    /// Verify the metadata contract, not the scientific truth of its claims.
    pub fn validate(&self) -> Result<()> {
        for value in [&self.name, &self.version, &self.reference] {
            if value.trim().is_empty() || value.len() > 4096 || value.contains(char::is_control) {
                return Err(SimError::InvalidArgument(
                    "invalid model metadata identifier or reference".into(),
                ));
            }
        }
        for (range, minimum) in [
            (self.valid_frequency_hz, 0.0),
            (self.valid_temperature_c, -273.15),
            (self.valid_salinity_psu, 0.0),
        ] {
            if let Some((lo, hi)) = range {
                if !lo.is_finite() || !hi.is_finite() || lo < minimum || lo > hi {
                    return Err(SimError::InvalidArgument(
                        "invalid model validity interval".into(),
                    ));
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[non_exhaustive]
pub struct ValidityLedger {
    models: Vec<ModelMetadata>,
    issues: Vec<ValidityIssue>,
}

impl ValidityLedger {
    pub fn models(&self) -> &[ModelMetadata] {
        &self.models
    }
    pub fn issues(&self) -> &[ValidityIssue] {
        &self.issues
    }

    pub fn push(&mut self, issue: ValidityIssue) {
        self.issues.push(issue);
    }

    pub fn record_model(
        &mut self,
        name: impl Into<String>,
        version: impl Into<String>,
        reference: impl Into<String>,
        maturity: ModelMaturity,
    ) {
        self.push_model(ModelMetadata {
            name: name.into(),
            version: version.into(),
            reference: reference.into(),
            maturity,
            valid_frequency_hz: None,
            valid_temperature_c: None,
            valid_salinity_psu: None,
        });
    }

    /// Register explicit, validated metadata without changing the legacy API.
    /// Identical registrations are idempotent; conflicting definitions fail.
    pub fn register_model(&mut self, metadata: ModelMetadata) -> Result<()> {
        metadata.validate()?;
        if let Some(existing) = self
            .models
            .iter()
            .find(|m| m.name == metadata.name && m.version == metadata.version)
        {
            if existing == &metadata {
                return Ok(());
            }
            return Err(SimError::InvalidArgument(
                "conflicting metadata for the same model version".into(),
            ));
        }
        self.push_model(metadata);
        Ok(())
    }

    fn push_model(&mut self, metadata: ModelMetadata) {
        let maturity = metadata.maturity;
        if maturity == ModelMaturity::ExperimentalResearch {
            self.issues.push(ValidityIssue::experimental(
                "model",
                "experimental research model enabled",
            ));
        } else if maturity == ModelMaturity::ValidatedWithWarnings {
            self.issues.push(ValidityIssue::warning(
                "model",
                "model enabled with documented caveats",
            ));
        }
        self.models.push(metadata);
    }

    pub fn quality(&self) -> PhysicsQuality {
        self.issues
            .iter()
            .fold(PhysicsQuality::Validated, |quality, issue| {
                let next = match issue.severity {
                    ValiditySeverity::Warning => PhysicsQuality::ValidatedWithWarnings,
                    ValiditySeverity::Extrapolation => PhysicsQuality::Extrapolated,
                    ValiditySeverity::Experimental => PhysicsQuality::Experimental,
                    ValiditySeverity::Invalid => PhysicsQuality::Invalid,
                };
                quality.max(next)
            })
    }
}
