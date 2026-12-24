use serde::{Deserialize, Serialize};

use crate::{
    db_to_linear, effective_directional_gain_dbi, link_budget, thermal_noise_dbm, Complex64,
    DeterministicRng, Emitter, Environment, OfdmSignal, PropagationModel, Receiver, Result,
    SimError, Waveform,
};

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IqSampleOut {
    pub i: f32,
    pub q: f32,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IqCaptureOut {
    pub id: String,
    pub timestamp_ms: u64,
    pub sample_rate_hz: f64,
    pub center_frequency_hz: f64,
    /// ADC full-scale voltage represented by a normalized sample magnitude of 1.
    pub full_scale_v: f64,
    /// ADC resolution used by the quantizer.
    pub adc_bits: u8,
    pub samples: Vec<IqSampleOut>,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SigintTruth {
    pub emitter_id: String,
    pub receiver_id: String,
    pub distance_m: f64,
    pub path_loss_db: f64,
    pub received_power_dbm: f64,
    pub thermal_noise_dbm: f64,
    pub snr_db: f64,
    pub radial_velocity_mps: f64,
    pub doppler_hz: f64,
    pub oscillator_offset_hz: f64,
    pub tx_effective_gain_dbi: f64,
    pub rx_effective_gain_dbi: f64,
    /// Fraction of generated complex samples for which either component reached
    /// or exceeded the normalized ADC rail before quantization.
    pub clipped_sample_fraction: f32,
    pub seed: u64,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SigintSimulation {
    pub capture: IqCaptureOut,
    pub truth: SigintTruth,
}

/// Antenna gains toward each other, cable and polarization losses removed.
pub(crate) fn link_gains_dbi(emitter: &Emitter, receiver: &Receiver) -> Result<(f64, f64)> {
    let tx = effective_directional_gain_dbi(
        &emitter.antenna,
        emitter.state,
        receiver.state.position_enu_m,
        emitter.center_frequency_hz,
    )? - emitter.antenna.cable_loss_db
        - emitter.antenna.polarization_loss_db;
    let rx = effective_directional_gain_dbi(
        &receiver.antenna,
        receiver.state,
        emitter.state.position_enu_m,
        emitter.center_frequency_hz,
    )? - receiver.antenna.cable_loss_db
        - receiver.antenna.polarization_loss_db;
    Ok((tx, rx))
}

/// Simulates one I/Q capture of an emitter seen by a receiver.
#[allow(clippy::too_many_arguments)]
pub fn simulate_iq(
    emitter: &Emitter,
    receiver: &Receiver,
    environment: Environment,
    propagation: PropagationModel,
    timestamp_ms: u64,
    sample_count: usize,
    seed: u64,
) -> Result<SigintSimulation> {
    simulate_iq_with_baseband(
        emitter,
        receiver,
        environment,
        propagation,
        timestamp_ms,
        sample_count,
        seed,
        |_| Ok(()),
    )
}

/// Same as [`simulate_iq`], with a caller-supplied change of the emitter's
/// complex baseband before transmission.
///
/// `transform` receives the `sample_count` samples of the waveform, taken at the
/// receiver sample rate and not scaled, before the channel, the receiver noise
/// and the receiver front end. It is meant to model the transmitter. The result
/// is scaled to the received power of the link budget, so a constant gain
/// applied by `transform` has no effect: the emitter power stays `tx_power_dbm`.
/// The Nyquist check covers the declared waveform only: content that
/// `transform` moves beyond half the sample rate aliases.
///
/// An error returned by `transform` is returned unchanged. A non-finite sample
/// or a signal without measurable power is rejected.
#[allow(clippy::too_many_arguments)]
pub fn simulate_iq_with_baseband(
    emitter: &Emitter,
    receiver: &Receiver,
    environment: Environment,
    propagation: PropagationModel,
    timestamp_ms: u64,
    sample_count: usize,
    seed: u64,
    transform: impl FnOnce(&mut [Complex64]) -> Result<()>,
) -> Result<SigintSimulation> {
    emitter.validate()?;
    receiver.validate()?;
    environment.validate()?;
    propagation.validate()?;
    if sample_count == 0 || sample_count > 16_384 {
        return Err(SimError::DimensionLimit {
            actual: sample_count,
            max: 16_384,
        });
    }

    let (tx_effective_gain_dbi, rx_effective_gain_dbi) = link_gains_dbi(emitter, receiver)?;

    let mut rng = DeterministicRng::new(seed);
    let budget = link_budget(
        emitter.tx_power_dbm,
        tx_effective_gain_dbi,
        rx_effective_gain_dbi,
        emitter.state,
        receiver.state,
        emitter.center_frequency_hz,
        environment,
        propagation,
        &mut rng,
    )?;
    // `thermal_noise_dbm` and `snr_db` are referred to the occupied bandwidth.
    // The samples carry white noise over the whole sampled bandwidth, at the
    // same power spectral density kTF.
    let occupied_bandwidth_hz = emitter.bandwidth_hz.min(receiver.sample_rate_hz);
    let noise_dbm = thermal_noise_dbm(
        occupied_bandwidth_hz,
        environment.temperature_k,
        receiver.noise_figure_db,
    )?;
    let snr_db = budget.received_power_dbm - noise_dbm;
    let sampled_snr = db_to_linear(snr_db) * (occupied_bandwidth_hz / receiver.sample_rate_hz);
    if !sampled_snr.is_finite() || sampled_snr <= 0.0 {
        return Err(SimError::InvalidArgument(
            "link SNR over the sampled bandwidth is not representable as a positive finite ratio"
                .into(),
        ));
    }
    let target_rms = receiver.agc_target_rms;

    // Pass 1: evaluate the deterministic baseband envelope and measure its
    // actual mean power. Duty-cycled and finite-window waveforms must not be
    // mistaken for unit-RMS signals.
    let mut envelope = Vec::with_capacity(sample_count);
    let mut mean_power = 0.0_f64;
    for index in 0..sample_count {
        let t = index as f64 / receiver.sample_rate_hz;
        envelope.push(waveform_sample(&emitter.waveform, t, emitter.bandwidth_hz)?);
    }
    transform(&mut envelope)?;
    for value in &envelope {
        mean_power += value.magnitude_squared();
    }
    mean_power /= sample_count as f64;
    if !mean_power.is_finite() {
        return Err(SimError::NonFinite);
    }
    if mean_power <= 1e-12 {
        return Err(SimError::InvalidArgument(
            "waveform produced no measurable power over the requested capture window".into(),
        ));
    }

    // The AGC levels the expected total power, signal plus noise, to the target.
    let signal_rms = target_rms / (1.0 + sampled_snr.recip()).sqrt();
    let noise_rms = target_rms / (1.0 + sampled_snr).sqrt();
    let agc_gain = signal_rms / mean_power.sqrt();
    let noise_component_std = noise_rms / 2.0_f64.sqrt();
    let oscillator_offset = emitter.center_frequency_hz * receiver.oscillator_ppm * 1e-6;
    let frequency_offset = budget.doppler_hz + oscillator_offset;
    let highest_hz = highest_frequency_hz(&emitter.waveform, frequency_offset);
    if highest_hz > receiver.sample_rate_hz / 2.0 {
        return Err(SimError::InvalidArgument(format!(
            "signal frequency {highest_hz} Hz exceeds the Nyquist limit of a {} Hz sample rate",
            receiver.sample_rate_hz
        )));
    }
    let front_end = FrontEnd::new(receiver);
    let mut phase_noise = 0.0_f64;
    let mut samples = Vec::with_capacity(sample_count);
    let mut clipped = 0usize;

    // Pass 2: carrier/CFO, phase noise, thermal noise, front-end IQ imbalance,
    // saturation accounting and quantization. The pseudo-random draw order is
    // stable for a fixed input and seed.
    for (index, base) in envelope.into_iter().enumerate() {
        let t = index as f64 / receiver.sample_rate_hz;
        phase_noise += rng.normal(0.0, receiver.phase_noise_rad_std)?;
        let phase = std::f64::consts::TAU * frequency_offset * t
            + phase_noise
            + budget.complex_channel.phase();
        let carrier = Complex64::from_polar(agc_gain, phase);
        let mut value = base * carrier;
        value.re += rng.normal(0.0, noise_component_std)?;
        value.im += rng.normal(0.0, noise_component_std)?;

        samples.push(front_end.sample(value, &mut clipped));
    }
    let clipped_sample_fraction = (clipped as f64 / sample_count as f64) as f32;

    Ok(SigintSimulation {
        capture: IqCaptureOut {
            id: format!("sim-{}-{}-{timestamp_ms}", emitter.id, receiver.id),
            timestamp_ms,
            sample_rate_hz: receiver.sample_rate_hz,
            center_frequency_hz: emitter.center_frequency_hz,
            full_scale_v: receiver.full_scale_v,
            adc_bits: receiver.adc_bits,
            samples,
        },
        truth: SigintTruth {
            emitter_id: emitter.id.clone(),
            receiver_id: receiver.id.clone(),
            distance_m: budget.distance_m,
            path_loss_db: budget.path_loss_db,
            received_power_dbm: budget.received_power_dbm,
            thermal_noise_dbm: noise_dbm,
            snr_db,
            radial_velocity_mps: budget.radial_velocity_mps,
            doppler_hz: budget.doppler_hz,
            oscillator_offset_hz: oscillator_offset,
            tx_effective_gain_dbi,
            rx_effective_gain_dbi,
            clipped_sample_fraction,
            seed,
        },
    })
}

/// Largest absolute baseband frequency of the carrier or of any subcarrier,
/// after the Doppler and oscillator shift. Pulse edges are not counted.
pub(crate) fn highest_frequency_hz(waveform: &Waveform, shift_hz: f64) -> f64 {
    match waveform {
        Waveform::ContinuousTone { offset_hz } | Waveform::PulseTrain { offset_hz, .. } => {
            (offset_hz + shift_hz).abs()
        }
        Waveform::Ofdm {
            subcarriers,
            subcarrier_spacing_hz,
        } => (*subcarriers as f64 - 1.0) / 2.0 * subcarrier_spacing_hz + shift_hz.abs(),
        Waveform::OfdmQam {
            subcarriers,
            subcarrier_spacing_hz,
            ..
        } => (*subcarriers / 2) as f64 * subcarrier_spacing_hz + shift_hz.abs(),
    }
}

pub(crate) fn waveform_sample(waveform: &Waveform, t: f64, bandwidth_hz: f64) -> Result<Complex64> {
    match waveform {
        Waveform::ContinuousTone { offset_hz } => Ok(Complex64::from_polar(
            1.0,
            std::f64::consts::TAU * offset_hz * t,
        )),
        Waveform::PulseTrain {
            offset_hz,
            pulse_repetition_hz,
            duty_cycle,
        } => {
            let phase = (t * pulse_repetition_hz).fract();
            if phase <= *duty_cycle {
                Ok(Complex64::from_polar(
                    1.0,
                    std::f64::consts::TAU * offset_hz * t,
                ))
            } else {
                Ok(Complex64::ZERO)
            }
        }
        Waveform::Ofdm {
            subcarriers,
            subcarrier_spacing_hz,
        } => {
            check_occupied(*subcarriers, *subcarrier_spacing_hz, bandwidth_hz)?;
            let mut value = Complex64::ZERO;
            let center = (*subcarriers as f64 - 1.0) / 2.0;
            for k in 0..*subcarriers {
                let freq = (k as f64 - center) * *subcarrier_spacing_hz;
                let deterministic_phase = ((k as u64).wrapping_mul(0x9E37_79B9) % 65_521) as f64
                    / 65_521.0
                    * std::f64::consts::TAU;
                value = value
                    + Complex64::from_polar(
                        1.0,
                        std::f64::consts::TAU * freq * t + deterministic_phase,
                    );
            }
            Ok(value.scale(1.0 / (*subcarriers as f64).sqrt()))
        }
        Waveform::OfdmQam {
            subcarriers,
            subcarrier_spacing_hz,
            cyclic_prefix_fraction,
            modulation,
            data_seed,
        } => {
            check_occupied(*subcarriers, *subcarrier_spacing_hz, bandwidth_hz)?;
            Ok(OfdmSignal {
                subcarriers: *subcarriers,
                subcarrier_spacing_hz: *subcarrier_spacing_hz,
                cyclic_prefix_fraction: *cyclic_prefix_fraction,
                modulation: *modulation,
                data_seed: *data_seed,
            }
            .sample(t))
        }
    }
}

/// I/Q imbalance, clipping and quantization of the receiver.
pub(crate) struct FrontEnd {
    gain_root: f64,
    half_sin: f64,
    half_cos: f64,
    quant_max: f64,
}

impl FrontEnd {
    pub(crate) fn new(receiver: &Receiver) -> Self {
        let (half_sin, half_cos) = (0.5 * receiver.iq_phase_imbalance_deg.to_radians()).sin_cos();
        Self {
            gain_root: 10.0_f64.powf(receiver.iq_gain_imbalance_db / 20.0).sqrt(),
            half_sin,
            half_cos,
            quant_max: ((1_u64 << (receiver.adc_bits - 1)) - 1) as f64,
        }
    }

    /// Digitizes one complex value and counts it if it reaches a rail.
    pub(crate) fn sample(&self, value: Complex64, clipped: &mut usize) -> IqSampleOut {
        // Symmetric gain/quadrature skew. A phase-only defect must generate
        // cross-coupling between I and Q; a scalar cos(phi) on Q is not enough.
        let i_raw = self.gain_root * value.re.mul_add(self.half_cos, value.im * self.half_sin);
        let q_raw = value.im.mul_add(self.half_cos, value.re * self.half_sin) / self.gain_root;
        if i_raw.abs() >= 1.0 || q_raw.abs() >= 1.0 {
            *clipped += 1;
        }
        IqSampleOut {
            i: quantize(i_raw, self.quant_max) as f32,
            q: quantize(q_raw, self.quant_max) as f32,
        }
    }
}

fn check_occupied(subcarriers: usize, spacing_hz: f64, bandwidth_hz: f64) -> Result<()> {
    if subcarriers as f64 * spacing_hz > bandwidth_hz * 1.25 {
        return Err(SimError::InvalidArgument(
            "OFDM occupied bandwidth exceeds emitter bandwidth envelope".into(),
        ));
    }
    Ok(())
}

fn quantize(value: f64, quant_max: f64) -> f64 {
    let clipped = value.clamp(-0.999_999, 0.999_999);
    (clipped * quant_max).round() / quant_max
}
