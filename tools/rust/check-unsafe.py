#!/usr/bin/env python3
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
FFI_CRATES = {"ffms2", "hunspell", "libass", "luajit", "mecab", "os-hooks", "pcre2", "webview-wry"}


def is_ffi_crate(name: str) -> bool:
    return name in FFI_CRATES or name.endswith("-sys")


def crate_roots(crate: Path, manifest: Path) -> list[Path]:
    data = tomllib.loads(manifest.read_text(encoding="utf-8"))
    roots: set[Path] = set()

    lib = data.get("lib")
    if isinstance(lib, dict) and "path" in lib:
        roots.add(crate / lib["path"])
    elif (crate / "src/lib.rs").exists():
        roots.add(crate / "src/lib.rs")

    for bin_entry in data.get("bin", []):
        if isinstance(bin_entry, dict):
            if "path" in bin_entry:
                roots.add(crate / bin_entry["path"])
            elif "name" in bin_entry:
                for cand in (crate / "src/bin" / f"{bin_entry['name']}.rs", crate / "src/main.rs"):
                    if cand.exists():
                        roots.add(cand)
                        break

    pkg = data.get("package", {})
    if pkg.get("autobins", True):
        if (crate / "src/main.rs").exists():
            roots.add(crate / "src/main.rs")
        bin_dir = crate / "src/bin"
        if bin_dir.is_dir():
            for p in bin_dir.glob("*.rs"):
                roots.add(p)
            for p in bin_dir.glob("*/main.rs"):
                roots.add(p)

    return sorted(roots)


def main() -> None:
    src_dir = ROOT / "src"
    problems: list[str] = []
    checked = 0
    for manifest in sorted(src_dir.glob("*/Cargo.toml")):
        crate = manifest.parent
        name = crate.name
        if is_ffi_crate(name):
            continue
        roots = crate_roots(crate, manifest)
        if not roots:
            problems.append(f"{name} has no crate root targets")
            continue
        for root in roots:
            if not root.exists():
                problems.append(f"{name}: declared root {root.relative_to(ROOT)} does not exist")
                continue
            text = root.read_text(encoding="utf-8")
            if not re.search(r"^#!\[forbid\(unsafe_code\)\]$", text, re.M):
                problems.append(f"{name}: {root.relative_to(ROOT)} lacks #![forbid(unsafe_code)]")
            checked += 1
    if checked == 0:
        problems.append("no crate roots found under src/")
    if problems:
        sys.exit("\n".join(problems))
    print(f"{checked} crate roots forbid unsafe code")


if __name__ == "__main__":
    main()
