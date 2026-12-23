#!/usr/bin/env python3
"""Fetch the MKVToolNix pinned in packaging/windows/mkvtoolnix.lock: the programs HikariSub runs, their licences and source.

    packaging/windows/fetch-mkvtoolnix.py <out-dir> [--cache <dir>]
    packaging/windows/fetch-mkvtoolnix.py --source-name

<out-dir> gets programs/, licenses/ and source/.
"""
from __future__ import annotations

import argparse
import io
import shutil
import sys
import tarfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from pinned import download, members  # noqa: E402

LOCK = HERE / "mkvtoolnix.lock"
LIBRARY_LICENSES = HERE / "mkvtoolnix"
PROGRAMS = ("mkvmerge.exe", "mkvextract.exe", "mkvpropedit.exe")
LICENSES = (
    "COPYING",
    "doc/licenses/Boost-1.0.txt",
    "doc/licenses/LGPL-2.1.txt",
    "doc/licenses/LGPL-3.0.txt",
    "doc/licenses/fmt-BSD.rst",
    "doc/licenses/nlohmann-json-MIT.txt",
    "doc/licenses/pugixml-MIT.txt",
)
NOTICE = """The programs in the mkvtoolnix folder are mkvmerge, mkvextract and mkvpropedit of MKVToolNix {version} by Moritz
Bunkus, unmodified: https://mkvtoolnix.download/

MKVToolNix is under the GNU General Public License, version 2: COPYING. HikariSub only runs these programs and
contains no part of them.

The source code of this version is {source}, which each HikariSub release has:

  https://github.com/altqx/hikari/releases
  https://mkvtoolnix.download/sources/{source}

It is built with these scripts, which name the source of each library: https://codeberg.org/mbunkus/mxe

The programs also contain:
- libEBML, libMatroska, librmff, GNU gettext and GNU libiconv: LGPL-2.1.txt
- Qt: LGPL-3.0.txt, which adds to the GPL 3 in the LICENSE beside HikariSub.exe
- Boost and utf8-cpp: Boost-1.0.txt
- libdvdread and avilib: COPYING
- FLAC, libogg and libvorbis: FLAC.txt, libogg.txt and libvorbis.txt
- fmt, nlohmann's JSON and pugixml: fmt-BSD.rst, nlohmann-json-MIT.txt and pugixml-MIT.txt
- zlib and PCRE2: licenses/zlib/LICENSE and licenses/pcre2/LICENSE
"""


def read_lock(lock: Path = LOCK) -> tuple[str, dict[str, tuple[str, str]]]:
    lines = lock.read_text(encoding="utf-8").splitlines()
    rows = [line.split() for line in lines if line and not line.startswith("#")]
    versions = {version for _, version, _, _ in rows}
    if len(versions) != 1:
        raise RuntimeError(f"{lock} pins the programs and the source of different versions")
    return versions.pop(), {name: (digest, url) for name, _, digest, url in rows}


def source_name(lock: Path = LOCK) -> str:
    _, url = read_lock(lock)[1]["source"]
    return url.rsplit("/", 1)[-1]


def licenses_of(source: bytes, version: str) -> dict[str, bytes]:
    with tarfile.open(fileobj=io.BytesIO(source), mode="r:xz") as archive:
        found = {}
        for path in LICENSES:
            file = archive.extractfile(f"mkvtoolnix-{version}/{path}")
            if file is None:
                raise RuntimeError(f"the source's {path} is no file")
            found[path.rsplit("/", 1)[-1]] = file.read()
        return found


def fetch(out_dir: Path, cache: Path, lock: Path = LOCK) -> Path:
    version, pinned = read_lock(lock)
    (programs_digest, programs_url), (source_digest, source_url) = pinned["programs"], pinned["source"]
    programs = members(download(programs_url, programs_digest, cache), programs_url, PROGRAMS)
    source = download(source_url, source_digest, cache)
    name = source_name(lock)
    licenses = {file.name: file.read_bytes() for file in LIBRARY_LICENSES.iterdir()}
    licenses |= licenses_of(source, version)
    licenses["NOTICE.txt"] = NOTICE.format(version=version, source=name).encode()
    if out_dir.exists():
        shutil.rmtree(out_dir)
    for folder, files in (("programs", programs), ("licenses", licenses), ("source", {name: source})):
        (out_dir / folder).mkdir(parents=True)
        for file, data in files.items():
            (out_dir / folder / file).write_bytes(data)
    return out_dir


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("out_dir", type=Path, nargs="?")
    parser.add_argument("--cache", type=Path, default=Path("out/mkvtoolnix-cache"))
    parser.add_argument("--source-name", action="store_true", help="print the name of the source archive")
    args = parser.parse_args(argv)
    if args.source_name:
        print(source_name())
    elif args.out_dir:
        print(fetch(args.out_dir.resolve(), args.cache.resolve()))
    else:
        parser.error("no out_dir")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
