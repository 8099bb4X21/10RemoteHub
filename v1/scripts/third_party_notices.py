#!/usr/bin/env python3
"""Generate THIRD_PARTY_NOTICES.txt for the 10RemoteHub desktop app.

Covers every third-party Rust crate the shipped macOS / Windows binaries can link (both Cargo
workspaces, filtered to the release targets) and the frontend's production npm packages. Each
package is listed with its version, declared license and source; the license / notice files the
package ships are reproduced once per distinct text.

Usage: python3 v1/scripts/third_party_notices.py [output-path]
Run from the repository root after `cargo fetch` (and `pnpm install` in v1/apps/desktop) so the
package sources are on disk.
"""
from __future__ import annotations

import hashlib
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
V1 = ROOT / "v1"
DESKTOP = V1 / "apps" / "desktop"
WORKSPACES = [V1, DESKTOP / "src-tauri"]
TARGETS = ["aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-pc-windows-msvc"]
LICENSE_PREFIXES = ("license", "licence", "copying", "notice", "copyright", "unlicense", "authors")
OUT = Path(sys.argv[1]) if len(sys.argv) > 1 else DESKTOP / "src-tauri" / "resources" / "THIRD_PARTY_NOTICES.txt"


def license_files(directory: Path) -> list[Path]:
    if not directory.is_dir():
        return []
    found = []
    for p in sorted(directory.iterdir()):
        name = p.name.lower()
        if p.is_file() and name.startswith(LICENSE_PREFIXES) and p.stat().st_size < 200_000:
            found.append(p)
    return found


def cargo_packages() -> dict[tuple[str, str], dict]:
    packages: dict[tuple[str, str], dict] = {}
    for ws in WORKSPACES:
        for target in TARGETS:
            raw = subprocess.run(
                ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target],
                cwd=ws, check=True, stdout=subprocess.PIPE,
            ).stdout
            meta = json.loads(raw)
            members = set(meta["workspace_members"])
            # Only packages reachable from the workspace members' resolved graph.
            reachable = {n["id"] for n in meta["resolve"]["nodes"]}
            for pkg in meta["packages"]:
                if pkg["id"] in members or pkg["id"] not in reachable or pkg.get("source") is None:
                    continue
                key = (pkg["name"], pkg["version"])
                packages.setdefault(key, {
                    "ecosystem": "Rust crate",
                    "name": pkg["name"],
                    "version": pkg["version"],
                    "license": pkg.get("license") or (f"see {pkg['license_file']}" if pkg.get("license_file") else "UNKNOWN"),
                    "source": pkg.get("repository") or f"https://crates.io/crates/{pkg['name']}",
                    "dir": Path(pkg["manifest_path"]).parent,
                })
    return packages


def npm_packages() -> dict[tuple[str, str], dict]:
    raw = subprocess.run(["pnpm", "licenses", "list", "--prod", "--json"], cwd=DESKTOP, check=True,
                         stdout=subprocess.PIPE).stdout
    data = json.loads(raw)
    packages: dict[tuple[str, str], dict] = {}
    for license_id, entries in data.items():
        for entry in entries:
            versions = entry.get("versions") or [entry.get("version", "")]
            paths = entry.get("paths") or ([entry["path"]] if entry.get("path") else [])
            for i, version in enumerate(versions):
                key = (entry["name"], version)
                packages.setdefault(key, {
                    "ecosystem": "npm package",
                    "name": entry["name"],
                    "version": version,
                    "license": license_id,
                    "source": entry.get("homepage") or f"https://www.npmjs.com/package/{entry['name']}",
                    "dir": Path(paths[i]) if i < len(paths) else None,
                })
    return packages


def main() -> None:
    packages = {**cargo_packages(), **npm_packages()}
    texts: dict[str, dict] = {}
    missing = []
    for key in sorted(packages, key=lambda k: (packages[k]["ecosystem"], k[0].lower(), k[1])):
        pkg = packages[key]
        files = license_files(pkg["dir"]) if pkg["dir"] else []
        if not files:
            missing.append(pkg)
        for f in files:
            raw = f.read_text(encoding="utf-8", errors="replace")
            body = "\n".join(line.rstrip() for line in raw.splitlines()).strip()
            digest = hashlib.sha256(body.encode()).hexdigest()
            entry = texts.setdefault(digest, {"body": body, "users": []})
            entry["users"].append(f"{pkg['name']} {pkg['version']} ({f.name})")

    lines = [
        "10RemoteHub — third-party notices",
        "=" * 34,
        "",
        "10RemoteHub is MIT licensed (see LICENSE). It includes the third-party software below,",
        "each under its own license. The G.722.1 and mSBC decoders (LGPL-2.1-or-later), the libusb",
        "library on macOS (LGPL-2.1), the pinyin dictionary, the Bluetooth dongle firmware and",
        "VB-CABLE on Windows have their own notice files next to this one.",
        "",
        f"Packages: {len(packages)}  (license texts below are de-duplicated)",
        "",
        "Part 1 — packages",
        "-----------------",
    ]
    for key in sorted(packages, key=lambda k: (packages[k]["ecosystem"], k[0].lower(), k[1])):
        p = packages[key]
        lines.append(f"{p['ecosystem']}: {p['name']} {p['version']} — {p['license']} — {p['source']}")
    lines += ["", "Part 2 — license and notice texts", "---------------------------------", ""]
    for entry in texts.values():
        lines.append("Used by: " + ", ".join(entry["users"]))
        lines.append("")
        lines.append(entry["body"])
        lines += ["", "-" * 72, ""]
    if missing:
        lines += ["Packages that ship no license file (their declared license applies, see Part 1):", ""]
        lines += [f"  {p['name']} {p['version']} — {p['license']}" for p in missing]
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text("\n".join(lines) + "\n", encoding="utf-8")
    unknown = [p for p in packages.values() if p["license"] in ("UNKNOWN", "")]
    print(f"wrote {OUT} ({OUT.stat().st_size} bytes): {len(packages)} packages, {len(texts)} distinct texts, "
          f"{len(missing)} without a license file, {len(unknown)} with no declared license")
    for p in unknown:
        print("  no declared license:", p["name"], p["version"])
    lic_count: dict[str, int] = {}
    for p in packages.values():
        lic_count[p["license"]] = lic_count.get(p["license"], 0) + 1
    for lic, n in sorted(lic_count.items(), key=lambda x: -x[1]):
        print(f"  {n:4d}  {lic}")


if __name__ == "__main__":
    main()
