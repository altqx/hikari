#!/usr/bin/env python3
"""Stage the Windows Cargo payload (HikariSub.exe + helper executables + Csri/ VSFilterMod + git/ + mkvtoolnix/ + language data + CRT +
licences) and PDB symbols."""
from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "packaging"))
import language_data  # noqa: E402
import notices  # noqa: E402
import staging  # noqa: E402

sys.path.insert(0, str(ROOT / "tools" / "crash"))
import posthog_symbols  # noqa: E402

REQUIRED_VCPKG_LICENSES = (
    *("hikari-ffms2", "ffmpeg", "zlib", "luajit", "hikari-cmath", "pcre2", "clipper2", "curl"),
    *("hunspell", "libass", "freetype", "fribidi", "harfbuzz", "libpng", "bzip2", "brotli"),
)
BINARIES = (
    ("hikarisub.exe", "HikariSub.exe"),
    ("hikari-media-helper.exe", "hikari-media-helper.exe"),
    ("hikari-plugin-host.exe", "hikari-plugin-host.exe"),
    ("hikari-lua-helper.exe", "hikari-lua-helper.exe"),
    ("hikarisub-confine.exe", "hikarisub-confine.exe"),
)
CRT_DLLS = (
    "vcruntime140.dll",
    "vcruntime140_1.dll",
    "msvcp140.dll",
    "msvcp140_1.dll",
    "msvcp140_2.dll",
)
DLL_RE = re.compile(r"[A-Za-z0-9_.-]+\.[Dd][Ll][Ll]")
RESERVED_PAYLOAD_NAMES = ("package-kind.txt", "install-manifest.txt")
VSFILTERMOD_LIBRARY = ("vsfiltermod.dll", "Csri/VSFiltermod.dll")
GIT_FOLDER = "git"
MKVTOOLNIX_FOLDER = "mkvtoolnix"


def find_pdb_for_binary(bin_dir: Path, src_exe: Path) -> Path:
    candidates: list[Path] = []
    codeview = posthog_symbols.pe_codeview(src_exe.read_bytes())
    if codeview and codeview[2]:
        candidates.append(bin_dir / codeview[2])
    stem = src_exe.stem
    candidates.append(bin_dir / f"{stem}.pdb")
    candidates.append(bin_dir / f"{stem.replace('-', '_')}.pdb")
    for cand in candidates:
        if cand.is_file():
            return cand
    searched = ", ".join(str(c) for c in candidates)
    raise RuntimeError(f"no PDB found for {src_exe.name} (checked: {searched})")


def find_crt_dlls(crt_dir: Path | None, arch: str = "x64") -> list[Path]:
    if crt_dir is None:
        env_dir = os.environ.get("VCToolsRedistDir", "").strip()
        if env_dir:
            crt_dir = Path(env_dir)
    if crt_dir is None or not crt_dir.is_dir():
        raise RuntimeError("MSVC redistributable directory not found (set VCToolsRedistDir or --crt-dir)")

    if "system32" in crt_dir.as_posix().lower().split("/"):
        raise RuntimeError(f"refusing CRT DLLs from System32: {crt_dir}")

    search_roots = [crt_dir]
    arch_dir = crt_dir / arch
    if arch_dir.is_dir():
        for child in sorted(arch_dir.glob("Microsoft.VC*.CRT")):
            if child.is_dir():
                search_roots.insert(0, child)

    found: dict[str, Path] = {}
    for root in search_roots:
        for dll_name in CRT_DLLS:
            if dll_name in found:
                continue
            for cand in root.iterdir():
                if cand.is_file() and cand.name.lower() == dll_name:
                    found[dll_name] = cand
                    break

    for required in ("vcruntime140.dll", "msvcp140.dll"):
        if required not in found:
            raise RuntimeError(f"missing required MSVC redistributable DLL {required} under {crt_dir}")
    return [found[name] for name in CRT_DLLS if name in found]


def check_dumpbin_imports(stage_dir: Path, system_dir: Path | None = None) -> None:
    dumpbin = shutil.which("dumpbin")
    if not dumpbin:
        raise RuntimeError("dumpbin not found on PATH (run inside MSVC developer environment)")
    sys_dir = system_dir or (Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32")
    own = [p for p in sorted(stage_dir.rglob("*")) if p.relative_to(stage_dir).parts[0] != GIT_FOLDER]
    present = {p.name.lower() for p in own if p.is_file()}
    problems: list[str] = []
    for binary in own:
        if not binary.is_file() or binary.suffix.lower() not in (".exe", ".dll"):
            continue
        proc = subprocess.run([dumpbin, "/nologo", "/dependents", str(binary)], capture_output=True, text=True)
        if proc.returncode != 0:
            problems.append(f"dumpbin failed on {binary.name}: {proc.stderr.strip()}")
            continue
        for dll in sorted(set(DLL_RE.findall(proc.stdout))):
            lower = dll.lower()
            if lower in present or lower.startswith(("api-ms-win-", "ext-ms-win-")):
                continue
            if re.match(r"^(msvcp|vcruntime|concrt|vccorlib)[0-9]", lower):
                problems.append(f"{binary.name} imports {dll}, which is missing from the payload")
            elif not (sys_dir / dll).is_file():
                problems.append(f"{binary.name} imports {dll}, which is neither in the payload nor in {sys_dir}")
    if problems:
        raise RuntimeError("unresolved Windows DLL imports:\n  " + "\n  ".join(problems))


def stage_windows_payload(
    bin_dir: Path,
    out_dir: Path,
    language_data_dir: Path,
    rust_notices_dir: Path,
    symbols_out: Path | None = None,
    vcpkg_prefix: Path | None = None,
    crt_dir: Path | None = None,
    run_dumpbin: bool = True,
    repo_root: Path = ROOT,
    vsfiltermod: Path | None = None,
    git: Path | None = None,
    mkvtoolnix: Path | None = None,
    arch: str = "x64",
) -> list[str]:
    if out_dir.exists():
        shutil.rmtree(out_dir)
    out_dir.mkdir(parents=True)
    if symbols_out is not None:
        if symbols_out.exists():
            shutil.rmtree(symbols_out)
        symbols_out.mkdir(parents=True)

    for src_name, dst_name in BINARIES:
        src = bin_dir / src_name
        if not src.is_file():
            raise RuntimeError(f"missing Windows binary: {src}")
        dst = out_dir / dst_name
        shutil.copy2(src, dst)
        if symbols_out is not None:
            pdb = find_pdb_for_binary(bin_dir, src)
            shutil.copy2(dst, symbols_out / dst_name)
            shutil.copy2(pdb, symbols_out / Path(dst_name).with_suffix(".pdb").name)

    staging.stage_automation(bin_dir, repo_root, out_dir, ".dll")

    for dll in find_crt_dlls(crt_dir, arch=arch):
        shutil.copy2(dll, out_dir / dll.name.lower())

    if vsfiltermod is not None:
        library, staged = VSFILTERMOD_LIBRARY
        for src, dst in (
            (vsfiltermod / library, out_dir / staged),
            (vsfiltermod / "LICENSE", out_dir / "licenses" / "vsfiltermod" / "LICENSE"),
        ):
            if not src.is_file():
                raise RuntimeError(f"missing VSFilterMod file: {src}")
            staging.copy_file(src, dst)

    if git is not None:
        if not (git / "cmd/git.exe").is_file():
            raise RuntimeError(f"no Git in {git}")
        shutil.copytree(git, out_dir / GIT_FOLDER)

    if mkvtoolnix is not None:
        for needed in ("programs/mkvmerge.exe", "licenses/COPYING", "licenses/NOTICE.txt"):
            if not (mkvtoolnix / needed).is_file():
                raise RuntimeError(f"no {needed} in {mkvtoolnix}")
        shutil.copytree(mkvtoolnix / "programs", out_dir / MKVTOOLNIX_FOLDER)
        shutil.copytree(mkvtoolnix / "licenses", out_dir / "licenses" / MKVTOOLNIX_FOLDER)

    vcpkg_prefix = staging.find_vcpkg_prefix(vcpkg_prefix)
    staging.stage_licenses(repo_root, vcpkg_prefix, REQUIRED_VCPKG_LICENSES, out_dir)

    language_platform = "windows-arm64" if arch == "arm64" else "windows-x86_64"
    language_data.stage(language_platform, language_data_dir, vcpkg_prefix, out_dir)
    language_data.list_dictionaries(out_dir)
    notices.stage(rust_notices_dir, out_dir)

    for forbidden in RESERVED_PAYLOAD_NAMES:
        if (out_dir / forbidden).exists():
            raise RuntimeError(f"payload must not carry {forbidden}")
    pdbs = list(out_dir.rglob("*.pdb"))
    if pdbs:
        raise RuntimeError(f"payload carries PDB files: {[p.name for p in pdbs]}")

    if run_dumpbin:
        check_dumpbin_imports(out_dir)

    staging.write_file_list(out_dir)
    everything = sorted(p.relative_to(out_dir).as_posix() for p in out_dir.rglob("*") if p.is_file())
    (out_dir.parent / "payload-manifest.txt").write_text("\n".join(everything) + "\n", encoding="utf-8")
    return everything


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--symbols-out", type=Path, default=None)
    parser.add_argument("--vcpkg-prefix", type=Path, default=None)
    parser.add_argument("--crt-dir", type=Path, default=None)
    parser.add_argument("--arch", choices=("x64", "arm64"), default="x64")
    parser.add_argument("--skip-dumpbin", action="store_true")
    parser.add_argument(
        "--vsfiltermod", type=Path, default=None, help="directory from packaging/fetch-vsfiltermod.py"
    )
    parser.add_argument("--git", type=Path, required=True, help="directory from packaging/windows/fetch-git.py")
    parser.add_argument(
        "--mkvtoolnix", type=Path, required=True, help="directory from packaging/windows/fetch-mkvtoolnix.py"
    )
    parser.add_argument(
        "--language-data", type=Path, required=True, help="directory from packaging/language_data.py"
    )
    parser.add_argument("--rust-notices", type=Path, required=True, help="directory from packaging/notices.py")
    args = parser.parse_args(argv)
    files = stage_windows_payload(
        bin_dir=args.bin_dir.resolve(),
        out_dir=args.out.resolve(),
        language_data_dir=args.language_data.resolve(),
        rust_notices_dir=args.rust_notices.resolve(),
        symbols_out=args.symbols_out.resolve() if args.symbols_out else None,
        vcpkg_prefix=args.vcpkg_prefix.resolve() if args.vcpkg_prefix else None,
        crt_dir=args.crt_dir.resolve() if args.crt_dir else None,
        run_dumpbin=not args.skip_dumpbin,
        vsfiltermod=args.vsfiltermod.resolve() if args.vsfiltermod else None,
        git=args.git.resolve(),
        mkvtoolnix=args.mkvtoolnix.resolve(),
        arch=args.arch,
    )
    print(f"Windows payload: {len(files)} files in {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
