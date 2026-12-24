#![forbid(unsafe_code)]
#![deny(missing_debug_implementations)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod artifact_io;
pub mod buildings;
pub mod coverage;
pub mod coverage_export;
pub mod detection;
pub mod error;
pub mod execution;
pub mod export;
pub mod formats;
pub mod geodata;
pub mod interfaces;
pub mod isac;
pub mod itm;
pub mod layers;
pub mod materials;
pub mod math;
pub mod micro_doppler;
pub mod ofdm;
pub mod physics;
pub mod provenance;
pub mod radar;
pub mod randomization;
pub mod replay;
pub mod report;
pub mod rf;
pub mod rng;
pub mod scene;
#[cfg(feature = "schema")]
pub mod schema;
pub mod scientific_validation;
pub mod sensing_targets;
pub mod simulator;
pub mod space;
pub mod terrain;
pub mod track_import;
pub mod validity;
pub mod viz;
pub mod water;
pub mod world;

pub use buildings::{Building, BuildingMaterial};
pub use coverage::*;
pub use coverage_export::*;
pub use detection::*;
pub use error::{Result, SimError};
pub use export::*;
pub use geodata::*;
pub use interfaces::*;
pub use isac::*;
pub use itm::*;
pub use layers::*;
pub use materials::{
    propagation_constant, Complex64 as MaterialComplex64, MaterialProperties, PropagationConstant,
    VACUUM_PERMEABILITY_H_PER_M, VACUUM_PERMITTIVITY_F_PER_M,
};
pub use math::*;
pub use micro_doppler::*;
pub use ofdm::*;
pub use physics::*;
pub use radar::*;
pub use randomization::*;
pub use replay::*;
pub use report::*;
pub use rf::*;
pub use rng::*;
pub use scene::*;
#[cfg(feature = "schema")]
pub use schema::{
    cuas_run_schema, pass_config_schema, pass_result_schema, scenario_schema, scene_run_schema,
    sigint_run_schema,
};
pub use sensing_targets::*;
pub use simulator::*;
pub use space::*;
pub use terrain::*;
pub use track_import::*;
pub use validity::*;
pub use water::*;
pub use world::*;
