"""Check the exact SI vacuum speed reference and its declared campaign domain."""
import argparse
import json
from pathlib import Path
from scientific_validation_check import finite, invalid_constant, strict_object

SOURCE = "https://www.bipm.org/en/si-base-units/metre"
ASSUMPTIONS = (
    "Ideal vacuum; 1 MHz; relative permittivity and permeability 1; "
    "zero conductivity and dielectric loss"
)
MAX_REPORT_BYTES = 1024 * 1024


def validate(report):
    if (type(report["schema_version"]) is not int or report["schema_version"] != 1
            or report["passed"] is not True or report["in_domain"] is not True):
        raise ValueError("scoped validation did not pass")
    axes = report["axes"]
    if len(axes) != 1:
        raise ValueError("unexpected domain axes")
    axis = axes[0]
    if (axis["axis"] != {"id": "frequency", "unit": "Hz",
                          "minimum": 1e6, "maximum": 1e6}
            or axis["status"] != "in_domain" or axis["observed"] != 1e6):
        raise ValueError("domain definition or verdict differs")
    numerical = report["numerical"]
    if (type(numerical["schema_version"]) is not int
            or numerical["schema_version"] != 1
            or numerical["passed"] is not True or len(numerical["results"]) != 1):
        raise ValueError("invalid numerical report")
    row = numerical["results"][0]
    ref = row["reference"]
    if ref != {
        "id": "vacuum.phase_velocity", "unit": "m/s",
        "source": SOURCE, "assumptions": ASSUMPTIONS,
        "kind": "analytical", "expected": 299792458,
        "tolerance": {"absolute": 0.001, "relative": 0.0},
    }:
        raise ValueError("published reference definition differs")
    actual = row["observed"]
    if not finite(actual):
        raise ValueError("nonfinite observation")
    error = abs(actual - 299792458)
    if (error > 0.001 or row["threshold"] != 0.001 or row["status"] != "pass"
            or not finite(row["absolute_error"]) or row["absolute_error"] != error):
        raise ValueError("SI reference comparison failed")
    return error


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    args = parser.parse_args()
    with args.report.open("rb") as stream:
        raw = stream.read(MAX_REPORT_BYTES + 1)
    if len(raw) > MAX_REPORT_BYTES:
        raise ValueError("report exceeds verification size limit")
    report = json.loads(raw, object_pairs_hook=strict_object, parse_constant=invalid_constant)
    print(f"SI vacuum reference passed; absolute error = {validate(report):.9g} m/s")


if __name__ == "__main__":
    main()
