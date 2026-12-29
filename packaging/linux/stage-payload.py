#!/usr/bin/env python3
"""Stage the Linux Cargo payload (hikarisub + helper binaries + Csri/ VSFilterMod + language data + licences)."""
from __future__ import annotations

import argparse
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "packaging"))
import language_data  # noqa: E402
import notices  # noqa: E402
import staging  # noqa: E402

REQUIRED_BINARIES = ("hikarisub", "hikari-media-helper", "hikari-plugin-host", "hikari-lua-helper")
REQUIRED_VCPKG_LICENSES = (
    *("hikari-ffms2", "ffmpeg", "zlib", "luajit", "hikari-cmath", "pcre2", "clipper2", "curl", "openssl", "libva", "ffnvcodec"),
    *("hunspell", "libass", "freetype", "fribidi", "harfbuzz", "libpng", "bzip2", "brotli", "fontconfig", "expat"),
)
VSFILTERMOD_LIBRARY = "vsfiltermod.so"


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
        staging.copy_file(src, out_dir / binary, executable=True)

    staging.stage_automation(bin_dir, repo_root, out_dir, ".so")

    if webview_addon is not None:
        if not webview_addon.is_file():
            raise RuntimeError(f"missing web view add-on: {webview_addon}")
        staging.copy_file(webview_addon, out_dir / "libhikari_webview.so", executable=False)

    if vsfiltermod is not None:
        for src, dst in (
            (vsfiltermod / VSFILTERMOD_LIBRARY, out_dir / "Csri" / VSFILTERMOD_LIBRARY),
            (vsfiltermod / "LICENSE", out_dir / "licenses" / "vsfiltermod" / "LICENSE"),
        ):
            if not src.is_file():
                raise RuntimeError(f"missing VSFilterMod file: {src}")
            staging.copy_file(src, dst)

    vcpkg_prefix = staging.find_vcpkg_prefix(vcpkg_prefix)
    staging.stage_licenses(repo_root, vcpkg_prefix, REQUIRED_VCPKG_LICENSES, out_dir)
    language_data.stage(f"linux-{arch}", language_data_dir, vcpkg_prefix, out_dir)
    language_data.list_dictionaries(out_dir)
    notices.stage(rust_notices_dir, out_dir)

    return staging.write_file_list(out_dir)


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
