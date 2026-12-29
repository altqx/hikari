#!/usr/bin/env python3
"""Black-box #1909 harness for 50k search, replace, and export workloads.

Covers the five Search, Replace & Export black-box rows in docs/rewrite/perf.md:
  - blackbox.search.plain.50k
  - blackbox.search.regex.50k
  - blackbox.replace.all.50k
  - blackbox.export.ass_filters.50k
  - blackbox.export.srt.50k

Emits JSON reports accepted directly by `tools/rewrite/generate_perf.py --apply-rust`,
matching `tools/perf/blackbox-app.py`.

Drives `hikarisub` via `HIKARISUB_PERF_COMMANDS` / `HIKARISUB_PERF_COMMAND_OUT`.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import platform
import statistics
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "tools" / "rewrite"))

import generate_perf  # noqa: E402

QT_CELLS, _ = generate_perf.load_existing(REPO_ROOT / "docs" / "rewrite" / "perf.md")


def recorded_qt_p95_ms(workload: str) -> float:
    parsed = generate_perf.parse_numeric_value(QT_CELLS[workload].qt_baseline)
    if parsed is None:
        raise ValueError(f"no numeric Qt baseline for {workload} in docs/rewrite/perf.md")
    return generate_perf.to_base_unit(*parsed)[0]


@dataclass(frozen=True)
class WorkloadSpec:
    name: str
    qt_p95_ms: float
    default_samples: int

    @property
    def floor_ms(self) -> float:
        return self.qt_p95_ms * 0.50

    @property
    def aim_ms(self) -> float:
        return self.qt_p95_ms / 3.0


WORKLOADS: dict[str, WorkloadSpec] = {
    "blackbox.search.plain.50k": WorkloadSpec(
        name="blackbox.search.plain.50k",
        qt_p95_ms=recorded_qt_p95_ms("blackbox.search.plain.50k"),
        default_samples=50,
    ),
    "blackbox.search.regex.50k": WorkloadSpec(
        name="blackbox.search.regex.50k",
        qt_p95_ms=recorded_qt_p95_ms("blackbox.search.regex.50k"),
        default_samples=50,
    ),
    "blackbox.replace.all.50k": WorkloadSpec(
        name="blackbox.replace.all.50k",
        qt_p95_ms=recorded_qt_p95_ms("blackbox.replace.all.50k"),
        default_samples=10,
    ),
    "blackbox.export.ass_filters.50k": WorkloadSpec(
        name="blackbox.export.ass_filters.50k",
        qt_p95_ms=recorded_qt_p95_ms("blackbox.export.ass_filters.50k"),
        default_samples=10,
    ),
    "blackbox.export.srt.50k": WorkloadSpec(
        name="blackbox.export.srt.50k",
        qt_p95_ms=recorded_qt_p95_ms("blackbox.export.srt.50k"),
        default_samples=10,
    ),
}

DEFAULT_LINES = 50_000
PLAIN_QUERY = r"\pos("
REGEX_QUERY = r"\{\\pos\([0-9]+,[0-9]+\)"


def current_host() -> dict[str, Any]:
    cpu = platform.processor() or platform.machine() or "unknown"
    cpuinfo = Path("/proc/cpuinfo")
    if cpuinfo.is_file():
        for line in cpuinfo.read_text(encoding="utf-8", errors="replace").splitlines():
            if line.lower().startswith("model name"):
                _, _, rhs = line.partition(":")
                if rhs.strip():
                    cpu = rhs.strip()
                    break
    os_desc = f"{platform.system()} {platform.release()}".strip()
    logical = os.cpu_count() or 1
    compiler = f"python {platform.python_version()}"
    return {
        "cpu": cpu,
        "logicalCores": logical,
        "os": os_desc,
        "compiler": compiler,
        "fingerprint": f"{cpu}|{logical}|{os_desc}|{compiler}",
    }


def format_ass_timestamp(ms: int) -> str:
    return (
        f"{ms // 3_600_000}:{(ms // 60_000) % 60:02d}:"
        f"{(ms // 1_000) % 60:02d}.{(ms // 10) % 100:02d}"
    )


def mixed_text(i: int) -> str:
    parts: list[str] = []
    if i % 10 == 0:
        parts.append(f"{{\\pos({320 + i % 640},{40 + i % 600})\\c&H{100_000 + i % 800_000}&}}")
    if i % 13 == 0:
        parts.append(f"{{hidden note {i}}}")
    parts.append(f"{{\\i1}}Line {i}{{\\i0}} with some text")
    if i % 7 == 0:
        parts.append(" and a longer clause that wraps across the Grid column" * 6)
    if i % 17 == 0:
        parts.append(r"\Nsecond row")
    return "".join(parts)


def write_mixed_ass(path: Path, lines: int) -> None:
    if path.is_symlink():
        raise ValueError(f"refusing symlink fixture path: {path}")
    header = (
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n"
        "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, "
        "OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, "
        "Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, "
        "MarginV, Encoding\n"
        "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,"
        "100,100,0,0,1,2,1,2,20,20,20,1\n\n"
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, "
        "Effect, Text\n"
    )
    with path.open("w", encoding="utf-8", newline="\n") as handle:
        handle.write(header)
        for i in range(lines):
            start = i * 1_000
            kind = "Comment" if i % 50 == 0 else "Dialogue"
            handle.write(
                f"{kind}: 0,{format_ass_timestamp(start)},{format_ass_timestamp(start + 900)},"
                f"Default,,0,0,0,,{mixed_text(i)}\n"
            )


def nearest_rank(values: list[float], pct: float) -> float:
    if not values:
        raise ValueError("cannot compute percentile of empty sample list")
    ordered = sorted(values)
    idx = max(0, min(len(ordered) - 1, math.ceil((pct / 100.0) * len(ordered)) - 1))
    return ordered[idx]


def grade_against_baseline(spec: WorkloadSpec, p95_ms: float) -> tuple[str, float]:
    ratio = spec.qt_p95_ms / p95_ms if p95_ms > 0 else float("inf")
    if p95_ms <= spec.aim_ms:
        return f"pass (aim, {ratio:.2f}× faster)", ratio
    if p95_ms <= spec.floor_ms:
        return f"pass (floor, {ratio:.2f}× faster)", ratio
    return f"under floor ({ratio:.2f}× vs qt-final)", ratio


def summarize_benchmark(spec: WorkloadSpec, samples_ms: list[float]) -> dict[str, Any]:
    p50 = statistics.median(samples_ms)
    p95 = nearest_rank(samples_ms, 95.0)
    p99 = nearest_rank(samples_ms, 99.0)
    mx = max(samples_ms)
    status, speedup = grade_against_baseline(spec, p95)
    run = {"samples": len(samples_ms), "p50": p50, "p95": p95, "max": mx}
    return {
        "name": spec.name,
        "unit": "ms",
        "p50": p50,
        "p95": p95,
        "p99": p99,
        "max": mx,
        "p95SpreadPercent": 0.0,
        "runs": [run],
        "observations": {
            "qtP95Ms": spec.qt_p95_ms,
            "floorMs": round(spec.floor_ms, 2),
            "aimMs": round(spec.aim_ms, 2),
            "speedupVsQt": round(speedup, 2) if math.isfinite(speedup) else None,
            "status": status,
        },
    }


def build_command_requests(
    workload: str,
    samples: int,
    warmup: int,
    scratch_dir: Path,
) -> list[dict[str, Any]]:
    reqs: list[dict[str, Any]] = []
    if workload == "blackbox.search.plain.50k":
        for _ in range(warmup + samples):
            reqs.append(
                {
                    "id": "GLOBAL_FIND_REPLACE",
                    "args": {
                        "find": PLAIN_QUERY,
                        "regex": False,
                        "include_comments": True,
                    },
                }
            )
    elif workload == "blackbox.search.regex.50k":
        for _ in range(warmup + samples):
            reqs.append(
                {
                    "id": "GLOBAL_FIND_REPLACE",
                    "args": {
                        "find": REGEX_QUERY,
                        "regex": True,
                        "include_comments": True,
                    },
                }
            )
    elif workload == "blackbox.replace.all.50k":
        for _ in range(warmup + samples):
            reqs.append(
                {
                    "id": "GLOBAL_FIND_REPLACE",
                    "args": {
                        "find": PLAIN_QUERY,
                        "replace": "\\pos(0,",
                        "regex": False,
                        "replace_all": True,
                        "include_comments": True,
                    },
                    "settle_frames": 1,
                }
            )
            reqs.append(
                {
                    "id": "GLOBAL_FIND_REPLACE",
                    "args": {
                        "find": "\\pos(0,",
                        "replace": PLAIN_QUERY,
                        "regex": False,
                        "replace_all": True,
                        "include_comments": True,
                    },
                    "settle_frames": 1,
                }
            )
    elif workload == "blackbox.export.ass_filters.50k":
        for i in range(warmup + samples):
            out = scratch_dir / f"export-ass-{i}.ass"
            reqs.append(
                {
                    "id": "GLOBAL_EXPORT_SUBS_AS",
                    "args": {
                        "path": str(out),
                        "format": "ass",
                        "filters": ["Clean Tags", "Fix Styles"],
                    },
                }
            )
    elif workload == "blackbox.export.srt.50k":
        for i in range(warmup + samples):
            out = scratch_dir / f"export-srt-{i}.srt"
            reqs.append(
                {
                    "id": "GLOBAL_EXPORT_SUBS_AS",
                    "args": {"path": str(out), "format": "srt", "filters": []},
                }
            )
    else:
        raise ValueError(f"unknown workload: {workload}")
    return reqs


def run_workloads(
    app_bin: Path,
    fixture: Path,
    selected: list[str],
    samples_override: int | None,
    warmup: int,
    timeout_s: int,
) -> list[dict[str, Any]]:
    benchmarks: list[dict[str, Any]] = []
    with tempfile.TemporaryDirectory(prefix="hikari-bb-cmd-") as tmp:
        root = Path(tmp)
        for name in selected:
            spec = WORKLOADS[name]
            n_samples = samples_override or spec.default_samples
            work_dir = root / name.replace(".", "_")
            work_dir.mkdir(parents=True, exist_ok=True)
            user_dir = work_dir / "user"
            user_dir.mkdir()
            req_path = work_dir / "commands.jsonl"
            out_path = work_dir / "responses.jsonl"
            trace_path = work_dir / "trace.log"

            reqs = build_command_requests(name, n_samples, warmup, work_dir)
            req_path.write_text(
                "\n".join(json.dumps(r) for r in reqs) + "\n", encoding="utf-8"
            )

            env = os.environ.copy()
            env["HIKARISUB_USER_DIR"] = str(user_dir)
            env["HIKARISUB_PERF_COMMANDS"] = str(req_path)
            env["HIKARISUB_PERF_COMMAND_OUT"] = str(out_path)
            env["HIKARISUB_PERF_TRACE"] = str(trace_path)

            proc = subprocess.run(
                [str(app_bin), "--no-single-instance", "--quit-after-first-frame", str(fixture)],
                env=env,
                capture_output=True,
                text=True,
                timeout=timeout_s,
                check=False,
            )
            if proc.returncode != 0 or not out_path.is_file():
                raise RuntimeError(
                    f"{name} failed (exit={proc.returncode}): {proc.stderr.strip()}"
                )

            responses = [
                json.loads(line)
                for line in out_path.read_text(encoding="utf-8").splitlines()
                if line.strip()
            ]
            timed: list[float] = []
            for idx, resp in enumerate(responses):
                if not resp.get("ok"):
                    raise RuntimeError(
                        f"{name} command {resp.get('id')} failed: {resp.get('error')}"
                    )
                res = resp.get("result") or {}
                if name == "blackbox.replace.all.50k":
                    if int(res.get("replaced", 0)) <= 0:
                        raise RuntimeError(f"{name}: expected replaced > 0, got {res}")
                    if idx % 2 == 1:
                        continue
                elif name.startswith("blackbox.search."):
                    if int(res.get("matches", 0)) <= 0:
                        raise RuntimeError(f"{name}: expected matches > 0, got {res}")
                elif name.startswith("blackbox.export."):
                    if int(res.get("bytes", 0)) <= 0:
                        raise RuntimeError(f"{name}: expected bytes > 0, got {res}")
                timed.append(float(resp["elapsed_ns"]) / 1_000_000.0)
            kept = timed[warmup:]
            if len(kept) < n_samples:
                raise RuntimeError(f"{name}: expected {n_samples} samples, got {len(kept)}")
            benchmarks.append(summarize_benchmark(spec, kept[:n_samples]))
    return benchmarks


def format_markdown_summary(benchmarks: list[dict[str, Any]]) -> str:
    lines = [
        "| Workload | Samples | p50 (ms) | p95 (ms) | Qt p95 (ms) | Floor (ms) | Aim (ms) | Status |",
        "|---|---:|---:|---:|---:|---:|---:|---|",
    ]
    for row in benchmarks:
        obs = row["observations"]
        samples = row["runs"][0]["samples"] if row["runs"] else 0
        lines.append(
            f"| `{row['name']}` | {samples} | {row['p50']:.3f} | {row['p95']:.3f} | "
            f"{obs['qtP95Ms']:.2f} | {obs['floorMs']:.2f} | {obs['aimMs']:.2f} | {obs['status']} |"
        )
    return "\n".join(lines)


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Run #1909 50k search, replace, and export black-box benchmarks."
    )
    parser.add_argument("--app", type=Path, help="Path to hikarisub binary (required)")
    parser.add_argument("--fixture", type=Path, help="Existing ASS fixture path (otherwise generated)")
    parser.add_argument("--lines", type=int, default=DEFAULT_LINES, help="Lines in generated fixture")
    parser.add_argument(
        "--only",
        help=f"Comma-separated workload names ({', '.join(WORKLOADS)})",
    )
    parser.add_argument("--samples", type=int, help="Override timed sample count per workload")
    parser.add_argument("--warmup", type=int, default=2, help="Warmup iterations per workload")
    parser.add_argument("--timeout", type=int, default=300, help="Per-workload timeout in seconds")
    parser.add_argument("--out", type=Path, help="Write JSON report to this path")
    parser.add_argument("--summary", action="store_true", help="Print Markdown summary table")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(sys.argv[1:] if argv is None else argv)
    if args.lines <= 0:
        print("--lines must be positive", file=sys.stderr)
        return 2
    if args.warmup < 0:
        print("--warmup must be >= 0", file=sys.stderr)
        return 2
    if args.samples is not None and args.samples <= 0:
        print("--samples must be positive", file=sys.stderr)
        return 2

    if args.only:
        selected = [item.strip() for item in args.only.split(",") if item.strip()]
        unknown = [name for name in selected if name not in WORKLOADS]
        if unknown:
            print(f"unknown workloads: {', '.join(unknown)}", file=sys.stderr)
            return 2
    else:
        selected = list(WORKLOADS.keys())

    if args.app is None or not args.app.is_file():
        print("--app must point to an executable hikarisub binary", file=sys.stderr)
        return 2
    with tempfile.TemporaryDirectory(prefix="hikari-bb-fixture-") as tmp:
        fixture_path = args.fixture
        if fixture_path is None:
            fixture_path = Path(tmp) / f"mixed-{args.lines}.ass"
            write_mixed_ass(fixture_path, lines=args.lines)
        elif fixture_path.is_symlink() or not fixture_path.is_file():
            print(f"invalid fixture file: {fixture_path}", file=sys.stderr)
            return 2
        benchmarks = run_workloads(args.app, fixture_path, selected, args.samples, args.warmup, args.timeout)
    report = {
        "host": current_host(),
        "calibrated": True,
        "benchmarks": benchmarks,
        "fresh": [],
    }

    if args.out is not None:
        if args.out.is_symlink():
            print(f"refusing symlink output path: {args.out}", file=sys.stderr)
            return 2
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")

    if args.summary:
        print(format_markdown_summary(benchmarks))
    else:
        print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
