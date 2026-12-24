//! ITM against results of the NTIA C++ reference implementation.

use spectra_sim::{
    itm_point_to_point, ItmClimate, ItmLink, ItmPolarization, ItmPrediction, ItmStatistics,
    ItmVariabilityMode, ItmWarning, TerrainProfile,
};

const CLIMATES: [ItmClimate; 7] = [
    ItmClimate::Equatorial,
    ItmClimate::ContinentalSubtropical,
    ItmClimate::MaritimeSubtropical,
    ItmClimate::Desert,
    ItmClimate::ContinentalTemperate,
    ItmClimate::MaritimeTemperateOverLand,
    ItmClimate::MaritimeTemperateOverSea,
];
const MODES: [ItmVariabilityMode; 4] = [
    ItmVariabilityMode::SingleMessage,
    ItmVariabilityMode::Accidental,
    ItmVariabilityMode::Mobile,
    ItmVariabilityMode::Broadcast,
];
/// Warning bits of the reference implementation.
const BITS: [(ItmWarning, u32); 15] = [
    (ItmWarning::TxHeight, 0x0001),
    (ItmWarning::RxHeight, 0x0002),
    (ItmWarning::Frequency, 0x0004),
    (ItmWarning::PathVeryLong, 0x0008),
    (ItmWarning::PathExtremelyLong, 0x0010),
    (ItmWarning::PathShorterThanHeightDifferenceAllows, 0x0020),
    (ItmWarning::PathShorterThanOneKilometre, 0x0040),
    (ItmWarning::TxHorizonAngle, 0x0080),
    (ItmWarning::RxHorizonAngle, 0x0100),
    (ItmWarning::TxHorizonVeryClose, 0x0200),
    (ItmWarning::RxHorizonVeryClose, 0x0400),
    (ItmWarning::TxHorizonVeryFar, 0x0800),
    (ItmWarning::RxHorizonVeryFar, 0x1000),
    (ItmWarning::ExtremeVariability, 0x2000),
    (ItmWarning::LowSurfaceRefractivity, 0x4000),
];

fn statistics(mdvar: u32, time: f64, location: f64, situation: f64) -> ItmStatistics {
    ItmStatistics {
        mode: MODES[(mdvar % 10) as usize],
        eliminate_location_variability: (mdvar / 10) % 2 == 1,
        eliminate_situation_variability: mdvar / 20 == 1,
        time_percent: time,
        location_percent: location,
        situation_percent: situation,
    }
}

fn close(actual: f64, expected: f64, context: &str) {
    assert!(
        (actual - expected).abs() <= 1.0e-6 * expected.abs().max(1.0),
        "{context}: {actual} vs {expected}"
    );
}

fn warning_bits(prediction: &ItmPrediction) -> u32 {
    BITS.iter()
        .filter(|(warning, _)| prediction.warnings.contains(warning))
        .map(|(_, bit)| bit)
        .sum()
}

/// One line: inputs, return code, warnings, loss, mode, reference
/// attenuation, delta h, effective heights, then the profile.
fn check_line(line: &str, context: &str) {
    let v: Vec<f64> = line
        .split_whitespace()
        .map(|x| x.parse().expect("number"))
        .collect();
    let link = ItmLink {
        tx_height_m: v[0],
        rx_height_m: v[1],
        climate: CLIMATES[v[2] as usize - 1],
        surface_refractivity: v[3],
        frequency_hz: v[4] * 1.0e6,
        polarization: if v[5] == 0.0 {
            ItmPolarization::Horizontal
        } else {
            ItmPolarization::Vertical
        },
        ground_permittivity: v[6],
        ground_conductivity_s_per_m: v[7],
    };
    let stats = statistics(v[8] as u32, v[9], v[10], v[11]);
    let points = v[20] as usize + 1;
    let profile = TerrainProfile {
        spacing_m: v[21],
        elevations_m: v[22..22 + points].to_vec(),
    };
    let result = itm_point_to_point(&profile, &link, &stats);
    if v[12] > 1.0 {
        assert!(result.is_err(), "{context}: expected error {}", v[12]);
        return;
    }
    let result = result.unwrap_or_else(|error| panic!("{context}: {error}"));
    assert_eq!(warning_bits(&result), v[13] as u32, "{context}: warnings");
    close(result.basic_transmission_loss_db, v[14], context);
    assert_eq!(result.mode as u32 + 1, v[15] as u32, "{context}: mode");
    close(result.reference_attenuation_db, v[16], context);
    close(result.delta_h_m, v[17], context);
    close(result.effective_height_m[0], v[18], context);
    close(result.effective_height_m[1], v[19], context);
}

#[test]
fn matches_the_reference_on_random_paths() {
    let data = include_str!("data/itm_reference.txt");
    for (index, line) in data.lines().enumerate() {
        check_line(line, &format!("line {}", index + 1));
    }
}

/// Test vectors published with the NTIA implementation (public domain).
#[test]
fn matches_the_published_ntia_cases() {
    let cases = include_str!("data/itm_ntia_p2p.csv").lines().skip(1);
    let profiles = include_str!("data/itm_ntia_profiles.csv").lines();
    let mut count = 0;
    for (case, profile) in cases.zip(profiles) {
        let v: Vec<f64> = case
            .split(',')
            .map(|x| x.trim().parse().expect("number"))
            .collect();
        let p: Vec<f64> = profile
            .split(',')
            .filter(|x| !x.trim().is_empty())
            .map(|x| x.trim().parse().expect("number"))
            .collect();
        let link = ItmLink {
            tx_height_m: v[0],
            rx_height_m: v[1],
            ground_permittivity: v[2],
            ground_conductivity_s_per_m: v[3],
            surface_refractivity: v[4],
            frequency_hz: v[5] * 1.0e6,
            polarization: if v[6] == 0.0 {
                ItmPolarization::Horizontal
            } else {
                ItmPolarization::Vertical
            },
            climate: CLIMATES[v[7] as usize - 1],
        };
        let terrain = TerrainProfile {
            spacing_m: p[1],
            elevations_m: p[2..].to_vec(),
        };
        assert_eq!(terrain.elevations_m.len(), p[0] as usize + 1);
        let result = itm_point_to_point(
            &terrain,
            &link,
            &statistics(v[11] as u32, v[8], v[9], v[10]),
        )
        .expect("prediction");
        // Published to two decimals.
        assert!(
            (result.basic_transmission_loss_db - v[12]).abs() < 0.006,
            "{case}: {}",
            result.basic_transmission_loss_db
        );
        count += 1;
    }
    assert_eq!(count, 5);
}

#[test]
fn flat_short_path_is_near_free_space_and_bad_input_is_rejected() {
    let link = ItmLink {
        tx_height_m: 30.0,
        rx_height_m: 30.0,
        frequency_hz: 900.0e6,
        polarization: ItmPolarization::Vertical,
        climate: ItmClimate::ContinentalTemperate,
        surface_refractivity: 301.0,
        ground_permittivity: 15.0,
        ground_conductivity_s_per_m: 0.005,
    };
    let median = statistics(1, 50.0, 50.0, 50.0);
    let mut profile = TerrainProfile {
        spacing_m: 100.0,
        elevations_m: vec![0.0; 51],
    };
    let result = itm_point_to_point(&profile, &link, &median).expect("prediction");
    assert!((result.basic_transmission_loss_db - result.free_space_loss_db).abs() < 3.0);

    profile.elevations_m[3] = f64::NAN;
    assert!(itm_point_to_point(&profile, &link, &median).is_err());
    profile.elevations_m = vec![0.0; 2];
    assert!(itm_point_to_point(&profile, &link, &median).is_err());
}
