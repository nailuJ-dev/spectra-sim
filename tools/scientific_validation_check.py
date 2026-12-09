"""Reproduce the six ideal dielectric reference values independently in Python."""
import argparse
from decimal import Decimal
import json
import math
from pathlib import Path

MAX_REPORT_BYTES = 1024 * 1024
SOURCE = "Closed-form lossless homogeneous dielectric identities"
ASSUMPTIONS = (
    "1 MHz; relative permittivity 4; relative permeability 1; zero conductivity "
    "and dielectric loss; ratios to vacuum"
)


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
    try:
        return type(value) in (int, float) and math.isfinite(value)
    except OverflowError:
        return False


def validate(report):
    expected = references()
    if type(report["schema_version"]) is not int or report["schema_version"] != 1 or report["passed"] is not True:
        raise ValueError("report did not pass")
    rows = report["results"]
    ids = [row["reference"]["id"] for row in rows]
    if ids != sorted(expected):
        raise ValueError("missing, duplicate, unknown or unordered reference cases")
    for row in rows:
        ref = row["reference"]
        unit, value = expected[ref["id"]]
        if (ref["unit"] != unit or ref["kind"] != "analytical"
                or not finite(ref["expected"]) or ref["expected"] != value
                or ref["tolerance"] != {"absolute": 1e-12, "relative": 1e-12}):
            raise ValueError("reference definition mismatch")
        if ref["source"] != SOURCE or ref["assumptions"] != ASSUMPTIONS:
            raise ValueError("reference assumptions or source mismatch")
        actual = row["observed"]
        threshold = max(1e-12, abs(value) * 1e-12)
        if not finite(actual) or abs(actual - value) > threshold:
            raise ValueError("independent numerical mismatch")
        if (row["status"] != "pass" or row["threshold"] != threshold
                or not finite(row["absolute_error"])
                or row["absolute_error"] != abs(actual - value)):
            raise ValueError("inconsistent validation result")
    return len(rows)


def strict_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate JSON object key")
        result[key] = value
    return result


def invalid_constant(value):
    raise ValueError(f"non-standard JSON constant: {value}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    args = parser.parse_args()
    with args.report.open("rb") as stream:
        raw = stream.read(MAX_REPORT_BYTES + 1)
    if len(raw) > MAX_REPORT_BYTES:
        raise ValueError("report exceeds verification size limit")
    count = validate(json.loads(raw, object_pairs_hook=strict_object, parse_constant=invalid_constant))
    print(f"independent analytical verification: {count} cases passed")


if __name__ == "__main__":
    main()
