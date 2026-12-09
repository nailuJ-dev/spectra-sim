import importlib.util
import json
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
                "source": checker.SOURCE, "assumptions": checker.ASSUMPTIONS,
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

    def test_forged_assumptions_and_boolean_reference(self):
        for key, value in (("assumptions", "other medium"), ("expected", False)):
            with self.subTest(key=key):
                report = fixture()
                report["results"][0]["reference"][key] = value
                with self.assertRaises(ValueError):
                    checker.validate(report)

    def test_duplicate_keys_and_nonstandard_json_constants(self):
        with self.assertRaises(ValueError):
            json.loads('{"passed": false, "passed": true}', object_pairs_hook=checker.strict_object)
        with self.assertRaises(ValueError):
            json.loads('{"observed": NaN}', parse_constant=checker.invalid_constant)

    def test_relaxed_tolerance_is_rejected(self):
        report = fixture()
        report["results"][0]["reference"]["tolerance"]["absolute"] = 1.0
        with self.assertRaises(ValueError):
            checker.validate(report)


if __name__ == "__main__":
    unittest.main()
