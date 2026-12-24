//! CCSDS 502.0-B-3 allows OCM trajectory time tags relative to `EPOCH_TZERO`.

use spectra_sim::OcmMessage;

fn message(tzero: &str, first: &str, second: &str) -> String {
    format!(
        "CCSDS_OCM_VERS = 3.0\nCREATION_DATE = 2026-01-01T00:00:00\nORIGINATOR = TEST\n\
         META_START\nTIME_SYSTEM = UTC\n{tzero}META_STOP\n\
         TRAJ_START\nTRAJ_REF_FRAME = GCRF\nTRAJ_TYPE = CARTPV\n\
         {first} 7000 0 0 0 7.5 0\n{second} 7000 450 0 0 7.5 0\nTRAJ_STOP\n"
    )
}

#[test]
fn relative_time_tags_count_si_seconds_from_epoch_tzero() {
    // The second record is one minute later, across the 2016 leap second.
    let text = message("EPOCH_TZERO = 2016-12-31T23:59:30\n", "0", "60.0");
    let parsed = OcmMessage::from_kvn(&text).unwrap();
    let states = &parsed.trajectory_states;
    assert_eq!(states.len(), 2);
    let elapsed = states[1]
        .epoch
        .seconds_since(&states[0].epoch, None)
        .unwrap();
    assert!((elapsed - 60.0).abs() < 1e-6);
    let absolute =
        OcmMessage::from_kvn(&message("", "2016-12-31T23:59:30", "2017-01-01T00:00:29")).unwrap();
    let difference = states[1]
        .epoch
        .seconds_since(&absolute.trajectory_states[1].epoch, None)
        .unwrap();
    assert!(difference.abs() < 1e-6, "{difference}");
}

#[test]
fn a_relative_time_tag_without_epoch_tzero_is_rejected() {
    assert!(OcmMessage::from_kvn(&message("", "0", "60.0")).is_err());
}
