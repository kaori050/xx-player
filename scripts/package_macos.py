"""Package a built macOS player with its Finder icon and Terminal launcher."""

import argparse
import plistlib
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APP = "XX Player.app/Contents"
LAUNCH = b'''#!/bin/sh
cd -P "$(dirname "$0")/../Resources" || exit 1
exec /usr/bin/open -a Terminal "$PWD/xx-player"
'''
CLI = b'''#!/bin/sh
exec "$(dirname "$0")/XX Player.app/Contents/Resources/xx-player" "$@"
'''


def package(binary, archive):
    version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    info = {
        "CFBundleIdentifier": "org.xx.xx-player",
        "CFBundleName": "XX Player",
        "CFBundleDisplayName": "XX Player",
        "CFBundleExecutable": "launch",
        "CFBundleIconFile": "logo.icns",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "LSMinimumSystemVersion": "11.0",
    }
    archive.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as output:
        def add(name, data, mode=0o644):
            entry = zipfile.ZipInfo("XX Player/" + name)
            entry.create_system = 3
            entry.external_attr = (0o100000 | mode) << 16
            output.writestr(entry, data, compress_type=zipfile.ZIP_DEFLATED)

        add(f"{APP}/Info.plist", plistlib.dumps(info))
        add(f"{APP}/Resources/logo.icns", (ROOT / "images/logo.icns").read_bytes())
        add(f"{APP}/Resources/xx-player", binary.read_bytes(), 0o755)
        add(f"{APP}/MacOS/launch", LAUNCH, 0o755)
        add("xx-player", CLI, 0o755)
        add("XX Player.command", CLI, 0o755)
        add("README.md", (ROOT / "README.md").read_bytes())
        for image in ("logo.png", "home.png", "all-tracks.png", "settings.png"):
            add(f"images/{image}", (ROOT / "images" / image).read_bytes())
        for notice in ("LICENSE", "README.md"):
            path = f"profiles/autoeq/{notice}"
            add(path, (ROOT / path).read_bytes())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("archive", type=Path)
    args = parser.parse_args()
    package(args.binary, args.archive)
