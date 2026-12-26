#!/usr/bin/env python3
"""Provision pinned vcpkg from tools/sdk/vcpkg.lock.json and install kept ports."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import re
import stat
import subprocess
import sys
import time
import urllib.error
import urllib.request
from collections.abc import Mapping
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
LOCK_FILE = ROOT / "tools/sdk/vcpkg.lock.json"
MANIFEST_FILE = ROOT / "vcpkg.json"
ASSET_SCRIPT = ROOT / "tools/sdk/asset-source.py"

LIBASS_FORK_MACROS = (
    "LIBASS_HAS_TRACK_EVENTS_MODIFIED",
    "LIBASS_HAS_FRAME_ATLAS",
    "LIBASS_HAS_FRAME_DISPATCH",
    "LIBASS_HAS_FONT_DIAGNOSTICS",
)

EXPECTED_HEADERS = (
    "ffms.h",
    "ass/ass.h",
    "mecab.h",
    "hikari-cmath.h",
    "pcre2.h",
    "clipper2/clipper.h",
    "hunspell/hunspell.h",
    "soundtouch/SoundTouch.h",
)

EXPECTED_LIBS: dict[str, dict[str, tuple[str, ...]]] = {
    "linux": {
        "hikari-ffms2": ("libhikari-ffms2.a",),
        "avcodec": ("libavcodec.a",),
        "avformat": ("libavformat.a",),
        "avutil": ("libavutil.a",),
        "swresample": ("libswresample.a",),
        "swscale": ("libswscale.a",),
        "libass": ("libass.a",),
        "libva": ("libva.a",),
        "luajit": ("libluajit-5.1.a", "libluajit*.a"),
        "hikari-cmath": ("libhikari-cmath.a",),
        "hunspell": ("libhunspell-*.a", "libhunspell.a"),
        "clipper2": ("libClipper2.a",),
        "mecab": ("libmecab.a",),
        "pcre2": ("libpcre2-8.a",),
        "soundtouch": ("libSoundTouch.a",),
    },
    "windows": {
        "hikari-ffms2": ("hikari-ffms2.lib",),
        "avcodec": ("avcodec.lib",),
        "avformat": ("avformat.lib",),
        "avutil": ("avutil.lib",),
        "swresample": ("swresample.lib",),
        "swscale": ("swscale.lib",),
        "libass": ("ass.lib", "libass.lib"),
        "luajit": ("lua51.lib", "luajit*.lib"),
        "hikari-cmath": ("hikari-cmath.lib",),
        "hunspell": ("hunspell*.lib", "libhunspell*.lib"),
        "clipper2": ("Clipper2.lib",),
        "mecab": ("mecab.lib",),
        "pcre2": ("pcre2-8-static.lib", "pcre2-8.lib"),
        "soundtouch": ("SoundTouch.lib",),
    },
}


EXPECTED_TOOLS: dict[str, tuple[str, ...]] = {
    "linux": ("tools/ffmpeg/ffmpeg", "tools/ffmpeg/ffprobe"),
    "windows": ("tools/ffmpeg/ffmpeg.exe", "tools/ffmpeg/ffprobe.exe"),
}


def detect_platform() -> str:
    sys_name = platform.system().lower()
    if sys_name == "windows":
        return "windows"
    if sys_name == "linux":
        return "linux"
    raise RuntimeError(f"Unsupported host platform for vcpkg SDK: {platform.system()}")


def detect_arch() -> str:
    machine = platform.machine().lower()
    if machine in ("x86_64", "amd64"):
        return "x64"
    if machine in ("aarch64", "arm64"):
        return "arm64"
    raise RuntimeError(f"Unsupported host architecture for vcpkg SDK: {platform.machine()}")


def default_triplet(host_platform: str, host_arch: str = "x64") -> str:
    if host_arch not in ("x64", "arm64"):
        raise RuntimeError(f"No default triplet for architecture {host_arch}")
    if host_platform == "windows":
        return f"{host_arch}-hikari-windows-release"
    if host_platform == "linux":
        return f"{host_arch}-hikari-linux-release"
    raise RuntimeError(f"No default triplet for platform {host_platform}")


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest().lower()


def git_cmd(repo: Path, args: list[str]) -> list[str]:
    safe_dir = repo.resolve().as_posix()
    return [
        "git",
        "-c",
        "credential.helper=",
        "-c",
        f"safe.directory={safe_dir}",
        "-C",
        str(repo),
        *args,
    ]


def git_safe_env(base_env: Mapping[str, str], repo: Path) -> dict[str, str]:
    env = dict(base_env)
    count = int(env.get("GIT_CONFIG_COUNT") or "0")
    env[f"GIT_CONFIG_KEY_{count}"] = "safe.directory"
    env[f"GIT_CONFIG_VALUE_{count}"] = repo.resolve().as_posix()
    env["GIT_CONFIG_COUNT"] = str(count + 1)
    return env


def run_git(repo: Path, args: list[str], capture: bool = False) -> str:
    cmd = git_cmd(repo, args)
    res = subprocess.run(cmd, text=True, capture_output=True)
    if res.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)} failed ({res.returncode}): {res.stderr.strip()}")
    return res.stdout.strip() if capture else ""


def find_override_tree(vcpkg_root: Path, name: str, version: str, port_version: int) -> str:
    db_path = vcpkg_root / "versions" / f"{name[0]}-" / f"{name}.json"
    if not db_path.exists():
        raise RuntimeError(f"vcpkg override version db missing: {db_path}")
    db = json.loads(db_path.read_text(encoding="utf-8"))
    for entry in db.get("versions", []):
        entry_ver = entry.get("version") or entry.get("version-string") or entry.get("version-semver") or entry.get("version-date")
        entry_pv = int(entry.get("port-version", 0))
        if entry_ver == version and entry_pv == port_version:
            tree = entry.get("git-tree", "")
            if tree:
                return tree
    raise RuntimeError(f"vcpkg override {name} {version}#{port_version} not found in locked registry")


def prefetch_overrides(vcpkg_root: Path, manifest_path: Path, scratch_dir: Path) -> None:
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    overrides = manifest.get("overrides", [])
    if not overrides:
        return
    tar_path = scratch_dir / "vcpkg-prefetch.tar"
    for item in overrides:
        name = item["name"]
        version = item["version"]
        port_version = int(item.get("port-version", 0))
        tree = find_override_tree(vcpkg_root, name, version, port_version)
        last_err = ""
        for attempt in range(1, 5):
            res = subprocess.run(
                git_cmd(vcpkg_root, ["archive", "--format=tar", "-o", str(tar_path), tree]),
                text=True,
                capture_output=True,
            )
            if res.returncode == 0:
                last_err = ""
                break
            last_err = res.stderr.strip()
            if attempt < 4:
                time.sleep(attempt * 15)
        tar_path.unlink(missing_ok=True)
        if last_err:
            raise RuntimeError(f"Fetching {name} {version}#{port_version} port tree failed: {last_err}")


def download_vcpkg_tool(tool_path: Path, url: str, expected_sha256: str, expected_bytes: int) -> None:
    part = tool_path.with_name(tool_path.name + ".part")
    pauses = (0, 5, 20)
    errors: list[str] = []
    for attempt, pause in enumerate(pauses, start=1):
        if pause:
            time.sleep(pause)
        part.unlink(missing_ok=True)
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "hikari-vcpkg-provision"})
            with urllib.request.urlopen(req, timeout=300) as resp, part.open("wb") as out:
                while True:
                    chunk = resp.read(1 << 20)
                    if not chunk:
                        break
                    out.write(chunk)
        except (urllib.error.URLError, TimeoutError, OSError) as exc:
            errors.append(f"{attempt}. {url}: {exc}")
            continue
        actual_sha = sha256_file(part)
        actual_bytes = part.stat().st_size
        if actual_sha != expected_sha256.lower():
            errors.append(f"{attempt}. {url}: SHA256 {actual_sha} != {expected_sha256}")
            continue
        if actual_bytes != expected_bytes:
            errors.append(f"{attempt}. {url}: size {actual_bytes} != {expected_bytes}")
            continue
        os.replace(part, tool_path)
        return
    part.unlink(missing_ok=True)
    raise RuntimeError("Official vcpkg tool acquisition failed:\n  " + "\n  ".join(errors))


def tool_lock_key(host_platform: str, host_arch: str = "x64") -> str:
    return f"{host_platform}-arm64" if host_arch == "arm64" else host_platform


def provision_vcpkg_checkout(
    sdk_dir: Path, host_platform: str, lock: dict, host_arch: str = "x64"
) -> tuple[Path, Path]:
    repo = lock["repository"]
    commit = lock["commit"]
    tree = lock["tree"]
    release = lock["tool_release"]
    tool_info = lock["tools"][tool_lock_key(host_platform, host_arch)]

    vcpkg_root = sdk_dir / "vcpkg"
    if not (vcpkg_root / ".git").exists():
        vcpkg_root.mkdir(parents=True, exist_ok=True)
        run_git(vcpkg_root, ["init", "-q"])
        run_git(vcpkg_root, ["remote", "add", "origin", repo])
        run_git(vcpkg_root, ["config", "remote.origin.promisor", "true"])
        run_git(vcpkg_root, ["config", "remote.origin.partialclonefilter", "blob:none"])
        run_git(vcpkg_root, ["fetch", "-q", "--filter=blob:none", "--no-tags", "origin", commit])
        run_git(vcpkg_root, ["checkout", "-q", "--detach", commit])

    head = run_git(vcpkg_root, ["rev-parse", "HEAD"], capture=True)
    head_tree = run_git(vcpkg_root, ["rev-parse", "HEAD^{tree}"], capture=True)
    dirty = run_git(vcpkg_root, ["status", "--porcelain", "--untracked-files=no"], capture=True)
    if head != commit or head_tree != tree or dirty != "":
        raise RuntimeError(
            f"vcpkg checkout at {vcpkg_root} is not the locked, clean {commit}; remove it to re-provision"
        )

    prefetch_overrides(vcpkg_root, MANIFEST_FILE, sdk_dir)

    metadata = (vcpkg_root / "scripts/vcpkg-tool-metadata.txt").read_text(encoding="utf-8")
    if not re.search(rf"^VCPKG_TOOL_RELEASE_TAG={re.escape(release)}\r?$", metadata, re.M):
        raise RuntimeError(f"vcpkg registry expects a different tool release than locked {release}")

    tool_name = "vcpkg.exe" if host_platform == "windows" else "vcpkg"
    tool_path = vcpkg_root / tool_name
    need_download = True
    if tool_path.exists():
        if (
            sha256_file(tool_path) == tool_info["sha256"].lower()
            and tool_path.stat().st_size == int(tool_info["bytes"])
        ):
            need_download = False
        else:
            tool_path.unlink()

    if need_download:
        url = f"https://github.com/microsoft/vcpkg-tool/releases/download/{release}/{tool_info['asset']}"
        download_vcpkg_tool(tool_path, url, tool_info["sha256"], int(tool_info["bytes"]))

    if host_platform != "windows":
        tool_path.chmod(tool_path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)

    return vcpkg_root, tool_path


def asset_sources_env(existing: str | None, python_exe: str, asset_script: Path) -> str:
    py = python_exe.replace("\\", "/")
    script = str(asset_script).replace("\\", "/")
    mirrors = f'x-script,"{py}" "{script}" {{url}} {{sha512}} {{dst}}'
    if existing:
        return f"{existing};{mirrors}"
    return mirrors


def verify_installed_prefix(prefix: Path, host_platform: str) -> None:
    include_dir = prefix / "include"
    lib_dir = prefix / "lib"
    missing: list[str] = []

    for header in EXPECTED_HEADERS:
        if not (include_dir / header).is_file():
            missing.append(f"header {header}")

    ass_h = include_dir / "ass/ass.h"
    if ass_h.is_file():
        ass_text = ass_h.read_text(encoding="utf-8", errors="ignore")
        for macro in LIBASS_FORK_MACROS:
            if macro not in ass_text:
                missing.append(f"libass fork macro {macro} in ass/ass.h")

    for label, patterns in EXPECTED_LIBS[host_platform].items():
        if not any(any(lib_dir.glob(pat)) for pat in patterns):
            missing.append(f"library {label} (expected one of {', '.join(patterns)})")

    for rel in EXPECTED_TOOLS[host_platform]:
        if not (prefix / rel).is_file():
            missing.append(f"tool {rel}")

    if missing:
        raise RuntimeError(
            f"Installed vcpkg prefix {prefix} is incomplete:\n  " + "\n  ".join(missing)
        )


def vcpkg_work_dirs(sdk_dir: Path) -> tuple[Path, Path, Path]:
    work = sdk_dir / "vcpkg-work"
    return work / "downloads", work / "buildtrees", work / "packages"


def install_manifest(
    sdk_dir: Path,
    vcpkg_root: Path,
    tool_path: Path,
    installed_dir: Path,
    binary_cache: Path,
    triplet: str,
    host_platform: str,
) -> Path:
    binary_cache.mkdir(parents=True, exist_ok=True)
    installed_dir.mkdir(parents=True, exist_ok=True)
    downloads_dir, buildtrees_dir, packages_dir = vcpkg_work_dirs(sdk_dir)
    for d in (downloads_dir, buildtrees_dir, packages_dir):
        d.mkdir(parents=True, exist_ok=True)

    env = git_safe_env(os.environ, vcpkg_root)
    env["VCPKG_ROOT"] = str(vcpkg_root)
    env["VCPKG_DOWNLOADS"] = str(downloads_dir)
    env["VCPKG_DEFAULT_BINARY_CACHE"] = str(binary_cache)
    env["VCPKG_DISABLE_METRICS"] = "1"
    env["X_VCPKG_ASSET_SOURCES"] = asset_sources_env(
        env.get("X_VCPKG_ASSET_SOURCES"), sys.executable, ASSET_SCRIPT
    )

    cmd = [
        str(tool_path),
        "install",
        f"--triplet={triplet}",
        f"--x-manifest-root={ROOT}",
        f"--x-install-root={installed_dir}",
        f"--x-buildtrees-root={buildtrees_dir}",
        f"--x-packages-root={packages_dir}",
        f"--overlay-ports={ROOT / 'ports'}",
        f"--overlay-triplets={ROOT / 'triplets'}",
        "--no-print-usage",
    ]
    print("+", " ".join(cmd), flush=True)
    res = subprocess.run(cmd, cwd=ROOT, env=env)
    if res.returncode != 0:
        raise RuntimeError(f"vcpkg install failed with exit code {res.returncode}")

    prefix = installed_dir / triplet
    verify_installed_prefix(prefix, host_platform)
    return prefix


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sdk-dir", type=Path, required=True, help="Directory holding vcpkg/ and default caches.")
    parser.add_argument("--installed-dir", type=Path, default=None, help="Directory for vcpkg install output.")
    parser.add_argument("--binary-cache", type=Path, default=None, help="Directory for VCPKG_DEFAULT_BINARY_CACHE.")
    parser.add_argument("--triplet", default=None, help="vcpkg triplet (defaults to host release triplet).")
    parser.add_argument("--install", action="store_true", help="Run vcpkg install for the repo manifest.")
    parser.add_argument("--github-env", type=Path, default=None, help="Append HIKARI_VCPKG_INSTALLED to this file.")
    args = parser.parse_args(argv)

    host_platform = detect_platform()
    host_arch = detect_arch()
    triplet = args.triplet or default_triplet(host_platform, host_arch)
    sdk_dir = args.sdk_dir.resolve()
    sdk_dir.mkdir(parents=True, exist_ok=True)
    installed_dir = (args.installed_dir or (sdk_dir / "vcpkg-installed")).resolve()
    binary_cache = (args.binary_cache or (sdk_dir / "vcpkg-archives")).resolve()

    lock = json.loads(LOCK_FILE.read_text(encoding="utf-8"))
    vcpkg_root, tool_path = provision_vcpkg_checkout(sdk_dir, host_platform, lock, host_arch)
    print(f"vcpkg ready: {tool_path}")

    if args.install:
        prefix = install_manifest(sdk_dir, vcpkg_root, tool_path, installed_dir, binary_cache, triplet, host_platform)
        print(f"HIKARI_VCPKG_INSTALLED={prefix}")
        if args.github_env:
            with args.github_env.open("a", encoding="utf-8") as f:
                f.write(f"HIKARI_VCPKG_INSTALLED={prefix}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
