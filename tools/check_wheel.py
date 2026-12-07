"""Check the identity and basic structure of a locally built wheel."""

import email
from pathlib import Path
import sys
import zipfile


def check_wheel(directory: Path, version: str) -> None:
    wheels = sorted(directory.glob("*.whl"))
    if len(wheels) != 1:
        raise ValueError("expected exactly one wheel")
    wheel = wheels[0]
    with zipfile.ZipFile(wheel) as archive:
        names = archive.namelist()
        metadata_names = [name for name in names if name.endswith(".dist-info/METADATA")]
        if len(metadata_names) != 1:
            raise ValueError("expected exactly one METADATA entry")
        prefix = metadata_names[0].removesuffix("METADATA")
        if prefix + "RECORD" not in names or prefix + "WHEEL" not in names:
            raise ValueError("missing wheel metadata or RECORD")
        metadata = email.message_from_bytes(archive.read(metadata_names[0]))
        if metadata["Name"].lower().replace("_", "-") != "spectra-sim":
            raise ValueError("unexpected distribution name")
        if metadata["Version"] != version:
            raise ValueError("unexpected distribution version")
        if "spectra_sim/__init__.py" not in names:
            raise ValueError("missing package initializer")
        if not any(
            name.startswith("spectra_sim/_spectra_sim") and name.endswith((".so", ".pyd"))
            for name in names
        ):
            raise ValueError("missing native extension")
    print(f"verified wheel metadata: {wheel.name}")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("usage: check_wheel.py DIRECTORY VERSION")
    try:
        check_wheel(Path(sys.argv[1]), sys.argv[2])
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        sys.exit(f"wheel verification failed: {error}")
