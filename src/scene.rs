//! Scenes: several emitters, receivers and targets moving over time.
//!
//! A scene samples the scenario at a fixed step. At each step every emitter to
//! receiver link gets a link budget with the interference of the other
//! emitters, and every radar sensor measures every target.
//!
//! Random propagation draws (shadowing and fading) are fixed for each pair
//! during the whole run, because no spatial correlation model is applied.
//! Measurement noise is drawn again at every step. Interference assumes a flat
//! spectrum over each emitter band.

use serde::{Deserialize, Serialize};

use crate::export::observe;
use crate::rf::{highest_frequency_hz, link_gains_dbi, waveform_sample, FrontEnd};
use crate::{
    db_to_linear, linear_to_db, link_budget, replay_manifest,
    simulate_monostatic_radar_with_propagation, thermal_noise_dbm, CfarSpec, DetectionOutcome,
    DeterministicRng, KinematicState, RadarConfig, RadarMeasurement, ReplayManifest, Result,
    Scenario, SimError, Vec3,
};
use crate::{Complex64, Emitter, IqCaptureOut, LinkBudget, Receiver};

const MAX_STEPS: usize = 10_000;
/// Largest number of link budgets and radar measurements of one run.
const MAX_EVALUATIONS: usize = 200_000;
const MAX_WAYPOINTS: usize = 10_000;
const MAX_CAPTURE_SAMPLES: usize = 16_384;
/// Largest number of samples times emitters of one run.
const MAX_CAPTURE_WORK: usize = 1 << 22;
const LINK_RNG_DOMAIN: u64 = 0x5343_454E_4C49_4E4B;
const RADAR_RNG_DOMAIN: u64 = 0x5343_454E_5241_4452;
const OBSERVE_RNG_DOMAIN: u64 = 0x5343_454E_4F42_5356;
const DETECT_RNG_DOMAIN: u64 = 0x4445_5445_4354_0000;
const CAPTURE_RNG_DOMAIN: u64 = 0x5343_454E_4341_5054;

/// Time sampling, motion and sensors of a scene.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Scene {
    pub duration_s: f64,
    pub step_s: f64,
    /// Entities without a trajectory keep the velocity of their initial state.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trajectories: Vec<Trajectory>,
    /// Receivers that also act as monostatic radars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radar: Option<SceneRadar>,
    /// I/Q snapshot holding every emitter, taken at every step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<SceneCaptureSpec>,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SceneCaptureSpec {
    pub receiver_id: String,
    /// Tuning frequency of the receiver.
    pub center_frequency_hz: f64,
    /// Complex samples per step, at the sample rate of the receiver.
    pub samples: usize,
}

impl Scene {
    /// A scene of `duration_s` seconds in steps of `step_s`, without
    /// trajectories, radar or capture.
    pub fn new(duration_s: f64, step_s: f64) -> Self {
        Self {
            duration_s,
            step_s,
            trajectories: Vec::new(),
            radar: None,
            capture: None,
        }
    }
}

impl SceneCaptureSpec {
    pub fn new(receiver_id: impl Into<String>, center_frequency_hz: f64, samples: usize) -> Self {
        Self {
            receiver_id: receiver_id.into(),
            center_frequency_hz,
            samples,
        }
    }
}

impl SceneRadar {
    /// Radar receivers, without a detector.
    pub fn new(sensor_ids: Vec<String>, config: RadarConfig) -> Self {
        Self {
            sensor_ids,
            config,
            detection: None,
        }
    }
}

/// One emitter inside an I/Q snapshot.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureSignal {
    pub emitter_id: String,
    pub received_power_dbm: f64,
    /// Baseband frequency of its carrier, Doppler and oscillator offset included.
    pub frequency_offset_hz: f64,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SceneCapture {
    pub iq: IqCaptureOut,
    /// Emitters present in the samples. Those fully outside the captured band
    /// are left out.
    pub signals: Vec<CaptureSignal>,
    /// Thermal noise in the sampled bandwidth.
    pub noise_dbm: f64,
    pub clipped_sample_fraction: f32,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EntityKind {
    Emitter,
    Receiver,
    Target,
}

/// Waypoints of one entity, joined by straight segments at constant speed.
/// The entity waits at the first point before its time and at the last point
/// after it.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trajectory {
    pub kind: EntityKind,
    pub id: String,
    pub waypoints: Vec<Waypoint>,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Waypoint {
    pub t_s: f64,
    pub position_enu_m: Vec3,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SceneRadar {
    pub sensor_ids: Vec<String>,
    pub config: RadarConfig,
    /// CFAR detector applied to every dwell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detection: Option<CfarSpec>,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SceneLink {
    pub emitter_id: String,
    pub receiver_id: String,
    pub distance_m: f64,
    pub received_power_dbm: f64,
    /// Against thermal noise in the occupied bandwidth.
    pub snr_db: f64,
    /// Against thermal noise plus the in-band power of the other emitters.
    pub sinr_db: f64,
    pub doppler_hz: f64,
    pub delay_s: f64,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SceneDetection {
    pub sensor_id: String,
    pub target_id: String,
    /// Noise-free radar solution.
    pub truth: RadarMeasurement,
    /// One simulated dwell of it, reported even when it is not detected.
    pub measured: RadarMeasurement,
    /// Present when the radar has a detector.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detection: Option<DetectionOutcome>,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntityState {
    pub kind: EntityKind,
    pub id: String,
    pub state: KinematicState,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SceneStep {
    pub t_s: f64,
    pub entities: Vec<EntityState>,
    pub links: Vec<SceneLink>,
    pub detections: Vec<SceneDetection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<SceneCapture>,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SceneRun {
    pub steps: Vec<SceneStep>,
    pub manifest: ReplayManifest,
}

fn invalid(message: &str) -> SimError {
    SimError::InvalidArgument(format!("scene: {message}"))
}

impl Scene {
    /// Number of time steps, both ends included.
    fn step_count(&self) -> Result<usize> {
        if !(self.duration_s.is_finite() && self.duration_s >= 0.0) {
            return Err(invalid("duration_s must be zero or positive"));
        }
        if !(self.step_s.is_finite() && self.step_s > 0.0) {
            return Err(invalid("step_s must be positive"));
        }
        // The margin keeps an exact multiple from losing its last step.
        let count = (self.duration_s / self.step_s + 1.0e-9).floor() + 1.0;
        if count > MAX_STEPS as f64 {
            return Err(invalid("at most 10000 steps"));
        }
        Ok(count as usize)
    }

    pub(crate) fn validate(&self, scenario: &Scenario) -> Result<()> {
        let steps = self.step_count()?;
        let mut seen = std::collections::BTreeSet::new();
        for trajectory in &self.trajectories {
            let id = trajectory.id.as_str();
            match trajectory.kind {
                EntityKind::Emitter => scenario.emitter(id).map(|_| ())?,
                EntityKind::Receiver => scenario.receiver(id).map(|_| ())?,
                EntityKind::Target => scenario.target(id).map(|_| ())?,
            }
            if !seen.insert((trajectory.kind as u8, id)) {
                return Err(invalid("an entity has two trajectories"));
            }
            let points = &trajectory.waypoints;
            if points.is_empty() || points.len() > MAX_WAYPOINTS {
                return Err(invalid("a trajectory needs 1 to 10000 waypoints"));
            }
            for point in points {
                point.position_enu_m.validate()?;
                if !point.t_s.is_finite() {
                    return Err(SimError::NonFinite);
                }
            }
            if points.windows(2).any(|pair| pair[1].t_s <= pair[0].t_s) {
                return Err(invalid("waypoint times must increase"));
            }
        }
        let mut pairs = scenario
            .emitters
            .len()
            .saturating_mul(scenario.receivers.len());
        if let Some(radar) = &self.radar {
            radar.config.validate()?;
            if let Some(detector) = &radar.detection {
                detector.validate()?;
            }
            for id in &radar.sensor_ids {
                scenario.receiver(id)?;
            }
            pairs = pairs.saturating_add(
                radar
                    .sensor_ids
                    .len()
                    .saturating_mul(scenario.targets.len()),
            );
        }
        if let Some(capture) = &self.capture {
            scenario.receiver(&capture.receiver_id)?;
            if !(capture.center_frequency_hz.is_finite() && capture.center_frequency_hz > 0.0) {
                return Err(invalid("capture center_frequency_hz must be positive"));
            }
            if capture.samples == 0 || capture.samples > MAX_CAPTURE_SAMPLES {
                return Err(invalid("capture samples must be 1 to 16384"));
            }
            let work = capture
                .samples
                .saturating_mul(scenario.emitters.len().max(1))
                .saturating_mul(steps);
            if work > MAX_CAPTURE_WORK {
                return Err(invalid(
                    "capture samples times emitters times steps must not exceed 4194304",
                ));
            }
        }
        if pairs.saturating_mul(steps) > MAX_EVALUATIONS {
            return Err(invalid("at most 200000 links and detections in one run"));
        }
        Ok(())
    }

    /// State of an entity at time `t_s`, from its initial state.
    pub fn state_at(
        &self,
        kind: EntityKind,
        id: &str,
        initial: KinematicState,
        t_s: f64,
    ) -> KinematicState {
        let zero = Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        let mut state = initial;
        let Some(points) = self
            .trajectories
            .iter()
            .find(|v| v.kind == kind && v.id == id)
            .map(|v| v.waypoints.as_slice())
        else {
            state.position_enu_m = initial
                .position_enu_m
                .add_vec(initial.velocity_enu_mps.scale(t_s));
            return state;
        };
        let next = points.partition_point(|point| point.t_s <= t_s);
        if next == 0 || next == points.len() {
            state.velocity_enu_mps = zero;
            if let Some(point) = points.get(next.saturating_sub(1)) {
                state.position_enu_m = point.position_enu_m;
            }
            return state;
        }
        let (a, b) = (points[next - 1], points[next]);
        let leg = b.position_enu_m.sub_vec(a.position_enu_m);
        let velocity = leg.scale(1.0 / (b.t_s - a.t_s));
        state.position_enu_m = a.position_enu_m.add_vec(velocity.scale(t_s - a.t_s));
        state.velocity_enu_mps = velocity;
        // A moving entity faces its ground track, clockwise from North.
        if velocity.x.hypot(velocity.y) > 1.0e-9 {
            state.yaw_deg = velocity.x.atan2(velocity.y).to_degrees();
        }
        state
    }
}

/// Seed of one evaluation. The first pair of the first step keeps `base`.
fn derive_seed(base: u64, step: usize, first: usize, second: usize) -> u64 {
    base ^ (step as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (first as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9)
        ^ (second as u64).wrapping_mul(0x94D0_49BB_1331_11EB)
}

/// Share of the band of an interferer that falls inside the wanted band.
pub(crate) fn band_overlap(wanted: (f64, f64), interferer: (f64, f64)) -> f64 {
    let low = |(center, width): (f64, f64)| center - 0.5 * width;
    let high = |(center, width): (f64, f64)| center + 0.5 * width;
    let common = high(wanted).min(high(interferer)) - low(wanted).max(low(interferer));
    (common / interferer.1).clamp(0.0, 1.0)
}

/// Link budget of emitter `i` at receiver `j`.
pub(crate) fn budget(
    scenario: &Scenario,
    emitter: &Emitter,
    receiver: &Receiver,
    i: usize,
    j: usize,
) -> Result<LinkBudget> {
    let (tx_gain_dbi, rx_gain_dbi) = link_gains_dbi(emitter, receiver)?;
    let propagation = scenario.link_propagation(
        emitter.state.position_enu_m,
        receiver.state.position_enu_m,
        emitter.center_frequency_hz,
    )?;
    let mut rng = DeterministicRng::new(derive_seed(scenario.seed ^ LINK_RNG_DOMAIN, 0, i, j));
    link_budget(
        emitter.tx_power_dbm,
        tx_gain_dbi,
        rx_gain_dbi,
        emitter.state,
        receiver.state,
        emitter.center_frequency_hz,
        scenario.environment,
        propagation,
        &mut rng,
    )
}

/// Samples of every emitter at one receiver, for one step.
fn capture_at(
    scenario: &Scenario,
    scene_step: &Scenario,
    spec: &SceneCaptureSpec,
    step: usize,
    t_s: f64,
) -> Result<SceneCapture> {
    let j = scene_step
        .receivers
        .iter()
        .position(|v| v.id == spec.receiver_id)
        .ok_or_else(|| SimError::NotFound(format!("receiver {}", spec.receiver_id)))?;
    let receiver = &scene_step.receivers[j];
    let half_band_hz = 0.5 * receiver.sample_rate_hz;
    let oscillator_hz = spec.center_frequency_hz * receiver.oscillator_ppm * 1.0e-6;
    // Unit mean power envelope, linear power in mW, frequency and phase.
    let mut waves = Vec::new();
    let mut signals = Vec::new();
    for (i, emitter) in scene_step.emitters.iter().enumerate() {
        let offset_hz = emitter.center_frequency_hz - spec.center_frequency_hz;
        if offset_hz.abs() - 0.5 * emitter.bandwidth_hz >= half_band_hz {
            continue;
        }
        let budget = budget(scenario, emitter, receiver, i, j)?;
        let frequency_hz = offset_hz + budget.doppler_hz + oscillator_hz;
        if highest_frequency_hz(&emitter.waveform, frequency_hz) > half_band_hz {
            return Err(SimError::InvalidArgument(format!(
                "scene: emitter {} crosses the edge of the captured band",
                emitter.id
            )));
        }
        let mut envelope = (0..spec.samples)
            .map(|n| {
                let t = n as f64 / receiver.sample_rate_hz;
                waveform_sample(&emitter.waveform, t, emitter.bandwidth_hz)
            })
            .collect::<Result<Vec<_>>>()?;
        let mean =
            envelope.iter().map(|v| v.magnitude_squared()).sum::<f64>() / spec.samples as f64;
        // A pulse train can be silent over a short window.
        if mean > 1.0e-12 {
            let scale = mean.sqrt().recip();
            envelope.iter_mut().for_each(|v| *v = v.scale(scale));
        }
        waves.push((
            envelope,
            db_to_linear(budget.received_power_dbm),
            frequency_hz,
            budget.complex_channel.phase(),
        ));
        signals.push(CaptureSignal {
            emitter_id: emitter.id.clone(),
            received_power_dbm: budget.received_power_dbm,
            frequency_offset_hz: frequency_hz,
        });
    }

    let noise_dbm = thermal_noise_dbm(
        receiver.sample_rate_hz,
        scenario.environment.temperature_k,
        receiver.noise_figure_db,
    )?;
    let noise_mw = db_to_linear(noise_dbm);
    let total_mw = noise_mw + waves.iter().map(|wave| wave.1).sum::<f64>();
    // The AGC levels the expected total power to the target RMS.
    let gain = receiver.agc_target_rms / total_mw.sqrt();
    let noise_std = gain * (0.5 * noise_mw).sqrt();
    let front_end = FrontEnd::new(receiver);
    let mut rng =
        DeterministicRng::new(derive_seed(scenario.seed ^ CAPTURE_RNG_DOMAIN, step, 0, j));
    let mut phase_noise = 0.0;
    let mut clipped = 0;
    let mut samples = Vec::with_capacity(spec.samples);
    for n in 0..spec.samples {
        let t = n as f64 / receiver.sample_rate_hz;
        // One local oscillator: its phase noise is common to all signals.
        phase_noise += rng.normal(0.0, receiver.phase_noise_rad_std)?;
        let mut value = Complex64::ZERO;
        for (envelope, power_mw, frequency_hz, phase) in &waves {
            let carrier = Complex64::from_polar(
                gain * power_mw.sqrt(),
                std::f64::consts::TAU * frequency_hz * t + phase_noise + phase,
            );
            value = value + envelope[n] * carrier;
        }
        value.re += rng.normal(0.0, noise_std)?;
        value.im += rng.normal(0.0, noise_std)?;
        samples.push(front_end.sample(value, &mut clipped));
    }
    let timestamp_ms = scenario
        .timestamp_ms
        .saturating_add((t_s * 1000.0).round() as u64);
    Ok(SceneCapture {
        iq: IqCaptureOut {
            id: format!("sim-scene-{}-{step}", receiver.id),
            timestamp_ms,
            sample_rate_hz: receiver.sample_rate_hz,
            center_frequency_hz: spec.center_frequency_hz,
            full_scale_v: receiver.full_scale_v,
            adc_bits: receiver.adc_bits,
            samples,
        },
        signals,
        noise_dbm,
        clipped_sample_fraction: (clipped as f64 / spec.samples as f64) as f32,
    })
}

fn links_at(scenario: &Scenario, scene_step: &Scenario) -> Result<Vec<SceneLink>> {
    let mut links = Vec::new();
    for (j, receiver) in scene_step.receivers.iter().enumerate() {
        let mut budgets = Vec::with_capacity(scene_step.emitters.len());
        for (i, emitter) in scene_step.emitters.iter().enumerate() {
            budgets.push(budget(scenario, emitter, receiver, i, j)?);
        }
        for (i, (emitter, budget)) in scene_step.emitters.iter().zip(&budgets).enumerate() {
            let bandwidth_hz = emitter.bandwidth_hz.min(receiver.sample_rate_hz);
            let noise_dbm = thermal_noise_dbm(
                bandwidth_hz,
                scenario.environment.temperature_k,
                receiver.noise_figure_db,
            )?;
            let interference_mw: f64 = scene_step
                .emitters
                .iter()
                .zip(&budgets)
                .enumerate()
                .filter(|(k, _)| *k != i)
                .map(|(_, (other, other_budget))| {
                    db_to_linear(other_budget.received_power_dbm)
                        * band_overlap(
                            (emitter.center_frequency_hz, bandwidth_hz),
                            (other.center_frequency_hz, other.bandwidth_hz),
                        )
                })
                .sum();
            let floor_dbm = linear_to_db(db_to_linear(noise_dbm) + interference_mw);
            links.push(SceneLink {
                emitter_id: emitter.id.clone(),
                receiver_id: receiver.id.clone(),
                distance_m: budget.distance_m,
                received_power_dbm: budget.received_power_dbm,
                snr_db: budget.received_power_dbm - noise_dbm,
                sinr_db: budget.received_power_dbm - floor_dbm,
                doppler_hz: budget.doppler_hz,
                delay_s: budget.distance_m / crate::SPEED_OF_LIGHT_MPS,
            });
        }
    }
    Ok(links)
}

fn detections_at(
    scenario: &Scenario,
    scene_step: &Scenario,
    radar: &SceneRadar,
    step: usize,
) -> Result<Vec<SceneDetection>> {
    let mut detections = Vec::new();
    for (j, sensor_id) in radar.sensor_ids.iter().enumerate() {
        let sensor = scene_step.receiver(sensor_id)?;
        for (i, target) in scene_step.targets.iter().enumerate() {
            let propagation = scenario.link_propagation(
                sensor.state.position_enu_m,
                target.state.position_enu_m,
                radar.config.carrier_frequency_hz,
            )?;
            let mut rng =
                DeterministicRng::new(derive_seed(scenario.seed ^ RADAR_RNG_DOMAIN, 0, i, j));
            let truth = simulate_monostatic_radar_with_propagation(
                sensor.state,
                target,
                &radar.config,
                scenario.environment,
                propagation,
                &mut rng,
            )?;
            let measured = observe(
                derive_seed(scenario.seed ^ OBSERVE_RNG_DOMAIN, step, i, j),
                &truth,
                radar.config.bandwidth_hz * radar.config.coherent_time_s,
                radar.config.coherent_time_s,
                target.sensing_model,
            )?;
            let detection = match &radar.detection {
                Some(detector) => {
                    let gain = radar.config.bandwidth_hz * radar.config.coherent_time_s;
                    let mut rng = DeterministicRng::new(derive_seed(
                        scenario.seed ^ DETECT_RNG_DOMAIN,
                        step,
                        i,
                        j,
                    ));
                    // The closed form needs the mean SNR and Swerling I.
                    let mean_db = target
                        .sensing_model
                        .is_none()
                        .then(|| f64::from(truth.snr_db) + linear_to_db(gain));
                    Some(detector.outcome(
                        db_to_linear(f64::from(measured.snr_db)) * gain,
                        mean_db,
                        &mut rng,
                    )?)
                }
                None => None,
            };
            detections.push(SceneDetection {
                sensor_id: sensor_id.clone(),
                target_id: target.id.clone(),
                truth,
                measured,
                detection,
            });
        }
    }
    Ok(detections)
}

/// Runs the `scene` block of a scenario.
pub fn run_scene(scenario: &Scenario) -> Result<SceneRun> {
    scenario.validate()?;
    let scene = scenario
        .scene
        .as_ref()
        .ok_or_else(|| invalid("the scenario has no scene block"))?;
    let mut steps = Vec::new();
    // The scenario with every entity moved to the time of the step.
    let mut moved = scenario.clone();
    for step in 0..scene.step_count()? {
        let t_s = step as f64 * scene.step_s;
        let mut entities = Vec::new();
        let mut track = |kind, id: &str, initial| {
            let state = scene.state_at(kind, id, initial, t_s);
            entities.push(EntityState {
                kind,
                id: id.to_string(),
                state,
            });
            state
        };
        for (entity, initial) in moved.emitters.iter_mut().zip(&scenario.emitters) {
            entity.state = track(EntityKind::Emitter, &initial.id, initial.state);
        }
        for (entity, initial) in moved.receivers.iter_mut().zip(&scenario.receivers) {
            entity.state = track(EntityKind::Receiver, &initial.id, initial.state);
        }
        for (entity, initial) in moved.targets.iter_mut().zip(&scenario.targets) {
            entity.state = track(EntityKind::Target, &initial.id, initial.state);
        }
        let detections = match &scene.radar {
            Some(radar) => detections_at(scenario, &moved, radar, step)?,
            None => Vec::new(),
        };
        steps.push(SceneStep {
            t_s,
            links: links_at(scenario, &moved)?,
            entities,
            detections,
            capture: scene
                .capture
                .as_ref()
                .map(|spec| capture_at(scenario, &moved, spec, step, t_s))
                .transpose()?,
        });
    }
    let manifest = replay_manifest(scenario, &steps)?;
    Ok(SceneRun { steps, manifest })
}
