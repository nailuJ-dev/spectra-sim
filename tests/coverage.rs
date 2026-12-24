//! Coverage maps checked against single links, Friis and the file formats.

use spectra_sim::{
    coverage_csv, coverage_geotiff, coverage_kml, run_coverage, run_scene, PropagationModel,
    Scenario, Scene,
};

fn example() -> Scenario {
    serde_json::from_str(include_str!("../examples/scenarios/coverage_urban.json")).unwrap()
}

fn close(a: f64, b: f64, tolerance: f64) {
    assert!((a - b).abs() <= tolerance, "{a} differs from {b}");
}

#[test]
fn a_point_equals_the_isolated_link_budget() {
    let mut scenario = example();
    let map = run_coverage(&scenario).unwrap();
    assert_eq!(map.points.len(), 64 * 48 * 4);
    let point = map.points[10 * 64 + 20].as_ref().unwrap();
    // The same link computed as a scene with the receiver at that position.
    scenario.coverage = None;
    scenario.receivers[0].state.position_enu_m = point.position_enu_m;
    scenario.scene = Some(Scene {
        duration_s: 0.0,
        step_s: 1.0,
        trajectories: Vec::new(),
        radar: None,
        capture: None,
    });
    let links = &run_scene(&scenario).unwrap().steps[0].links;
    let best = links
        .iter()
        .max_by(|a, b| a.received_power_dbm.total_cmp(&b.received_power_dbm))
        .unwrap();
    assert_eq!(point.best_emitter_id, best.emitter_id);
    close(point.received_power_dbm, best.received_power_dbm, 1e-12);
    close(point.snr_db, best.snr_db, 1e-12);
    close(point.sinr_db, best.sinr_db, 1e-12);
}

#[test]
fn free_space_follows_friis() {
    let mut scenario = example();
    scenario.propagation = PropagationModel::FreeSpace;
    scenario.environment.extra_loss_db = 0.0;
    scenario.emitters.truncate(1);
    let map = run_coverage(&scenario).unwrap();
    let emitter = &scenario.emitters[0];
    let receiver = &scenario.receivers[0];
    for point in map.points.iter().flatten().step_by(97) {
        let distance = emitter
            .state
            .position_enu_m
            .sub_vec(point.position_enu_m)
            .norm();
        let wavelength = 299_792_458.0 / emitter.center_frequency_hz;
        let gains = emitter.antenna.gain_dbi
            - emitter.antenna.cable_loss_db
            - emitter.antenna.polarization_loss_db
            + receiver.antenna.gain_dbi
            - receiver.antenna.cable_loss_db
            - receiver.antenna.polarization_loss_db;
        let friis = emitter.tx_power_dbm
            + gains
            + 20.0 * (wavelength / (4.0 * std::f64::consts::PI * distance)).log10();
        close(point.received_power_dbm, friis, 1e-9);
    }
}

#[test]
fn geotiff_places_pixel_centres_on_the_points() {
    let scenario = example();
    let spec = scenario.coverage.as_ref().unwrap();
    let map = run_coverage(&scenario).unwrap();
    let tiff = coverage_geotiff(&scenario.origin, spec, &map, 0, |p| p.received_power_dbm).unwrap();
    assert_eq!(&tiff[..4], b"II\x2a\x00");
    let u16_at = |o: usize| u16::from_le_bytes(tiff[o..o + 2].try_into().unwrap());
    let u32_at = |o: usize| u32::from_le_bytes(tiff[o..o + 4].try_into().unwrap()) as usize;
    let directory = u32_at(4);
    let doubles = |tag: u16| -> Vec<f64> {
        let entry = (0..usize::from(u16_at(directory)))
            .map(|n| directory + 2 + 12 * n)
            .find(|o| u16_at(*o) == tag)
            .unwrap();
        let start = u32_at(entry + 8);
        (0..u32_at(entry + 4))
            .map(|n| {
                let o = start + 8 * n;
                f64::from_le_bytes(tiff[o..o + 8].try_into().unwrap())
            })
            .collect()
    };
    let (scale, tie, projection) = (doubles(33550), doubles(33922), doubles(34736));
    assert_eq!(
        projection,
        [
            scenario.origin.longitude_deg,
            scenario.origin.latitude_deg,
            0.0,
            0.0,
            1.0
        ]
    );
    for (column, row) in [(0, 0), (63, 0), (0, 47), (63, 47), (31, 20)] {
        let (i, j) = (column as f64 + 0.5, (47 - row) as f64 + 0.5);
        // Pixel centres are the grid points.
        close(
            tie[3] + i * scale[0],
            spec.west_m + column as f64 * 5.0,
            1e-9,
        );
        close(tie[4] - j * scale[1], spec.south_m + row as f64 * 5.0, 1e-9);
        // Pixels start after the header, north row first.
        let offset = 8 + 4 * ((47 - row) * 64 + column);
        let value = f32::from_le_bytes(tiff[offset..offset + 4].try_into().unwrap());
        match &map.points[row * 64 + column] {
            Some(point) => assert_eq!(value, point.received_power_dbm as f32),
            None => assert!(value.is_nan()),
        }
    }
}

#[test]
fn text_files_and_invalid_grids() {
    let scenario = example();
    let spec = scenario.coverage.as_ref().unwrap();
    let map = run_coverage(&scenario).unwrap();
    // Points indoors have no value.
    let valued = map.points.iter().flatten().count();
    assert!(valued > 0 && valued < 64 * 48 * 4);
    assert_eq!(coverage_csv(&map).lines().count(), 1 + valued);
    let kml = coverage_kml(&scenario.origin, spec, &map).unwrap();
    assert_eq!(kml.matches("<Placemark>").count(), valued);

    let mut bad = scenario.clone();
    bad.coverage.as_mut().unwrap().columns = 1_000_000;
    assert!(bad.validate().is_err());
    let mut bad = scenario.clone();
    bad.propagation = PropagationModel::Rician {
        k_factor_db: 6.0,
        shadowing_std_db: 1.0,
    };
    assert!(bad.validate().is_err());
    let mut bad = scenario;
    bad.coverage = None;
    assert!(run_coverage(&bad).is_err());
}

#[test]
fn layers_and_reception_coverage_equal_single_links() {
    let mut scenario: Scenario = serde_json::from_str(include_str!(
        "../examples/scenarios/coverage_reception.json"
    ))
    .unwrap();
    let map = run_coverage(&scenario).unwrap();
    let spec = scenario.coverage.clone().unwrap();
    assert_eq!(map.heights_m, spec.heights_m());
    // A point of the third layer, computed as a scene with the emitter there.
    let point = map.layer(2).unwrap()[10 * map.columns + 12]
        .as_ref()
        .unwrap();
    let moved = spec.emitter_id.clone().unwrap();
    assert_eq!(point.best_emitter_id, moved);
    scenario.coverage = None;
    let index = scenario
        .emitters
        .iter()
        .position(|e| e.id == moved)
        .unwrap();
    scenario.emitters[index].state.position_enu_m = point.position_enu_m;
    scenario.scene = Some(Scene {
        duration_s: 0.0,
        step_s: 1.0,
        trajectories: Vec::new(),
        radar: None,
        capture: None,
    });
    let links = &run_scene(&scenario).unwrap().steps[0].links;
    let link = links
        .iter()
        .find(|l| l.emitter_id == moved && l.receiver_id == spec.receiver_id)
        .unwrap();
    close(point.received_power_dbm, link.received_power_dbm, 1e-12);
    close(point.snr_db, link.snr_db, 1e-12);
    close(point.sinr_db, link.sinr_db, 1e-12);
    assert!(map.layer(map.heights_m.len()).is_none());
}

#[test]
fn heights_must_increase() {
    let mut scenario = example();
    scenario.coverage.as_mut().unwrap().upper_heights_m = vec![1.0];
    assert!(scenario.validate().is_err());
}
