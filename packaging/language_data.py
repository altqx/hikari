#!/usr/bin/env python3
"""Fetch the spelling dictionaries and harper-ls pinned in packaging/language-data.lock, laid out as in the payload.

    packaging/language_data.py <platform> <out-dir> [--cache <dir>]

The payload staging scripts add that folder and vcpkg's UniDic with stage().
"""
from __future__ import annotations

import argparse
import shutil
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from pinned import download, members, sha256

ROOT = Path(__file__).resolve().parents[1]
LOCK = Path(__file__).resolve().parent / "language-data.lock"
ARCHIVES = (".tar.gz", ".zip", ".vsix")
UNIDIC_FILES = ("sys.dic", "matrix.bin", "char.bin", "unk.dic", "dicrc", "mecabrc", "BSD", "COPYING", "AUTHORS")
VCPKG_FILES = (
    *((f"hikari-unidic-lite/dicdir/{name}", f"Dictionary/unidic-lite/{name}") for name in UNIDIC_FILES),
    ("hikari-unidic-lite/copyright", "licenses/unidic/LICENSE"),
    ("mecab/copyright", "licenses/mecab/LICENSE"),
)


def read_lock(platform: str, lock: Path = LOCK) -> list[tuple[str, str, str]]:
    rows = [line.split() for line in lock.read_text(encoding="utf-8").splitlines() if line and line[0] != "#"]
    if platform not in {row[0] for row in rows} - {"all"}:
        raise RuntimeError(f"no platform {platform} in {lock}")
    return [(path, digest, source) for name, path, digest, source in rows if name in ("all", platform)]


def read_pinned(row: tuple[str, str, str], cache: Path) -> tuple[str, bytes]:
    path, digest, source = row
    if source.startswith("https://"):
        data = download(source, digest, cache)
    else:
        data = (ROOT / source).read_bytes()
        if sha256(data) != digest:
            raise RuntimeError(f"SHA-256 mismatch for {source}: got {sha256(data)}, pinned {digest}")
    name = path.rsplit("/", 1)[-1]
    if source.endswith(ARCHIVES):
        data = members(data, source, (name,))[name]
    return path, data


def fetch(platform: str, out_dir: Path, cache: Path) -> None:
    if out_dir.exists():
        shutil.rmtree(out_dir)
    with ThreadPoolExecutor(max_workers=6) as pool:
        files = list(pool.map(lambda row: read_pinned(row, cache), read_lock(platform)))
    for path, data in files:
        target = out_dir / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)


def stage(platform: str, language_data: Path, vcpkg_prefix: Path, payload: Path) -> None:
    sources = [(language_data / path, path) for path, _, _ in read_lock(platform)]
    sources += [(vcpkg_prefix / "share" / src, path) for src, path in VCPKG_FILES]
    missing = [str(src) for src, _ in sources if not src.is_file()]
    if missing:
        raise RuntimeError("missing language data:\n  " + "\n  ".join(missing))
    for src, path in sources:
        target = payload / path
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, target)
        target.chmod(0o755 if target.name.startswith("harper-ls") else 0o644)


def list_dictionaries(payload: Path) -> None:
    """Adds the spelling dictionaries to the payload's bundled-files.sha256."""
    files = sorted(p for p in (payload / "Dictionary").iterdir() if p.suffix in (".dic", ".aff"))
    with (payload / "bundled-files.sha256").open("a", encoding="utf-8", newline="\n") as listing:
        listing.writelines(f"{sha256(p.read_bytes())} Dictionary/{p.name}\n" for p in files)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("platform")
    parser.add_argument("out_dir", type=Path)
    parser.add_argument("--cache", type=Path, default=Path("out/language-data-cache"))
    args = parser.parse_args(argv)
    fetch(args.platform, args.out_dir.resolve(), args.cache.resolve())
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
