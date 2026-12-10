#!/usr/bin/env python3
import argparse
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--fuzz-dir", required=True)
    parser.add_argument("--scratch", required=True)
    parser.add_argument("--seconds", type=int, default=60)
    parser.add_argument("--target", default="")
    args = parser.parse_args()

    if os.name == "nt":
        print("fuzz skipped: cargo-fuzz runs on Linux only")
        return
    fuzz_dir = Path(args.fuzz_dir).resolve()
    if not (fuzz_dir / "Cargo.toml").exists():
        print(f"fuzz skipped: {fuzz_dir} has no Cargo.toml")
        return

    tc = (fuzz_dir / "rust-toolchain.toml").read_text(encoding="utf-8")
    m = re.search(r'^channel = "([^"]+)"$', tc, re.M)
    if not m:
        sys.exit("fuzz/rust-toolchain.toml names no channel")
    nightly = m.group(1)

    rustup = shutil.which("rustup")
    if not rustup:
        sys.exit("rustup not found")
    cargo = [rustup, "run", nightly, "cargo"]
    if subprocess.run([*cargo, "fuzz", "--version"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode != 0:
        sys.exit("cargo-fuzz is not installed")

    if subprocess.run([*cargo, "fetch", "--locked", "--offline", "--manifest-path", str(fuzz_dir / "Cargo.toml")],
                      stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode != 0:
        subprocess.run([*cargo, "fetch", "--locked", "--manifest-path", str(fuzz_dir / "Cargo.toml")], check=True)

    targets = [args.target] if args.target else sorted(p.stem for p in (fuzz_dir / "fuzz_targets").glob("*.rs"))
    scratch = Path(args.scratch).resolve()
    env = dict(os.environ)
    env["CARGO_NET_OFFLINE"] = "true"
    env["CARGO_TARGET_DIR"] = str(scratch / "target")

    for target in targets:
        corpus = scratch / "corpus" / target
        artifacts = scratch / "artifacts" / target
        corpus.mkdir(parents=True, exist_ok=True)
        artifacts.mkdir(parents=True, exist_ok=True)
        cmd = [*cargo, "fuzz", "run", "--fuzz-dir", str(fuzz_dir), target, str(corpus)]
        seeds = fuzz_dir / "corpus" / target
        if seeds.is_dir():
            cmd.append(str(seeds))
        cmd.extend(["--", f"-max_total_time={args.seconds}", f"-artifact_prefix={artifacts}/"])
        print(f"fuzz {target}: {args.seconds} s on {nightly}", flush=True)
        subprocess.run(cmd, cwd=fuzz_dir, env=env, check=True)


if __name__ == "__main__":
    main()
