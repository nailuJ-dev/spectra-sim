"""Run one simulation with an installed spectra_sim package."""

import json
from pathlib import Path
import sys

import spectra_sim


def main(path: str) -> None:
    scenario = Path(path).read_text(encoding="utf-8")
    spectra_sim.validate(scenario)
    result = spectra_sim.run_sigint(scenario)
    expected = json.loads(scenario)["sigint_job"]["samples"]
    if len(result.iq) != expected:
        sys.exit(f"expected {expected} samples, got {len(result.iq)}")
    verdict = spectra_sim.verify_replay(scenario, result.manifest_json, "sigint")
    if verdict != "match":
        sys.exit(f"replay verdict: {verdict}")
    print(f"spectra_sim {spectra_sim.__version__}: {len(result.iq)} samples, replay {verdict}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: wheel_smoke.py SCENARIO")
    main(sys.argv[1])
