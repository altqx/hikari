#!/usr/bin/env python3
"""Compares a nightly summary.json with the nights before it and fails on a p95 more than 25 % worse (Q1040, #1675).

  tools/perf/compare-nightly.py SUMMARY --history FILE [--markdown FILE] [--sha SHA] [--run-id ID] [--date DATE]

Each workload's p95 is compared with the median p95 of the last BASELINE_NIGHTS clean nights on the same CPU model;
with fewer than MIN_NIGHTS of them (a new history or a new runner CPU) the night is observe-only. Tonight is appended
to the history (JSON lines). Exit 1 means a clean night regressed.
"""

import argparse
import datetime
import json
import os
import re
import statistics
import sys

THRESHOLD = 1.25
BASELINE_NIGHTS = 7
MIN_NIGHTS = 3
KEPT_NIGHTS = 60
MIN_DELTA_MS = 0.005
MIN_FRESH_SAMPLES = 20


def main_span(spans):
    return next((s for s in spans if s["from"] == "spawn" or s["to"] == "grid_frame_swapped"), None)


def tonight_metrics(summary):
    metrics = {}
    for b in summary.get("workloadRuns", []):
        if not b["runs"]:
            continue
        p95s = [r["p95Ms"] for r in b["runs"]]
        metrics[f"{b['binaryRun']}:{b['workload']}"] = {
            "p95Ms": statistics.median(p95s), "raw": f"per-run p95 {' / '.join(f'{v:g}' for v in p95s)} ms",
            "contaminated": b["contention"]["contaminated"]}
    for f in summary.get("freshRuns", []):
        span = main_span(f["spans"])
        if span is None or span["ms"]["samples"] < MIN_FRESH_SAMPLES:
            continue
        binary = re.search(r"\(([^)]+)\)$", f["run"])
        stats = span["ms"]
        metrics[f"{binary.group(1) if binary else 'fresh'}:{f['workload']}"] = {
            "p95Ms": stats["p95"],
            "raw": (f"{span['from']} → {span['to']}: p50 {stats['p50']:g} / p95 {stats['p95']:g} / max "
                    f"{stats['max']:g} ms, {stats['samples']} samples, {f['failures']} failed"),
            "contaminated": f["contention"]["contaminated"]}
    return metrics


def read_history(path):
    if not os.path.exists(path):
        return []
    with open(path, encoding="utf-8") as file:
        return [json.loads(line) for line in file if line.strip()]


def baseline(history, key, cpu):
    def clean(nights):
        values = [n["metrics"][key]["p95Ms"] for n in nights
                  if key in n["metrics"] and not n["metrics"][key]["contaminated"]]
        return values[-BASELINE_NIGHTS:]

    values = clean([n for n in history if n["cpu"] == cpu])
    return (statistics.median(values) if len(values) >= MIN_NIGHTS else None), len(values)


def fill_by_cpu(history):
    nights = {}
    for night in history:
        nights.setdefault(night["cpu"], []).append(night)
    parts = []
    for cpu, kept in nights.items():
        clean = {}
        for night in kept:
            for key, m in night["metrics"].items():
                clean[key] = clean.get(key, 0) + int(not m["contaminated"])
        ready = sum(1 for n in clean.values() if n >= MIN_NIGHTS)
        parts.append(f"{cpu}: {len(kept)} night{'s' if len(kept) != 1 else ''}, {ready} of {len(clean)} workloads "
                     f"with {MIN_NIGHTS}+ clean nights")
    return "; ".join(parts)


def verdict(now, base, contaminated):
    if base is None:
        return "no baseline yet"
    over = now > base * THRESHOLD and now - base >= MIN_DELTA_MS
    if not over:
        return "ok"
    return "over, contaminated (not failing)" if contaminated else "FAIL"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("summary")
    ap.add_argument("--history", required=True)
    ap.add_argument("--markdown")
    ap.add_argument("--sha", default="")
    ap.add_argument("--run-id", default="")
    ap.add_argument("--date", default=datetime.date.today().isoformat())
    args = ap.parse_args()

    with open(args.summary, encoding="utf-8") as file:
        summary = json.load(file)
    cpu = summary["host"]["cpu"]
    history = read_history(args.history)
    metrics = tonight_metrics(summary)

    rows = []
    failed = []
    contaminated_over = 0
    compared = 0
    for key, m in sorted(metrics.items()):
        base, nights = baseline(history, key, cpu)
        result = verdict(m["p95Ms"], base, m["contaminated"])
        compared += int(base is not None)
        ratio = m["p95Ms"] / base if base else float("inf")
        contaminated_over += int(result.startswith("over, contaminated"))
        if result == "FAIL":
            failed.append(f"`{key}` p95 {m['p95Ms']:g} ms against a baseline median of {base:g} ms ({ratio:.2f}×)")
        change = f"{(ratio - 1) * 100:+.1f} %" if base else "—"
        based = f"{base:g} ms ({nights} nights)" if base is not None else f"— ({nights} clean nights)"
        rows.append(f"| `{key}` | {m['p95Ms']:g} ms | {based} | {change} | "
                    f"{'contaminated' if m['contaminated'] else 'clean'} | {result} | {m['raw']} |")

    history.append({"date": args.date, "sha": args.sha, "runId": args.run_id, "cpu": cpu, "metrics": {
        k: {"p95Ms": m["p95Ms"], "contaminated": m["contaminated"]} for k, m in metrics.items()}})
    os.makedirs(os.path.dirname(os.path.abspath(args.history)), exist_ok=True)
    history = history[-KEPT_NIGHTS:]
    with open(args.history, "w", encoding="utf-8") as file:
        for night in history:
            file.write(json.dumps(night, ensure_ascii=False) + "\n")

    if failed:
        head = f"p95 over {THRESHOLD:g}× baseline: {failed[0]}"
    elif contaminated_over:
        head = f"no failure, but {contaminated_over} over the baseline on a contaminated night"
    else:
        head = "pass" if compared else f"observe-only: fewer than {MIN_NIGHTS} clean nights on this CPU"
    lines = [f"## perf-nightly {args.date}: {head}", "",
             f"Runner CPU: {cpu}. Uncalibrated observation on a GitHub-hosted runner, not a bound host. A workload fails "
             f"when its p95 is more than {round((THRESHOLD - 1) * 100)} % above the median of the last "
             f"{BASELINE_NIGHTS} clean nights on the same CPU model (at least {MIN_NIGHTS} nights, and at least "
             f"{MIN_DELTA_MS * 1000:g} µs more) and tonight's run is not contaminated.", "",
             f"Clean nights per runner CPU, tonight included: {fill_by_cpu(history)}.", ""]
    if len(failed) > 1:
        lines += ["Also over:", *[f"- {f}" for f in failed[1:]], ""]
    lines += ["| Workload | p95 tonight | Baseline | Change | CPU contention | Verdict | Raw |",
              "| --- | --- | --- | --- | --- | --- | --- |", *rows, ""]
    text = "\n".join(lines)
    if args.markdown:
        with open(args.markdown, "a", encoding="utf-8") as file:
            file.write(text + "\n")
    print(text)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
