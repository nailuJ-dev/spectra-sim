//! Command-line interface for the `spectra-sim` binary.

mod ber_cmd;
mod coverage_cmd;
mod examples;
mod import_cmd;
mod io;
mod micro_cmd;
mod obstacle_cmd;
mod plot_cmd;
mod replay_cmd;
#[cfg(feature = "schema")]
mod schema_cmd;
mod space_pass;
mod studio;
mod sweep;
mod validate;

use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand, ValueEnum};
use spectra_sim::{
    run_cuas, run_scene, run_sigint, DomainRandomization, Result, RunKind, SimError,
};

use io::{
    ensure_dir, load_scenario, read_json, write_cuas_outputs, write_iq_extras, write_json,
    write_scene_outputs, write_sigint_outputs, write_validity_report,
};

#[derive(Debug, Parser)]
#[command(
    name = "spectra-sim",
    version,
    about = "Deterministic physics-based RF, radar, ISAC and space-link simulation toolkit"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Command-line spelling of [`RunKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum KindArg {
    Sigint,
    Cuas,
    Scene,
}

impl KindArg {
    /// The spelling used on the command line and in `sweep_manifest.json`.
    pub fn as_str(self) -> &'static str {
        match self {
            KindArg::Sigint => "sigint",
            KindArg::Cuas => "cuas",
            KindArg::Scene => "scene",
        }
    }
}

impl From<KindArg> for RunKind {
    fn from(kind: KindArg) -> Self {
        match kind {
            KindArg::Sigint => RunKind::Sigint,
            KindArg::Cuas => RunKind::Cuas,
            KindArg::Scene => RunKind::Scene,
        }
    }
}

/// Extra I/Q interchange formats written by `sigint --also`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ExtraFormat {
    /// NumPy `.npy` (`complex64`).
    Npy,
    /// SigMF `.sigmf-data` + `.sigmf-meta` (`cf32_le`).
    Sigmf,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum MaterialArg {
    Concrete,
    Brick,
    Glass,
    Wood,
    Metal,
}

impl From<MaterialArg> for spectra_sim::BuildingMaterial {
    fn from(value: MaterialArg) -> Self {
        match value {
            MaterialArg::Concrete => Self::Concrete,
            MaterialArg::Brick => Self::Brick,
            MaterialArg::Glass => Self::Glass,
            MaterialArg::Wood => Self::Wood,
            MaterialArg::Metal => Self::Metal,
        }
    }
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum SourceArg {
    Adsb,
    RemoteId,
}

impl From<SourceArg> for spectra_sim::TrackSource {
    fn from(value: SourceArg) -> Self {
        match value {
            SourceArg::Adsb => Self::Adsb,
            SourceArg::RemoteId => Self::RemoteId,
        }
    }
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run a SIGINT scenario and write the capture, truth and manifest.
    Sigint {
        /// Path to the scenario JSON file.
        scenario: PathBuf,
        /// Output directory.
        #[arg(long, default_value = "artifacts/sigint")]
        out: PathBuf,
        /// Also write the I/Q capture as these formats (comma-separated or repeated).
        #[arg(long, value_enum, value_delimiter = ',')]
        also: Vec<ExtraFormat>,
    },
    /// Run a counter-UAS scenario and write radar/ISAC truth and manifest.
    Cuas {
        /// Path to the scenario JSON file.
        scenario: PathBuf,
        /// Output directory.
        #[arg(long, default_value = "artifacts/cuas")]
        out: PathBuf,
    },
    /// Run the time-stepped scene of a scenario: links and detections at every step.
    Scene {
        /// Path to the scenario JSON file.
        scenario: PathBuf,
        /// Output directory.
        #[arg(long, default_value = "artifacts/scene")]
        out: PathBuf,
    },
    /// Compute the coverage map of a scenario: CSV, KML and GeoTIFF files.
    Coverage {
        /// Path to the scenario JSON file.
        scenario: PathBuf,
        /// Output directory.
        #[arg(long, default_value = "artifacts/coverage")]
        out: PathBuf,
    },
    /// Simulate the micro-Doppler echo of a rotor drone or a bird.
    MicroDoppler {
        /// Path to the dwell configuration (see `examples show micro_doppler_quadcopter`).
        config: PathBuf,
        /// Output directory.
        #[arg(long, default_value = "artifacts/micro-doppler")]
        out: PathBuf,
    },
    /// Turn recorded ADS-B or Remote ID positions (CSV) into a scene scenario.
    ImportTracks {
        /// CSV file with time, icao24 or uas_id, lat, lon and geoaltitude or altitude_m.
        csv: PathBuf,
        /// Scenario with a scene block, whose sensors observe the tracks.
        #[arg(long)]
        scenario: PathBuf,
        #[arg(long, value_enum)]
        source: SourceArg,
        /// Target of the scenario copied for every track (default: the first).
        #[arg(long)]
        template: Option<String>,
        /// Scenario file to write.
        #[arg(long, default_value = "artifacts/tracks.json")]
        out: PathBuf,
    },
    /// Add building footprints (GeoJSON, longitude and latitude) to a scenario.
    ImportBuildings {
        geojson: PathBuf,
        #[arg(long)]
        scenario: PathBuf,
        /// Height of the buildings that give none, in metres.
        #[arg(long, default_value_t = 6.0)]
        default_height: f64,
        #[arg(long, value_enum, default_value = "concrete")]
        material: MaterialArg,
        #[arg(long, default_value = "artifacts/obstacles.json")]
        out: PathBuf,
    },
    /// Add ground heights (ESRI ASCII grid, longitude and latitude) to a scenario.
    ImportTerrain {
        grid: PathBuf,
        #[arg(long)]
        scenario: PathBuf,
        /// Distance between the posts of the local grid, in metres.
        #[arg(long, default_value_t = 30.0)]
        spacing: f64,
        #[arg(long, default_value = "artifacts/obstacles.json")]
        out: PathBuf,
    },
    /// Apply domain randomization to a scenario.
    Randomize {
        /// Path to the scenario JSON file.
        scenario: PathBuf,
        /// Path to the randomization config JSON file.
        randomization: PathBuf,
        /// Seed for the randomization (defaults to the scenario seed).
        // Parsed manually so the legacy error message is preserved.
        #[arg(long, allow_hyphen_values = true)]
        seed: Option<String>,
        /// Output file.
        #[arg(long, default_value = "artifacts/randomized_scenario.json")]
        out: PathBuf,
    },
    /// Check a scenario file without running a simulation.
    Validate {
        /// Path to the scenario JSON file.
        scenario: PathBuf,
        /// Print the result as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Re-run a scenario and verify it against a stored replay manifest.
    Replay {
        /// Path to the scenario JSON file.
        scenario: PathBuf,
        /// Path to the replay_manifest.json written by a previous run.
        manifest: PathBuf,
        /// Which job the manifest was produced by.
        #[arg(long, value_enum)]
        kind: KindArg,
    },
    /// Run a scenario over a range of seeds (Monte Carlo batch).
    Sweep {
        /// Path to the scenario JSON file.
        scenario: PathBuf,
        /// Which job to run for every seed.
        #[arg(long, value_enum)]
        kind: KindArg,
        /// Half-open seed range `A..B` (at most 100000 seeds).
        // Parsed manually so range errors map to the usual exit code.
        #[arg(long, allow_hyphen_values = true)]
        seeds: String,
        /// Randomization config JSON applied per seed before the run.
        #[arg(long)]
        randomization: Option<PathBuf>,
        /// Worker threads, 1 to 1024 (default: available parallelism).
        #[arg(long)]
        jobs: Option<usize>,
        /// Output directory.
        #[arg(long, default_value = "artifacts/sweep")]
        out: PathBuf,
        /// Write into a non-empty output directory. Existing seed_* directories
        /// are kept; sweep_manifest.json is the authoritative index of a sweep.
        #[arg(long)]
        force: bool,
    },
    /// Render SVG plots (constellation, spectrum, spectrogram) of an I/Q capture.
    Plot {
        /// Path to an iq_capture.json written by `sigint`.
        capture: PathBuf,
        /// Output directory.
        #[arg(long, default_value = "artifacts/plots")]
        out: PathBuf,
        /// FFT length for the spectrum and spectrogram (power of two, 2 to 1048576).
        #[arg(long, default_value_t = 256)]
        fft: usize,
    },
    /// Predict a ground-station pass from a TLE or OMM: az/el, range, Doppler and Doppler rate.
    SpacePass {
        /// Path to the pass config JSON (TLE or OMM, ground station, time grid, carrier, EOP file).
        config: PathBuf,
        /// Use the prediction rows of a finals2000A file (derived LOD, zero dX/dY where blank).
        #[arg(long)]
        eop_predictions: bool,
        /// Output directory.
        #[arg(long, default_value = "artifacts/space-pass")]
        out: PathBuf,
    },
    /// Measure OFDM bit error rates in white noise and compare with theory.
    Ber {
        /// Output directory.
        #[arg(long, default_value = "artifacts/ber")]
        out: PathBuf,
        /// Highest Eb/N0 in dB; points run from 0 dB in steps of 2 dB.
        #[arg(long, default_value_t = 16)]
        max_eb_n0_db: u8,
        /// Bits per point, at most 20000000.
        #[arg(long, default_value_t = 200_000)]
        bits: usize,
        #[arg(long, default_value_t = 1)]
        seed: u64,
    },
    /// Serve Spectra Studio, a local web page to edit, run and inspect scenarios.
    Studio {
        /// Loopback TCP port (0 picks a free one).
        #[arg(long, default_value_t = 8787)]
        port: u16,
    },
    /// List or print the example scenarios embedded in this binary.
    Examples {
        #[command(subcommand)]
        action: ExamplesAction,
    },
    /// Print the JSON Schema of a scenario file or an in-memory run result.
    #[cfg(feature = "schema")]
    Schema {
        /// Which schema to print.
        #[arg(value_enum)]
        kind: schema_cmd::SchemaKind,
    },
}

#[derive(Debug, Subcommand)]
enum ExamplesAction {
    /// List the embedded example names.
    List,
    /// Print an embedded example to stdout.
    Show {
        /// Example name (see `examples list`).
        name: String,
    },
}

/// Maps an error to the process exit code.
pub fn exit_code(error: &SimError) -> i32 {
    match error {
        SimError::InvalidArgument(_)
        | SimError::NotFound(_)
        | SimError::DimensionLimit { .. }
        | SimError::NonFinite
        | SimError::Json(_) => 2,
        SimError::Io(_) => 3,
        // A kind of error added after this command line was written.
        _ => 1,
    }
}

/// Parses arguments, executes the command and returns the process exit code.
pub fn run() -> i32 {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        // clap prints help/version to stdout and usage errors to stderr,
        // and picks exit 0 / 2 accordingly.
        Err(error) => error.exit(),
    };
    match dispatch(cli.command) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("spectra-sim: {error}");
            exit_code(&error)
        }
    }
}

fn dispatch(command: Command) -> Result<()> {
    match command {
        Command::Sigint {
            scenario,
            out,
            also,
        } => cmd_sigint(&scenario, &out, &also),
        Command::Cuas { scenario, out } => cmd_cuas(&scenario, &out),
        Command::Scene { scenario, out } => cmd_scene(&scenario, &out),
        Command::Coverage { scenario, out } => coverage_cmd::run(&scenario, &out),
        Command::MicroDoppler { config, out } => micro_cmd::run(&config, &out),
        Command::ImportBuildings {
            geojson,
            scenario,
            default_height,
            material,
            out,
        } => obstacle_cmd::buildings(&geojson, &scenario, default_height, material.into(), &out),
        Command::ImportTerrain {
            grid,
            scenario,
            spacing,
            out,
        } => obstacle_cmd::terrain(&grid, &scenario, spacing, &out),
        Command::ImportTracks {
            csv,
            scenario,
            source,
            template,
            out,
        } => import_cmd::run(&csv, &scenario, source.into(), template.as_deref(), &out),
        Command::Randomize {
            scenario,
            randomization,
            seed,
            out,
        } => cmd_randomize(&scenario, &randomization, seed.as_deref(), &out),
        Command::Validate { scenario, json } => validate::run(&scenario, json),
        Command::Replay {
            scenario,
            manifest,
            kind,
        } => replay_cmd::run(&scenario, &manifest, kind),
        Command::Sweep {
            scenario,
            kind,
            seeds,
            randomization,
            jobs,
            out,
            force,
        } => sweep::run(
            &scenario,
            kind,
            &seeds,
            randomization.as_deref(),
            jobs,
            &out,
            force,
        ),
        Command::Plot { capture, out, fft } => plot_cmd::run(&capture, &out, fft),
        Command::SpacePass {
            config,
            out,
            eop_predictions,
        } => space_pass::run(&config, &out, eop_predictions),
        Command::Ber {
            out,
            max_eb_n0_db,
            bits,
            seed,
        } => ber_cmd::run(&out, max_eb_n0_db, bits, seed),
        Command::Studio { port } => studio::run(port),
        Command::Examples { action } => match action {
            ExamplesAction::List => examples::run_list(),
            ExamplesAction::Show { name } => examples::run_show(&name),
        },
        #[cfg(feature = "schema")]
        Command::Schema { kind } => schema_cmd::run(kind),
    }
}

fn cmd_sigint(scenario_path: &Path, out: &Path, also: &[ExtraFormat]) -> Result<()> {
    let scenario = load_scenario(scenario_path)?;
    let run = run_sigint(&scenario)?;
    write_sigint_outputs(out, &scenario, &run)?;
    write_validity_report(out, &scenario)?;
    write_iq_extras(out, &scenario, &run, also)
}

fn cmd_cuas(scenario_path: &Path, out: &Path) -> Result<()> {
    let scenario = load_scenario(scenario_path)?;
    let run = run_cuas(&scenario)?;
    write_cuas_outputs(out, &run)?;
    write_validity_report(out, &scenario)
}

fn cmd_scene(scenario_path: &Path, out: &Path) -> Result<()> {
    let scenario = load_scenario(scenario_path)?;
    let run = run_scene(&scenario)?;
    write_scene_outputs(out, &run)?;
    write_validity_report(out, &scenario)
}

fn cmd_randomize(
    scenario_path: &Path,
    randomization_path: &Path,
    seed: Option<&str>,
    out: &Path,
) -> Result<()> {
    let scenario = load_scenario(scenario_path)?;
    let config: DomainRandomization = read_json(randomization_path)?;
    let seed = match seed {
        Some(raw) => raw.parse::<u64>().map_err(|_| {
            SimError::InvalidArgument(format!("--seed must be an unsigned integer: {raw}"))
        })?,
        None => scenario.seed,
    };
    let randomized = config.apply(&scenario, seed)?;
    if let Some(parent) = out.parent() {
        ensure_dir(parent)?;
    }
    write_json(out, &randomized)
}
