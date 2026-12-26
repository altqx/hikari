#!/usr/bin/env python3
"""Fetch the MinGit and git-lfs pinned in packaging/windows/git.lock and unpack them as one Git.

    packaging/windows/fetch-git.py <out-dir> [--arch x64|arm64] [--cache <dir>]

Git Credential Manager stays out: HikariSub answers sign-ins itself, and the manager is 20 MB of the download.
"""
from __future__ import annotations

import argparse
import io
import re
import shutil
import sys
import zipfile
from pathlib import Path, PurePosixPath

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from pinned import download, members  # noqa: E402

LOCK = HERE / "git.lock"
ARCH_LAYOUT = {
    "x64": ("mingit", "git-lfs", "ucrt64/bin", "ucrt64/share/licenses"),
    "arm64": ("mingit-arm64", "git-lfs-arm64", "clangarm64/bin", "clangarm64/share/licenses"),
}
CREDENTIAL_MANAGER = (
    "git-credential-manager",
    "av_libglesv2.dll",
    "libharfbuzzsharp.dll",
    "libskiasharp.dll",
    "msalruntime.dll",
)
CREDENTIAL_SETTING = re.compile(r"^\[credential\]\n\s*helper = manager\n", re.MULTILINE)
SOURCES = """Git in this folder is Git for Windows {git} (MinGit) without Git Credential Manager, and Git LFS {lfs}.

Git and most programs beside it are under the GNU GPL, Git itself under version 2; LICENSE.txt
and {licenses} hold the licences. The complete source code is at:

  https://github.com/git-for-windows/git/tree/v{git}
  https://github.com/git-for-windows/build-extra
  https://github.com/git-for-windows/MINGW-packages
  https://github.com/git-for-windows/MSYS2-packages
  https://repo.msys2.org/mingw/sources/ and https://repo.msys2.org/msys/sources/
  https://github.com/git-lfs/git-lfs/tree/v{lfs}

etc/package-versions.txt names the version of each part.
"""


def read_lock(lock: Path = LOCK) -> dict[str, tuple[str, str, str]]:
    rows = [line.split() for line in lock.read_text(encoding="utf-8").splitlines() if not line.startswith("#")]
    return {name: (version, digest, url) for name, version, digest, url in filter(None, rows)}


def is_credential_manager(name: str) -> bool:
    return any(part.lower().startswith(CREDENTIAL_MANAGER) for part in PurePosixPath(name).parts)


def unpack_mingit(archive: bytes, out_dir: Path) -> None:
    with zipfile.ZipFile(io.BytesIO(archive)) as z:
        for info in z.infolist():
            path = PurePosixPath(info.filename)
            if info.is_dir() or is_credential_manager(info.filename):
                continue
            if path.is_absolute() or ".." in path.parts or "\\" in info.filename or ":" in info.filename:
                raise RuntimeError(f"MinGit holds a path outside its folder: {info.filename}")
            target = out_dir / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(z.read(info))
    settings = out_dir / "etc/gitconfig"
    text, removed = CREDENTIAL_SETTING.subn("", settings.read_text(encoding="utf-8"))
    if removed != 1:
        raise RuntimeError("MinGit's etc/gitconfig no longer names the credential manager as expected")
    settings.write_text(text, encoding="utf-8", newline="\n")


def fetch(out_dir: Path, cache: Path, lock: Path = LOCK, arch: str = "x64") -> Path:
    if arch not in ARCH_LAYOUT:
        raise RuntimeError(f"unsupported Windows Git architecture: {arch}")
    mingit_key, lfs_key, programs, licenses = ARCH_LAYOUT[arch]
    pinned = read_lock(lock)
    (git, git_digest, git_url), (lfs, lfs_digest, lfs_url) = pinned[mingit_key], pinned[lfs_key]
    mingit = download(git_url, git_digest, cache)
    git_lfs = members(download(lfs_url, lfs_digest, cache), lfs_url, ("git-lfs.exe",))
    if out_dir.exists():
        shutil.rmtree(out_dir)
    unpack_mingit(mingit, out_dir)
    (out_dir / programs / "git-lfs.exe").write_bytes(git_lfs["git-lfs.exe"])
    lfs_license = out_dir / licenses / "git-lfs"
    lfs_license.mkdir(parents=True)
    shutil.copy2(HERE / "git-lfs/LICENSE.md", lfs_license)
    sources = SOURCES.format(git=git, lfs=lfs, licenses=licenses)
    (out_dir / "SOURCES.txt").write_text(sources, encoding="utf-8", newline="\n")
    for needed in ("cmd/git.exe", f"{programs}/git.exe", f"{programs}/git-remote-https.exe", "LICENSE.txt"):
        if not (out_dir / needed).is_file():
            raise RuntimeError(f"MinGit lacks {needed}")
    return out_dir


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("out_dir", type=Path)
    parser.add_argument("--arch", choices=sorted(ARCH_LAYOUT), default="x64")
    parser.add_argument("--cache", type=Path, default=Path("out/git-cache"))
    args = parser.parse_args(argv)
    print(fetch(args.out_dir.resolve(), args.cache.resolve(), arch=args.arch))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
