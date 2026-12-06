import hashlib
from pathlib import Path
import tempfile
import unittest

from tools.verify_release import verify_release


class VerifyReleaseTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.tag = "v0.5.1"
        self.names = [
            "spectra-sim-v0.5.1-linux-x64.tar.gz",
            "spectra-sim-v0.5.1-macos-arm64.tar.gz",
            "spectra-sim-v0.5.1-windows-x64.zip",
            "spectra-orekit-sidecar-0.5.1.jar",
        ]
        for name in self.names:
            data = name.encode()
            (self.root / name).write_bytes(data)
            digest = hashlib.sha256(data).hexdigest()
            (self.root / (name + ".sha256")).write_text(
                f"{digest}  {name}\n", encoding="ascii"
            )

    def test_valid(self):
        verify_release(self.root, self.tag)

    def test_tampering(self):
        (self.root / self.names[0]).write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "checksum mismatch"):
            verify_release(self.root, self.tag)

    def test_missing_checksum(self):
        (self.root / (self.names[0] + ".sha256")).unlink()
        with self.assertRaises(ValueError):
            verify_release(self.root, self.tag)

    def test_wrong_name(self):
        sidecar = self.root / (self.names[0] + ".sha256")
        sidecar.write_text("0" * 64 + "  ../outside\n", encoding="ascii")
        with self.assertRaises(ValueError):
            verify_release(self.root, self.tag)

    def test_unexpected_asset(self):
        (self.root / "unexpected.bin").write_bytes(b"unexpected")
        with self.assertRaises(ValueError):
            verify_release(self.root, self.tag)

    def test_symlink(self):
        target = self.root / self.names[0]
        target.unlink()
        target.symlink_to(self.root / self.names[1])
        with self.assertRaises(ValueError):
            verify_release(self.root, self.tag)

    def test_invalid_tag(self):
        with self.assertRaises(ValueError):
            verify_release(self.root, "../invalid")


if __name__ == "__main__":
    unittest.main()
