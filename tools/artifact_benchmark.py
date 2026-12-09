"""Run each fixed artifact benchmark in a fresh Linux process and validate results."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import subprocess
import tempfile

WORKERS = (1, 2, 4, 8)
JOBS = 256
PAYLOAD = 65536


def validate_case(case, workers):
    if (case["workers"], case["jobs"], case["payload_bytes"]) != (workers, JOBS, PAYLOAD):
        raise ValueError("unexpected workload")
    for key in ("wall_seconds", "jobs_per_second", "peak_rss_kib"):
        value = case[key]
        if not math.isfinite(value) or value <= 0:
            raise ValueError(f"invalid measurement: {key}")
    times = [case[key] for key in ("p50_ns", "p95_ns", "p99_ns", "max_ns")]
    if any(type(value) is not int or value <= 0 for value in times) or times != sorted(times):
        raise ValueError("invalid latency percentiles")
    if not math.isclose(case["jobs_per_second"], JOBS / case["wall_seconds"], rel_tol=1e-9):
        raise ValueError("throughput mismatch")
    history = case["history"]
    if history["admitted"] != JOBS or history["succeeded"] != JOBS or history["dropped"] != JOBS:
        raise ValueError("missing completed jobs")
    for key in ("failed", "cancelled", "abandoned", "refused_tasks", "refused_memory",
                "refused_disk", "invalid_transitions"):
        if history[key] != 0:
            raise ValueError(f"unexpected counter: {key}")
    if history["saturated"] or history["evicted_events"] != JOBS * 4 - 128:
        raise ValueError("journal accounting mismatch")
    if case["journal_entries"] != 128 or any(case["declared_reservations"].values()):
        raise ValueError("unbounded journal or leaked reservations")


def run(binary, output):
    binary = binary.resolve(strict=True)
    cases = []
    for workers in WORKERS:
        with tempfile.TemporaryDirectory(prefix="spectra-benchmark-") as directory:
            root = Path(directory)
            data = root / "data"
            data.mkdir()
            rss = root / "rss.txt"
            completed = subprocess.run(
                ["/usr/bin/time", "-f", "%M", "-o", str(rss), str(binary), str(data), str(workers)],
                check=True, capture_output=True, text=True, timeout=120,
            )
            case = json.loads(completed.stdout)
            case["peak_rss_kib"] = int(rss.read_text().strip())
            validate_case(case, workers)
            cases.append(case)
    report = {
        "schema_version": 1,
        "workload": "generic-artifact-copy-v1",
        "source_revision": os.environ.get("SPECTRA_SOURCE_REVISION"),
        "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
        "runner": platform.platform(),
        "machine": platform.machine(),
        "logical_cpu_count": os.cpu_count(),
        "compiler": subprocess.check_output(["rustc", "--version"], text=True).strip(),
        "rss_method": "GNU time maximum resident set size, KiB, fresh child per case",
        "latency_scope": "execute only; includes admission, I/O, transform, sync and publication",
        "throughput_scope": "wall time including verification, cleanup and thread management",
        "cases": cases,
    }
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(report, indent=2, allow_nan=False) + "\n", encoding="utf-8")
    print(json.dumps(report, allow_nan=False))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    run(args.binary, args.out)
