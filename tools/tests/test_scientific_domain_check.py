import sys
from pathlib import Path
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import scientific_domain_check as checker


def fixture():
    return {
        "schema_version": 1, "passed": True, "in_domain": True,
        "axes": [{
            "axis": {"id": "frequency", "unit": "Hz", "minimum": 1e6, "maximum": 1e6},
            "status": "in_domain", "observed": 1e6,
        }],
        "numerical": {
            "schema_version": 1, "passed": True,
            "results": [{
                "reference": {
                    "id": "vacuum.phase_velocity", "unit": "m/s",
                    "source": checker.SOURCE, "assumptions": checker.ASSUMPTIONS,
                    "kind": "analytical", "expected": 299792458,
                    "tolerance": {"absolute": 0.001, "relative": 0.0},
                },
                "observed": 299792458, "absolute_error": 0.0,
                "threshold": 0.001, "status": "pass",
            }],
        },
    }


class DomainCheckTests(unittest.TestCase):
    def test_valid(self):
        self.assertEqual(checker.validate(fixture()), 0.0)

    def test_forged_domain(self):
        report = fixture()
        report["axes"][0]["observed"] = 2e6
        with self.assertRaises(ValueError):
            checker.validate(report)

    def test_forged_reference_and_verdict(self):
        for key, value in (("unit", "km/s"), ("expected", 0), ("source", "unknown")):
            with self.subTest(key=key):
                report = fixture()
                report["numerical"]["results"][0]["reference"][key] = value
                with self.assertRaises(ValueError):
                    checker.validate(report)
        report = fixture()
        report["numerical"]["results"][0]["observed"] = 299792459
        with self.assertRaises(ValueError):
            checker.validate(report)


if __name__ == "__main__":
    unittest.main()
