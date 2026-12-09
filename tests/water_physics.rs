use spectra_sim::{propagation_constant, water_properties, WaterPermittivityModel, WaterState};

#[test]
fn meissner_wentz_reproduces_pure_water_reference_point() {
    let state = WaterState::new(25.0, 0.0).unwrap();
    let props = water_properties(
        1.7e9,
        &state,
        WaterPermittivityModel::MeissnerWentzDoubleDebye,
    )
    .unwrap();
    assert!((props.relative_permittivity.re - 77.83).abs() < 0.6);
    assert!((props.relative_permittivity.im.abs() - 6.42).abs() < 0.6);
}

#[test]
fn seawater_is_more_attenuating_than_fresh_water_at_vlf() {
    let fresh = water_properties(
        30_000.0,
        &WaterState::new(15.0, 0.0).unwrap(),
        WaterPermittivityModel::ConductiveLowFrequency,
    )
    .unwrap();
    let sea = water_properties(
        30_000.0,
        &WaterState::new(15.0, 35.0).unwrap(),
        WaterPermittivityModel::ConductiveLowFrequency,
    )
    .unwrap();
    let gamma_fresh = propagation_constant(30_000.0, &fresh).unwrap();
    let gamma_sea = propagation_constant(30_000.0, &sea).unwrap();
    assert!(gamma_sea.alpha_np_per_m > gamma_fresh.alpha_np_per_m);
    assert!(gamma_sea.skin_depth_m < gamma_fresh.skin_depth_m);
}

#[test]
fn seawater_model_marks_extrapolated_inputs() {
    let state = WaterState::new(40.0, 35.0).unwrap();
    let props = water_properties(
        100.0e9,
        &state,
        WaterPermittivityModel::MeissnerWentzDoubleDebye,
    )
    .unwrap();
    assert!(!props.validity.issues().is_empty());
}

#[test]
fn water_rejects_invalid_public_state_fields() {
    for state in [
        WaterState {
            temperature_c: f64::NAN,
            salinity_psu: 0.0,
        },
        WaterState {
            temperature_c: -273.15,
            salinity_psu: 0.0,
        },
        WaterState {
            temperature_c: 20.0,
            salinity_psu: -1.0,
        },
        WaterState {
            temperature_c: 20.0,
            salinity_psu: f64::INFINITY,
        },
    ] {
        for model in [
            WaterPermittivityModel::ConductiveLowFrequency,
            WaterPermittivityModel::MeissnerWentzDoubleDebye,
        ] {
            assert!(water_properties(1.0e6, &state, model).is_err());
        }
    }
    assert!(WaterState::new(-273.15, 0.0).is_err());
}

#[test]
fn water_rejects_nonphysical_model_output() {
    let state = WaterState::new(f64::MAX, 35.0).unwrap();
    for model in [
        WaterPermittivityModel::ConductiveLowFrequency,
        WaterPermittivityModel::MeissnerWentzDoubleDebye,
    ] {
        assert!(water_properties(1.0e6, &state, model).is_err());
    }
}

#[test]
fn water_rejects_singular_debye_parameters() {
    let state = WaterState::new(-45.0, 0.0).unwrap();
    assert!(water_properties(
        1.0e6,
        &state,
        WaterPermittivityModel::MeissnerWentzDoubleDebye,
    )
    .is_err());
}
