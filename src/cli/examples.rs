//! `examples` subcommand: list and print the scenarios embedded in the binary.

use spectra_sim::{Result, SimError};

/// Scenario files shipped inside the binary, as `(name, contents)`.
pub const EMBEDDED: &[(&str, &str)] = &[
    (
        "cuas_aircraft_adsb",
        include_str!("../../examples/scenarios/cuas_aircraft_adsb.json"),
    ),
    (
        "cuas_bird",
        include_str!("../../examples/scenarios/cuas_bird.json"),
    ),
    (
        "cuas_directional_radar",
        include_str!("../../examples/scenarios/cuas_directional_radar.json"),
    ),
    (
        "coverage_reception",
        include_str!("../../examples/scenarios/coverage_reception.json"),
    ),
    (
        "coverage_urban",
        include_str!("../../examples/scenarios/coverage_urban.json"),
    ),
    (
        "cuas_drone_isac",
        include_str!("../../examples/scenarios/cuas_drone_isac.json"),
    ),
    (
        "cuas_ship_ais",
        include_str!("../../examples/scenarios/cuas_ship_ais.json"),
    ),
    (
        "coverage_terrain",
        include_str!("../../examples/scenarios/coverage_terrain.json"),
    ),
    (
        "cuas_uav_terrain",
        include_str!("../../examples/scenarios/cuas_uav_terrain.json"),
    ),
    (
        "cuas_uav_urban",
        include_str!("../../examples/scenarios/cuas_uav_urban.json"),
    ),
    (
        "micro_doppler_bird",
        include_str!("../../examples/micro_doppler/micro_doppler_bird.json"),
    ),
    (
        "micro_doppler_quadcopter",
        include_str!("../../examples/micro_doppler/micro_doppler_quadcopter.json"),
    ),
    (
        "randomization",
        include_str!("../../examples/scenarios/randomization.json"),
    ),
    (
        "scene_two_drones",
        include_str!("../../examples/scenarios/scene_two_drones.json"),
    ),
    (
        "sigint_ofdm",
        include_str!("../../examples/scenarios/sigint_ofdm.json"),
    ),
    (
        "sigint_ofdm_qam",
        include_str!("../../examples/scenarios/sigint_ofdm_qam.json"),
    ),
    (
        "sigint_urban",
        include_str!("../../examples/scenarios/sigint_urban.json"),
    ),
];

/// Names of the embedded examples, sorted.
pub fn list() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = EMBEDDED.iter().map(|(name, _)| *name).collect();
    names.sort_unstable();
    names
}

/// Contents of the embedded example `name`.
pub fn show(name: &str) -> Result<&'static str> {
    EMBEDDED
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .map(|(_, contents)| *contents)
        .ok_or_else(|| {
            SimError::NotFound(format!(
                "unknown example '{name}' (run `spectra-sim examples list`)"
            ))
        })
}

/// Prints the example names, one per line.
pub fn run_list() -> Result<()> {
    for name in list() {
        println!("{name}");
    }
    Ok(())
}

/// Prints the example `name` verbatim.
pub fn run_show(name: &str) -> Result<()> {
    print!("{}", show(name)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use spectra_sim::{DomainRandomization, Scenario};

    #[test]
    fn embedded_examples_all_validate() {
        assert_eq!(EMBEDDED.len(), 17);
        for (name, contents) in EMBEDDED {
            if *name == "randomization" {
                let parsed: std::result::Result<DomainRandomization, _> =
                    serde_json::from_str(contents);
                assert!(parsed.is_ok(), "{name}: {:?}", parsed.err());
            } else if name.starts_with("micro_doppler") {
                let parsed: spectra_sim::MicroDopplerConfig = serde_json::from_str(contents)
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
                assert!(parsed.validate().is_ok(), "{name} failed validation");
            } else {
                let scenario: Scenario = serde_json::from_str(contents)
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
                assert!(scenario.validate().is_ok(), "{name} failed validation");
            }
        }
    }

    #[test]
    fn every_example_file_is_embedded() {
        let mut on_disk: Vec<String> = ["examples/scenarios", "examples/micro_doppler"]
            .iter()
            .flat_map(|name| {
                let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
                std::fs::read_dir(&dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
            })
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
            .filter_map(|path| {
                path.file_stem()
                    .and_then(|stem| stem.to_str())
                    .map(str::to_owned)
            })
            .collect();
        on_disk.sort();
        let embedded: Vec<String> = list().into_iter().map(str::to_owned).collect();
        assert_eq!(on_disk, embedded);
    }

    #[test]
    fn show_unknown_is_not_found() {
        assert!(matches!(show("nope"), Err(SimError::NotFound(_))));
    }
}
