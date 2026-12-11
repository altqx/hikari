#!/usr/bin/env python3
"""vcpkg x-script asset source with GNU mirrors and altqx/hikari release fallback."""

from __future__ import annotations

import hashlib
import os
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path

GNU_RE = re.compile(
    r"^https?://(ftp\.gnu\.org/(?:pub/)?gnu|ftpmirror\.gnu\.org(?:/gnu)?|"
    r"www\.mirrorservice\.org/sites/ftp\.gnu\.org/gnu)/(.+)$"
)
MIRROR_BASE = "https://github.com/altqx/hikari/releases/download/vcpkg-assets"


def candidate_urls(url: str, sha512: str) -> tuple[list[str], int]:
    urls = [url]
    first_timeout = 600
    m = GNU_RE.match(url)
    if m:
        rel = m.group(2)
        filename = rel.rsplit("/", 1)[-1]
        first_timeout = 30
        for mirror in (
            f"https://mirrors.kernel.org/gnu/{rel}",
            f"https://www.mirrorservice.org/sites/ftp.gnu.org/gnu/{rel}",
            f"https://mirrors.ocf.berkeley.edu/gnu/{rel}",
            f"https://mirror.csclub.uwaterloo.ca/gnu/{rel}",
            f"https://fossies.org/linux/privat/{filename}",
        ):
            if mirror not in urls:
                urls.append(mirror)
    fallback = f"{MIRROR_BASE}/{sha512.lower()}"
    if fallback not in urls:
        urls.append(fallback)
    return urls, first_timeout


def sha512_file(path: Path) -> str:
    h = hashlib.sha512()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest().lower()


def download_verified(url: str, sha512: str, dst: Path) -> str:
    expected = sha512.lower()
    urls, first_timeout = candidate_urls(url, expected)
    dst.parent.mkdir(parents=True, exist_ok=True)
    part = dst.with_name(dst.name + ".part")
    timeout = first_timeout
    errors: list[str] = []

    for candidate in urls:
        part.unlink(missing_ok=True)
        try:
            req = urllib.request.Request(candidate, headers={"User-Agent": "hikari-vcpkg-asset-source"})
            with urllib.request.urlopen(req, timeout=timeout) as resp, part.open("wb") as out:
                while True:
                    chunk = resp.read(1 << 20)
                    if not chunk:
                        break
                    out.write(chunk)
        except (urllib.error.URLError, TimeoutError, OSError) as exc:
            errors.append(f"{candidate}: {exc}")
            if isinstance(exc, urllib.error.HTTPError):
                exc.close()
            timeout = 600
            continue
        timeout = 600
        actual = sha512_file(part)
        if actual != expected:
            errors.append(f"{candidate}: SHA512 {actual} != {expected}")
            continue
        os.replace(part, dst)
        return candidate

    part.unlink(missing_ok=True)
    detail = "\n  ".join(errors)
    raise RuntimeError(f"No source served {url}:\n  {detail}")


def main(argv: list[str] | None = None) -> int:
    args = sys.argv[1:] if argv is None else argv
    if len(args) != 3:
        print("usage: asset-source.py <url> <sha512> <dst>", file=sys.stderr)
        return 2
    url, sha512, dst = args
    try:
        chosen = download_verified(url, sha512, Path(dst))
    except RuntimeError as exc:
        print(str(exc), file=sys.stderr)
        return 1
    print(f"Downloaded {chosen}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
