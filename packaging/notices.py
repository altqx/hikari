#!/usr/bin/env python3
"""Licence notices of the third-party code built into the shipped programs.

Run, it writes the notices of the Rust crates linked into them, from Cargo.lock:

  python3 packaging/notices.py linux-x86_64|linux-aarch64|windows-x86_64|windows-arm64 <out folder>

Fails for a crate without a licence text; add its upstream text as packaging/rust-notices/<crate>.txt.
"""
from __future__ import annotations

import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
UPSTREAM_TEXTS = ROOT / "packaging" / "rust-notices"
THIRD_PARTY = "THIRD-PARTY.txt"
STANDARD_LIBRARY = "COPYRIGHT-library.html"
VENDORED_SOURCES = {
    "Thirdparty/DependencyControl/LICENSE": "dependency-control",
    "Thirdparty/ILL-clipper2/LICENSE": "ill-clipper2",
    "Thirdparty/SubInspector/COPYING": "subinspector",
    "Thirdparty/luabins/COPYRIGHT": "luabins",
}

HELPER_FEATURES = "hikari-ffms2/vcpkg,hikari-lua-helper/vcpkg"
HELPERS = ("hikari-ffms2", "hikari-plugin-host", "hikari-lua-helper")
BUILDS = {
    "linux-x86_64": (
        "x86_64-unknown-linux-gnu",
        (
            (("--no-default-features", "--features", "hikari-app/vcpkg"), ("hikari-app",)),
            (
                ("--features", f"{HELPER_FEATURES},hikari-webview-addon-cdylib-sys/wry"),
                (*HELPERS, "hikari-webview-addon-cdylib-sys"),
            ),
        ),
    ),
    "linux-aarch64": (
        "aarch64-unknown-linux-gnu",
        (
            (("--no-default-features", "--features", "hikari-app/vcpkg"), ("hikari-app",)),
            (
                ("--features", f"{HELPER_FEATURES},hikari-webview-addon-cdylib-sys/wry"),
                (*HELPERS, "hikari-webview-addon-cdylib-sys"),
            ),
        ),
    ),
    "windows-x86_64": (
        "x86_64-pc-windows-msvc",
        (
            (("--features", "hikari-app/vcpkg"), ("hikari-app",)),
            (("--features", HELPER_FEATURES), (*HELPERS, "hikari-os-hooks")),
        ),
    ),
    "windows-arm64": (
        "aarch64-pc-windows-msvc",
        (
            (("--features", "hikari-app/vcpkg"), ("hikari-app",)),
            (("--features", HELPER_FEATURES), (*HELPERS, "hikari-os-hooks")),
        ),
    ),
}

LICENCE_NAME = re.compile(r"(un)?licen[sc]e|copying|copyright|notice", re.IGNORECASE)
NOT_LINKED = {"benches", "examples", "fuzz", "target", "test", "tests"}
SOURCE_CODE = {".c", ".cc", ".cpp", ".h", ".js", ".py", ".rs", ".sh", ".toml", ".yml"}


def cargo(*args: str) -> str:
    return subprocess.run(
        ["cargo", *args], cwd=ROOT, check=True, stdout=subprocess.PIPE, encoding="utf-8"
    ).stdout


def reachable(tree: str, roots: tuple[str, ...]) -> set[tuple[str, str]]:
    needs: dict[tuple[str, str], set[tuple[str, str]]] = {}
    path: list[tuple[str, str]] = []
    for line in filter(None, tree.splitlines()):
        depth, name, version = re.match(r"(\d+)(\S+) v(\S+)", line).groups()
        path[int(depth) :] = [(name, version)]
        needs.setdefault(path[-1], set())
        if len(path) > 1:
            needs[path[-2]].add(path[-1])
    missing = set(roots) - {name for name, _ in needs}
    if missing:
        raise RuntimeError(f"not in the workspace: {', '.join(sorted(missing))}")
    waiting = [crate for crate in needs if crate[0] in roots]
    found: set[tuple[str, str]] = set()
    while waiting:
        crate = waiting.pop()
        if crate not in found:
            found.add(crate)
            waiting += needs[crate]
    return found


def linked_packages(platform: str) -> tuple[list[dict], list[dict]]:
    target, builds = BUILDS[platform]
    linked: set[tuple[str, str]] = set()
    for features, roots in builds:
        tree = cargo(
            "tree",
            "--locked",
            "--workspace",
            *features,
            "--target",
            target,
            "--edges",
            "normal,no-proc-macro",
            "--prefix",
            "depth",
            "--format",
            "{p}",
        )
        linked |= reachable(tree, roots)
    metadata = json.loads(
        cargo("metadata", "--locked", "--format-version", "1", "--all-features", "--filter-platform", target)
    )
    external = [p for p in metadata["packages"] if p["source"]]
    return [p for p in external if (p["name"], p["version"]) in linked], external


def own_texts(package: dict) -> list[str]:
    folder = Path(package["manifest_path"]).parent
    files = {
        path
        for path in folder.rglob("*")
        if LICENCE_NAME.match(path.name)
        and path.is_file()
        and path.suffix.lower() not in SOURCE_CODE
        and not NOT_LINKED.intersection(path.relative_to(folder).parts)
    }
    if package["license_file"]:
        files.add(folder / package["license_file"])
    return [path.read_text(encoding="utf-8", errors="replace") for path in sorted(files)]


def licence_texts(package: dict, external: list[dict], standard: Path) -> list[str]:
    texts = own_texts(package)
    if texts:
        return texts
    upstream = UPSTREAM_TEXTS / f"{package['name']}.txt"
    if upstream.is_file():
        return [upstream.read_text(encoding="utf-8")]
    for sibling in external:
        if (sibling["repository"], sibling["license"]) == (package["repository"], package["license"]):
            texts = own_texts(sibling)
            if texts:
                return texts
    licence = package["license"] or ""
    if "Apache-2.0" in licence and " AND " not in licence:
        names = ["Apache-2.0.txt"] + ["LLVM-exception.txt"] * ("LLVM-exception" in licence)
        return [(standard / name).read_text(encoding="utf-8") for name in names]
    raise RuntimeError(
        f"{package['name']} {package['version']} ({licence}) has no licence text; "
        f"add {upstream.relative_to(ROOT).as_posix()} from {package['repository']}"
    )


def tidy(text: str) -> str:
    return "\n".join(line.rstrip() for line in text.replace("\r\n", "\n").strip("\ufeff\n\r ").split("\n"))


def notices(packages: list[dict], external: list[dict], standard: Path) -> str:
    by_text: dict[str, tuple[str, list[str]]] = {}
    for package in sorted(packages, key=lambda p: (p["name"], p["version"])):
        line = f"{package['name']} {package['version']} ({package['license'] or 'see below'})"
        if package["repository"]:
            line += f" {package['repository']}"
        for text in dict.fromkeys(map(tidy, licence_texts(package, external, standard))):
            crates = by_text.setdefault(" ".join(text.split()), (text, []))[1]
            crates.append(line)
    rule = "=" * 80
    parts = [f"Rust crates linked into HikariSub: {len(packages)}\n"]
    for text, crates in sorted(by_text.values(), key=lambda item: item[1][0]):
        parts.append("\n".join([rule, *crates, "-" * 80, "", text, ""]))
    return "\n".join(parts)


def generate(platform: str, out: Path) -> int:
    sysroot = subprocess.run(
        ["rustc", "--print", "sysroot"], cwd=ROOT, check=True, stdout=subprocess.PIPE, encoding="utf-8"
    ).stdout.strip()
    toolchain = Path(sysroot) / "share" / "doc" / "rust"
    packages, external = linked_packages(platform)
    text = notices(packages, external, toolchain / "licenses")
    out.mkdir(parents=True, exist_ok=True)
    (out / THIRD_PARTY).write_text(text, encoding="utf-8", newline="\n")
    shutil.copyfile(toolchain / STANDARD_LIBRARY, out / STANDARD_LIBRARY)
    return len(packages)


def stage(rust_notices: Path, out_dir: Path) -> None:
    licences = out_dir / "licenses"
    copies = {ROOT / src: licences / name / "LICENSE" for src, name in VENDORED_SOURCES.items()}
    copies |= {rust_notices / name: licences / "rust" / name for name in (THIRD_PARTY, STANDARD_LIBRARY)}
    for src, dst in copies.items():
        if not src.is_file():
            raise RuntimeError(f"missing licence notice: {src}")
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, dst)
        dst.chmod(0o644)


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] not in BUILDS:
        sys.exit(__doc__)
    print(f"notices of {generate(sys.argv[1], Path(sys.argv[2]))} crates in {sys.argv[2]}")
