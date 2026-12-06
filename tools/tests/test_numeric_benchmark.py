import copy
import unittest

from tools.numeric_benchmark import splitmix_reference, validate


class NumericBenchmarkTests(unittest.TestCase):
    def fixture(self):
        return {
            "schema_version": "numeric-benchmark-v1",
            "samples": 100_000,
            "seed": 2026,
            "sqrt_cases": [
                {"input": {"re": 3.0, "im": 4.0}, "output": {"re": 2.0, "im": 1.0}}
                for _ in range(23)
            ],
            "rng_golden_hex": splitmix_reference(2026, 16),
            "uniform": {"mean": 0.5, "variance": 1 / 12, "bins": [10_000] * 10},
            "normal": {"mean": 0.0, "variance": 1.0},
            "timing": {"operation": "complex_sqrt", "batch_size": 100_000, "seconds": [0.01] * 5},
        }

    def test_reference_fixture(self):
        self.assertEqual(validate(self.fixture())["status"], "pass")

    def test_rejects_numerical_regression(self):
        data = self.fixture()
        data["sqrt_cases"][0]["output"]["im"] = 0.0
        self.assertEqual(validate(data)["status"], "fail")

    def test_rejects_rng_regression(self):
        data = self.fixture()
        data["rng_golden_hex"][0] = "0" * 16
        self.assertEqual(validate(data)["status"], "fail")

    def test_rejects_invalid_timing(self):
        data = copy.deepcopy(self.fixture())
        data["timing"]["seconds"][0] = 0.0
        with self.assertRaises(ValueError):
            validate(data)

    def test_rejects_statistical_regression(self):
        data = self.fixture()
        data["normal"]["variance"] = 2.0
        self.assertEqual(validate(data)["status"], "fail")
