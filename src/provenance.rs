//! Build context for audit records, independent of the legacy replay schema.

use serde::{Deserialize, Serialize};

/// Informational build metadata, not a signed build attestation.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildProvenance {
    pub package_version: String,
    pub compiler: Option<String>,
    pub target: Option<String>,
    pub profile: Option<String>,
    pub declared_source_revision: Option<String>,
    pub rng_contract: String,
}

impl BuildProvenance {
    /// Capture compile-time context without timestamps or runtime network access.
    pub fn current() -> Self {
        Self {
            package_version: env!("CARGO_PKG_VERSION").into(),
            compiler: option_env!("SPECTRA_BUILD_RUSTC").map(str::to_owned),
            target: option_env!("SPECTRA_BUILD_TARGET").map(str::to_owned),
            profile: option_env!("SPECTRA_BUILD_PROFILE").map(str::to_owned),
            declared_source_revision: option_env!("SPECTRA_BUILD_REVISION").map(str::to_owned),
            rng_contract: "spectra-sim-splitmix64-box-muller-v1".into(),
        }
    }
}
