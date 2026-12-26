#!/usr/bin/env python3
"""Stage the Linux Cargo payload (hikarisub + helper binaries + Csri/ VSFilterMod + language data + licences)."""
from __future__ import annotations

import argparse
import hashlib
import os
import shutil
import stat
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "packaging"))
import language_data  # noqa: E402
import notices  # noqa: E402

REQUIRED_BINARIES = ("hikarisub", "hikari-media-helper", "hikari-plugin-host", "hikari-lua-helper")
REQUIRED_VCPKG_LICENSES = (
    *("hikari-ffms2", "ffmpeg", "zlib", "luajit", "hikari-cmath", "pcre2", "clipper2", "curl", "openssl", "libva", "ffnvcodec"),
    *("hunspell", "libass", "freetype", "fribidi", "harfbuzz", "libpng", "bzip2", "brotli", "fontconfig", "expat"),
)
OPTIONAL_VCPKG_LICENSES = ("dav1d",)
VSFILTERMOD_LIBRARY = "vsfiltermod.so"


def copy_file(src: Path, dst: Path, executable: bool = False) -> None:
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, dst)
    mode = 0o755 if executable else 0o644
    dst.chmod(mode)


def stage_payload(
    bin_dir: Path,
    out_dir: Path,
    language_data_dir: Path,
    rust_notices_dir: Path,
    vcpkg_prefix: Path | None = None,
    repo_root: Path = ROOT,
    webview_addon: Path | None = None,
    vsfiltermod: Path | None = None,
    arch: str = "x86_64",
) -> list[str]:
    if out_dir.exists():
        shutil.rmtree(out_dir)
    out_dir.mkdir(parents=True)

    for binary in REQUIRED_BINARIES:
        src = bin_dir / binary
        if not src.is_file():
            raise RuntimeError(f"missing binary: {src}")
        copy_file(src, out_dir / binary, executable=True)

    native_dir = bin_dir / "automation-native"
    if not native_dir.is_dir():
        raise RuntimeError(f"missing automation-native directory: {native_dir}")
    native_so_count = 0
    for src in sorted(native_dir.rglob("*")):
        if src.is_symlink():
            raise RuntimeError(f"automation-native must not contain symlinks: {src}")
        if src.is_file():
            rel = src.relative_to(native_dir)
            copy_file(src, out_dir / "automation-native" / rel, executable=False)
            if src.suffix == ".so":
                native_so_count += 1
    if native_so_count == 0:
        raise RuntimeError(f"automation-native contains no .so modules: {native_dir}")

    automation_dir = repo_root / "Automation" / "automation"
    if not automation_dir.is_dir():
        raise RuntimeError(f"missing bundled automation directory: {automation_dir}")
    automation_entries: list[tuple[str, str]] = []
    for src in sorted(automation_dir.rglob("*")):
        if src.is_symlink():
            raise RuntimeError(f"bundled automation must not contain symlinks: {src}")
        if src.is_file():
            rel = src.relative_to(repo_root)
            copy_file(src, out_dir / rel, executable=False)
            digest = hashlib.sha256(src.read_bytes()).hexdigest()
            automation_entries.append((rel.as_posix(), digest))
    if not automation_entries:
        raise RuntimeError(f"bundled automation directory is empty: {automation_dir}")
    automation_entries.sort(key=lambda item: item[0])
    sha_manifest = out_dir / "bundled-files.sha256"
    sha_manifest.write_text(
        "".join(f"{digest} {rel}\n" for rel, digest in automation_entries),
        encoding="utf-8",
        newline="\n",
    )
    sha_manifest.chmod(0o644)

    if webview_addon is not None:
        if not webview_addon.is_file():
            raise RuntimeError(f"missing web view add-on: {webview_addon}")
        copy_file(webview_addon, out_dir / "libhikari_webview.so", executable=False)

    if vsfiltermod is not None:
        for src, dst in (
            (vsfiltermod / VSFILTERMOD_LIBRARY, out_dir / "Csri" / VSFILTERMOD_LIBRARY),
            (vsfiltermod / "LICENSE", out_dir / "licenses" / "vsfiltermod" / "LICENSE"),
        ):
            if not src.is_file():
                raise RuntimeError(f"missing VSFilterMod file: {src}")
            copy_file(src, dst)

    license_file = repo_root / "LICENSE"
    if not license_file.is_file():
        raise RuntimeError(f"missing repo LICENSE: {license_file}")
    copy_file(license_file, out_dir / "LICENSE")

    pkg_licenses = repo_root / "packaging" / "licenses"
    if pkg_licenses.is_dir():
        for src in sorted(pkg_licenses.rglob("*")):
            if src.is_file():
                rel = src.relative_to(pkg_licenses)
                copy_file(src, out_dir / "licenses" / rel)

    if vcpkg_prefix is None:
        env_prefix = os.environ.get("HIKARI_VCPKG_INSTALLED", "").strip()
        if env_prefix:
            vcpkg_prefix = Path(env_prefix)

    if vcpkg_prefix is None or not vcpkg_prefix.is_dir():
        raise RuntimeError(
            "vcpkg installed prefix is required (pass --vcpkg-prefix or set HIKARI_VCPKG_INSTALLED)"
        )

    language_data.stage(f"linux-{arch}", language_data_dir, vcpkg_prefix, out_dir)
    language_data.list_dictionaries(out_dir)
    notices.stage(rust_notices_dir, out_dir)

    for pkg in REQUIRED_VCPKG_LICENSES:
        src = vcpkg_prefix / "share" / pkg / "copyright"
        if not src.is_file():
            raise RuntimeError(f"missing required vcpkg copyright: {src}")
        copy_file(src, out_dir / "licenses" / pkg / "LICENSE")

    for pkg in OPTIONAL_VCPKG_LICENSES:
        src = vcpkg_prefix / "share" / pkg / "copyright"
        if src.is_file():
            copy_file(src, out_dir / "licenses" / pkg / "LICENSE")

    bundled = sorted(
        p.relative_to(out_dir).as_posix()
        for p in out_dir.rglob("*")
        if p.is_file() and p.name != "bundled-files.txt"
    )
    manifest = out_dir / "bundled-files.txt"
    manifest.write_text("\n".join(bundled) + "\n", encoding="utf-8")
    manifest.chmod(stat.S_IRUSR | stat.S_IWUSR | stat.S_IRGRP | stat.S_IROTH)
    return bundled


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--arch", choices=("x86_64", "aarch64"), default="x86_64")
    parser.add_argument("--vcpkg-prefix", type=Path, default=None)
    parser.add_argument("--webview-addon", type=Path, default=None)
    parser.add_argument(
        "--vsfiltermod", type=Path, default=None, help="directory from packaging/fetch-vsfiltermod.py"
    )
    parser.add_argument(
        "--language-data", type=Path, required=True, help="directory from packaging/language_data.py"
    )
    parser.add_argument("--rust-notices", type=Path, required=True, help="directory from packaging/notices.py")
    args = parser.parse_args(argv)
    bundled = stage_payload(
        args.bin_dir.resolve(),
        args.out.resolve(),
        args.language_data.resolve(),
        args.rust_notices.resolve(),
        args.vcpkg_prefix,
        webview_addon=args.webview_addon.resolve() if args.webview_addon else None,
        vsfiltermod=args.vsfiltermod.resolve() if args.vsfiltermod else None,
        arch=args.arch,
    )
    print(f"staged {len(bundled)} files into {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
