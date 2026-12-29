#!/usr/bin/env python3
import hashlib
import os
import platform
import shutil
import stat
import sys
import tarfile
import time
import urllib.error
import urllib.request
import zipfile
from pathlib import Path

NEXTEST_VERSION = "0.9.152"
CARGO_DENY_VERSION = "0.22.2"
SCCACHE_VERSION = "0.23.0"

SPECS = {
    "windows": {
        "nextest": (
            f"https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-{NEXTEST_VERSION}/"
            f"cargo-nextest-{NEXTEST_VERSION}-x86_64-pc-windows-msvc.zip",
            f"cargo-nextest-{NEXTEST_VERSION}-x86_64-pc-windows-msvc.zip",
            "cc6bf4b6a7ac18e462cd6c9bae67e26921b888249c2988c6acabf3df387ed9d6",
            "cargo-nextest.exe",
            "233efae1b8ba015e52cb9972a77c5ad56ba8dc2b0c5673938491309ed792d9d7",
        ),
        "cargo-deny": (
            f"https://github.com/EmbarkStudios/cargo-deny/releases/download/{CARGO_DENY_VERSION}/"
            f"cargo-deny-{CARGO_DENY_VERSION}-x86_64-pc-windows-msvc.tar.gz",
            f"cargo-deny-{CARGO_DENY_VERSION}-x86_64-pc-windows-msvc.tar.gz",
            "da696b3647f5a661d599807cadb13ed120e56fb421ee3ef113082c274194572c",
            f"cargo-deny-{CARGO_DENY_VERSION}-x86_64-pc-windows-msvc/cargo-deny.exe",
            "5a13d3ac867264578357be5faf8f2ec83993bd31394456083500705ca8a49f16",
        ),
    },
    "linux": {
        "nextest": (
            f"https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-{NEXTEST_VERSION}/"
            f"cargo-nextest-{NEXTEST_VERSION}-x86_64-unknown-linux-musl.tar.gz",
            f"cargo-nextest-{NEXTEST_VERSION}-x86_64-unknown-linux-musl.tar.gz",
            "521c5f790ed07ee69d0a88403d9d86a8c8ab27977f12fc73f22aa4e7e14a0f71",
            "cargo-nextest",
            "48b24b85406132894d2fe89d25fd8397e92afe3027ded337ca99f09f92c783d5",
        ),
        "cargo-deny": (
            f"https://github.com/EmbarkStudios/cargo-deny/releases/download/{CARGO_DENY_VERSION}/"
            f"cargo-deny-{CARGO_DENY_VERSION}-x86_64-unknown-linux-musl.tar.gz",
            f"cargo-deny-{CARGO_DENY_VERSION}-x86_64-unknown-linux-musl.tar.gz",
            "9f831cfb5d03a5093c0810091a7bd3b5e4724a1288cbe5718d8ce8cef2590adf",
            f"cargo-deny-{CARGO_DENY_VERSION}-x86_64-unknown-linux-musl/cargo-deny",
            "da62dad53fba572b3757248afee158e1d9e235f87d4e4956bf6d197ee9d6abc2",
        ),
    },
}

SCCACHE_SHA256 = {
    "x86_64-pc-windows-msvc": (
        "7c206a459043cedd80071427ab405001db4dc839fef9eb39989f24246d3d201e",
        "efc8bad318b14a0febcc7f37ee7f3885bf12a38e3f79cf73ea1f8469c1da7199",
    ),
    "aarch64-pc-windows-msvc": (
        "5164ab83df4848a9654d41f68aaedfcbbe9791a13332fcd7379f784ceeace4fc",
        "a4865b1931a7704f5f244a0ed9e0c6cc9185e21071504bc7d8b3f3dee4f8dd7a",
    ),
    "x86_64-unknown-linux-musl": (
        "14a7dbbc66390341a5107c442d01e2c79b384d9730eaa5e480c7fbb75133fecb",
        "6c3cd5513749fdeb4f53ccf5ac77aba3a4664388cd78807efbf65d9a9d239b28",
    ),
    "aarch64-unknown-linux-musl": (
        "1fbb6f1e11cd2ffff123b448c45d4b436f79f308a7134a9f1bfb3f1138109007",
        "3d1332a811c82c7ec5a9007e511332e75a49b5c14094557631f7db161e76ba0a",
    ),
}


def sccache_spec(target: str) -> tuple[str, str, str, str, str]:
    archive_sha, bin_sha = SCCACHE_SHA256[target]
    archive_suffix, exe_suffix = (".zip", ".exe") if "windows" in target else (".tar.gz", "")
    stem = f"sccache-v{SCCACHE_VERSION}-{target}"
    archive = stem + archive_suffix
    url = f"https://github.com/mozilla/sccache/releases/download/v{SCCACHE_VERSION}/{archive}"
    return url, archive, archive_sha, f"{stem}/sccache{exe_suffix}", bin_sha


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def download(url: str, archive: Path) -> None:
    attempts = 5
    for attempt in range(1, attempts + 1):
        try:
            urllib.request.urlretrieve(url, archive)
            return
        except OSError as error:
            archive.unlink(missing_ok=True)
            gone = isinstance(error, urllib.error.HTTPError) and error.code < 500 and error.code != 429
            if gone or attempt == attempts:
                raise
            print(f"{url}: {error}, trying again", file=sys.stderr)
            time.sleep(5 * attempt)


def fetch_one(downloads: Path, spec: tuple[str, str, str, str, str], is_win: bool) -> Path:
    url, archive_name, archive_sha, member, bin_sha = spec
    downloads.mkdir(parents=True, exist_ok=True)
    archive = downloads / archive_name
    if archive.exists() and sha256_file(archive) != archive_sha:
        archive.unlink()
    if not archive.exists():
        download(url, archive)
        if sha256_file(archive) != archive_sha:
            archive.unlink()
            sys.exit(f"SHA-256 mismatch for {archive_name}")
    stem = archive_name.removesuffix(".tar.gz").removesuffix(".zip")
    dest = downloads / stem
    binary = dest / member
    if not binary.exists() or sha256_file(binary) != bin_sha:
        if dest.exists():
            shutil.rmtree(dest)
        dest.mkdir(parents=True, exist_ok=True)
        if archive_name.endswith(".zip"):
            with zipfile.ZipFile(archive) as z:
                z.extract(member, dest)
        else:
            with tarfile.open(archive, "r:gz") as t:
                t.extract(member, dest, filter="data")
        if sha256_file(binary) != bin_sha:
            sys.exit(f"SHA-256 mismatch for {binary}")
        if not is_win:
            binary.chmod(binary.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return binary


def main() -> None:
    if len(sys.argv) not in (2, 3):
        sys.exit("usage: fetch-tools.py <downloads-dir> [<sccache-target>]")
    is_win = os.name == "nt"
    downloads = Path(sys.argv[1])
    if len(sys.argv) == 3:
        print(fetch_one(downloads, sccache_spec(sys.argv[2]), is_win))
        return
    arch = platform.machine().lower()
    if arch not in ("x86_64", "amd64"):
        sys.exit(f"pinned cargo-nextest, cargo-deny and sccache are x86_64 only, not {arch}")
    os_key = "windows" if is_win else "linux"
    nextest = fetch_one(downloads, SPECS[os_key]["nextest"], is_win)
    deny = fetch_one(downloads, SPECS[os_key]["cargo-deny"], is_win)
    sccache_target = "x86_64-pc-windows-msvc" if is_win else "x86_64-unknown-linux-musl"
    sccache = fetch_one(downloads, sccache_spec(sccache_target), is_win)
    print(nextest)
    print(deny)
    print(sccache)


if __name__ == "__main__":
    main()
