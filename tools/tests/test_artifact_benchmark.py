import copy
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location(
    "artifact_benchmark", Path(__file__).resolve().parents[1] / "artifact_benchmark.py"
)
benchmark = importlib.util.module_from_spec(spec)
spec.loader.exec_module(benchmark)


def case():
    return {
        "workers": 2, "jobs": 256, "payload_bytes": 65536,
        "wall_seconds": 2.0, "jobs_per_second": 128.0, "peak_rss_kib": 4096,
        "p50_ns": 10, "p95_ns": 20, "p99_ns": 30, "max_ns": 40,
        "history": {
            "admitted": 256, "succeeded": 256, "dropped": 256,
            "failed": 0, "cancelled": 0, "abandoned": 0,
            "refused_tasks": 0, "refused_memory": 0, "refused_disk": 0,
            "invalid_transitions": 0, "saturated": False, "evicted_events": 896,
        },
        "declared_reservations": {"tasks": 0, "memory_bytes": 0, "disk_bytes": 0},
        "journal_entries": 128,
    }


class BenchmarkValidation(unittest.TestCase):
    def test_valid(self):
        benchmark.validate_case(case(), 2)

    def test_measurement_errors(self):
        for key, value in (("peak_rss_kib", 0), ("wall_seconds", float("nan")),
                           ("jobs_per_second", 129.0), ("p95_ns", 1)):
            with self.subTest(key=key):
                record = case()
                record[key] = value
                with self.assertRaises(ValueError):
                    benchmark.validate_case(record, 2)

    def test_accounting_errors(self):
        for section, key, value in (
            ("history", "failed", 1), ("history", "evicted_events", 895),
            ("declared_reservations", "memory_bytes", 1),
        ):
            with self.subTest(key=key):
                record = copy.deepcopy(case())
                record[section][key] = value
                with self.assertRaises(ValueError):
                    benchmark.validate_case(record, 2)


if __name__ == "__main__":
    unittest.main()
