//! An OMM and the TLE it was derived from give the same pass.

use spectra_sim::{
    compute_pass, compute_pass_from_omm, parse_eop, OmmMessage, OmmPassConfig, PassConfig,
    PassEopInput, PassOmmInput, Tle,
};

#[test]
fn omm_pass_matches_the_equivalent_tle_pass() {
    let tle_config: PassConfig =
        serde_json::from_str(include_str!("../examples/space/vanguard1_pass.json")).unwrap();
    let eop = parse_eop(
        tle_config.eop.format,
        include_str!("../examples/space/eop_c04_2000-06.txt"),
    )
    .unwrap();
    // Mean elements copied from the example TLE; epoch day 179.78495062 of 2000.
    let omm = OmmMessage::from_json(
        r#"{"OBJECT_NAME":"VANGUARD 1","OBJECT_ID":"1958-002B",
            "EPOCH":"2000-06-27T18:50:19.733568","MEAN_MOTION":10.82419157,
            "ECCENTRICITY":0.1859667,"INCLINATION":34.2682,"RA_OF_ASC_NODE":348.7242,
            "ARG_OF_PERICENTER":331.7664,"MEAN_ANOMALY":19.3264,"EPHEMERIS_TYPE":0,
            "CLASSIFICATION_TYPE":"U","NORAD_CAT_ID":5,"ELEMENT_SET_NO":475,
            "REV_AT_EPOCH":41366,"BSTAR":0.000028098,"MEAN_MOTION_DOT":0.00000023,
            "MEAN_MOTION_DDOT":0}"#,
    )
    .unwrap();
    assert!(Tle::parse(None, &tle_config.tle.line1, &tle_config.tle.line2).is_ok());
    let omm_config = OmmPassConfig {
        omm: PassOmmInput {
            path: "vanguard1.json".into(),
        },
        ground_station: tle_config.ground_station.clone(),
        start_utc: tle_config.start_utc.clone(),
        duration_s: tle_config.duration_s,
        step_s: tle_config.step_s,
        carrier_frequency_hz: tle_config.carrier_frequency_hz,
        eop: PassEopInput {
            format: tle_config.eop.format,
            path: tle_config.eop.path.clone(),
        },
    };

    let from_tle = compute_pass(&tle_config, &eop).unwrap();
    let from_omm = compute_pass_from_omm(&omm_config, &omm, &eop).unwrap();

    assert_eq!(from_omm.object_name.as_deref(), Some("VANGUARD 1"));
    assert_eq!(from_omm.windows.len(), from_tle.windows.len());
    for (a, b) in from_omm.samples.iter().zip(&from_tle.samples) {
        assert!(
            (a.range_m - b.range_m).abs() < 1.0,
            "{} {}",
            a.range_m,
            b.range_m
        );
        assert!((a.doppler_hz - b.doppler_hz).abs() < 0.01);
    }
}
