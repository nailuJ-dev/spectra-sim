import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location(
    "scientific_validation_check",
    Path(__file__).resolve().parents[1] / "scientific_validation_check.py",
)
checker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checker)


def fixture():
    rows = []
    for key, (unit, value) in sorted(checker.references().items()):
        rows.append({
            "reference": {
                "id": key, "unit": unit, "expected": value, "kind": "analytical",
                "source": "fixture", "assumptions": "fixture",
                "tolerance": {"absolute": 1e-12, "relative": 1e-12},
            },
            "observed": value, "absolute_error": 0.0,
            "threshold": max(1e-12, abs(value) * 1e-12), "status": "pass",
        })
    return {"schema_version": 1, "passed": True, "results": rows}


class ScientificValidationCheckTests(unittest.TestCase):
    def test_valid(self):
        self.assertEqual(checker.validate(fixture()), 6)

    def test_missing_and_duplicate(self):
        for duplicate in (False, True):
            with self.subTest(duplicate=duplicate):
                report = fixture()
                report["results"].pop()
                if duplicate:
                    report["results"].append(report["results"][0])
                with self.assertRaises(ValueError):
                    checker.validate(report)

    def test_forged_pass_and_nonfinite_observation(self):
        for value in (1e-6, float("nan"), float("inf"), None, True):
            with self.subTest(value=value):
                report = fixture()
                report["results"][0]["observed"] = value
                with self.assertRaises(ValueError):
                    checker.validate(report)

    def test_relaxed_tolerance_is_rejected(self):
        report = fixture()
        report["results"][0]["reference"]["tolerance"]["absolute"] = 1.0
        with self.assertRaises(ValueError):
            checker.validate(report)


if __name__ == "__main__":
    unittest.main()
