//! Import of recorded ADS-B and Remote ID tracks as scene targets.
//!
//! The input is a CSV file of decoded positions, such as OpenSky state vectors
//! or a Remote ID receiver log. Raw Mode S or Remote ID frames are not decoded.

use std::collections::BTreeMap;

use crate::{
    ecef_delta_to_enu, geodetic_to_ecef, CooperativeIdentity, EntityKind, GeodeticPosition, Origin,
    Result, Scenario, SimError, TargetKind, Trajectory, Vec3, Waypoint,
};

/// Where the positions come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TrackSource {
    /// Aircraft broadcasts; the targets become `aircraft`.
    Adsb,
    /// Drone Remote ID broadcasts; the targets become `drone`.
    RemoteId,
}

/// What an import did.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ImportSummary {
    pub tracks: usize,
    pub points: usize,
    /// Rows without a time, identifier or position, or repeating a time.
    pub skipped_rows: usize,
    /// Unix time of `t_s = 0`.
    pub start_unix_s: f64,
}

fn invalid(message: impl std::fmt::Display) -> SimError {
    SimError::InvalidArgument(format!("track import: {message}"))
}

/// East-North-Up position of a WGS 84 point (height above the ellipsoid).
pub(crate) fn to_enu(
    origin: &Origin,
    latitude_deg: f64,
    longitude_deg: f64,
    height_m: f64,
) -> Vec3 {
    let station = GeodeticPosition {
        latitude_rad: origin.latitude_deg.to_radians(),
        longitude_rad: origin.longitude_deg.to_radians(),
        height_m: origin.altitude_m,
    };
    let point = geodetic_to_ecef(GeodeticPosition {
        latitude_rad: latitude_deg.to_radians(),
        longitude_rad: longitude_deg.to_radians(),
        height_m,
    });
    let base = geodetic_to_ecef(station);
    let [x, y, z] = ecef_delta_to_enu(
        [point[0] - base[0], point[1] - base[1], point[2] - base[2]],
        station,
    );
    Vec3 { x, y, z }
}

struct Columns {
    time: usize,
    id: usize,
    latitude: usize,
    longitude: usize,
    height: usize,
}

impl Columns {
    fn find(header: &str) -> Result<Self> {
        let names: Vec<String> = header
            .split(',')
            .map(|n| {
                n.trim_matches(|c: char| c.is_whitespace() || c == '"' || c == '\u{feff}')
                    .to_ascii_lowercase()
            })
            .collect();
        let column = |aliases: &[&str]| {
            aliases
                .iter()
                .find_map(|a| names.iter().position(|n| n == a))
                .ok_or_else(|| invalid(format!("no column named {}", aliases.join(" or "))))
        };
        Ok(Self {
            time: column(&["time", "timestamp"])?,
            id: column(&["icao24", "uas_id", "id"])?,
            latitude: column(&["lat", "latitude"])?,
            longitude: column(&["lon", "longitude"])?,
            // Height above the WGS 84 ellipsoid; barometric altitude differs.
            height: column(&["geoaltitude", "altitude_m"])?,
        })
    }
}

/// Replaces the targets of `base` with one target per identifier of the CSV,
/// moving along its recorded positions. `base` needs a `scene` block, whose
/// duration is set to the span of the data, and a target to copy: `template`,
/// or the first one.
pub fn import_tracks(
    base: &Scenario,
    csv: &str,
    source: TrackSource,
    template: Option<&str>,
) -> Result<(Scenario, ImportSummary)> {
    let template = match template {
        Some(id) => base.target(id)?,
        None => base
            .targets
            .first()
            .ok_or_else(|| invalid("the scenario has no target to copy"))?,
    }
    .clone();
    let mut scenario = base.clone();
    let scene = scenario
        .scene
        .as_mut()
        .ok_or_else(|| invalid("the scenario has no scene block"))?;

    let mut lines = csv.lines();
    let columns = Columns::find(lines.next().unwrap_or_default())?;
    // Positions by identifier; times in file order are sorted afterwards.
    let mut tracks: BTreeMap<String, Vec<(f64, f64, f64, f64)>> = BTreeMap::new();
    let mut skipped_rows = 0;
    for line in lines.filter(|l| !l.trim().is_empty()) {
        let fields: Vec<&str> = line
            .split(',')
            .map(|f| f.trim_matches(|c: char| c.is_whitespace() || c == '"'))
            .collect();
        let number = |i: usize| {
            fields
                .get(i)
                .and_then(|f| f.parse::<f64>().ok())
                .filter(|v| v.is_finite())
        };
        let row = (
            fields.get(columns.id).filter(|id| !id.is_empty()),
            number(columns.time),
            number(columns.latitude).filter(|v| v.abs() <= 90.0),
            number(columns.longitude).filter(|v| v.abs() <= 180.0),
            number(columns.height),
        );
        match row {
            (Some(id), Some(t), Some(lat), Some(lon), Some(height)) => tracks
                .entry((*id).to_string())
                .or_default()
                .push((t, lat, lon, height)),
            _ => skipped_rows += 1,
        }
    }
    for points in tracks.values_mut() {
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        let before = points.len();
        points.dedup_by(|later, first| later.0 <= first.0);
        skipped_rows += before - points.len();
    }
    let start_unix_s = tracks
        .values()
        .filter_map(|p| p.first())
        .map(|p| p.0)
        .fold(f64::INFINITY, f64::min);
    if !(start_unix_s.is_finite() && start_unix_s >= 0.0) {
        return Err(invalid("no usable row, or a negative time"));
    }

    let (kind, broadcast) = match source {
        TrackSource::Adsb => (TargetKind::Aircraft, "Adsb"),
        TrackSource::RemoteId => (TargetKind::Drone, "RemoteId"),
    };
    let confidence = template
        .cooperative_identity
        .as_ref()
        .map_or(1.0, |c| c.source_confidence);
    scenario.targets.clear();
    scene.trajectories.retain(|t| t.kind != EntityKind::Target);
    scene.duration_s = 0.0;
    let mut summary = ImportSummary {
        tracks: tracks.len(),
        points: 0,
        skipped_rows,
        start_unix_s,
    };
    for (id, points) in tracks {
        let waypoints: Vec<Waypoint> = points
            .iter()
            .map(|&(t, lat, lon, height)| Waypoint {
                t_s: t - start_unix_s,
                position_enu_m: to_enu(&base.origin, lat, lon, height),
            })
            .collect();
        summary.points += waypoints.len();
        let mut target = template.clone();
        target.id.clone_from(&id);
        target.kind = kind;
        target.state.position_enu_m = waypoints[0].position_enu_m;
        target.state.velocity_enu_mps = Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        target.cooperative_identity = Some(CooperativeIdentity {
            kind: broadcast.to_string(),
            identity: id.clone(),
            source_confidence: confidence,
        });
        scenario.targets.push(target);
        scene.duration_s = waypoints
            .last()
            .map_or(scene.duration_s, |w| scene.duration_s.max(w.t_s));
        scene.trajectories.push(Trajectory {
            kind: EntityKind::Target,
            id,
            waypoints,
        });
    }
    scenario.timestamp_ms = (start_unix_s * 1000.0).round() as u64;
    scenario.validate()?;
    Ok((scenario, summary))
}
