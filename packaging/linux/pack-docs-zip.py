#!/usr/bin/env python3
"""Validate `hikarisub --export-docs` output and pack deterministic `hikarisub-docs-<version>.zip`."""
from __future__ import annotations

import argparse
import json
import os
import tempfile
import zipfile
from pathlib import Path

DOCS_FILES = (
    "meta.json",
    "commands.json",
    "settings.json",
    "guide-links.json",
    "api.json",
    "api.md",
    "hikari.lua",
    "hikari.d.ts",
)
JSON_FILES = ("meta.json", "commands.json", "settings.json", "guide-links.json", "api.json")
FIXED_ZIP_TIME = (1980, 1, 1, 0, 0, 0)


def pack_docs_zip(docs_dir: Path, out_zip: Path, expected_version: str | None = None) -> list[str]:
    if docs_dir.is_symlink() or not docs_dir.is_dir():
        raise RuntimeError(f"docs export directory is missing or a symlink: {docs_dir}")
    if out_zip.is_symlink():
        raise RuntimeError(f"refusing to write symlink archive: {out_zip}")

    payloads: list[tuple[str, bytes]] = []
    meta: dict[str, object] | None = None
    for name in DOCS_FILES:
        src = docs_dir / name
        if src.is_symlink() or not src.is_file():
            raise RuntimeError(f"missing or symlink docs export file: {src}")
        data = src.read_bytes()
        if not data:
            raise RuntimeError(f"empty docs export file: {src}")
        if name in JSON_FILES:
            try:
                parsed = json.loads(data.decode("utf-8"))
            except (UnicodeDecodeError, json.JSONDecodeError) as exc:
                raise RuntimeError(f"invalid JSON in {src}: {exc}") from exc
            if not isinstance(parsed, dict):
                raise RuntimeError(f"expected JSON object in {src}")
            if name == "meta.json":
                meta = parsed
        payloads.append((name, data))

    assert meta is not None
    if meta.get("schema") != 1:
        raise RuntimeError(f"unexpected meta.json schema: {meta.get('schema')!r}")
    if meta.get("application") != "HikariSub":
        raise RuntimeError(f"unexpected meta.json application: {meta.get('application')!r}")
    expected_data_files = list(DOCS_FILES[1:])
    if meta.get("files") != expected_data_files:
        raise RuntimeError(
            f"meta.json files {meta.get('files')!r} do not match {expected_data_files!r}"
        )
    if expected_version is not None and meta.get("version") != expected_version:
        raise RuntimeError(
            f"meta.json version {meta.get('version')!r} does not match expected {expected_version!r}"
        )

    out_zip.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=".docs-zip-", suffix=".tmp", dir=out_zip.parent)
    os.close(fd)
    tmp_path = Path(tmp_name)
    try:
        with zipfile.ZipFile(tmp_path, mode="w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
            for name, data in payloads:
                info = zipfile.ZipInfo(filename=name, date_time=FIXED_ZIP_TIME)
                info.compress_type = zipfile.ZIP_DEFLATED
                info.external_attr = 0o644 << 16
                zf.writestr(info, data)
        os.chmod(tmp_path, 0o644)
        os.replace(tmp_path, out_zip)
    except BaseException:
        tmp_path.unlink(missing_ok=True)
        raise

    return [name for name, _ in payloads]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--docs-dir", type=Path, required=True, help="Directory written by hikarisub --export-docs")
    parser.add_argument("--out", type=Path, required=True, help="Output path for hikarisub-docs-<version>.zip")
    parser.add_argument("--version", default=None, help="Expected version in meta.json")
    args = parser.parse_args(argv)
    members = pack_docs_zip(args.docs_dir, args.out, expected_version=args.version)
    print(f"Packed {len(members)} docs files into {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
