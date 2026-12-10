#!/usr/bin/env python3
"""Compares workload heap peaks of the change with its parent's and fails a workload over +10 % and 64 KiB (Q1040).

  tools/perf/heap-compare.py PR.tsv [--base BASE.tsv] [--base-note TEXT]
  tools/perf/heap-compare.py --extract REPORT.json WORKLOAD

Each TSV line is "<workload>\\t<peak bytes>", as tools/perf/heap-pass.sh writes them from the --heap-pass counting
allocator (reset after setup). Without --base the run is observe-only, and the summary's first line says so.
"""

import argparse
import json
import sys

THRESHOLD = 1.10
MIN_DELTA_BYTES = 64 * 1024


def peaks(path):
    with open(path, encoding="utf-8") as file:
        return {name: int(value) for name, value in (line.rstrip("\n").split("\t") for line in file if line.strip())}


def extract_workload_peak(report_path, workload):
    with open(report_path, encoding="utf-8") as file:
        report = json.load(file)
    for bench in report.get("benchmarks", []):
        if bench.get("name") == workload:
            peak = bench.get("heapPeakBytes")
            if isinstance(peak, int) and not isinstance(peak, bool) and peak > 0:
                return peak
            raise ValueError(f"{report_path}: missing positive heapPeakBytes for {workload}")
    raise ValueError(f"{report_path}: no benchmark named {workload}")


def mib(value):
    return f"{value / 1048576:,.2f} MiB"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("pr", nargs="?")
    ap.add_argument("--base")
    ap.add_argument("--base-note", default="")
    ap.add_argument("--extract", nargs=2, metavar=("REPORT", "WORKLOAD"))
    args = ap.parse_args()

    if args.extract:
        try:
            print(extract_workload_peak(args.extract[0], args.extract[1]))
            return 0
        except (OSError, ValueError, json.JSONDecodeError) as exc:
            print(str(exc), file=sys.stderr)
            return 1
    if not args.pr:
        ap.error("PR.tsv is required unless --extract is given")

    pr = peaks(args.pr)
    base = peaks(args.base) if args.base else {}
    rows = []
    over = []
    for name, now in pr.items():
        before = base.get(name)
        if before is None:
            rows.append(f"| `{name}` | — | {mib(now)} | — | no base |")
            continue
        ratio = now / before if before else float("inf")
        failed = ratio > THRESHOLD and now - before >= MIN_DELTA_BYTES
        if failed:
            over.append(f"`{name}` {mib(before)} → {mib(now)} ({ratio:.2f}×)")
        rows.append(f"| `{name}` | {mib(before)} | {mib(now)} | {(ratio - 1) * 100:+.2f} % | "
                    f"{'OVER' if failed else 'ok'} |")

    if not args.base:
        head = "OBSERVE-ONLY, not a pass: no base peaks to compare with"
    elif over:
        head = f"heap peak over +10 %: {over[0]}"
    else:
        head = "pass: no workload over +10 % (and 64 KiB) heap peak"
    lines = [f"## perf-heap: {head}", ""]
    if args.base_note:
        lines += [args.base_note, ""]
    if len(over) > 1:
        lines += ["Also over:", *[f"- {o}" for o in over[1:]], ""]
    lines += ["| Workload | Peak heap, base | Peak heap, PR | Change | +10 % and 64 KiB |",
              "| --- | --- | --- | --- | --- |", *rows, ""]
    print("\n".join(lines))
    return 1 if over else 0


if __name__ == "__main__":
    sys.exit(main())
