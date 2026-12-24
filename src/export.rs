use serde::{Deserialize, Serialize};

use crate::{
    cuas_reference_features, db_to_linear, effective_directional_gain_dbi, link_budget,
    thermal_noise_dbm, DeterministicRng, IsacMeasurement, Origin, RadarMeasurement, Result,
    Scenario, SensingTargetModel, SigintSimulation, SimError, Target, TargetKind, Vec3,
};

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PositionGeo {
    pub latitude_deg: f64,
    pub longitude_deg: f64,
    pub altitude_m: f64,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VelocityNed {
    pub north_mps: f64,
    pub east_mps: f64,
    pub down_mps: f64,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateOut {
    pub timestamp_ms: u64,
    pub position: PositionGeo,
    pub velocity: VelocityNed,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CooperativeTrackOut {
    pub kind: String,
    pub identity: String,
    pub timestamp_ms: u64,
    pub position: PositionGeo,
    pub velocity: VelocityNed,
    pub source_confidence: f32,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceSensorMeasurementsOut {
    pub range_m: f64,
    pub radial_velocity_mps: f64,
    pub azimuth_deg: f64,
    pub elevation_deg: f64,
    pub snr_db: f32,
    pub doppler_spread_hz: f32,
    pub micro_doppler_index: f32,
    pub rcs_proxy: f32,
    pub rf_energy: f32,
    pub burstiness: f32,
    pub angular_rate_dps: f32,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordedSensorFrameOut {
    pub id: String,
    pub sensor_id: String,
    pub timestamp_ms: u64,
    pub measurements: ReferenceSensorMeasurementsOut,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "source_type", rename_all = "snake_case")]
pub enum GoldenCuasSourceOut {
    Recorded { frame: RecordedSensorFrameOut },
    IsacRecorded { input: GoldenIsacRecordedInputOut },
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoldenIsacRecordedInputOut {
    pub infrastructure_id: String,
    pub operator_id: String,
    pub timestamp_ms: u64,
    pub valid_from_ms: u64,
    pub valid_until_ms: u64,
    pub authorization_token: String,
    pub configuration_token: String,
    pub features: Vec<f32>,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoldenCuasScenarioOut {
    pub name: String,
    pub source: GoldenCuasSourceOut,
    pub candidate: Option<CandidateOut>,
    pub cooperative_tracks: Vec<CooperativeTrackOut>,
    pub expected_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoldenSigintScenarioOut {
    pub capture: crate::IqCaptureOut,
    pub expected_label: Option<String>,
}

pub fn sigint_golden_scenario(
    scenario: &Scenario,
    capture: &crate::IqCaptureOut,
) -> Result<GoldenSigintScenarioOut> {
    let job = scenario
        .sigint_job
        .as_ref()
        .ok_or_else(|| SimError::InvalidArgument("scenario has no sigint_job".into()))?;
    let emitter = scenario.emitter(&job.emitter_id)?;
    let expected_label = match &emitter.waveform {
        crate::Waveform::ContinuousTone { .. } => Some("continuous_tone".to_string()),
        crate::Waveform::PulseTrain { .. } => Some("pulsed_carrier".to_string()),
        crate::Waveform::Ofdm { .. } | crate::Waveform::OfdmQam { .. } => None,
    };
    Ok(GoldenSigintScenarioOut {
        capture: capture.clone(),
        expected_label,
    })
}

pub fn sigint_sdk_capture(simulation: &SigintSimulation) -> &crate::IqCaptureOut {
    &simulation.capture
}

pub fn cuas_recorded_scenario(
    scenario: &Scenario,
    sensor_id: &str,
    target: &Target,
    measurement: &RadarMeasurement,
) -> Result<GoldenCuasScenarioOut> {
    let radar = &scenario
        .cuas_job
        .as_ref()
        .ok_or_else(|| SimError::InvalidArgument("scenario has no cuas_job".into()))?
        .radar;
    let measurement = &observe(
        scenario.seed,
        measurement,
        radar.bandwidth_hz * radar.coherent_time_s,
        radar.coherent_time_s,
        target.sensing_model,
    )?;
    let candidate = observed_candidate(scenario, sensor_id, measurement)?;
    let cooperative_tracks = cooperative_tracks(scenario, target)?;
    let rf_energy = rf_energy_proxy(scenario, sensor_id, target)?;
    let expected = expected_label(target.kind).to_string();
    Ok(GoldenCuasScenarioOut {
        name: format!("simulated-{expected}-{}", target.id),
        source: GoldenCuasSourceOut::Recorded {
            frame: RecordedSensorFrameOut {
                id: format!("sim-frame-{}-{}", sensor_id, target.id),
                sensor_id: sensor_id.to_string(),
                timestamp_ms: scenario.timestamp_ms,
                measurements: ReferenceSensorMeasurementsOut {
                    range_m: measurement.range_m,
                    radial_velocity_mps: measurement.radial_velocity_mps,
                    azimuth_deg: measurement.azimuth_deg,
                    elevation_deg: measurement.elevation_deg,
                    snr_db: measurement.snr_db,
                    doppler_spread_hz: measurement.doppler_spread_hz,
                    micro_doppler_index: measurement.micro_doppler_index,
                    rcs_proxy: measurement.rcs_m2.min(f32::MAX as f64) as f32,
                    rf_energy,
                    burstiness: target.rf_burstiness,
                    angular_rate_dps: target.angular_rate_dps,
                },
            },
        },
        candidate: Some(candidate),
        cooperative_tracks,
        expected_label: Some(expected),
    })
}

pub fn cuas_isac_scenario(
    scenario: &Scenario,
    infrastructure_id: &str,
    operator_id: &str,
    target: &Target,
    measurement: &IsacMeasurement,
) -> Result<GoldenCuasScenarioOut> {
    // OFDM sensing integrates over the occupied band and all symbols.
    let bandwidth_hz = crate::SPEED_OF_LIGHT_MPS / (2.0 * measurement.range_resolution_m);
    let observed = observe(
        scenario.seed,
        &measurement.radar,
        // The cyclic prefix lengthens the dwell but adds no processed energy.
        bandwidth_hz * measurement.symbols as f64 / measurement.subcarrier_spacing_hz,
        measurement.coherent_time_s,
        target.sensing_model,
    )?;
    let candidate = observed_candidate(scenario, infrastructure_id, &observed)?;
    let features = cuas_reference_features(
        &observed,
        rf_energy_proxy(scenario, infrastructure_id, target)?,
        target.rf_burstiness,
        target.angular_rate_dps,
    );
    Ok(GoldenCuasScenarioOut {
        name: format!("simulated-isac-{}", target.id),
        source: GoldenCuasSourceOut::IsacRecorded {
            input: GoldenIsacRecordedInputOut {
                infrastructure_id: infrastructure_id.to_string(),
                operator_id: operator_id.to_string(),
                timestamp_ms: scenario.timestamp_ms,
                valid_from_ms: scenario.timestamp_ms.saturating_sub(1_000),
                valid_until_ms: scenario.timestamp_ms.saturating_add(1_000),
                authorization_token: format!("sim-authorization-{}", scenario.seed),
                configuration_token: format!("sim-config-{}", scenario.seed),
                features,
            },
        },
        candidate: Some(candidate),
        cooperative_tracks: cooperative_tracks(scenario, target)?,
        expected_label: Some(expected_label(target.kind).to_string()),
    })
}

/// Turns a noise-free radar solution into one simulated dwell.
///
/// * Swerling I: the radar cross-section seen during the dwell is exponentially
///   distributed around the target mean, which scales power, SNR and RCS. A
///   target with a 3GPP sensing model uses its log-normal fluctuation instead.
/// * Ideal coherent integration raises the single-pulse SNR by the
///   time-bandwidth product `B * T`.
/// * Range, radial velocity and angle errors are Gaussian, with the usual
///   `resolution / sqrt(2 SNR)` accuracy law (monopulse slope 1.6 for angles).
///
/// No detection threshold is applied: a dwell is reported even when the target
/// would be missed. The draw depends only on the scenario seed.
pub(crate) fn observe(
    seed: u64,
    truth: &RadarMeasurement,
    time_bandwidth: f64,
    coherent_time_s: f64,
    sensing_model: Option<SensingTargetModel>,
) -> Result<RadarMeasurement> {
    let mut rng = DeterministicRng::new(seed ^ 0x4F42_5345_5256_4544);
    let (fluctuation, fluctuation_db) = match sensing_model {
        Some(model) => {
            let db = model.draw_fluctuation_db(&mut rng)?;
            (db_to_linear(db), db)
        }
        None => {
            let linear = (-(1.0 - rng.unit_f64()).ln()).max(1.0e-6);
            (linear, 10.0 * linear.log10())
        }
    };
    let integrated_snr =
        10.0_f64.powf(f64::from(truth.snr_db) / 10.0) * time_bandwidth * fluctuation;
    // Below 0 dB the accuracy law no longer holds: keep errors at one cell or less.
    let scale = 1.0 / (2.0 * integrated_snr.max(1.0)).sqrt();

    let mut out = truth.clone();
    out.range_m = rng
        .normal(truth.range_m, truth.range_resolution_m * scale)?
        .max(0.01);
    out.radial_velocity_mps = rng.normal(
        truth.radial_velocity_mps,
        truth.velocity_resolution_mps * scale,
    )?;
    let angle_sigma = truth.angle_resolution_deg * scale / 1.6;
    let azimuth = rng.normal(truth.azimuth_deg, angle_sigma)?;
    out.azimuth_deg = (azimuth + 180.0).rem_euclid(360.0) - 180.0;
    out.elevation_deg = rng
        .normal(truth.elevation_deg, angle_sigma)?
        .clamp(-90.0, 90.0);
    out.received_power_dbm += fluctuation_db;
    out.snr_db += fluctuation_db as f32;
    out.rcs_m2 *= fluctuation;

    // The micro-Doppler spread is only known to one Doppler bin.
    let bin_hz = 1.0 / coherent_time_s;
    let spread_hz = (f64::from(truth.doppler_spread_hz) / bin_hz).round() * bin_hz;
    out.doppler_spread_hz = spread_hz as f32;
    out.micro_doppler_index = (spread_hz / (spread_hz + 500.0)) as f32;
    Ok(out)
}

/// Candidate track built from what the sensor measured. A single dwell only
/// observes the velocity component along the line of sight.
fn observed_candidate(
    scenario: &Scenario,
    sensor_id: &str,
    measurement: &RadarMeasurement,
) -> Result<CandidateOut> {
    let sensor = scenario.receiver(sensor_id)?.state;
    let azimuth = measurement.azimuth_deg.to_radians();
    let elevation = measurement.elevation_deg.to_radians();
    let line_of_sight = Vec3 {
        x: elevation.cos() * azimuth.sin(),
        y: elevation.cos() * azimuth.cos(),
        z: elevation.sin(),
    };
    let position = Vec3 {
        x: sensor.position_enu_m.x + measurement.range_m * line_of_sight.x,
        y: sensor.position_enu_m.y + measurement.range_m * line_of_sight.y,
        z: sensor.position_enu_m.z + measurement.range_m * line_of_sight.z,
    };
    // Ground-relative radial speed: add back the known sensor motion.
    let radial_mps = measurement.radial_velocity_mps + sensor.velocity_enu_mps.dot(line_of_sight);
    Ok(CandidateOut {
        timestamp_ms: scenario.timestamp_ms,
        position: enu_to_geo(&scenario.origin, position)?,
        velocity: enu_velocity_to_ned(Vec3 {
            x: radial_mps * line_of_sight.x,
            y: radial_mps * line_of_sight.y,
            z: radial_mps * line_of_sight.z,
        }),
    })
}

pub fn enu_to_geo(origin: &Origin, enu_m: Vec3) -> Result<PositionGeo> {
    origin.validate()?;
    enu_m.validate()?;
    let geodetic_origin = crate::GeodeticPosition {
        latitude_rad: origin.latitude_deg.to_radians(),
        longitude_rad: origin.longitude_deg.to_radians(),
        height_m: origin.altitude_m,
    };
    let origin_ecef = crate::geodetic_to_ecef(geodetic_origin);
    let delta_ecef = crate::enu_delta_to_ecef([enu_m.x, enu_m.y, enu_m.z], geodetic_origin);
    let point_ecef = [
        origin_ecef[0] + delta_ecef[0],
        origin_ecef[1] + delta_ecef[1],
        origin_ecef[2] + delta_ecef[2],
    ];
    let geodetic = crate::ecef_to_geodetic(point_ecef)?;
    Ok(PositionGeo {
        latitude_deg: geodetic.latitude_rad.to_degrees(),
        longitude_deg: geodetic.longitude_rad.to_degrees(),
        altitude_m: geodetic.height_m,
    })
}

pub fn enu_velocity_to_ned(velocity: Vec3) -> VelocityNed {
    VelocityNed {
        north_mps: velocity.y,
        east_mps: velocity.x,
        down_mps: -velocity.z,
    }
}

fn cooperative_tracks(scenario: &Scenario, target: &Target) -> Result<Vec<CooperativeTrackOut>> {
    let Some(identity) = &target.cooperative_identity else {
        return Ok(Vec::new());
    };
    identity.validate()?;
    Ok(vec![CooperativeTrackOut {
        kind: identity.kind.clone(),
        identity: identity.identity.clone(),
        timestamp_ms: scenario.timestamp_ms,
        position: enu_to_geo(&scenario.origin, target.state.position_enu_m)?,
        velocity: enu_velocity_to_ned(target.state.velocity_enu_mps),
        source_confidence: identity.source_confidence,
    }])
}

fn expected_label(kind: TargetKind) -> &'static str {
    match kind {
        TargetKind::Drone => "drone",
        TargetKind::Bird => "bird",
        TargetKind::Aircraft => "aircraft",
        TargetKind::Ship => "ship",
        TargetKind::Vehicle => "vehicle",
        TargetKind::Other => "background",
    }
}
fn rf_energy_proxy(scenario: &Scenario, sensor_id: &str, target: &Target) -> Result<f32> {
    let (Some(tx_dbm), Some(frequency_hz), Some(bandwidth_hz)) = (
        target.rf_tx_power_dbm,
        target.rf_center_frequency_hz,
        target.rf_bandwidth_hz,
    ) else {
        return Ok(0.0);
    };
    let sensor = scenario.receiver(sensor_id)?;
    let rx_gain_dbi = effective_directional_gain_dbi(
        &sensor.antenna,
        sensor.state,
        target.state.position_enu_m,
        frequency_hz,
    )? - sensor.antenna.cable_loss_db
        - sensor.antenna.polarization_loss_db;
    let mut rng = DeterministicRng::new(scenario.seed ^ 0x5246_5F45_4E45_5247);
    let budget = link_budget(
        tx_dbm,
        0.0,
        rx_gain_dbi,
        target.state,
        sensor.state,
        frequency_hz,
        scenario.environment,
        scenario.link_propagation(
            target.state.position_enu_m,
            sensor.state.position_enu_m,
            frequency_hz,
        )?,
        &mut rng,
    )?;
    let received_dbm = budget.received_power_dbm;
    let noise_dbm = thermal_noise_dbm(
        bandwidth_hz.min(sensor.sample_rate_hz),
        scenario.environment.temperature_k,
        sensor.noise_figure_db,
    )?;
    let snr_db = received_dbm - noise_dbm;
    let detectability = 1.0 / (1.0 + (-(snr_db - 3.0) / 6.0).exp());
    Ok(detectability.clamp(0.0, 1.0) as f32)
}

pub fn ensure_feature_dim(features: &[f32], expected: usize) -> Result<()> {
    if features.len() != expected {
        return Err(SimError::InvalidArgument(format!(
            "expected {expected} features, got {}",
            features.len()
        )));
    }
    Ok(())
}
