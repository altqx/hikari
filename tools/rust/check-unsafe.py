#!/usr/bin/env python3
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
FFI_CRATES = {"ffms2"}


def is_ffi_crate(name: str) -> bool:
    return name in FFI_CRATES or name.endswith("-sys")


def main() -> None:
    src_dir = ROOT / "src"
    problems: list[str] = []
    checked = 0
    for manifest in sorted(src_dir.glob("*/Cargo.toml")):
        crate = manifest.parent
        name = crate.name
        if is_ffi_crate(name):
            continue
        roots = [p for p in (crate / "src/lib.rs", crate / "src/main.rs") if p.exists()]
        if not roots:
            problems.append(f"{name} has no src/lib.rs or src/main.rs")
            continue
        for root in roots:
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
