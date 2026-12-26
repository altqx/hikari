#!/usr/bin/env python3
import hashlib
import json
import os
import stat
import sys
import urllib.request
import zipfile
from pathlib import Path


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> None:
    if len(sys.argv) != 3:
        sys.exit("usage: fetch-bun.py <downloads-dir> <linux-x64|linux-arm64|windows-x64|windows-arm64>")
    downloads = Path(sys.argv[1])
    platform = sys.argv[2]
    manifest = json.loads((Path(__file__).resolve().parent / "bun.json").read_text(encoding="utf-8"))
    version = manifest["version"]
    info = manifest["platforms"][platform]
    downloads.mkdir(parents=True, exist_ok=True)
    archive = downloads / f"{version}-{info['archive']}"
    if archive.exists() and sha256_file(archive) != info["archive_sha256"]:
        archive.unlink()
    if not archive.exists():
        url = f"https://github.com/oven-sh/bun/releases/download/bun-v{version}/{info['archive']}"
        urllib.request.urlretrieve(url, archive)
        if sha256_file(archive) != info["archive_sha256"]:
            archive.unlink()
            sys.exit(f"SHA-256 mismatch for {archive.name}")
    dest = downloads / f"bun-{version}-{platform}"
    binary = dest / info["member"]
    if not binary.exists() or sha256_file(binary) != info["sha256"]:
        if dest.exists():
            import shutil
            shutil.rmtree(dest)
        with zipfile.ZipFile(archive) as z:
            z.extract(info["member"], dest)
        if sha256_file(binary) != info["sha256"]:
            sys.exit(f"SHA-256 mismatch for extracted {binary}")
        if not platform.startswith("windows"):
            binary.chmod(binary.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    print(binary)


if __name__ == "__main__":
    main()
