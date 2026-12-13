#!/usr/bin/env python3
"""Verify `hikarisub` builds without any WebKitGTK/GTK/wry dependency when default features are off (AlmaLinux 9)."""
from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
FORBIDDEN_CRATES = ("wry", "webkit2gtk", "webkit2gtk-sys", "gtk", "gtk-sys", "hikari-webview-wry")
CRATE_RE = re.compile(
    r"\b(" + "|".join(re.escape(c) for c in FORBIDDEN_CRATES) + r")\s+v[0-9]"
)


def find_forbidden_crates(tree_output: str) -> list[str]:
    return sorted(set(CRATE_RE.findall(tree_output)))


def run_cargo_tree(args: list[str]) -> str:
    return subprocess.check_output(
        ["cargo", "tree", "--frozen", "--edges", "normal", *args],
        cwd=ROOT,
        text=True,
    )


def check_webview_trees(no_default_tree: str, default_tree: str) -> list[str]:
    problems: list[str] = []
    leaked = find_forbidden_crates(no_default_tree)
    if leaked:
        problems.append(
            "hikarisub (--no-default-features / AlmaLinux 9) must not depend on "
            f"WebKitGTK/GTK/wry crates: {', '.join(leaked)}"
        )
    if "hikari-webview-wry" not in find_forbidden_crates(default_tree):
        problems.append(
            "hikarisub (default features) did not include hikari-webview-wry (check is vacuous)"
        )
    return problems


def run_self_test() -> None:
    clean = "hikari-app v0.1.0\n└── hikari-webview-core v0.1.0\n"
    enabled = "hikari-app v0.1.0\n└── hikari-webview-wry v0.1.0\n    └── webkit2gtk v3.1.0\n"
    assert check_webview_trees(clean, enabled) == []
    assert check_webview_trees(enabled, enabled)
    assert check_webview_trees(clean, clean)
    print("check-webview-feature self-test passed")


def main() -> None:
    if len(sys.argv) == 2 and sys.argv[1] == "--self-test":
        run_self_test()
        return
    if len(sys.argv) != 1:
        sys.exit("usage: check-webview-feature.py [--self-test]")
    no_default_tree = run_cargo_tree(["-p", "hikari-app", "--no-default-features"])
    default_tree = run_cargo_tree(["-p", "hikari-app"])
    problems = check_webview_trees(no_default_tree, default_tree)
    if problems:
        sys.exit("\n".join(problems))
    print(
        "OK: hikarisub --no-default-features has zero wry/WebKitGTK/GTK dependencies; "
        "default build enables hikari-webview-wry"
    )


if __name__ == "__main__":
    main()
