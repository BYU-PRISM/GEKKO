"""Build per-platform wheels from GEKKO's complete wheel.

Run after building the complete distribution, for example
    python tools/platform_wheels.py dist/gekko-2.0.0-py3-none-any.whl
Requires wheel. All source modules and notices remain in each distribution.
Each wheel stays under the 100 MB file limit of PyPI; the complete wheel does not,
so upload only the sdist and the platform wheels. The Linux binaries need glibc 2.17.
"""
import argparse
from copy import copy
from pathlib import Path

from wheel.wheelfile import WheelFile


# One executable per platform runs all solvers.
TARGETS = {
    "win_amd64": ("win_amd64.pyd", ("apm_rust.exe",)),
    "manylinux_2_17_x86_64": ("linux_x86_64.so", ("apm_rust",)),
    "manylinux_2_17_aarch64": ("linux_aarch64.so", ("apm_rust_aarch64",)),
    # PyPI accepts only manylinux or musllinux tags for Linux, not linux_armv6l.
    "manylinux_2_17_armv7l": ("linux_armhf.so", ("apm_rust_arm",)),
    "macosx_11_0_universal2": ("macos_universal2.so", ("apm_rust_mac",)),
}


def build(path):
    suffix = "-py3-none-any.whl"
    if not path.name.endswith(suffix):
        raise ValueError("Expected the complete GEKKO wheel ending in " + suffix)
    with WheelFile(str(path)) as source:
        for platform, (engine, executables) in TARGETS.items():
            target = path.with_name(path.name[:-len(suffix)] + "-py3-none-" + platform + ".whl")
            keep = {"gekko/bin/" + name for name in executables}
            keep.add("gekko/gk_eopt/bin/gekko_rs_" + engine)
            missing = keep.difference(source.namelist())
            if missing:
                raise ValueError("Missing native payloads " + str(missing))
            with WheelFile(str(target), "w") as dest:
                for entry in source.infolist():
                    name = entry.filename
                    if name.endswith(".dist-info/RECORD"):
                        continue  # WheelFile recomputes all sizes and hashes.
                    if name.startswith(("gekko/bin/apm", "gekko/gk_eopt/bin/")) and name not in keep:
                        continue
                    data = source.read(name)
                    if name.endswith(".dist-info/WHEEL"):
                        tags = "\n".join("Tag: py3-none-" + tag for tag in platform.split("."))
                        data = data.replace(b"Root-Is-Purelib: true", b"Root-Is-Purelib: false")
                        data = data.replace(b"Tag: py3-none-any", tags.encode("ascii"))
                    dest.writestr(copy(entry), data)
            with WheelFile(str(target)) as check:
                for name in check.namelist():
                    check.read(name)
            print(target, target.stat().st_size, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("wheel", type=Path)
    build(parser.parse_args().wheel)
