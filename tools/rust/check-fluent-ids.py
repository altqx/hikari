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
POSITION_RES = [
    re.compile(r"\.(?:get|try_get|format|format_into)\(\s*" + LIT),
    re.compile(r"\b\w*ftl\w*\s*:\s*" + WRAP + LIT),
    re.compile(r"\b\w*ftl\w*\(\s*" + LIT),
    re.compile(r"\bMenuItem::(?:command|toggle|action)\(\s*" + LIT + r"\s*,\s*" + LIT),
    re.compile(r"\bMenuItem::submenu\(\s*" + LIT + r"\s*,\s*" + LIT),
    re.compile(r"\bMenuItem::label_only\(\s*" + LIT),
    re.compile(r"\bPanelDescriptor::\w+\(\s*" + LIT + r"\s*,\s*" + LIT),
]
LAST_GROUP_ONLY = {3, 4, 6}
TEMPLATE_RE = re.compile(r"\bformat!\(\s*" + LIT)
PLACEHOLDER_RE = re.compile(r"\{[^{}]*\}")
KEBAB_RE = re.compile(r"^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$")
NOT_FLUENT = {
    "problems-external": "ProblemMarker.fallback_text carries the linter's own message",
    "problems-qc-note": "ProblemMarker.fallback_text carries the note text",
    "automation-backup-{}": "backup folder name",
}
TEST_MOD_RE = re.compile(r"^#\[cfg\(test\)\]\s*\n\s*mod\b", re.M)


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
    match = TEST_MOD_RE.search(text)
    return text[: match.start()] if match else text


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


def template_regex(template: str) -> re.Pattern[str] | None:
    if "{" not in template or "{{" in template:
        return None
    pieces = PLACEHOLDER_RE.split(template)
    if not all(KEBAB_RE.match(p.strip("-")) or p.strip("-") == "" for p in pieces):
        return None
    return re.compile("^" + "[A-Za-z0-9_-]+".join(re.escape(p) for p in pieces) + "$")


def scan(root: Path):
    en_ids = load_ids(root / EN_DIR)
    prefixes = stems(root / EN_DIR)
    missing: dict[str, list[str]] = defaultdict(list)
    raw: dict[str, list[str]] = defaultdict(list)
    dead_templates: dict[str, list[str]] = defaultdict(list)
    refs = 0
    for path, rel in rust_files(root):
        text = production_source(path)
        for index, pattern in enumerate(POSITION_RES):
            for match in pattern.finditer(text):
                groups = match.groups()
                values = groups[-1:] if index in LAST_GROUP_ONLY else groups
                for value in values:
                    where = f"{rel}:{line_of(text, match.start())}"
                    if index == 0 and not value.startswith(tuple(prefixes)):
                        continue
                    if "{" in value:
                        continue
                    refs += 1
                    if value in en_ids or value in NOT_FLUENT:
                        continue
                    if value.startswith(tuple(prefixes)):
                        missing[value].append(where)
                    elif KEBAB_RE.match(value) and index != 0:
                        raw[value].append(where)
        for match in TEMPLATE_RE.finditer(text):
            template = match.group(1)
            if template in NOT_FLUENT or not template.startswith(tuple(prefixes)):
                continue
            regex = template_regex(template)
            if regex is None:
                continue
            refs += 1
            if not any(regex.match(i) for i in en_ids):
                dead_templates[template].append(f"{rel}:{line_of(text, match.start())}")
    return refs, missing, raw, dead_templates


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

    refs, missing, raw, dead = scan(root)
    report("missing from en", missing)
    report("non-Fluent ids in Fluent positions", raw)
    report("format! templates matching no en id", dead)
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

    failures = len(missing) + len(raw) + len(dead) + len(runtime_missing)
    if failures:
        return 1
    print(f"OK: {refs} Fluent references resolve in {EN_DIR}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
