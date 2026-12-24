//! `simulate_iq_with_baseband`: the caller's change of the emitter baseband.

use spectra_sim::{
    simulate_iq, simulate_iq_with_baseband, Complex64, Result, Scenario, SigintSimulation, SimError,
};

/// The change applied to the baseband; `None` calls `simulate_iq`.
type Transform<'a> = Option<&'a dyn Fn(&mut [Complex64]) -> Result<()>>;

fn run(transform: Transform) -> Result<SigintSimulation> {
    let scenario: Scenario =
        serde_json::from_str(include_str!("../examples/scenarios/sigint_ofdm_qam.json")).unwrap();
    let job = scenario.sigint_job.as_ref().unwrap();
    let emitter = scenario.emitter(&job.emitter_id)?;
    let receiver = scenario.receiver(&job.receiver_id)?;
    let propagation = scenario.link_propagation(
        emitter.state.position_enu_m,
        receiver.state.position_enu_m,
        emitter.center_frequency_hz,
    )?;
    let (environment, time) = (scenario.environment, scenario.timestamp_ms);
    match transform {
        Some(f) => simulate_iq_with_baseband(
            emitter,
            receiver,
            environment,
            propagation,
            time,
            job.samples,
            7,
            f,
        ),
        None => simulate_iq(
            emitter,
            receiver,
            environment,
            propagation,
            time,
            job.samples,
            7,
        ),
    }
}

#[test]
fn an_unchanged_or_rescaled_baseband_gives_the_plain_capture() {
    let plain = run(None).unwrap();
    assert_eq!(run(Some(&|_| Ok(()))).unwrap(), plain);
    // A power of two is exact in floating point, so the rescaling is too.
    let doubled = run(Some(&|samples| {
        for s in samples.iter_mut() {
            *s = s.scale(2.0);
        }
        Ok(())
    }))
    .unwrap();
    assert_eq!(doubled, plain);
}

#[test]
fn a_changed_baseband_changes_the_samples_but_not_the_link() {
    let plain = run(None).unwrap();
    let conjugated = run(Some(&|samples| {
        for s in samples.iter_mut() {
            s.im = -s.im;
        }
        Ok(())
    }))
    .unwrap();
    assert_ne!(conjugated.capture.samples, plain.capture.samples);
    assert_eq!(
        conjugated.truth.received_power_dbm,
        plain.truth.received_power_dbm
    );
    assert_eq!(conjugated.truth.snr_db, plain.truth.snr_db);
}

#[test]
fn a_silent_non_finite_or_failed_transform_is_rejected() {
    let silent = run(Some(&|samples| {
        samples.fill(Complex64::ZERO);
        Ok(())
    }));
    assert!(matches!(silent, Err(SimError::InvalidArgument(_))));
    let non_finite = run(Some(&|samples| {
        samples[0].re = f64::NAN;
        Ok(())
    }));
    assert!(matches!(non_finite, Err(SimError::NonFinite)));
    let failed = run(Some(&|_| Err(SimError::InvalidArgument("boom".into()))));
    assert!(matches!(failed, Err(SimError::InvalidArgument(m)) if m == "boom"));
}
