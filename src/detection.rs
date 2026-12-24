//! Cell-averaging CFAR detection with a square-law detector in white Gaussian
//! noise, and its exact probabilities.

use serde::{Deserialize, Serialize};

use crate::{db_to_linear, linear_to_db, DeterministicRng, Result, SimError};

const MAX_REFERENCE_CELLS: u16 = 1024;

/// Detector of one radar dwell.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CfarSpec {
    /// Probability of false alarm per resolution cell.
    pub pfa: f64,
    /// Noise-only cells averaged to estimate the noise power.
    pub reference_cells: u16,
}

/// Outcome of the detector on one dwell.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct DetectionOutcome {
    pub detected: bool,
    /// SNR of this dwell after coherent integration.
    pub integrated_snr_db: f64,
    /// Probability of detection over the Swerling I fluctuation, at the mean
    /// integrated SNR. Absent for targets with another fluctuation law.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pd_swerling1: Option<f64>,
}

impl CfarSpec {
    pub fn validate(&self) -> Result<()> {
        if !(self.pfa > 0.0 && self.pfa < 1.0) {
            return Err(SimError::InvalidArgument(
                "detection: pfa must be between 0 and 1".into(),
            ));
        }
        if !(1..=MAX_REFERENCE_CELLS).contains(&self.reference_cells) {
            return Err(SimError::InvalidArgument(
                "detection: reference_cells must be 1 to 1024".into(),
            ));
        }
        Ok(())
    }

    /// Threshold over the mean of the reference cells:
    /// `N (pfa^(-1/N) - 1)`.
    pub fn threshold_factor(&self) -> f64 {
        cfar_factor(self.pfa, usize::from(self.reference_cells))
    }

    /// Probability of detecting a Swerling I target of mean linear SNR `snr`:
    /// `(1 + alpha / (N (1 + snr)))^-N`.
    pub fn pd_swerling1(&self, snr: f64) -> f64 {
        let n = f64::from(self.reference_cells);
        (-n * (self.threshold_factor() / (n * (1.0 + snr))).ln_1p()).exp()
    }

    /// Draws the cell under test and the reference cells for a target of linear
    /// SNR `snr` in this dwell, and applies the threshold.
    pub(crate) fn draw(&self, snr: f64, rng: &mut DeterministicRng) -> Result<bool> {
        let std = 0.5_f64.sqrt();
        let re = snr.sqrt() + rng.normal(0.0, std)?;
        let im = rng.normal(0.0, std)?;
        let mut sum = 0.0;
        for _ in 0..self.reference_cells {
            // Unit mean exponential noise power.
            sum += -(1.0 - rng.unit_f64()).ln();
        }
        let noise = sum / f64::from(self.reference_cells);
        Ok(re * re + im * im > self.threshold_factor() * noise)
    }

    pub(crate) fn outcome(
        &self,
        integrated_snr: f64,
        mean_integrated_snr_db: Option<f64>,
        rng: &mut DeterministicRng,
    ) -> Result<DetectionOutcome> {
        Ok(DetectionOutcome {
            detected: self.draw(integrated_snr, rng)?,
            integrated_snr_db: linear_to_db(integrated_snr),
            pd_swerling1: mean_integrated_snr_db.map(|db| self.pd_swerling1(db_to_linear(db))),
        })
    }
}

fn cfar_factor(pfa: f64, cells: usize) -> f64 {
    let n = cells as f64;
    n * (-pfa.ln() / n).exp_m1()
}

/// Cells of a power profile (linear units) that exceed the cell-averaging CFAR
/// threshold. Up to `training` cells are averaged on each side, outside
/// `guard` cells; near the ends the factor follows the number available, so
/// the false alarm probability holds everywhere.
pub fn ca_cfar(power: &[f64], guard: usize, training: usize, pfa: f64) -> Result<Vec<usize>> {
    if !(pfa > 0.0 && pfa < 1.0) || training == 0 {
        return Err(SimError::InvalidArgument(
            "detection: pfa must be between 0 and 1 and training at least 1".into(),
        ));
    }
    if power.iter().any(|p| !(p.is_finite() && *p >= 0.0)) {
        return Err(SimError::InvalidArgument(
            "detection: power cells must be finite and non-negative".into(),
        ));
    }
    let mut hits = Vec::new();
    for (index, &cell) in power.iter().enumerate() {
        let left_end = index.saturating_sub(guard);
        let left = &power[left_end.saturating_sub(training)..left_end];
        let right_start = index
            .saturating_add(guard)
            .saturating_add(1)
            .min(power.len());
        let right = &power[right_start..right_start.saturating_add(training).min(power.len())];
        let cells = left.len() + right.len();
        if cells == 0 {
            continue;
        }
        let mean = left.iter().chain(right).sum::<f64>() / cells as f64;
        if cell > cfar_factor(pfa, cells) * mean {
            hits.push(index);
        }
    }
    Ok(hits)
}
