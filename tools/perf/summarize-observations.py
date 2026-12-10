#!/usr/bin/env python3
"""Summarizes tools/perf/run-observations.sh results against docs/performance.md."""

import argparse
import glob
import json
import os
import statistics
import sys

# Percent of one core, from top's one-second samples.
OTHER_CPU_MEDIAN_LIMIT = 25.0
OTHER_CPU_PEAK_LIMIT = 100.0
LOAD1_START_LIMIT = 1.5
MEMORY_GROWTH_LIMIT_MIB = 32
MEMORY_SLOPE_LIMIT_MIB = 0.5

WORKLOADS = {
    "core.ass_load.50k_lines": {
        "row": "G open → parsed, selectable visible grid, W",
        "boundMs": 2000, "percentile": "p95",
        "measures": "in-process parse of a generated 50,000-Line ASS script (no process start, file read, model, "
                    "grid or presentation)",
    },
    "core.frame_lookup.ntsc.x1000": {
        "row": None,
        "measures": "1,000 frame lookups on a 24000/1001 timeline per operation (a building block of exact "
                    "stepping; no budget row)",
    },
    "app.editor.keystroke.50k": {
        "row": "G select/reveal; E keystroke/composition update → visible, W",
        "boundMs": 50, "percentile": "p95",
        "measures": "one key into the edit box of the generated 50,000-Line script → the queued refresh → the next "
                    "swapped frame, inside one running app (the G script, not the E fixture; no IME; frameSwapped, not "
                    "a native presentation trace)",
    },
    "ui.grid_paint.50k_lines.1280x720": {
        "row": "G scroll, W: presented-frame interval",
        "boundMs": 20, "p99BoundMs": 34, "percentile": "p95",
        "measures": "CPU paint of one 1280×720 Grid frame into a QImage at scattered scroll positions over "
                    "50,000 Lines (offscreen; no scene graph, GPU or presented frames)",
    },
}

FRESH_WORKLOADS = {
    "app.startup.warm": {"row": "Empty startup → input-ready workspace, W", "boundMs": 1500},
    "app.startup.cold": {"row": "Empty startup → input-ready workspace, C", "boundMs": 4000},
    "app.startup.new_user_folder": {"row": None},
    "app.quit.unreachable_runtime": {"row": None},
}
FRESH_WORKLOADS.update({
    "app.open.1k": {"row": None}, "app.open.10k": {"row": None},
    "app.open.50k": {"row": "G open → parsed, selectable visible grid, W", "boundMs": 2000,
                     "measures": "openFile → the Grid painted the new Document and that frame was swapped, 20 samples "
                                 "inside one running app (no native presentation trace)"},
    "app.open.200k": {"row": None},
})
FRESH_MEASURES = ("spawn → first presented frame of the main window, 20 fresh processes (frameSwapped, not a "
                  "native presentation trace; the first frame is not proven input-ready)")

ROWS = [
    ("Empty startup → input-ready workspace, C / W", "4 s / 1.5 s", "partial",
     "app.startup.warm (W: spawn → first presented frame, 20 fresh processes; C needs the page cache dropped, "
     "not measured)"),
    ("G open → parsed, selectable visible grid, C / W", "4 s / 2 s", "partial",
     "app.open.50k (W, inside one running app: openFile → Grid painted → frame swapped; C not measured)"),
    ("G scroll, W: presented-frame interval p95 / p99", "20 / 34 ms", "partial",
     "ui.grid_paint.50k_lines.1280x720 (CPU paint only)"),
    ("G select/reveal; E keystroke/composition update → visible, W", "50 ms", "partial",
     "app.editor.keystroke.50k (keystroke on G only; E fixture with 10,000-character lines and IME not packaged)"),
    ("V exact indexed step, W", "100 ms", "missing", "no seek/frame-delivery workload; V fixture not packaged"),
    ("V seeded random seek → correct frame, W / M", "500 / 1,500 ms", "missing",
     "no seek workload; V fixture not packaged"),
    ("A waveform zoom → complete viewport, W / M", "50 / 250 ms", "missing", "no workload; A fixture not packaged"),
    ("A spectrum zoom → complete viewport, W / M", "100 / 500 ms", "missing", "no workload (spectrum not built yet)"),
    ("A/V offset p95 / max; drift (three 30-minute wired runs)", "40 / 80 ms; 20 ms", "needs-calibration",
     "needs calibrated audio-loopback/video capture (≤5 ms uncertainty); callback clocks cannot pass"),
    ("G+V+A active peak CPU / attributable GPU memory", "1.5 GiB / 256 MiB", "missing",
     "no workload; no GPU allocation tracking"),
    ("Memory growth over 30 open/edit/zoom/close cycles (final idle; fitted slope)",
     "≤32 MiB CPU / 16 MiB GPU; ≤0.5 / 0.25 MiB per cycle", "partial",
     "app.memory_cycle.G_V (the application's PSS only: no helpers, no zoom, no GPU memory)"),
]

ASKED_MISSING = [
    ("seek", "V exact indexed step and seeded random seek (W/M)"),
    ("frame delivery", "presented-frame timing for indexed and general playback; native presentation traces"),
    ("overlay rendering", "libass overlay render/composite timing per frame (part of seek/step/scroll endpoints)"),
    ("audio latency", "A/V offset and drift; needs calibrated loopback capture"),
    ("helper resource growth", "the media and Lua helpers' PSS over the 30 cycles (app.memory_cycle.G_V reads only "
                               "the application)"),
]


def per_run(runs, key):
    return " / ".join(f"{run[key]:.3f}" for run in runs)


def ms(us):
    return round(us / 1000.0, 3)


def contention(run_dir, name, pid):
    samples = []
    path = os.path.join(run_dir, "raw", f"{name}-samples.jsonl")
    if os.path.exists(path):
        with open(path) as f:
            samples = [json.loads(line) for line in f if line.strip()]
    with open(os.path.join(run_dir, "raw", f"{name}-before.json")) as f:
        before = json.load(f)

    def other(p):
        return not p.get("own") and p["pid"] != pid and p["command"] != "top"

    others = [sum(p["cpu"] for p in s["busiest"] if other(p)) for s in samples]
    loads = [s["load1"] for s in samples] or [before["load1"]]
    temps = [s["cpuTempC"] for s in samples if s.get("cpuTempC") is not None]
    median_other = statistics.median(others) if others else 0.0
    peak_other = max(others) if others else 0.0
    reasons = []
    if before["load1"] > LOAD1_START_LIMIT:
        reasons.append(f"load average {before['load1']} at start (limit {LOAD1_START_LIMIT})")
    if median_other > OTHER_CPU_MEDIAN_LIMIT:
        reasons.append(f"other processes used a median {median_other:.0f}% CPU (limit {OTHER_CPU_MEDIAN_LIMIT:.0f}%)")
    if peak_other > OTHER_CPU_PEAK_LIMIT:
        reasons.append(f"other processes peaked at {peak_other:.0f}% CPU (limit {OTHER_CPU_PEAK_LIMIT:.0f}%)")
    busiest = {}
    for s in samples:
        for p in s["busiest"]:
            if other(p):
                busiest[p["command"]] = max(busiest.get(p["command"], 0), p["cpu"])
    return {
        "samples": len(samples),
        "load1Start": before["load1"], "load1Min": min(loads), "load1Max": max(loads),
        "load1Mean": round(statistics.mean(loads), 2),
        "otherCpuMedian": round(median_other, 1), "otherCpuPeak": round(peak_other, 1),
        "busiestOthers": sorted(busiest.items(), key=lambda kv: -kv[1])[:5],
        "cpuTempC": [min(temps), max(temps)] if temps else None,
        "contaminated": bool(reasons), "reasons": reasons,
    }


def idle_wait(run_dir):
    try:
        lines = open(os.path.join(run_dir, "environment.txt")).read().splitlines()
    except FileNotFoundError:
        return None
    return next((line.split(": ", 1)[1] for line in lines if line.startswith("idle wait: ")), None)


def mib(distribution):
    return f"{distribution['p50']:.1f}" if distribution["samples"] else "—"


def verdict(bench, spec, calibrated, contaminated):
    if spec.get("row") is None:
        return "diagnostic", "no budget row"
    worst95 = max(r["p95Ms"] for r in bench["runs"])
    worst99 = max(r["p99Ms"] for r in bench["runs"])
    bound = spec["boundMs"]
    within = worst95 <= bound and worst99 <= spec.get("p99BoundMs", 2 * bound)
    parts = [f"worst run p95 {worst95:.3f} ms, p99 {worst99:.3f} ms against {spec['row']} "
             f"p95 {bound} ms / p99 {spec.get('p99BoundMs', 2 * bound)} ms: component "
             f"{'within' if within else 'OVER'} the bound"]
    parts.append("measures only " + spec["measures"])
    if not calibrated:
        parts.append("uncalibrated host")
    if contaminated:
        parts.append("contaminated by other CPU work")
    return ("fail" if not within and not contaminated else "inconclusive"), "; ".join(parts)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("date_dir")
    ap.add_argument("--host-inventory")
    args = ap.parse_args()
    runs = []
    fresh = []
    idle_waits = {}
    for run_dir in sorted(d for d in glob.glob(os.path.join(args.date_dir, "*")) if os.path.isdir(os.path.join(d, "raw"))):
        idle_waits[os.path.basename(run_dir)] = idle_wait(run_dir)
        for run_meta in sorted(glob.glob(os.path.join(run_dir, "raw", "*-run.json"))):
            meta = json.load(open(run_meta))
            report_path = os.path.join(run_dir, "raw", f"{meta['name']}-report.json")
            if not os.path.exists(report_path):
                continue
            report = json.load(open(report_path))
            cont = contention(run_dir, meta["name"], meta["pid"])
            for f in report.get("fresh", []):
                main_span = next((x for x in f["spans"] if x["from"] == "spawn" or x["to"] == "grid_frame_swapped"),
                                 None)
                spec = FRESH_WORKLOADS.get(f["name"], {"row": None})
                entry = {"workload": f["name"], "run": f"{os.path.basename(run_dir)} ({meta['name']})",
                         "failures": f["failures"],
                         "process": f.get("process", "fresh"),
                         "spans": f["spans"], "memoryEvent": f["memoryEvent"], "residentMiB": f["residentMiB"],
                         "peakResidentMiB": f["peakResidentMiB"], "privateMiB": f["privateMiB"],
                         "observations": f.get("observations", {}),
                         "calibrated": report["calibrated"], "contention": cont}
                if spec["row"] is None or main_span is None or main_span["ms"]["samples"] == 0:
                    entry["verdict"] = "diagnostic" if spec["row"] is None else "inconclusive"
                else:
                    within = main_span["ms"]["p95"] <= spec["boundMs"]
                    entry["verdict"] = "fail" if not within and not cont["contaminated"] and report["calibrated"] \
                        else "inconclusive"
                    entry["verdictDetail"] = (f"p95 {main_span['ms']['p95']:.0f} ms against {spec['row']} "
                                              f"{spec['boundMs']} ms: {'within' if within else 'OVER'}; measures "
                                              + spec.get("measures", FRESH_MEASURES))
                fresh.append(entry)
            for b in report["benchmarks"]:
                bench = {
                    "workload": b["name"], "binaryRun": meta["name"], "run": os.path.basename(run_dir),
                    "started": meta["started"], "ended": meta["ended"], "binarySha256": meta["sha256"],
                    "warmupMs": b["warmupMs"], "p95SpreadPercent": round(b["p95SpreadPercent"], 1),
                    "observations": b.get("observations", {}),
                    "runs": [{"operations": r["operations"], "p50Ms": ms(r["p50Us"]), "p95Ms": ms(r["p95Us"]),
                              "p99Ms": ms(r["p99Us"]), "maxMs": ms(r["maxUs"]), "meanMs": ms(r["meanUs"])}
                             for r in b["runs"]],
                    "calibrated": report["calibrated"], "harnessNote": report["note"],
                    "host": report["host"], "contention": cont,
                }
                spec = WORKLOADS.get(b["name"], {"row": None, "measures": "unmapped workload"})
                bench["verdict"], bench["verdictDetail"] = verdict(bench, spec, report["calibrated"], cont["contaminated"])
                bench["label"] = "uncalibrated observation" if not report["calibrated"] else "calibrated measurement"
                runs.append(bench)
    if not runs and not fresh:
        sys.exit("no runs found")

    diag = []
    for path in sorted(glob.glob(os.path.join(args.date_dir, "*", "raw", "diag-*.stderr"))):
        name = os.path.basename(path)[5:-7]
        lines = [l.strip() for l in open(path, errors="replace") if " ms" in l or "MiB" in l]
        before = json.load(open(path.replace(".stderr", "-before.json")))
        diag.append({"run": path.split(os.sep)[-3], "name": name, "load1Start": before["load1"], "lines": lines})

    inventory = json.load(open(args.host_inventory)) if args.host_inventory else None
    summary = {
        "card": "PERF-0 #1675", "contract": "docs/performance.md",
        "label": "uncalibrated observation",
        "host": (runs[0]["host"] if runs else json.load(open(glob.glob(os.path.join(args.date_dir, "*", "raw",
                                                                                     "*-report.json"))[0]))["host"]),
        "hostInventory": args.host_inventory,
        "contaminationRule": {
            "load1AtStartAbove": LOAD1_START_LIMIT, "otherCpuMedianAbovePercent": OTHER_CPU_MEDIAN_LIMIT,
            "otherCpuPeakAbovePercent": OTHER_CPU_PEAK_LIMIT,
            "note": "other processes' CPU from top's one-second samples every ~2 s, the workload's own process tree (the app it launches and the app's helpers) excluded",
        },
        "idleWaits": idle_waits,
        "workloadRuns": runs,
        "freshRuns": fresh,
        "budgetRows": [{"row": r, "release": rel, "coverage": cov, "detail": det,
                        "verdict": "inconclusive" if cov != "partial" else None} for r, rel, cov, det in ROWS],
        "missingWorkloads": [{"asked": a, "needs": n} for a, n in ASKED_MISSING],
        "diagnostics": diag,
    }
    for row in summary["budgetRows"]:
        if row["coverage"] != "partial":
            continue
        name = row["detail"].split(" ")[0]
        cands = [r for r in runs + fresh if r["workload"] == name]
        clean = [r for r in cands if not r["contention"]["contaminated"]]
        pick = (clean or cands)[-1] if cands else None
        row["verdict"] = pick["verdict"] if pick else "inconclusive"
        growth = pick.get("observations", {}).get("finalGrowthMiB") if pick else None
        if growth is not None:
            slope = pick["observations"].get("fittedMiBPerCycleLast10", 0)
            over = growth > MEMORY_GROWTH_LIMIT_MIB or slope > MEMORY_SLOPE_LIMIT_MIB
            row["verdict"] = "fail" if over and not pick["contention"]["contaminated"] else "inconclusive"
            row["detail"] += (f"; growth {growth:.1f} MiB, slope {slope:.2f} MiB per cycle: "
                              f"{'OVER' if over else 'within'} the bound")
        row["basedOn"] = f"{pick['run']} ({'clean' if pick and not pick['contention']['contaminated'] else 'contaminated'})" if pick else None

    with open(os.path.join(args.date_dir, "summary.json"), "w") as f:
        json.dump(summary, f, indent=1, ensure_ascii=False)

    out = []
    w = out.append
    h = summary["host"]
    w(f"# Performance observations, {os.path.basename(os.path.abspath(args.date_dir))}: {h['cpu']}")
    w("")
    w("**Uncalibrated observation** (PERF-0 #1675) on a bound host. Its inventory is in "
      f"[`hosts/{inventory['host'] if inventory else '?'}.md`](../../hosts/{inventory['host'] if inventory else '?'}.md). "
      "The host is bound (H3 #126) but not calibrated, and the harness reports `calibrated: false`. No result here is "
      "a budget pass. Gates that need calibrated A/V loopback capture stay inconclusive.")
    w("")
    w(f"Harness fingerprint: `{h['fingerprint']}`. Repetition rule (docs/performance.md): five runs, at least 1,000 "
      "timed operations, 10 s warmup (W), nearest-rank p95/p99/max per run, never pooled.")
    w("")
    w("Contamination rule: a run is contaminated when the load average exceeds "
      f"{LOAD1_START_LIMIT} at its start, or other processes use more than a median {OTHER_CPU_MEDIAN_LIMIT:.0f}% "
      f"or a peak {OTHER_CPU_PEAK_LIMIT:.0f}% of a core during it. Both are sampled every ~2 s.")
    waited = [f"{label} {wait}" for label, wait in idle_waits.items() if wait]
    if waited:
        w("")
        w(f"Idle wait before the run (`--wait-idle`): {'; '.join(waited)}.")
    w("")
    w("## Workload runs")
    w("")
    w("| Run | Workload | Per-run p95 (ms) | Per-run p99 (ms) | Per-run max (ms) | Spread | Load 1-min (start / max) | Other CPU (median / peak) | Contention | Verdict |")
    w("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |")
    timed = [r for r in runs if r["runs"]]
    for r in timed:
        c = r["contention"]
        w(f"| {r['run']} | `{r['workload']}` | {per_run(r['runs'], 'p95Ms')} | "
          f"{per_run(r['runs'], 'p99Ms')} | {per_run(r['runs'], 'maxMs')} | "
          f"{r['p95SpreadPercent']}% | {c['load1Start']} / {c['load1Max']} | {c['otherCpuMedian']}% / {c['otherCpuPeak']}% | "
          f"{'**contaminated**' if c['contaminated'] else 'clean'} | {r['verdict']} ({r['label']}) |")
    w("")
    for r in timed:
        c = r["contention"]
        if c["contaminated"]:
            w(f"- {r['run']} `{r['workload']}`: contaminated by {'; '.join(c['reasons'])}. Busiest others: "
              + ", ".join(f"{k} {v:.0f}%" for k, v in c["busiestOthers"]) + ".")
    w("")
    if fresh:
        w("## Sampled workloads")
        w("")
        w("Each workload takes 20 samples (contract C/W rule; a check that only counts failures may take fewer) and reports nearest-rank p50 / p95 / max over them. "
          "`fresh` starts the app once per sample; `in-process` repeats the action inside one running app (W). "
          "Memory is read inside the app at the event named.")
        w("")
        w("| Run | Workload | Process | Span | p50 / p95 / max (ms) | Samples | Failed | Peak RSS p50 (MiB) | PSS / private p50 (MiB) | Contention | Verdict |")
        w("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |")
        for f in fresh:
            for i, span in enumerate(f["spans"]):
                d = span["ms"]
                first = i == 0
                w(f"| {f['run'] if first else ''} | {'`' + f['workload'] + '`' if first else ''} | "
                  f"{f['process'] if first else ''} | "
                  f"{span['from']} → {span['to']} | {d['p50']:.1f} / {d['p95']:.1f} / {d['max']:.1f} | {d['samples']} | "
                  f"{f['failures'] if first else ''} | {mib(f['peakResidentMiB']) if first else ''} | "
                  f"{mib(f['privateMiB']) if first else ''} | "
                  f"{('**contaminated**' if f['contention']['contaminated'] else 'clean') if first else ''} | "
                  f"{f['verdict'] if first else ''} |")
        w("")
        for f in fresh:
            if f.get("verdictDetail"):
                w(f"- `{f['workload']}` ({f['run']}): {f['verdictDetail']}.")
        w("")
    observed = [r for r in runs + fresh if r.get("observations")]
    if observed:
        w("## One-shot readings")
        w("")
        for r in observed:
            w(f"- `{r['workload']}` ({r['run']}{', contaminated' if r['contention']['contaminated'] else ''}): "
              + ", ".join(f"{k} {v:,.1f}" if isinstance(v, float) else f"{k} {v}" for k, v in r["observations"].items())
              + ".")
        w("")
    w("## Budget rows")
    w("")
    w("| Row | Release bound | Coverage | Verdict | Detail |")
    w("| --- | --- | --- | --- | --- |")
    for row in summary["budgetRows"]:
        w(f"| {row['row']} | {row['release']} | {row['coverage']} | **{row['verdict']}** | {row['detail']}"
          + (f"; based on {row['basedOn']}" if row.get("basedOn") else "") + " |")
    w("")
    for r in runs:
        if r["verdictDetail"] != "no budget row" and r is [x for x in runs if x["workload"] == r["workload"]][-1]:
            w(f"- `{r['workload']}` ({r['run']}): {r['verdictDetail']}.")
    w("")
    w("## Workloads that do not exist yet")
    w("")
    for m in summary["missingWorkloads"]:
        w(f"- **{m['asked']}**: {m['needs']}.")
    if diag:
        w("")
        w("## Single-shot diagnostics (not harness workloads)")
        w("")
        w("These are timings that backend tests print once per run. They have no repetitions or percentiles and no budget verdict.")
        w("")
        for d in diag:
            w(f"- {d['run']} `{d['name']}` (load {d['load1Start']} at start): " + "; ".join(d["lines"]))
    with open(os.path.join(args.date_dir, "summary.md"), "w") as f:
        f.write("\n".join(out) + "\n")
    print(os.path.join(args.date_dir, "summary.md"))


if __name__ == "__main__":
    main()
