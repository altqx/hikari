#!/usr/bin/env python3
"""Run the UI end-to-end scenarios against the Qt reference and a Rust/GPUI binary, side by side.

    python3 -B tools/rewrite/ui_e2e/run.py --rust <bin> --out <dir> [--scenario X ...]

App profiles live in `<out>/_profiles` (the shared /tmp fills up under many workers).
Qt runs on display :122 and Rust on :123, in parallel per scenario;
`--jobs N` runs N scenarios at a time, each further job on the next two displays.
`--qt-results <dir>` reuses a previous run's Qt side instead of re-running the reference app.
"""

from __future__ import annotations

import argparse
import os
import queue
import shutil
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import fixtures  # noqa: E402
import report  # noqa: E402
from driver import QT_APPIMAGE, App, Display  # noqa: E402
from harness import run_scenario  # noqa: E402
from scenarios import SCENARIOS  # noqa: E402


def git_desc() -> str:
    root = Path(__file__).resolve().parents[3]
    return subprocess.run(["git", "-C", str(root), "log", "-1", "--format=%h %s"],
                          capture_output=True, text=True).stdout.strip()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--rust", help="hikarisub binary to test")
    ap.add_argument("--qt", default=QT_APPIMAGE, help="Qt reference AppImage (default: %(default)s)")
    ap.add_argument("--out", type=Path)
    ap.add_argument("--scenario", action="append", help="run only these (repeatable); see --list")
    ap.add_argument("--only", choices=["qt", "rust"], help="run one side only")
    ap.add_argument("--qt-results", type=Path, help="reuse Qt results from an earlier --out dir")
    ap.add_argument("--qt-display", type=int, default=122)
    ap.add_argument("--rust-display", type=int, default=123)
    ap.add_argument("--jobs", type=int, default=1, help="scenarios to run at the same time (default: 1)")
    ap.add_argument("--baseline", type=Path, help="also export a thumbnails-only copy of the report here")
    ap.add_argument("--label", help="what the Rust binary was built from (default: this checkout's HEAD)")
    ap.add_argument("--list", action="store_true")
    args = ap.parse_args()

    if args.list:
        for sc in SCENARIOS:
            print(f"{sc.name:16} {sc.title}")
        return 0
    if not args.out:
        ap.error("--out <dir> is required")
    chosen = [s for s in SCENARIOS if not args.scenario or s.name in args.scenario]
    if not chosen:
        ap.error(f"no scenario matches {args.scenario}")
    sides = ["qt", "rust"] if not args.only else [args.only]
    if args.qt_results:
        sides = [s for s in sides if s != "qt"]
    if "rust" in sides and not args.rust:
        ap.error("--rust <binary> is required unless --only qt")

    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    media = fixtures.write_media(out / "_fixtures")
    os.environ.setdefault("UI_E2E_PROFILE_ROOT", str(out / "_profiles"))
    if args.qt_results and args.qt_results.resolve() != out:
        for sc in chosen:
            src = args.qt_results / sc.name / "qt"
            if src.exists():
                shutil.rmtree(out / sc.name / "qt", ignore_errors=True)
                shutil.copytree(src, out / sc.name / "qt")

    started = time.time()
    waiting = queue.SimpleQueue()
    for sc in chosen:
        waiting.put(sc)

    def work(job: int):
        apps = {}
        if "qt" in sides:
            apps["qt"] = App("qt", Display(args.qt_display + 2 * job).start(), binary=args.qt)
        if "rust" in sides:
            apps["rust"] = App("rust", Display(args.rust_display + 2 * job).start(),
                               binary=str(Path(args.rust).resolve()))
        with ThreadPoolExecutor(max_workers=len(apps) or 1) as pool:
            while True:
                try:
                    sc = waiting.get_nowait()
                except queue.Empty:
                    break
                futures = {k: pool.submit(run_scenario, sc, app, out, media) for k, app in apps.items()}
                for kind, fut in futures.items():
                    rec = fut.result()
                    statuses = " ".join(s["status"][0] for s in rec["steps"])
                    print(f"{sc.name:16} {kind:5} {rec['seconds']:6.1f}s  {statuses}", flush=True)
        for app in apps.values():
            app.display.stop()

    with ThreadPoolExecutor(max_workers=args.jobs) as workers:
        list(workers.map(work, range(args.jobs)))

    meta = {
        "rust binary": args.rust or "-",
        "rust built from": args.label or git_desc(),
        "qt reference": args.qt,
        "screen": "Xvfb 1600x1000, openbox, main window 1280x800 at 0,0",
        "run time": f"{time.time() - started:.0f}s on {time.strftime('%Y-%m-%d %H:%M')}",
    }
    summary = report.build(out, chosen if not args.scenario else SCENARIOS, meta=meta)
    c = report.counts(summary)
    print(" ".join(f"{k}={v}" for k, v in c.items()))
    print(f"report: {out / 'index.html'}")
    if args.baseline:
        report.export_baseline(out, args.baseline)
        print(f"baseline copy: {args.baseline}")
    return 0 if sum(c.values()) == c["same"] + c["Qt reference failed"] else 1


if __name__ == "__main__":
    sys.exit(main())
