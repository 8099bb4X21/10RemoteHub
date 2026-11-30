#!/usr/bin/env python3
"""Generate `SHA256SUMS` and `latest.json` for 10RemoteHub in-app updates.

Usage:
  python3 v1/scripts/generate_release_manifest.py \
    --dir artifacts/v1-alpha \
    --version 1.0.0 \
    --base-url https://github.com/yizhixiaoheigou/10RemoteHub/releases/download/v1.0.0 \
    --release-url https://github.com/yizhixiaoheigou/10RemoteHub/releases/tag/v1.0.0 \
    --notes "10RemoteHub 1.0.0 首个原生 Rust 版本发布"
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import subprocess
from pathlib import Path


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def detect_platform_key(filename: str) -> str | None:
    lower = filename.lower()
    if lower.endswith(".pkg") and "arm64" in lower:
        return "macos-arm64"
    if lower.endswith(".pkg") and ("x64" in lower or "x86_64" in lower):
        return "macos-x64"
    if lower.endswith(".exe") and ("win-x64" in lower or "x64" in lower):
        return "win-x64"
    if lower.endswith(".exe") and "arm64" in lower:
        return "win-arm64"
    if lower.endswith(".deb") and ("amd64" in lower or "x64" in lower):
        return "linux-x64"
    if lower.endswith(".deb") and ("arm64" in lower or "aarch64" in lower):
        return "linux-arm64"
    return None


def main() -> None:
    ap = argparse.ArgumentParser(description="Generate SHA256SUMS and latest.json for 10RemoteHub.")
    ap.add_argument("--dir", required=True, help="Directory containing built installers")
    ap.add_argument("--version", required=True, help="Release semantic version, e.g. 1.0.0")
    ap.add_argument("--base-url", required=True, help="HTTPS base download URL without trailing slash")
    ap.add_argument("--release-url", default="", help="HTTPS release notes page URL")
    ap.add_argument("--notes", default="", help="Inline release notes text")
    ap.add_argument("--notes-file", default="", help="Optional UTF-8 markdown file with release notes")
    ap.add_argument(
        "--sign-key",
        default="",
        help="Optional RSA private key PEM path to sign SHA256SUMS.sig and latest.json.sig",
    )
    args = ap.parse_args()

    out_dir = Path(args.dir).resolve()
    version = args.version.strip().lstrip("vV")
    base_url = args.base_url.rstrip("/")
    release_url = (
        args.release_url.strip()
        or f"https://github.com/yizhixiaoheigou/10RemoteHub/releases/tag/v{version}"
    )
    notes = args.notes
    if args.notes_file:
        notes = Path(args.notes_file).read_text(encoding="utf-8").strip()

    platforms: dict[str, dict[str, object]] = {}
    checksum_lines: list[str] = []

    for entry in sorted(out_dir.iterdir()):
        if not entry.is_file():
            continue
        key = detect_platform_key(entry.name)
        if not key:
            continue
        if f"-{version}-" not in entry.name and f"_{version}_" not in entry.name:
            raise SystemExit(
                f"Installer filename '{entry.name}' does not match requested release version '{version}'. "
                f"Remove stale artifacts or pass the exact matching --version."
            )
        if key in platforms:
            raise SystemExit(
                f"Duplicate installer artifacts map to platform '{key}': "
                f"{platforms[key]['filename']} and {entry.name}. "
                f"Remove stale release artifacts from {out_dir} first."
            )
        digest = sha256_file(entry)
        size = entry.stat().st_size
        checksum_lines.append(f"{digest}  {entry.name}")
        platforms[key] = {
            "filename": entry.name,
            "url": f"{base_url}/{entry.name}",
            "sha256": digest,
            "size": size,
        }

    if not platforms:
        raise SystemExit(f"No recognized installer artifacts found in {out_dir}")

    sums_path = out_dir / "SHA256SUMS"
    sums_path.write_text("\n".join(checksum_lines) + "\n", encoding="utf-8")

    manifest = {
        "version": version,
        "published_at": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "notes": notes,
        "release_url": release_url,
        "platforms": platforms,
    }
    manifest_path = out_dir / "latest.json"
    manifest_path.write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(f"Wrote {sums_path} ({len(checksum_lines)} entries)")
    print(f"Wrote {manifest_path} ({', '.join(sorted(platforms.keys()))})")

    if args.sign_key:
        key_path = Path(args.sign_key).expanduser().resolve()
        if not key_path.is_file():
            raise SystemExit(f"Signing key not found: {key_path}")
        for target in (sums_path, manifest_path):
            sig_path = target.with_name(target.name + ".sig")
            subprocess.run(
                ["openssl", "dgst", "-sha256", "-sign", str(key_path), "-out", str(sig_path), str(target)],
                check=True,
            )
            print(f"Signed {sig_path}")


if __name__ == "__main__":
    main()
