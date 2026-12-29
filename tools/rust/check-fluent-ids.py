#!/usr/bin/env python3
"""Report Fluent ids that Rust UI code references but the English catalog lacks (#2340)."""
from __future__ import annotations

import argparse
import re
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
EN_DIR = Path("i18n/locales/en")
LOCALES_DIR = Path("i18n/locales")
GETTEXT_FILE = "automation-gettext.ftl"

MESSAGE_RE = re.compile(r"^(-?[A-Za-z][A-Za-z0-9_-]*)\s*=", re.M)
LIT = r'"((?:[^"\\]|\\.)*)"'
WRAP = r"(?:[\w:]+(?:::<[^>]*>)?\(\s*)?"
FIRST_ARG = r"\(\s*"
SECOND_ARG = r"\([^,;]*,\s*"
GET_RE = re.compile(r"\.(?:get|try_get|format|format_into)" + FIRST_ARG + LIT)
I18N_RECEIVER_RE = re.compile(r"\b(?:i18n|I18n|I18nEntity|runtime)\b[^;{},=]*$")
POSITION_RES = [
    GET_RE,
    re.compile(r"\b\w*ftl\w*\s*:\s*" + WRAP + LIT),
    re.compile(r"\b\w*ftl\w*" + FIRST_ARG + LIT),
    re.compile(r"\b(?:MenuItem::label_only|FileFilter::new)" + FIRST_ARG + LIT),
    re.compile(r"\b(?:MenuItem::(?:command|toggle|action|submenu)|TopMenu::new|PanelDescriptor::\w+)" + SECOND_ARG + LIT),
]
NOT_FLUENT = {
    "problems-external": "ProblemMarker.fallback_text carries the linter's own message",
    "problems-qc-note": "ProblemMarker.fallback_text carries the note text",
}
TEST_MOD_RE = re.compile(r"^#\[cfg\(test\)\]\s*\nmod \w+(?:;|\s*\{.*?^\})", re.M | re.S)


def load_ids(directory: Path) -> set[str]:
    ids: set[str] = set()
    for path in sorted(directory.glob("*.ftl")):
        if path.name == GETTEXT_FILE:
            continue
        ids.update(MESSAGE_RE.findall(path.read_text(encoding="utf-8")))
    return ids


def stems(directory: Path) -> list[str]:
    return sorted(
        (p.stem + "-" for p in directory.glob("*.ftl") if p.name != GETTEXT_FILE),
        key=len,
        reverse=True,
    )


def production_source(path: Path) -> str:
    text = path.read_text(encoding="utf-8")
    return TEST_MOD_RE.sub(lambda match: "\n" * match.group().count("\n"), text)


def rust_files(root: Path):
    for path in sorted((root / "src").rglob("*.rs")):
        rel = path.relative_to(root)
        parts = rel.parts
        if "tests" in parts or "benches" in parts or "bin" in parts or path.name == "build.rs":
            continue
        if parts[1].endswith("-sys") or parts[1] in {"i18n", "ai-sidecar"}:
            continue
        yield path, rel


def line_of(text: str, offset: int) -> int:
    return text.count("\n", 0, offset) + 1


def is_i18n_receiver(text: str, dot: int) -> bool:
    return I18N_RECEIVER_RE.search(text, max(0, dot - 120), dot) is not None


def scan(root: Path):
    en_ids = load_ids(root / EN_DIR)
    prefixes = tuple(stems(root / EN_DIR))
    missing: dict[str, list[str]] = defaultdict(list)
    raw: dict[str, list[str]] = defaultdict(list)
    refs = 0
    for path, rel in rust_files(root):
        text = production_source(path)
        for pattern in POSITION_RES:
            for match in pattern.finditer(text):
                value = match[1]
                has_prefix = value.startswith(prefixes)
                if pattern is GET_RE and not has_prefix and not is_i18n_receiver(text, match.start()):
                    continue
                if not value or "{" in value:
                    continue
                refs += 1
                if value in en_ids or value in NOT_FLUENT:
                    continue
                where = f"{rel}:{line_of(text, match.start())}"
                (missing if has_prefix else raw)[value].append(where)
    return refs, missing, raw


def orphans(root: Path) -> dict[str, list[str]]:
    en_ids = load_ids(root / EN_DIR)
    result: dict[str, list[str]] = {}
    for locale in sorted((root / LOCALES_DIR).iterdir()):
        if locale.name == "en" or not locale.is_dir():
            continue
        extra = sorted(load_ids(locale) - en_ids)
        if extra:
            result[locale.name] = extra
    return result


def report(title: str, entries: dict[str, list[str]]) -> None:
    if not entries:
        return
    print(f"{title} ({len(entries)}):")
    for key in sorted(entries):
        sites = entries[key]
        more = f" (+{len(sites) - 1})" if len(sites) > 1 else ""
        print(f"  {key}  {sites[0]}{more}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument(
        "--runtime-log",
        type=Path,
        help="file of ids the app looked up but no catalog held (HIKARI_I18N_MISSING_LOG)",
    )
    args = parser.parse_args()
    root = args.root.resolve()

    refs, missing, raw = scan(root)
    report("missing from en", missing)
    report("non-Fluent ids in Fluent positions", raw)
    for locale, extra in orphans(root).items():
        print(f"{locale}: {len(extra)} ids not in en, e.g. {', '.join(extra[:5])}")

    runtime_missing: list[str] = []
    if args.runtime_log:
        seen = {l.strip() for l in args.runtime_log.read_text(encoding="utf-8").splitlines()}
        runtime_missing = sorted(s for s in seen if s)
        if runtime_missing:
            print(f"looked up at runtime but missing ({len(runtime_missing)}):")
            for key in runtime_missing:
                print(f"  {key}")

    failures = len(missing) + len(raw) + len(runtime_missing)
    if failures:
        return 1
    print(f"OK: {refs} Fluent references resolve in {EN_DIR}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
