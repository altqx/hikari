#!/usr/bin/env python3
"""Turns gungraun's `--output-format=json` lines into the perf-gate job summary.

  tools/perf/callgrind-summary.py RESULTS.jsonl [--base-note TEXT]
"""

import argparse
import json
import sys


def rows(path):
    with open(path, encoding="utf-8") as file:
        for line in file:
            if not line.strip():
                continue
            bench = json.loads(line)
            total = bench["profiles"][0]["data"]["total"]
            name = f"{bench['module_path'].removeprefix('callgrind::')} {bench['id']}"
            regressions = [r for kind in total["regressions"] for r in kind.values()
                           if r["metric"] == {"Callgrind": "Ir"}]
            yield name, total["metrics"], regressions


def count(metric, side):
    value = metric["values"].get(side) if metric else None
    return f"{value:,}" if value is not None else "—"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("results")
    ap.add_argument("--base-note", default="")
    args = ap.parse_args()

    table = []
    over = []
    compared = 0
    for name, metrics, regressions in rows(args.results):
        ir = metrics["Ir"]
        old = ir["values"].get("old")
        change = f"{float(ir['change']['diff_pct']):+.2f} %" if old is not None else "—"
        compared += int(old is not None)
        if regressions:
            r = regressions[0]
            over.append(f"`{name}` {float(r['diff_pct']):+.2f} % instructions ({r['old']:,} → {r['new']:,})")
        cycles = metrics.get("EstimatedCycles")
        table.append(f"| `{name}` | {count(ir, 'old')} | {count(ir, 'new')} | {change} | "
                     f"{count(cycles, 'old')} | {count(cycles, 'new')} | {'OVER' if regressions else 'ok'} |")

    if over:
        head = f"instructions over +3 %: {over[0]}"
    elif compared:
        head = "pass: no benchmark over +3 % instructions"
    else:
        head = "observe-only: no base numbers to compare with"
    lines = [f"## perf-gate Callgrind: {head}", ""]
    if args.base_note:
        lines += [args.base_note, ""]
    if len(over) > 1:
        lines += ["Also over:", *[f"- {o}" for o in over[1:]], ""]
    lines += ["| Benchmark | Instructions, base | Instructions, PR | Change | Est. cycles, base | Est. cycles, PR | +3 % |",
              "| --- | --- | --- | --- | --- | --- | --- |", *table, ""]
    print("\n".join(lines))
    return 1 if over else 0


if __name__ == "__main__":
    sys.exit(main())
