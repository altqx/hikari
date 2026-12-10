#!/usr/bin/env python3
"""Extracts `<workload>\\t<peak bytes>` TSV from gungraun's DHAT `--output-format=json` lines.

  tools/perf/dhat-peaks.py RESULTS.jsonl [--side new|old]
"""
from __future__ import annotations

import argparse
import json
import sys


def extract_peaks(path: str, side: str = "new") -> list[tuple[str, int]]:
    rows: list[tuple[str, int]] = []
    with open(path, encoding="utf-8") as file:
        for line_no, raw in enumerate(file, start=1):
            if not raw.strip():
                continue
            bench = json.loads(raw)
            profiles = bench.get("profiles") or []
            profile = next(
                (p for p in profiles if str(p.get("tool", "")).lower() == "dhat"),
                profiles[0] if len(profiles) == 1 else None,
            )
            if profile is None:
                raise ValueError(f"{path}:{line_no}: no DHAT profile found")
            metrics = profile["data"]["total"]["metrics"]
            peak = metrics.get("AtTGmaxBytes")
            if peak is None:
                raise ValueError(f"{path}:{line_no}: missing AtTGmaxBytes metric")
            value = peak["values"].get(side)
            if value is None:
                raise ValueError(f"{path}:{line_no}: missing AtTGmaxBytes.{side}")
            mod = bench["module_path"].removeprefix("callgrind::")
            bench_id = bench.get("id")
            name = f"{mod} {bench_id}" if bench_id else mod
            rows.append((name, int(value)))
    if not rows:
        raise ValueError(f"{path}: no DHAT benchmark records found")
    return rows


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("results", help="gungraun --default-tool=dhat --output-format=json output")
    ap.add_argument("--side", choices=("new", "old"), default="new")
    args = ap.parse_args(argv)
    try:
        rows = extract_peaks(args.results, args.side)
    except (OSError, ValueError, KeyError, json.JSONDecodeError) as exc:
        print(f"dhat-peaks: {exc}", file=sys.stderr)
        return 1
    for name, peak_bytes in rows:
        print(f"{name}\t{peak_bytes}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
