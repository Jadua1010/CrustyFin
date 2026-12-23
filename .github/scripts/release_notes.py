#!/usr/bin/env python3
"""Prints the GitHub release body for a version tag, built from CHANGELOG.md.

Usage: release_notes.py <tag>        (for example: release_notes.py v0.9.3)

Exits with an error, and prints nothing, if the tag's version differs from the one in
Cargo.toml or if CHANGELOG.md has no notes under "## [<version>]". The app compares its
Cargo.toml version with the latest release tag to offer updates, so a release whose tag
disagrees with Cargo.toml would keep offering itself as an update.
"""

import pathlib
import re
import sys
import tomllib

ROOT = pathlib.Path(__file__).resolve().parents[2]


def extract_section(text: str, version: str) -> str:
    # A section ends at the next level-1 or level-2 heading or at the link definitions
    # ("[x]: url") at the end of the file, not at any line that happens to start with "[".
    pattern = rf"(?ms)^## \[{re.escape(version)}\][^\n]*\n(.*?)(?=^##? |^\[(?!\^)[^\]\n]+\]:|\Z)"
    m = re.search(pattern, text)
    if not m:
        return ""
    body = m.group(1).strip()
    return re.sub(r"(?m)^### ", "#### ", body)


def fail(message: str) -> int:
    print(f"release_notes.py: {message}", file=sys.stderr)
    return 1


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        return fail("usage: release_notes.py <tag>")
    tag = argv[1]
    ver = tag.removeprefix("v")

    cargo_version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    if ver != cargo_version:
        return fail(f"tag {tag} does not match Cargo.toml version {cargo_version}")

    changelog = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
    sec = extract_section(changelog, ver)
    if not any(line.strip() and not line.lstrip().startswith("#") for line in sec.splitlines()):
        return fail(f'CHANGELOG.md has no notes under "## [{ver}]"')

    parts = [
        "Native Jellyfin desktop client built with Rust + GPUI.",
        f"### What's New in v{ver}\n\n{sec}",
        "\n".join([
            "### Downloads",
            "- **Windows (x86_64)**: `JaduaMediaClient-windows-x86_64.zip` *(includes MPV and libmpv)* or standalone `JaduaMediaClient.exe` *(install the inbuilt engine from Settings -> MPV Engine & Hardware)*",
            "- **macOS (Apple Silicon M-series)**: `JaduaMediaClient-macos-arm64.dmg` or `JaduaMediaClient-macos-arm64.app.zip` *(includes MPV and libmpv)*",
            "- **macOS (Intel)**: `JaduaMediaClient-macos-x64.dmg` or `JaduaMediaClient-macos-x64.app.zip` *(includes MPV and libmpv)*",
            "- **Linux (x86_64)**: `JaduaMediaClient-x86_64.AppImage` or `JaduaMediaClient-linux-x86_64.tar.gz` *(both require system `mpv` / `libmpv2` and glibc 2.39+)*",
            "",
            "### Notes",
            "- The macOS app is ad-hoc signed, not notarized, so macOS blocks the first launch. On macOS 15 and later, try to open it once, then choose **Open Anyway** in System Settings -> Privacy & Security. On macOS 12-14, use Right-Click -> Open. Or run `xattr -cr /Applications/JaduaMediaClient.app` first.",
            "- The external MPV player bundled with the macOS app needs macOS 15 or later. On macOS 12-14, install mpv yourself (for example with MacPorts: `sudo port install mpv`) or use the in-app player, which works without it.",
        ]),
    ]
    sys.stdout.reconfigure(encoding="utf-8")
    sys.stdout.write("\n\n".join(parts) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
