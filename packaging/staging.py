from __future__ import annotations

import os
import shutil
from pathlib import Path

from pinned import sha256

OPTIONAL_VCPKG_LICENSES = ("dav1d",)


def copy_file(src: Path, dst: Path, executable: bool = False) -> None:
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, dst)
    dst.chmod(0o755 if executable else 0o644)


def stage_automation(bin_dir: Path, repo_root: Path, out_dir: Path, module_suffix: str) -> None:
    native_dir = bin_dir / "automation-native"
    if not native_dir.is_dir():
        raise RuntimeError(f"missing automation-native directory: {native_dir}")
    has_module = False
    for src in sorted(native_dir.rglob("*")):
        if src.is_symlink():
            raise RuntimeError(f"automation-native must not contain symlinks: {src}")
        if src.is_file():
            copy_file(src, out_dir / "automation-native" / src.relative_to(native_dir))
            has_module |= src.suffix.lower() == module_suffix
    if not has_module:
        raise RuntimeError(f"automation-native contains no {module_suffix} modules: {native_dir}")

    automation_dir = repo_root / "Automation" / "automation"
    if not automation_dir.is_dir():
        raise RuntimeError(f"missing bundled automation directory: {automation_dir}")
    digests: dict[str, str] = {}
    for src in sorted(automation_dir.rglob("*")):
        if src.is_symlink():
            raise RuntimeError(f"bundled automation must not contain symlinks: {src}")
        if src.is_file():
            rel = src.relative_to(repo_root)
            copy_file(src, out_dir / rel)
            digests[rel.as_posix()] = sha256(src.read_bytes())
    if not digests:
        raise RuntimeError(f"bundled automation directory is empty: {automation_dir}")
    listing = out_dir / "bundled-files.sha256"
    listing.write_text(
        "".join(f"{digest} {rel}\n" for rel, digest in sorted(digests.items())), encoding="utf-8", newline="\n"
    )
    listing.chmod(0o644)


def find_vcpkg_prefix(vcpkg_prefix: Path | None) -> Path:
    if vcpkg_prefix is None:
        env_prefix = os.environ.get("HIKARI_VCPKG_INSTALLED", "").strip()
        if env_prefix:
            vcpkg_prefix = Path(env_prefix)
    if vcpkg_prefix is None or not vcpkg_prefix.is_dir():
        raise RuntimeError("vcpkg installed prefix is required (pass --vcpkg-prefix or set HIKARI_VCPKG_INSTALLED)")
    return vcpkg_prefix


def stage_licenses(repo_root: Path, vcpkg_prefix: Path, required_packages: tuple[str, ...], out_dir: Path) -> None:
    license_file = repo_root / "LICENSE"
    if not license_file.is_file():
        raise RuntimeError(f"missing repo LICENSE: {license_file}")
    copy_file(license_file, out_dir / "LICENSE")

    licenses = out_dir / "licenses"
    repo_licenses = repo_root / "packaging" / "licenses"
    for src in sorted(repo_licenses.rglob("*")):
        if src.is_file():
            copy_file(src, licenses / src.relative_to(repo_licenses))

    for package in (*required_packages, *OPTIONAL_VCPKG_LICENSES):
        src = vcpkg_prefix / "share" / package / "copyright"
        if src.is_file():
            copy_file(src, licenses / package / "LICENSE")
        elif package in required_packages:
            raise RuntimeError(f"missing required vcpkg copyright: {src}")


def write_file_list(out_dir: Path) -> list[str]:
    listing = out_dir / "bundled-files.txt"
    bundled = sorted(
        p.relative_to(out_dir).as_posix() for p in out_dir.rglob("*") if p.is_file() and p.name != listing.name
    )
    listing.write_text("\n".join(bundled) + "\n", encoding="utf-8")
    listing.chmod(0o644)
    return bundled
