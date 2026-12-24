//! Micro-Doppler radar signals of rotor drones and flapping birds.
//!
//! The target is a point body seen from far away, plus either rotor blades as
//! thin uniform rods, which integrate exactly to a sinc term, or wings as a row
//! of point scatterers with random fixed phases (a rough surface). Amplitudes
//! are relative to the body: this is a signature model, not a calibrated radar
//! cross section.

use serde::{Deserialize, Serialize};

use crate::{
    Complex64, DeterministicRng, IqCaptureOut, IqSampleOut, Result, SimError, SPEED_OF_LIGHT_MPS,
};

const MAX_SAMPLES: usize = 1 << 20;
/// Point scatterers along each wing.
const WING_POINTS: u8 = 5;

/// What moves on the target.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MicroMotion {
    /// Rotors turning in horizontal planes, hubs evenly spaced on a circle.
    Rotorcraft {
        rotors: u8,
        blades_per_rotor: u8,
        /// Distance from the hub where the blade starts.
        root_radius_m: f64,
        tip_radius_m: f64,
        /// Distance from the body to each hub.
        arm_length_m: f64,
        rpm: f64,
        /// Each rotor turns at `rpm` times `1 + u`, `u` uniform within this.
        #[serde(default)]
        rpm_spread_fraction: f64,
    },
    /// Two rigid wings flapping about the body axis, the direction of flight.
    Bird {
        wing_length_m: f64,
        flap_hz: f64,
        /// Largest wing angle from the horizontal.
        flap_amplitude_deg: f64,
    },
}

/// Radar dwell on one target.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MicroDopplerConfig {
    pub carrier_frequency_hz: f64,
    /// Slow-time sample rate (pulse repetition frequency).
    pub sample_rate_hz: f64,
    pub samples: usize,
    /// Elevation of the radar seen from the target.
    pub elevation_deg: f64,
    /// Azimuth of the radar seen from the target, from the flight direction.
    #[serde(default)]
    pub azimuth_deg: f64,
    /// Body range rate, positive when receding.
    #[serde(default)]
    pub radial_velocity_mps: f64,
    pub motion: MicroMotion,
    /// Echo of one blade seen broadside, or mean echo of one wing, relative to
    /// the body.
    pub part_to_body_db: f64,
    /// Body power over noise power per sample. No noise when absent.
    #[serde(default)]
    pub snr_db: Option<f64>,
    #[serde(default)]
    pub seed: u64,
}

/// Quantities that follow from the configuration.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MicroDopplerTruth {
    pub body_doppler_hz: f64,
    /// Largest Doppler shift of a blade or wing tip about the body line.
    pub max_micro_doppler_hz: f64,
    /// Rotor blade flash rate (of one rotor at `rpm`), or wing beat rate.
    pub modulation_rate_hz: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MicroDopplerSignal {
    /// Relative complex echo; the body has magnitude 1.
    pub samples: Vec<Complex64>,
    pub truth: MicroDopplerTruth,
}

fn invalid(message: &str) -> SimError {
    SimError::InvalidArgument(format!("micro-doppler: {message}"))
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

/// Echo of a uniform rod from `l1` to `l2` metres along a direction whose
/// projection on the line of sight (toward the radar) is `q`, divided by the
/// rod length: the integral of `exp(j k q l) dl / (l2 - l1)`, `k = 4 pi / lambda`.
pub fn rod_echo(k: f64, q: f64, l1: f64, l2: f64) -> Complex64 {
    let half = 0.5 * k * q * (l2 - l1);
    let sinc = if half.abs() < 1e-8 {
        1.0
    } else {
        half.sin() / half
    };
    Complex64::from_polar(1.0, 0.5 * k * q * (l1 + l2)).scale(sinc)
}

impl MicroDopplerConfig {
    fn truth(&self) -> MicroDopplerTruth {
        let wavelength = SPEED_OF_LIGHT_MPS / self.carrier_frequency_hz;
        let body_doppler_hz = -2.0 * self.radial_velocity_mps / wavelength;
        let (elevation, azimuth) = (
            self.elevation_deg.to_radians(),
            self.azimuth_deg.to_radians(),
        );
        let (tip_speed, projection, modulation_rate_hz) = match self.motion {
            MicroMotion::Rotorcraft {
                blades_per_rotor,
                tip_radius_m,
                rpm,
                rpm_spread_fraction,
                ..
            } => {
                let rotation_hz = rpm / 60.0;
                // Opposite blades flash together when their number is even.
                let flashes = if blades_per_rotor % 2 == 0 { 1.0 } else { 2.0 };
                (
                    std::f64::consts::TAU
                        * tip_radius_m
                        * rotation_hz
                        * (1.0 + rpm_spread_fraction),
                    elevation.cos().abs(),
                    flashes * f64::from(blades_per_rotor) * rotation_hz,
                )
            }
            MicroMotion::Bird {
                wing_length_m,
                flap_hz,
                flap_amplitude_deg,
            } => (
                // Largest wing angle rate is amplitude times 2 pi f.
                wing_length_m * flap_amplitude_deg.to_radians() * std::f64::consts::TAU * flap_hz,
                // Bound of |dq/dpsi| over the wing angle.
                (elevation.cos() * azimuth.sin()).hypot(elevation.sin()),
                flap_hz,
            ),
        };
        MicroDopplerTruth {
            body_doppler_hz,
            max_micro_doppler_hz: 2.0 * tip_speed * projection / wavelength,
            modulation_rate_hz,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if !positive(self.carrier_frequency_hz) || !positive(self.sample_rate_hz) {
            return Err(invalid("frequencies must be positive"));
        }
        if self.samples == 0 || self.samples > MAX_SAMPLES {
            return Err(invalid("samples must be 1 to 1048576"));
        }
        if !(self.elevation_deg.abs() <= 90.0
            && self.azimuth_deg.is_finite()
            && self.radial_velocity_mps.is_finite()
            && self.part_to_body_db.abs() <= 100.0
            && self.snr_db.is_none_or(|v| v.abs() <= 200.0))
        {
            return Err(invalid("angle, velocity or level out of range"));
        }
        let valid_motion = match self.motion {
            MicroMotion::Rotorcraft {
                rotors,
                blades_per_rotor,
                root_radius_m,
                tip_radius_m,
                arm_length_m,
                rpm,
                rpm_spread_fraction,
            } => {
                (1..=16).contains(&rotors)
                    && (1..=8).contains(&blades_per_rotor)
                    && root_radius_m >= 0.0
                    && positive(tip_radius_m - root_radius_m)
                    && arm_length_m >= 0.0
                    && arm_length_m.is_finite()
                    && positive(rpm)
                    && (0.0..=0.5).contains(&rpm_spread_fraction)
            }
            MicroMotion::Bird {
                wing_length_m,
                flap_hz,
                flap_amplitude_deg,
            } => {
                positive(wing_length_m)
                    && positive(flap_hz)
                    && positive(flap_amplitude_deg)
                    && flap_amplitude_deg <= 90.0
            }
        };
        if !valid_motion {
            return Err(invalid("invalid rotor or wing parameters"));
        }
        let truth = self.truth();
        let highest = truth.body_doppler_hz.abs() + truth.max_micro_doppler_hz;
        if !(highest.is_finite() && highest < 0.5 * self.sample_rate_hz) {
            return Err(SimError::InvalidArgument(format!(
                "micro-doppler: a Doppler shift of {highest} Hz would alias at this sample rate"
            )));
        }
        Ok(())
    }
}

/// Simulates the slow-time echo of the target over one dwell.
pub fn simulate_micro_doppler(config: &MicroDopplerConfig) -> Result<MicroDopplerSignal> {
    config.validate()?;
    let k = 4.0 * std::f64::consts::PI * config.carrier_frequency_hz / SPEED_OF_LIGHT_MPS;
    let (sin_el, cos_el) = config.elevation_deg.to_radians().sin_cos();
    let (sin_az, cos_az) = config.azimuth_deg.to_radians().sin_cos();
    let line_of_sight = [cos_el * cos_az, cos_el * sin_az, sin_el];
    let part = 10.0_f64.powf(config.part_to_body_db / 20.0);
    let mut rng = DeterministicRng::new(config.seed);

    // Per rotor: angular rate, start angle and phase of the hub position.
    let mut rotors = Vec::new();
    if let MicroMotion::Rotorcraft {
        rotors: count,
        arm_length_m,
        rpm,
        rpm_spread_fraction,
        ..
    } = config.motion
    {
        for index in 0..count {
            let spread = rng.uniform(-rpm_spread_fraction, rpm_spread_fraction)?;
            let omega = std::f64::consts::TAU * rpm * (1.0 + spread) / 60.0;
            let start = rng.uniform(0.0, std::f64::consts::TAU)?;
            let arm = std::f64::consts::TAU * (f64::from(index) + 0.5) / f64::from(count);
            let hub = arm_length_m * (arm.cos() * line_of_sight[0] + arm.sin() * line_of_sight[1]);
            rotors.push((omega, start, k * hub));
        }
    }
    // Fixed phase of every wing point.
    let mut wing_phases = [[0.0; WING_POINTS as usize]; 2];
    for phase in wing_phases.iter_mut().flatten() {
        *phase = rng.uniform(0.0, std::f64::consts::TAU)?;
    }
    let noise_std = config
        .snr_db
        .map(|snr| (10.0_f64.powf(-snr / 10.0) / 2.0).sqrt());

    let mut samples = Vec::with_capacity(config.samples);
    for index in 0..config.samples {
        let t = index as f64 / config.sample_rate_hz;
        let mut echo = Complex64::from_polar(1.0, 0.0);
        match config.motion {
            MicroMotion::Rotorcraft {
                blades_per_rotor,
                root_radius_m,
                tip_radius_m,
                ..
            } => {
                for &(omega, start, hub_phase) in &rotors {
                    for blade in 0..blades_per_rotor {
                        let angle = omega * t
                            + start
                            + std::f64::consts::TAU * f64::from(blade)
                                / f64::from(blades_per_rotor);
                        let q = line_of_sight[0] * angle.cos() + line_of_sight[1] * angle.sin();
                        echo = echo
                            + rod_echo(k, q, root_radius_m, tip_radius_m)
                                * Complex64::from_polar(part, hub_phase);
                    }
                }
            }
            MicroMotion::Bird {
                wing_length_m,
                flap_hz,
                flap_amplitude_deg,
            } => {
                let psi =
                    flap_amplitude_deg.to_radians() * (std::f64::consts::TAU * flap_hz * t).cos();
                let amplitude = part / f64::from(WING_POINTS).sqrt();
                for (side, phases) in [1.0, -1.0].iter().zip(&wing_phases) {
                    let q = side * line_of_sight[1] * psi.cos() + line_of_sight[2] * psi.sin();
                    for (n, phase) in phases.iter().enumerate() {
                        let along = (n as f64 + 0.5) / f64::from(WING_POINTS) * wing_length_m;
                        echo = echo + Complex64::from_polar(amplitude, k * q * along + phase);
                    }
                }
            }
        }
        // A receding body lowers the frequency.
        let body = -k * config.radial_velocity_mps * t;
        let mut value = echo * Complex64::from_polar(1.0, body);
        if let Some(std) = noise_std {
            value.re += rng.normal(0.0, std)?;
            value.im += rng.normal(0.0, std)?;
        }
        samples.push(value);
    }
    Ok(MicroDopplerSignal {
        samples,
        truth: config.truth(),
    })
}

impl MicroDopplerSignal {
    /// The signal scaled to a peak component of 1, for the file exporters and
    /// plots that take a capture. `center_frequency_hz` is the radar carrier.
    pub fn to_capture(&self, config: &MicroDopplerConfig) -> IqCaptureOut {
        let peak = self
            .samples
            .iter()
            .fold(0.0_f64, |m, s| m.max(s.re.abs()).max(s.im.abs()));
        let scale = if peak > 0.0 { peak.recip() } else { 1.0 };
        IqCaptureOut {
            id: format!("micro-doppler-{}", config.seed),
            timestamp_ms: 0,
            sample_rate_hz: config.sample_rate_hz,
            center_frequency_hz: config.carrier_frequency_hz,
            full_scale_v: 1.0,
            adc_bits: 32,
            samples: self
                .samples
                .iter()
                .map(|s| IqSampleOut {
                    i: (s.re * scale) as f32,
                    q: (s.im * scale) as f32,
                })
                .collect(),
        }
    }
}
