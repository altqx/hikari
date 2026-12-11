#!/usr/bin/env python3
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent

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
    meta = pkg.get("metadata")
    if not isinstance(meta, dict):
        return None
    hikari = meta.get("hikari")
    if not isinstance(hikari, dict):
        return None
    layer = hikari.get("layer")
    return layer if isinstance(layer, str) else None


def check_packages(packages: list[dict]) -> list[str]:
    problems: list[str] = []
    layers: dict[str, str] = {}
    for pkg in packages:
        name = pkg["name"]
        layer = classify(pkg)
        if layer is None:
            problems.append(
                f"{name}: missing [package.metadata.hikari] layer in Cargo.toml"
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
        pkg("hikari-a11y-core", [], layer="L0"),
        pkg("hikari-subtitle", [], layer="L0"),
        pkg("hikari-icon-cache", [], layer="L0"),
        pkg("hikari-document", [("hikari-subtitle", None)], layer="L0"),
        pkg("hikari-ffms2", [("hikari-subtitle", None)], layer="L1"),
        pkg("hikari-a11y", [("gpui", None), ("hikari-a11y-core", None)], layer="L2"),
        pkg("hikari-theme", [("gpui", None), ("gpui-component", None), ("hikari-icon-cache", None)], layer="L2"),
        pkg("hikari-dock", [("gpui", None), ("hikari-theme", None), ("hikari-a11y", None), ("hikari-test-support", "dev")], layer="L2"),
        pkg("hikari-shell", [("gpui", None), ("hikari-theme", None), ("hikari-dock", None), ("hikari-a11y", None), ("hikari-document", None)], layer="L2"),
        pkg("hikari-test-support", [("gpui", None), ("hikari-theme", None), ("hikari-a11y", None)], layer="L2"),
        pkg("hikari-grid", [("gpui", None), ("hikari-shell", None), ("hikari-a11y", None), ("hikari-document", None)], layer="L3"),
        pkg("hikari-app", [("gpui", None), ("hikari-shell", None), ("hikari-grid", None), ("hikari-ffms2", None)], layer="L4-app"),
        pkg("hikari-lua-helper", [("hikari-subtitle", None), ("hikari-ffms2", None)], layer="L4-helper"),
    ]) == []

    bad_cases = [
        [pkg("hikari-a11y-core", [("gpui", None)], layer="L0")],
        [pkg("hikari-a11y", [("hikari-theme", None)], layer="L2"), pkg("hikari-theme", [], layer="L2")],
        [pkg("hikari-a11y", [("hikari-shell", None)], layer="L2"), pkg("hikari-shell", [], layer="L2")],
        [pkg("hikari-document", [("gpui", None)], layer="L0")],
        [pkg("hikari-ffms2", [("gpui_platform", None)], layer="L1")],
        [pkg("hikari-lua-helper", [("gpui-component", None)], layer="L4-helper")],
        [pkg("hikari-dock", [("hikari-shell", None)], layer="L2"), pkg("hikari-shell", [], layer="L2")],
        [pkg("hikari-shell", [("hikari-test-support", None)], layer="L2"), pkg("hikari-test-support", [], layer="L2")],
        [pkg("hikari-grid", [("hikari-video", None)], layer="L3"), pkg("hikari-video", [], layer="L3")],
        [pkg("hikari-grid", [("hikari-app", None)], layer="L3"), pkg("hikari-app", [], layer="L4-app")],
        [pkg("hikari-unknown", [])],
        [pkg("hikari-foo-sys", [])],
        [pkg("hikari-bad-layer", [], layer="L9")],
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
