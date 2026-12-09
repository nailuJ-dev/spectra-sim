"""Reproduce the six ideal dielectric reference values independently in Python."""
import argparse
from decimal import Decimal
import json
import math
from pathlib import Path

MAX_REPORT_BYTES = 1024 * 1024


def references():
    index = Decimal(4).sqrt()
    inverse = Decimal(1) / index
    return {
        "lossless.attenuation": ("Np/m", 0.0),
        "lossless.beta_ratio": ("1", float(index)),
        "lossless.impedance_imag": ("ohm", 0.0),
        "lossless.impedance_ratio": ("1", float(inverse)),
        "lossless.velocity_ratio": ("1", float(inverse)),
        "lossless.wavelength_ratio": ("1", float(inverse)),
    }


def finite(value):
    return type(value) in (int, float) and math.isfinite(value)


def validate(report):
    expected = references()
    if report["schema_version"] != 1 or report["passed"] is not True:
        raise ValueError("report did not pass")
    rows = report["results"]
    ids = [row["reference"]["id"] for row in rows]
    if ids != sorted(expected):
        raise ValueError("missing, duplicate, unknown or unordered reference cases")
    for row in rows:
        ref = row["reference"]
        unit, value = expected[ref["id"]]
        if (ref["unit"] != unit or ref["kind"] != "analytical"
                or ref["expected"] != value
                or ref["tolerance"] != {"absolute": 1e-12, "relative": 1e-12}):
            raise ValueError("reference definition mismatch")
        if not ref["source"] or not ref["assumptions"]:
            raise ValueError("missing reference metadata")
        actual = row["observed"]
        threshold = max(1e-12, abs(value) * 1e-12)
        if not finite(actual) or abs(actual - value) > threshold:
            raise ValueError("independent numerical mismatch")
        if (row["status"] != "pass" or row["threshold"] != threshold
                or not finite(row["absolute_error"])
                or row["absolute_error"] != abs(actual - value)):
            raise ValueError("inconsistent validation result")
    return len(rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    args = parser.parse_args()
    with args.report.open("rb") as stream:
        raw = stream.read(MAX_REPORT_BYTES + 1)
    if len(raw) > MAX_REPORT_BYTES:
        raise ValueError("report exceeds verification size limit")
    count = validate(json.loads(raw))
    print(f"independent analytical verification: {count} cases passed")


if __name__ == "__main__":
    main()
