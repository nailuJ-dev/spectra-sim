import tempfile
import unittest
import zipfile
from pathlib import Path

from tools.check_wheel import check_wheel


class CheckWheelTests(unittest.TestCase):
    def make_wheel(self, root, version="0.5.1", native=True):
        wheel = root / "spectra_sim-0.5.1-test.whl"
        with zipfile.ZipFile(wheel, "w") as archive:
            prefix = "spectra_sim-0.5.1.dist-info/"
            archive.writestr(prefix + "METADATA", f"Name: spectra-sim\nVersion: {version}\n")
            archive.writestr(prefix + "WHEEL", "Wheel-Version: 1.0\n")
            archive.writestr(prefix + "RECORD", "")
            archive.writestr("spectra_sim/__init__.py", "")
            if native:
                archive.writestr("spectra_sim/_spectra_sim.abi3.so", b"fixture")
        return wheel

    def test_valid(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            self.make_wheel(root)
            check_wheel(root, "0.5.1")

    def test_version_mismatch(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            self.make_wheel(root, version="0.5.0")
            with self.assertRaisesRegex(ValueError, "version"):
                check_wheel(root, "0.5.1")

    def test_missing_native_extension(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            self.make_wheel(root, native=False)
            with self.assertRaisesRegex(ValueError, "native extension"):
                check_wheel(root, "0.5.1")
