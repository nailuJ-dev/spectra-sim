//! Bounded, dependency-free benchmark of general mathematical primitives.

use spectra_sim::provenance::BuildProvenance;
use spectra_sim::{Complex64, DeterministicRng};
use std::hint::black_box;
use std::time::Instant;

const SEED: u64 = 2026;
const SAMPLES: usize = 100_000;
const REPEATS: usize = 5;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut cases = Vec::new();
    for scale in [1.0e-200, 1.0e-100, 1.0, 1.0e100, 1.0e200] {
        for (x, y) in [(0.8, 0.6), (-0.8, 0.6), (-0.8, -0.6), (0.8, -0.6)] {
            let z = Complex64::new(scale * x, scale * y);
            cases.push(serde_json::json!({"input": z, "output": z.sqrt()}));
        }
    }
    for loss in [1.0e-8, 1.0e-20, 1.0e-100] {
        let z = Complex64::new(4.0, -loss);
        cases.push(serde_json::json!({"input": z, "output": z.sqrt()}));
    }

    let mut rng = DeterministicRng::new(SEED);
    let golden: Vec<String> = (0..16)
        .map(|_| format!("{:016x}", rng.next_u64()))
        .collect();
    let mut rng = DeterministicRng::new(SEED);
    let mut bins = [0_u64; 10];
    let mut sum = 0.0;
    let mut sum_sq = 0.0;
    for _ in 0..SAMPLES {
        let x = rng.unit_f64();
        bins[((x * 10.0) as usize).min(9)] += 1;
        sum += x;
        sum_sq += x * x;
    }
    let uniform = moments(sum, sum_sq);
    let mut rng = DeterministicRng::new(SEED);
    let mut sum = 0.0;
    let mut sum_sq = 0.0;
    for _ in 0..SAMPLES {
        let x = rng.normal(0.0, 1.0)?;
        sum += x;
        sum_sq += x * x;
    }
    let normal = moments(sum, sum_sq);

    let mut timings = Vec::new();
    // Warm up, then time fixed-size batches without I/O.
    black_box(sqrt_batch());
    for _ in 0..REPEATS {
        let start = Instant::now();
        black_box(sqrt_batch());
        timings.push(start.elapsed().as_secs_f64());
    }
    let report = serde_json::json!({
        "schema_version": "numeric-benchmark-v1",
        "build": BuildProvenance::current(),
        "seed": SEED,
        "samples": SAMPLES,
        "sqrt_cases": cases,
        "rng_golden_hex": golden,
        "uniform": {"mean": uniform.0, "variance": uniform.1, "bins": bins},
        "normal": {"mean": normal.0, "variance": normal.1},
        "timing": {"operation": "complex_sqrt", "batch_size": SAMPLES, "seconds": timings},
    });
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}

fn moments(sum: f64, sum_sq: f64) -> (f64, f64) {
    let n = SAMPLES as f64;
    let mean = sum / n;
    (mean, sum_sq / n - mean * mean)
}

fn sqrt_batch() -> f64 {
    let mut sum = 0.0;
    for i in 0..SAMPLES {
        let x = (i % 1024) as f64 / 1024.0;
        let z = black_box(Complex64::new(x, 0.5));
        sum += black_box(z.sqrt()).re;
    }
    sum
}
