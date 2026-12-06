"""Compare Rust output with independent Python references and report timings."""

import argparse
import cmath
import json
import math
from pathlib import Path
import platform
import statistics
import subprocess
import sys
import time

MASK = (1 << 64) - 1
INCREMENT = 0x9E3779B97F4A7C15


def splitmix_reference(seed, count):
    """Integer reference of the documented seeded sequence."""
    state = seed ^ INCREMENT
    values = []
    for _ in range(count):
        state = (state + INCREMENT) & MASK
        z = state
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK
        values.append(f"{z ^ (z >> 31):016x}")
    return values


def validate(data):
    failures = []
    if data["schema_version"] != "numeric-benchmark-v1":
        raise ValueError("unexpected benchmark schema")
    if data["samples"] != 100_000 or data["seed"] != 2026:
        raise ValueError("unexpected benchmark workload")
    errors = []
    cases = data["sqrt_cases"]
    if len(cases) != 23:
        failures.append("unexpected number of sqrt cases")
    for case in cases:
        z = complex(**{"real": case["input"]["re"], "imag": case["input"]["im"]})
        expected = cmath.sqrt(z)
        actual = complex(case["output"]["re"], case["output"]["im"])
        # Component-wise relative error is deliberate: a tiny imaginary
        # component must not be hidden by a much larger real component.
        for value, reference in ((actual.real, expected.real), (actual.imag, expected.imag)):
            error = abs(value - reference) / max(abs(reference), 1e-300)
            errors.append(error)
            if not math.isfinite(error) or error > 2e-12:
                failures.append(f"sqrt mismatch for {z!r}")
    if data["rng_golden_hex"] != splitmix_reference(data["seed"], 16):
        failures.append("integer RNG sequence differs")
    uniform = data["uniform"]
    normal = data["normal"]
    expected_bin = data["samples"] / 10
    bins = uniform["bins"]
    if len(bins) != 10 or sum(bins) != data["samples"] or any(b < 0 for b in bins):
        failures.append("invalid uniform histogram")
    chi2 = sum((b - expected_bin) ** 2 / expected_bin for b in bins)
    checks = [
        (uniform["mean"], 0.5, 0.006, "uniform mean"),
        (uniform["variance"], 1 / 12, 0.004, "uniform variance"),
        (normal["mean"], 0.0, 0.02, "normal mean"),
        (normal["variance"], 1.0, 0.05, "normal variance"),
    ]
    for actual, expected, tolerance, name in checks:
        if not math.isfinite(actual) or abs(actual - expected) > tolerance:
            failures.append(name)
    if not math.isfinite(chi2) or chi2 > 35:
        failures.append("uniform histogram chi-square")
    timing = data["timing"]
    durations = timing["seconds"]
    if timing["batch_size"] != data["samples"] or len(durations) != 5:
        raise ValueError("unexpected timing workload")
    if any(not math.isfinite(t) or t <= 0 for t in durations):
        raise ValueError("invalid timing sample")
    return {
        "status": "fail" if failures else "pass",
        "failures": failures,
        "reference": "Python standard library cmath and integer arithmetic",
        "sqrt_cases": len(cases),
        "sqrt_max_component_relative_error": max(errors, default=0.0),
        "uniform_chi_square": chi2,
        "uniform": uniform,
        "normal": normal,
        "timing": {
            "operation": timing["operation"],
            "batch_size": timing["batch_size"],
            "seconds": durations,
            "median_ns_per_operation": statistics.median(durations) * 1e9 / timing["batch_size"],
            "min_seconds": min(durations),
            "max_seconds": max(durations),
        },
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    start = time.monotonic()
    run = subprocess.run(
        [str(args.binary.resolve())], check=True, capture_output=True, text=True, timeout=30
    )
    wall = time.monotonic() - start
    data = json.loads(run.stdout)
    report = validate(data)
    report["build"] = data["build"]
    report["platform"] = platform.platform()
    report["python"] = platform.python_version()
    report["process_wall_seconds"] = wall
    if sys.platform.startswith("linux"):
        import resource

        usage = resource.getrusage(resource.RUSAGE_CHILDREN)
        report["child_peak_rss_kib"] = usage.ru_maxrss
        report["child_cpu_seconds"] = usage.ru_utime + usage.ru_stime
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2, allow_nan=False) + "\n", encoding="utf-8")
    print(json.dumps(report, indent=2, allow_nan=False))
    return 0 if report["status"] == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())
