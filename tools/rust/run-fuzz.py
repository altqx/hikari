#!/usr/bin/env python3
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import threading
import time


def host_target_triple(rustup: str, nightly: str) -> str:
    out = subprocess.check_output([rustup, "run", nightly, "rustc", "-vV"], text=True)
    match = re.search(r"^host:\s+(\S+)", out, re.M)
    if not match:
        sys.exit("rustc -vV reported no host target triple")
    return match.group(1)


def run_target(
    target: str,
    binary: Path,
    fuzz_dir: Path,
    scratch: Path,
    seconds: int,
    env: dict[str, str],
    log_lock: threading.Lock,
) -> tuple[str, int, float, str]:
    corpus = scratch / "corpus" / target
    artifacts = scratch / "artifacts" / target
    corpus.mkdir(parents=True, exist_ok=True)
    artifacts.mkdir(parents=True, exist_ok=True)
    seeds = fuzz_dir / "corpus" / target
    cmd = [
        str(binary),
        str(corpus),
        *([str(seeds)] if seeds.is_dir() else []),
        f"-max_total_time={seconds}",
        f"-artifact_prefix={artifacts}/",
    ]
    with log_lock:
        print(f"fuzz {target}: start ({seconds} s)", flush=True)
    started = time.monotonic()
    proc = subprocess.run(
        cmd,
        cwd=fuzz_dir,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        errors="replace",
    )
    elapsed = time.monotonic() - started
    status = "ok" if proc.returncode == 0 else f"FAILED (exit {proc.returncode})"
    with log_lock:
        print(f"fuzz {target}: {status} in {elapsed:.1f} s", flush=True)
    return target, proc.returncode, elapsed, proc.stdout


def main() -> None:
    default_jobs = min(os.cpu_count() or 1, 4)
    parser = argparse.ArgumentParser()
    parser.add_argument("--fuzz-dir", required=True)
    parser.add_argument("--scratch", required=True)
    parser.add_argument("--seconds", type=int, default=60)
    parser.add_argument("--target", default="")
    parser.add_argument("--jobs", type=int, default=default_jobs)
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
    if not targets:
        sys.exit(f"no fuzz targets found in {fuzz_dir / 'fuzz_targets'}")

    jobs = max(1, args.jobs)
    scratch = Path(args.scratch).resolve()
    env = dict(os.environ)
    env["CARGO_NET_OFFLINE"] = "true"
    env["CARGO_TARGET_DIR"] = str(scratch / "target")

    build_cmd = [*cargo, "fuzz", "build", "--fuzz-dir", str(fuzz_dir)]
    if args.target:
        build_cmd.append(args.target)
    print(f"building {len(targets)} fuzz target(s) on {nightly}", flush=True)
    build_started = time.monotonic()
    subprocess.run(build_cmd, cwd=fuzz_dir, env=env, check=True)
    print(f"built {len(targets)} fuzz target(s) in {time.monotonic() - build_started:.1f} s", flush=True)

    host_triple = host_target_triple(rustup, nightly)
    bin_dir = scratch / "target" / host_triple / "release"
    binaries = {target: bin_dir / target for target in targets}
    missing = [target for target, path in binaries.items() if not path.is_file()]
    if missing:
        sys.exit(f"missing built fuzz binaries in {bin_dir}: {', '.join(missing)}")

    run_env = dict(env)
    run_env.setdefault("RUST_BACKTRACE", "1")
    run_env.setdefault("ASAN_OPTIONS", "detect_odr_violation=0")

    max_workers = min(jobs, len(targets))
    print(f"running {len(targets)} fuzz target(s) with {max_workers} worker(s) ({args.seconds} s each)", flush=True)
    log_lock = threading.Lock()
    failures: list[tuple[str, int, str]] = []
    with ThreadPoolExecutor(max_workers=max_workers) as executor:
        futures = [
            executor.submit(
                run_target,
                target,
                binaries[target],
                fuzz_dir,
                scratch,
                args.seconds,
                run_env,
                log_lock,
            )
            for target in targets
        ]
        for future in as_completed(futures):
            target, returncode, _elapsed, output = future.result()
            if returncode != 0:
                failures.append((target, returncode, output))

    if failures:
        failures.sort(key=lambda item: item[0])
        for target, returncode, output in failures:
            print(f"\n=== fuzz target failed: {target} (exit {returncode}) ===", file=sys.stderr, flush=True)
            print(output, file=sys.stderr, end="" if output.endswith("\n") else "\n", flush=True)
        failed_names = ", ".join(target for target, _, _ in failures)
        sys.exit(f"{len(failures)} fuzz target(s) failed: {failed_names}")


if __name__ == "__main__":
    main()
