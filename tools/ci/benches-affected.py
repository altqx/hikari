#!/usr/bin/env python3
import os
import pathlib
import subprocess
import sys
import tomllib


def emit(affected: bool, reason: str) -> None:
    value = "true" if affected else "false"
    print(f"affected={value} ({reason})")
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as fh:
        fh.write(f"affected={value}\n")
    sys.exit(0)


def dep_tables(data: dict, include_dev: bool):
    sections = (
        ("dependencies", "dev-dependencies", "build-dependencies")
        if include_dev
        else ("dependencies", "build-dependencies")
    )
    for section in sections:
        tbl = data.get(section)
        if isinstance(tbl, dict):
            yield tbl
    targets = data.get("target")
    if isinstance(targets, dict):
        for target in targets.values():
            if isinstance(target, dict):
                for section in sections:
                    tbl = target.get(section)
                    if isinstance(tbl, dict):
                        yield tbl


def git(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(["git", *args], capture_output=True, text=True)


def main(workflow: str) -> None:
    root = pathlib.Path.cwd().resolve()
    root_cargo = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    ws_deps = root_cargo.get("workspace", {}).get("dependencies", {})

    benches_dir = (root / "benches").resolve()
    seen: set[pathlib.Path] = set()
    queue = [benches_dir]
    while queue:
        crate_dir = queue.pop()
        if crate_dir in seen:
            continue
        seen.add(crate_dir)
        manifest = crate_dir / "Cargo.toml"
        if not manifest.is_file():
            continue
        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        for tbl in dep_tables(data, include_dev=(crate_dir == benches_dir)):
            for dep_name, spec in tbl.items():
                if not isinstance(spec, dict):
                    continue
                dep_path = None
                if "path" in spec:
                    dep_path = (crate_dir / spec["path"]).resolve()
                elif spec.get("workspace"):
                    ws_spec = ws_deps.get(spec.get("package", dep_name))
                    if isinstance(ws_spec, dict) and "path" in ws_spec:
                        dep_path = (root / ws_spec["path"]).resolve()
                if dep_path is not None and dep_path not in seen:
                    queue.append(dep_path)

    crate_prefixes = tuple(sorted(f"{p.relative_to(root).as_posix()}/" for p in seen))

    before = os.environ.get("BEFORE_SHA", "").strip()
    zero_sha = "0" * 40
    if os.environ.get("EVENT_NAME") == "push" and before and before != zero_sha:
        if git("cat-file", "-e", f"{before}^{{commit}}").returncode != 0:
            git("fetch", "--no-tags", "--depth=50", "origin", before)
        if git("cat-file", "-e", f"{before}^{{commit}}").returncode != 0:
            emit(True, f"before commit {before[:12]} unreachable")
        base_ref = before
    else:
        if git("cat-file", "-e", "HEAD^1^{commit}").returncode != 0:
            emit(True, "HEAD^1 unreachable")
        base_ref = "HEAD^1"

    diff = git("-c", "core.quotepath=false", "diff", "--name-only", f"{base_ref}..HEAD")
    if diff.returncode != 0:
        emit(True, f"git diff failed: {diff.stderr.strip()}")

    changed = [line.strip() for line in diff.stdout.splitlines() if line.strip()]
    if not changed:
        emit(True, "empty diff")

    always_exact = {
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        "tools/ci/apt-install.sh",
        "tools/ci/benches-affected.py",
        "tools/rewrite/generate_perf.py",
        workflow,
    }
    always_prefixes = (
        ".github/actions/benches-",
        "benches/",
        "tools/perf/",
        "tests/tools/",
        "docs/rewrite/perf",
    )

    hits = [
        f
        for f in changed
        if f in always_exact or f.startswith(always_prefixes) or f.startswith(crate_prefixes)
    ]
    print(f"Resolved {len(crate_prefixes)} local crates; {len(changed)} changed files; {len(hits)} hits")
    if hits:
        suffix = f" (+{len(hits) - 1} more)" if len(hits) > 1 else ""
        emit(True, f"matched {hits[0]}{suffix}")
    emit(False, "no affected crates or perf paths")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: benches-affected.py <workflow-path>")
    try:
        main(sys.argv[1])
    except Exception as exc:
        emit(True, f"error: {exc}")
