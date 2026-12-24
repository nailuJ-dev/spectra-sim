//! EOP interpolation across leap seconds and `finals2000A` prediction rows.

use spectra_sim::{EopSample, EopTable};

fn sample(mjd_utc: f64, ut1_minus_utc_s: f64) -> EopSample {
    EopSample {
        mjd_utc,
        polar_motion_x_rad: 0.0,
        polar_motion_y_rad: 0.0,
        ut1_minus_utc_s,
        lod_s: 0.0,
        dx_rad: 0.0,
        dy_rad: 0.0,
    }
}

#[test]
fn ut1_interpolation_does_not_ramp_through_a_leap_second() {
    // IERS values around the leap second at the end of 2016-12-31.
    let table = EopTable::new(
        vec![sample(57_753.0, -0.408), sample(57_754.0, 0.591)],
        "leap",
    )
    .unwrap();
    let noon = table.sample_at_mjd(57_753.5).unwrap();
    assert!((noon.ut1_minus_utc_s - (-0.4085)).abs() < 1e-9);
    let after = table.sample_at_mjd(57_754.0).unwrap();
    assert!((after.ut1_minus_utc_s - 0.591).abs() < 1e-12);
}

/// Fixed-width `finals2000A` row; blank fields stay blank.
fn row(mjd: f64, x: &str, dut1: &str, lod_ms: &str, dx_mas: &str) -> String {
    let mut line = vec![b' '; 125];
    let mut put = |start: usize, width: usize, text: &str| {
        let begin = start + width - text.len();
        line[begin..begin + text.len()].copy_from_slice(text.as_bytes());
    };
    put(7, 8, &format!("{mjd:.2}"));
    put(18, 9, x);
    put(37, 9, x);
    put(58, 10, dut1);
    put(79, 7, lod_ms);
    put(97, 9, dx_mas);
    put(116, 9, dx_mas);
    String::from_utf8(line).unwrap()
}

#[test]
fn prediction_rows_without_lod_or_celestial_offsets_are_kept() {
    let text = [
        row(61_000.0, "0.100000", "0.1000000", "1.0000", "0.300"),
        row(61_001.0, "0.100000", "0.0990000", "", "0.300"),
        row(61_002.0, "0.100000", "0.0970000", "", ""),
        row(61_003.0, "", "", "", ""),
    ]
    .join("\n");
    assert!(
        EopTable::from_finals2000a(&text).is_err(),
        "the strict parser keeps only the first complete row"
    );
    let table = EopTable::from_finals2000a_with_predictions(&text).unwrap();
    let samples = table.samples();
    assert_eq!(samples.len(), 3);
    assert!((samples[0].lod_s - 0.001).abs() < 1e-12);
    // LOD = -d(UT1-UTC)/dt per day: centred inside, one-sided at the end.
    assert!((samples[1].lod_s - 0.0015).abs() < 1e-12);
    assert!((samples[2].lod_s - 0.002).abs() < 1e-12);
    assert!(samples[1].dx_rad > 0.0);
    assert_eq!(samples[2].dx_rad, 0.0);
}
