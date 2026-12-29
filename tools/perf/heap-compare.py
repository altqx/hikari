#!/usr/bin/env python3
"""Compares heaptrack peaks of the change with its parent's and fails a workload over +10 % and 64 KiB (Q1040).

  tools/perf/heap-compare.py PR.tsv [--base BASE.tsv] [--base-note TEXT]

Each TSV line is "<workload>\\t<peak bytes>", as tools/perf/dhat-peaks.py writes them. Without --base the run is
observe-only, and the summary's first line says so.
"""

import argparse
import sys

THRESHOLD = 1.10
MIN_DELTA_BYTES = 64 * 1024


def peaks(path):
    with open(path, encoding="utf-8") as file:
        return {name: int(value) for name, value in (line.rstrip("\n").split("\t") for line in file if line.strip())}


def mib(value):
    return f"{value / 1048576:,.2f} MiB"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("pr")
    ap.add_argument("--base")
    ap.add_argument("--base-note", default="")
    args = ap.parse_args()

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
