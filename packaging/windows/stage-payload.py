#!/usr/bin/env python3
"""Stage the Windows Cargo payload (HikariSub.exe + helper executables + Csri/ VSFilterMod + git/ + mkvtoolnix/ + language data + CRT +
licences) and PDB symbols."""
from __future__ import annotations

import argparse
import hashlib
import os
import re
import shutil
import struct
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "packaging"))
import language_data  # noqa: E402
import notices  # noqa: E402

REQUIRED_VCPKG_LICENSES = (
    *("hikari-ffms2", "ffmpeg", "zlib", "luajit", "hikari-cmath", "pcre2", "clipper2", "curl"),
    *("hunspell", "libass", "freetype", "fribidi", "harfbuzz", "libpng", "bzip2", "brotli"),
)
OPTIONAL_VCPKG_LICENSES = ("dav1d",)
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


def pe_pdb_name(data: bytes) -> str | None:
    if data[:2] != b"MZ" or len(data) < 0x40:
        return None
    (pe,) = struct.unpack_from("<I", data, 0x3C)
    if pe + 24 > len(data) or data[pe : pe + 4] != b"PE\0\0":
        return None
    (sections,) = struct.unpack_from("<H", data, pe + 6)
    (optional_size,) = struct.unpack_from("<H", data, pe + 20)
    optional = pe + 24
    (magic,) = struct.unpack_from("<H", data, optional)
    directories = optional + (112 if magic == 0x20B else 96)
    (count,) = struct.unpack_from("<I", data, directories - 4)
    if count <= 6:
        return None
    rva, size = struct.unpack_from("<II", data, directories + 6 * 8)
    if not rva or size < 28:
        return None
    table = optional + optional_size

    def file_offset(address: int) -> int | None:
        for i in range(sections):
            vsize, vaddr, rsize, rat = struct.unpack_from("<IIII", data, table + i * 40 + 8)
            if vaddr <= address < vaddr + max(vsize, rsize):
                return address - vaddr + rat
        return None

    at = file_offset(rva)
    if at is None:
        return None
    for entry in range(size // 28):
        kind, data_size, _, raw_at = struct.unpack_from("<IIII", data, at + entry * 28 + 12)
        if kind == 2 and data_size >= 24 and data[raw_at : raw_at + 4] == b"RSDS":
            raw_path = data[raw_at + 24 : raw_at + data_size].split(b"\0")[0]
            return raw_path.decode("utf-8", errors="replace").replace("\\", "/").rsplit("/", 1)[-1]
    return None


def find_pdb_for_binary(bin_dir: Path, src_exe: Path) -> Path:
    candidates: list[Path] = []
    rsds_name = pe_pdb_name(src_exe.read_bytes())
    if rsds_name:
        candidates.append(bin_dir / rsds_name)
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

    native_dir = bin_dir / "automation-native"
    if not native_dir.is_dir():
        raise RuntimeError(f"missing automation-native directory: {native_dir}")
    native_dll_count = 0
    for src in sorted(native_dir.rglob("*")):
        if src.is_symlink():
            raise RuntimeError(f"automation-native must not contain symlinks: {src}")
        if src.is_file():
            rel = src.relative_to(native_dir)
            dst = out_dir / "automation-native" / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(src, dst)
            if src.suffix.lower() == ".dll":
                native_dll_count += 1
    if native_dll_count == 0:
        raise RuntimeError(f"automation-native contains no .dll modules: {native_dir}")

    automation_dir = repo_root / "Automation" / "automation"
    if not automation_dir.is_dir():
        raise RuntimeError(f"missing bundled automation directory: {automation_dir}")
    automation_entries: list[tuple[str, str]] = []
    for src in sorted(automation_dir.rglob("*")):
        if src.is_symlink():
            raise RuntimeError(f"bundled automation must not contain symlinks: {src}")
        if src.is_file():
            rel = src.relative_to(repo_root)
            dst = out_dir / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(src, dst)
            digest = hashlib.sha256(src.read_bytes()).hexdigest()
            automation_entries.append((rel.as_posix(), digest))
    if not automation_entries:
        raise RuntimeError(f"bundled automation directory is empty: {automation_dir}")
    automation_entries.sort(key=lambda item: item[0])
    (out_dir / "bundled-files.sha256").write_text(
        "".join(f"{digest} {rel}\n" for rel, digest in automation_entries),
        encoding="utf-8",
        newline="\n",
    )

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
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(src, dst)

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

    license_file = repo_root / "LICENSE"
    if not license_file.is_file():
        raise RuntimeError(f"missing repo LICENSE: {license_file}")
    shutil.copy2(license_file, out_dir / "LICENSE")

    pkg_licenses = repo_root / "packaging" / "licenses"
    if pkg_licenses.is_dir():
        for src in sorted(pkg_licenses.rglob("*")):
            if src.is_file():
                rel = src.relative_to(pkg_licenses)
                dst = out_dir / "licenses" / rel
                dst.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(src, dst)

    if vcpkg_prefix is None:
        env_prefix = os.environ.get("HIKARI_VCPKG_INSTALLED", "").strip()
        if env_prefix:
            vcpkg_prefix = Path(env_prefix)
    if vcpkg_prefix is None or not vcpkg_prefix.is_dir():
        raise RuntimeError("vcpkg installed prefix is required (--vcpkg-prefix or HIKARI_VCPKG_INSTALLED)")

    language_platform = "windows-arm64" if arch == "arm64" else "windows-x86_64"
    language_data.stage(language_platform, language_data_dir, vcpkg_prefix, out_dir)
    language_data.list_dictionaries(out_dir)
    notices.stage(rust_notices_dir, out_dir)

    for pkg in REQUIRED_VCPKG_LICENSES:
        src = vcpkg_prefix / "share" / pkg / "copyright"
        if not src.is_file():
            raise RuntimeError(f"missing required vcpkg copyright: {src}")
        dst = out_dir / "licenses" / pkg / "LICENSE"
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dst)

    for pkg in OPTIONAL_VCPKG_LICENSES:
        src = vcpkg_prefix / "share" / pkg / "copyright"
        if src.is_file():
            dst = out_dir / "licenses" / pkg / "LICENSE"
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(src, dst)

    for forbidden in RESERVED_PAYLOAD_NAMES:
        if (out_dir / forbidden).exists():
            raise RuntimeError(f"payload must not carry {forbidden}")
    pdbs = list(out_dir.rglob("*.pdb"))
    if pdbs:
        raise RuntimeError(f"payload carries PDB files: {[p.name for p in pdbs]}")

    if run_dumpbin:
        check_dumpbin_imports(out_dir)

    bundled = sorted(
        p.relative_to(out_dir).as_posix()
        for p in out_dir.rglob("*")
        if p.is_file() and p.name != "bundled-files.txt"
    )
    (out_dir / "bundled-files.txt").write_text("\n".join(bundled) + "\n", encoding="utf-8")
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
