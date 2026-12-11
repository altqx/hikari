#!/usr/bin/env python3
"""Verify altqx/gpui's `headless` renderer feature stays out of `hikarisub` and on in `hikari-test-support`."""
from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
HEADLESS_CRATES = ("gpui_renderer_wgpu", "gpui_renderer_d3d11")
FEATURE_RE = re.compile(r"\b(gpui_renderer_(?:wgpu|d3d11))\s+feature\s+\"headless\"")


def find_headless_features(tree_output: str) -> list[str]:
    return sorted(set(FEATURE_RE.findall(tree_output)))


def run_cargo_tree(args: list[str]) -> str:
    return subprocess.check_output(
        ["cargo", "tree", "--frozen", "--edges", "normal", "-e", "features", *args],
        cwd=ROOT,
        text=True,
    )


def check_trees(app_tree: str, test_support_tree: str) -> list[str]:
    problems: list[str] = []
    leaked = find_headless_features(app_tree)
    if leaked:
        problems.append(
            f"hikarisub normal dependency graph must not enable `headless` feature: {', '.join(leaked)}"
        )
    enabled = find_headless_features(test_support_tree)
    if not enabled:
        problems.append(
            "hikari-test-support did not enable `headless` on any GPUI renderer crate (check is vacuous)"
        )
    return problems


def run_self_test() -> None:
    clean_app = "hikari-app v0.1.0\n└── gpui_renderer_wgpu feature \"default\"\n"
    leaked_app = "hikari-app v0.1.0\n└── gpui_renderer_wgpu feature \"headless\"\n"
    good_ts = "hikari-test-support v0.1.0\n└── gpui_renderer_wgpu feature \"headless\"\n"
    empty_ts = "hikari-test-support v0.1.0\n└── gpui feature \"default\"\n"

    assert check_trees(clean_app, good_ts) == []
    assert check_trees(leaked_app, good_ts)
    assert check_trees(clean_app, empty_ts)
    print("check-headless-feature self-test passed")


def main() -> None:
    if len(sys.argv) == 2 and sys.argv[1] == "--self-test":
        run_self_test()
        return
    if len(sys.argv) != 1:
        sys.exit("usage: check-headless-feature.py [--self-test]")
    app_tree = run_cargo_tree(["-p", "hikari-app"])
    ts_tree = run_cargo_tree(["-p", "hikari-test-support"])
    problems = check_trees(app_tree, ts_tree)
    if problems:
        sys.exit("\n".join(problems))
    enabled = ", ".join(find_headless_features(ts_tree))
    print(f"OK: hikarisub has no `headless` feature; hikari-test-support enables it on {enabled}")


if __name__ == "__main__":
    main()
