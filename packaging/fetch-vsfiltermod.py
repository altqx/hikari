#!/usr/bin/env python3
"""Fetch the VSFilterMod release pinned in packaging/vsfiltermod.lock and unpack its library and LICENSE.

    packaging/fetch-vsfiltermod.py <platform> <out-dir> [--cache <dir>]

Prints the library's path. An archive already in the cache is reused when its SHA-256 matches.
"""
from __future__ import annotations

import argparse
import shutil
from pathlib import Path

from pinned import download, members

LOCK = Path(__file__).resolve().parent / "vsfiltermod.lock"


def read_lock(platform: str, lock: Path = LOCK) -> tuple[str, str, str]:
    for line in lock.read_text(encoding="utf-8").splitlines():
        fields = line.split()
        if len(fields) == 4 and not line.startswith("#") and fields[0] == platform:
            return fields[1], fields[2], fields[3]
    raise RuntimeError(f"no platform {platform} in {lock}")


def fetch(platform: str, out_dir: Path, cache: Path, lock: Path = LOCK) -> Path:
    library, expected, url = read_lock(platform, lock)
    files = members(download(url, expected, cache), url, (library, "LICENSE"))
    if out_dir.exists():
        shutil.rmtree(out_dir)
    out_dir.mkdir(parents=True)
    for name, data in files.items():
        (out_dir / name).write_bytes(data)
    return out_dir / library


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("platform")
    parser.add_argument("out_dir", type=Path)
    parser.add_argument("--cache", type=Path, default=Path("out/vsfiltermod-cache"))
    args = parser.parse_args(argv)
    print(fetch(args.platform, args.out_dir.resolve(), args.cache.resolve()))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
