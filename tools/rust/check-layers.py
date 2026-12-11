#!/usr/bin/env python3
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent

EXPLICIT_LAYERS: dict[str, str] = {
    "hikari-a11y-core": "L0",
    "hikari-agent-catalog": "L0",
    "hikari-ai": "L0",
    "hikari-ass": "L0",
    "hikari-audio-library": "L0",
    "hikari-automation": "L0",
    "hikari-base64": "L0",
    "hikari-document": "L0",
    "hikari-editor-core": "L0",
    "hikari-helper-endpoint": "L0",
    "hikari-helper-framing": "L0",
    "hikari-helper-host": "L0",
    "hikari-helper-messages": "L0",
    "hikari-i18n": "L0",
    "hikari-icon-cache": "L0",
    "hikari-keyframes": "L0",
    "hikari-lua-protocol": "L0",
    "hikari-media-helper": "L0",
    "hikari-media-protocol": "L0",
    "hikari-minisign": "L0",
    "hikari-motion-data": "L0",
    "hikari-override-tags": "L0",
    "hikari-package-info": "L0",
    "hikari-peak-pyramid": "L0",
    "hikari-perf": "L0",
    "hikari-seams": "L0",
    "hikari-settings": "L0",
    "hikari-shape": "L0",
    "hikari-subtitle": "L0",
    "hikari-task-pool": "L0",
    "hikari-thread-store": "L0",
    "hikari-vcpkg-build": "L0",
    "hikari-vcs": "L0",
    "hikari-video-panel-fit": "L0",
    "hikari-ffms2": "L1",
    "hikari-os-hooks": "L1",
    "hikari-a11y": "L2",
    "hikari-theme": "L2",
    "hikari-dock": "L2",
    "hikari-shell": "L2",
    "hikari-test-support": "L2",
    "hikari-app": "L4-app",
    "hikari-lua-helper": "L4-helper",
    "hikari-plugin-host": "L4-helper",
}

L2_ALLOWED_L2_DEPS: dict[str, set[str]] = {
    "hikari-a11y": set(),
    "hikari-theme": set(),
    "hikari-dock": {"hikari-theme", "hikari-a11y"},
    "hikari-shell": {"hikari-theme", "hikari-dock", "hikari-a11y"},
    "hikari-test-support": {"hikari-theme", "hikari-a11y"},
}

VALID_LAYERS = {"L0", "L1", "L2", "L3", "L4-app", "L4-helper"}
GPUI_FREE_LAYERS = {"L0", "L1", "L4-helper"}


def is_gpui_crate(name: str) -> bool:
    return name == "gpui" or name.startswith("gpui_") or name.startswith("gpui-")


def classify(pkg: dict) -> str | None:
    name = pkg["name"]
    meta_layer = (pkg.get("metadata") or {}).get("hikari", {}).get("layer")
    if meta_layer is not None:
        return meta_layer
    if name in EXPLICIT_LAYERS:
        return EXPLICIT_LAYERS[name]
    if name.endswith("-sys"):
        return "L1"
    return None


def check_packages(packages: list[dict]) -> list[str]:
    problems: list[str] = []
    layers: dict[str, str] = {}
    for pkg in packages:
        name = pkg["name"]
        layer = classify(pkg)
        if layer is None:
            problems.append(
                f"{name}: unclassified crate (add to EXPLICIT_LAYERS in tools/rust/check-layers.py "
                f"or set [package.metadata.hikari] layer)"
            )
            continue
        if layer not in VALID_LAYERS:
            problems.append(f"{name}: invalid layer {layer!r}")
            continue
        layers[name] = layer

    for pkg in packages:
        name = pkg["name"]
        src_layer = layers.get(name)
        if src_layer is None:
            continue
        for dep in pkg.get("dependencies", []):
            dep_name = dep["name"]
            kind = dep.get("kind") or "normal"
            is_dev = kind == "dev"

            if src_layer in GPUI_FREE_LAYERS and is_gpui_crate(dep_name):
                problems.append(f"{name} ({src_layer}) must not depend on GPUI crate {dep_name} ({kind})")
                continue

            dst_layer = layers.get(dep_name)
            if dst_layer is None:
                continue

            if dep_name == "hikari-test-support" and not is_dev:
                problems.append(f"{name} ({src_layer}) depends on hikari-test-support as {kind} (dev-only)")
                continue

            if dst_layer in ("L4-app", "L4-helper"):
                problems.append(f"{name} ({src_layer}) must not depend on binary crate {dep_name} ({dst_layer})")
                continue

            if src_layer == "L0":
                if dst_layer != "L0":
                    problems.append(f"{name} (L0) must not depend on {dep_name} ({dst_layer}, {kind})")
            elif src_layer == "L1":
                if dst_layer not in ("L0", "L1"):
                    problems.append(f"{name} (L1) must not depend on {dep_name} ({dst_layer}, {kind})")
            elif src_layer == "L2":
                if dst_layer == "L0":
                    continue
                if dst_layer == "L2":
                    if is_dev and dep_name == "hikari-test-support" and name != "hikari-test-support":
                        continue
                    allowed = L2_ALLOWED_L2_DEPS.get(name, set())
                    if dep_name not in allowed:
                        problems.append(f"{name} (L2) must not depend on {dep_name} (L2, {kind})")
                else:
                    problems.append(f"{name} (L2) must not depend on {dep_name} ({dst_layer}, {kind})")
            elif src_layer == "L3":
                if dst_layer not in ("L0", "L2"):
                    problems.append(f"{name} (L3) must not depend on {dep_name} ({dst_layer}, {kind})")
            elif src_layer == "L4-app":
                if dst_layer not in ("L0", "L1", "L2", "L3"):
                    problems.append(f"{name} (L4-app) must not depend on {dep_name} ({dst_layer}, {kind})")
            elif src_layer == "L4-helper":
                if dst_layer not in ("L0", "L1"):
                    problems.append(f"{name} (L4-helper) must not depend on {dep_name} ({dst_layer}, {kind})")

    return problems


def run_self_test() -> None:
    def pkg(name: str, deps: list[tuple[str, str | None]], layer: str | None = None) -> dict:
        out: dict = {
            "name": name,
            "dependencies": [{"name": d, "kind": k} for d, k in deps],
        }
        if layer is not None:
            out["metadata"] = {"hikari": {"layer": layer}}
        return out

    assert check_packages([
        pkg("hikari-a11y-core", []),
        pkg("hikari-subtitle", []),
        pkg("hikari-icon-cache", []),
        pkg("hikari-document", [("hikari-subtitle", None)]),
        pkg("hikari-ffms2", [("hikari-subtitle", None)]),
        pkg("hikari-a11y", [("gpui", None), ("hikari-a11y-core", None)]),
        pkg("hikari-theme", [("gpui", None), ("gpui-component", None), ("hikari-icon-cache", None)]),
        pkg("hikari-dock", [("gpui", None), ("hikari-theme", None), ("hikari-a11y", None), ("hikari-test-support", "dev")]),
        pkg("hikari-shell", [("gpui", None), ("hikari-theme", None), ("hikari-dock", None), ("hikari-a11y", None), ("hikari-document", None)]),
        pkg("hikari-test-support", [("gpui", None), ("hikari-theme", None), ("hikari-a11y", None)]),
        pkg("hikari-grid", [("gpui", None), ("hikari-shell", None), ("hikari-a11y", None), ("hikari-document", None)], layer="L3"),
        pkg("hikari-app", [("gpui", None), ("hikari-shell", None), ("hikari-grid", None), ("hikari-ffms2", None)]),
        pkg("hikari-lua-helper", [("hikari-subtitle", None), ("hikari-ffms2", None)]),
    ]) == []

    bad_cases = [
        [pkg("hikari-a11y-core", [("gpui", None)])],
        [pkg("hikari-a11y", [("hikari-theme", None)]), pkg("hikari-theme", [])],
        [pkg("hikari-a11y", [("hikari-shell", None)]), pkg("hikari-shell", [])],
        [pkg("hikari-document", [("gpui", None)])],
        [pkg("hikari-ffms2", [("gpui_platform", None)])],
        [pkg("hikari-lua-helper", [("gpui-component", None)])],
        [pkg("hikari-dock", [("hikari-shell", None)]), pkg("hikari-shell", [])],
        [pkg("hikari-shell", [("hikari-test-support", None)]), pkg("hikari-test-support", [])],
        [pkg("hikari-grid", [("hikari-video", None)], layer="L3"), pkg("hikari-video", [], layer="L3")],
        [pkg("hikari-grid", [("hikari-app", None)], layer="L3"), pkg("hikari-app", [])],
        [pkg("hikari-unknown", [])],
    ]
    for case in bad_cases:
        errs = check_packages(case)
        assert errs, f"expected violation for {case}"
    print("check-layers self-test passed")


def main() -> None:
    if len(sys.argv) == 2 and sys.argv[1] == "--self-test":
        run_self_test()
        return
    if len(sys.argv) != 1:
        sys.exit("usage: check-layers.py [--self-test]")
    raw = subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        cwd=ROOT,
        text=True,
    )
    meta = json.loads(raw)
    member_ids = set(meta["workspace_members"])
    members = [p for p in meta["packages"] if p["id"] in member_ids]
    problems = check_packages(members)
    if problems:
        sys.exit("\n".join(problems))
    print(f"{len(members)} workspace crates obey layer boundaries")


if __name__ == "__main__":
    main()
