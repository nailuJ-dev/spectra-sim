//! Track import checked against the geodetic conversion and a scene run.

use spectra_sim::{enu_to_geo, import_tracks, run_scene, Scenario, TargetKind, TrackSource};

fn base() -> Scenario {
    serde_json::from_str(include_str!("../examples/scenarios/scene_two_drones.json")).unwrap()
}

const CSV: &str = include_str!("../examples/tracks/remote_id_synthetic.csv");

#[test]
fn positions_round_trip_and_the_scene_runs() {
    let (scenario, summary) = import_tracks(&base(), CSV, TrackSource::RemoteId, None).unwrap();
    assert_eq!(
        (summary.tracks, summary.points, summary.skipped_rows),
        (2, 22, 0)
    );
    let scene = scenario.scene.as_ref().unwrap();
    assert_eq!(scene.duration_s, 20.0);
    assert_eq!(scenario.timestamp_ms, 1_798_122_000_000);
    for target in &scenario.targets {
        assert_eq!(target.kind, TargetKind::Drone);
        assert_eq!(
            target.cooperative_identity.as_ref().unwrap().kind,
            "RemoteId"
        );
    }
    // The first row of the file, converted back to geodetic coordinates.
    let row: Vec<&str> = CSV.lines().nth(1).unwrap().split(',').collect();
    let trajectory = scene
        .trajectories
        .iter()
        .find(|t| t.id == "SYNTH-RID-001")
        .unwrap();
    let point = trajectory.waypoints[0].position_enu_m;
    let geo = enu_to_geo(&scenario.origin, point).unwrap();
    assert!((geo.latitude_deg - row[2].parse::<f64>().unwrap()).abs() < 1e-9);
    assert!((geo.longitude_deg - row[3].parse::<f64>().unwrap()).abs() < 1e-9);
    assert!((geo.altitude_m - row[4].parse::<f64>().unwrap()).abs() < 1e-4);
    // 16 m north in 2 s.
    let steps = run_scene(&scenario).unwrap().steps;
    let moved = steps[1]
        .entities
        .iter()
        .find(|e| e.id == "SYNTH-RID-001")
        .unwrap();
    assert!((moved.state.velocity_enu_mps.y - 8.0).abs() < 0.05);
}

#[test]
fn incomplete_rows_are_counted_and_bad_files_rejected() {
    let csv = "time,icao24,lat,lon,geoaltitude\n\
               10,abc,48.1,-1.6,1000\n\
               10,abc,48.2,-1.6,1000\n\
               11,abc,,-1.6,1000\n\
               12,abc,48.1,-1.6,\n\
               13,abc,48.11,-1.6,1100\n";
    let (scenario, summary) = import_tracks(&base(), csv, TrackSource::Adsb, None).unwrap();
    assert_eq!((summary.points, summary.skipped_rows), (2, 3));
    assert_eq!(scenario.targets[0].kind, TargetKind::Aircraft);
    for bad in [
        "time,icao24,lat,lon,baroaltitude\n1,a,48,-1,100\n",
        "time,icao24,lat,lon,geoaltitude\n",
    ] {
        assert!(import_tracks(&base(), bad, TrackSource::Adsb, None).is_err());
    }
}
