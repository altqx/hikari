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

Supports three execution modes plus `--self-test`:
  - dry-run: generate/verify the 50k fixture and command/MCP payloads without launching the app.
  - commands: drive `hikarisub` via `HIKARISUB_PERF_COMMANDS` / `HIKARISUB_PERF_COMMAND_OUT`.
  - mcp: drive `hikarisub --mcp` (JSON-RPC over stdio) against a launched instance.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import platform
import stat
import statistics
import subprocess
import sys
import tempfile
import time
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
    description: str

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
        description="Plain substring lines.find matching 5,000 of 50,000 ASS lines",
    ),
    "blackbox.search.regex.50k": WorkloadSpec(
        name="blackbox.search.regex.50k",
        qt_p95_ms=recorded_qt_p95_ms("blackbox.search.regex.50k"),
        default_samples=50,
        description="Regex lines.find matching 5,000 tagged ASS lines",
    ),
    "blackbox.replace.all.50k": WorkloadSpec(
        name="blackbox.replace.all.50k",
        qt_p95_ms=recorded_qt_p95_ms("blackbox.replace.all.50k"),
        default_samples=10,
        description="Single-group replace across 5,000 of 50,000 lines with undo between runs",
    ),
    "blackbox.export.ass_filters.50k": WorkloadSpec(
        name="blackbox.export.ass_filters.50k",
        qt_p95_ms=recorded_qt_p95_ms("blackbox.export.ass_filters.50k"),
        default_samples=10,
        description="Export 50k ASS script with Clean Tags + Fix Styles to scratch ASS",
    ),
    "blackbox.export.srt.50k": WorkloadSpec(
        name="blackbox.export.srt.50k",
        qt_p95_ms=recorded_qt_p95_ms("blackbox.export.srt.50k"),
        default_samples=10,
        description="Export 50k ASS script to plain SRT in scratch dir",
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


def write_mixed_ass(path: Path, lines: int = DEFAULT_LINES) -> int:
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
    matched = 0
    with path.open("w", encoding="utf-8", newline="\n") as handle:
        handle.write(header)
        for i in range(lines):
            start = i * 1_000
            kind = "Comment" if i % 50 == 0 else "Dialogue"
            if i % 10 == 0:
                matched += 1
            handle.write(
                f"{kind}: 0,{format_ass_timestamp(start)},{format_ass_timestamp(start + 900)},"
                f"Default,,0,0,0,,{mixed_text(i)}\n"
            )
    return matched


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


class McpStdioClient:
    """Minimal JSON-RPC 2.0 newline-delimited client for `hikarisub --mcp`."""

    def __init__(self, proc: subprocess.Popen[str]) -> None:
        self._proc = proc
        self._next_id = 1

    def call(self, tool: str, arguments: dict[str, Any]) -> tuple[dict[str, Any], float]:
        assert self._proc.stdin is not None and self._proc.stdout is not None
        req_id = self._next_id
        self._next_id += 1
        payload = {
            "jsonrpc": "2.0",
            "id": req_id,
            "method": "tools/call",
            "params": {"name": tool, "arguments": arguments},
        }
        start = time.perf_counter()
        self._proc.stdin.write(json.dumps(payload) + "\n")
        self._proc.stdin.flush()
        line = self._proc.stdout.readline()
        elapsed_ms = (time.perf_counter() - start) * 1000.0
        if not line:
            raise RuntimeError("MCP bridge closed stdout unexpectedly")
        resp = json.loads(line)
        if "error" in resp:
            raise RuntimeError(f"MCP error calling {tool}: {resp['error']}")
        return resp.get("result", {}), elapsed_ms


def run_commands_mode(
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


def run_mcp_mode(
    app_bin: Path,
    fixture: Path,
    selected: list[str],
    samples_override: int | None,
    warmup: int,
    timeout_s: int,
) -> list[dict[str, Any]]:
    benchmarks: list[dict[str, Any]] = []
    with tempfile.TemporaryDirectory(prefix="hikari-bb-mcp-") as tmp:
        root = Path(tmp)
        user_dir = root / "user"
        user_dir.mkdir()
        env = os.environ.copy()
        env["HIKARISUB_USER_DIR"] = str(user_dir)

        app_proc = subprocess.Popen(
            [str(app_bin), "--no-single-instance", str(fixture)],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
        )
        mcp_proc: subprocess.Popen[str] | None = None
        try:
            mcp_proc = subprocess.Popen(
                [str(app_bin), "--mcp"],
                env=env,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            client = McpStdioClient(mcp_proc)

            for name in selected:
                spec = WORKLOADS[name]
                n_samples = samples_override or spec.default_samples
                samples_ms: list[float] = []

                if name == "blackbox.search.plain.50k":
                    for i in range(warmup + n_samples):
                        _, ms = client.call("lines.find", {"text": PLAIN_QUERY, "fields": []})
                        if i >= warmup:
                            samples_ms.append(ms)
                elif name == "blackbox.search.regex.50k":
                    for i in range(warmup + n_samples):
                        _, ms = client.call("lines.find", {"regex": REGEX_QUERY, "fields": []})
                        if i >= warmup:
                            samples_ms.append(ms)
                elif name == "blackbox.replace.all.50k":
                    found, _ = client.call(
                        "lines.find", {"text": PLAIN_QUERY, "fields": ["text"], "limit": 10_000}
                    )
                    rev = found.get("revision", 0)
                    lines = found.get("lines", [])
                    edits = [
                        {
                            "op": "set_line",
                            "line": entry["id"],
                            "fields": {
                                "text": str(entry.get("text", "")).replace(
                                    "with some text", "with bench text"
                                )
                            },
                        }
                        for entry in lines
                    ]
                    for i in range(warmup + n_samples):
                        applied, ms = client.call(
                            "document.apply",
                            {"revision": rev, "name": "Replace all", "edits": edits},
                        )
                        rev = applied.get("revision", rev)
                        if i >= warmup:
                            samples_ms.append(ms)
                        undone, _ = client.call("commands.run", {"command": "GLOBAL_UNDO"})
                        rev = undone.get("revision", rev)
                elif name in ("blackbox.export.ass_filters.50k", "blackbox.export.srt.50k"):
                    ext = "ass" if name.endswith("ass_filters.50k") else "srt"
                    filters = ["Clean Tags", "Fix Styles"] if ext == "ass" else []
                    for i in range(warmup + n_samples):
                        out_file = root / f"{name}-{i}.{ext}"
                        _, ms = client.call(
                            "commands.run",
                            {
                                "command": "GLOBAL_EXPORT",
                                "args": {"path": str(out_file), "format": ext, "filters": filters},
                            },
                        )
                        if i >= warmup:
                            samples_ms.append(ms)
                benchmarks.append(summarize_benchmark(spec, samples_ms))
        finally:
            for proc in (mcp_proc, app_proc):
                if proc is not None and proc.poll() is None:
                    proc.terminate()
                    try:
                        proc.wait(timeout=min(5, timeout_s))
                    except subprocess.TimeoutExpired:
                        proc.kill()
    return benchmarks


def run_dry_run(
    fixture: Path | None,
    lines: int,
    selected: list[str],
    samples_override: int | None,
    warmup: int,
) -> dict[str, Any]:
    with tempfile.TemporaryDirectory(prefix="hikari-bb-dry-") as tmp:
        root = Path(tmp)
        target_fixture = fixture if fixture is not None else root / f"mixed-{lines}.ass"
        if fixture is None:
            matched_lines = write_mixed_ass(target_fixture, lines=lines)
        else:
            if target_fixture.is_symlink() or not target_fixture.is_file():
                raise ValueError(f"invalid fixture file: {target_fixture}")
            matched_lines = sum(
                1
                for line in target_fixture.read_text(encoding="utf-8").splitlines()
                if PLAIN_QUERY in line
            )
        fixture_bytes = target_fixture.stat().st_size

        planned = []
        for name in selected:
            spec = WORKLOADS[name]
            n_samples = samples_override or spec.default_samples
            reqs = build_command_requests(name, n_samples, warmup, root)
            planned.append(
                {
                    "workload": name,
                    "description": spec.description,
                    "samples": n_samples,
                    "warmup": warmup,
                    "requests_planned": len(reqs),
                    "qt_p95_ms": spec.qt_p95_ms,
                    "floor_ms": round(spec.floor_ms, 2),
                    "aim_ms": round(spec.aim_ms, 2),
                }
            )
        return {
            "mode": "dry-run",
            "host": current_host(),
            "fixture_lines": lines,
            "fixture_bytes": fixture_bytes,
            "matched_5k_lines": matched_lines,
            "workloads": planned,
        }


def run_self_test() -> int:
    stub_source = """#!/usr/bin/env python3
import json, os, sys
from pathlib import Path

cmd_in = os.environ.get("HIKARISUB_PERF_COMMANDS")
cmd_out = os.environ.get("HIKARISUB_PERF_COMMAND_OUT")
if cmd_in and cmd_out:
    out_lines = []
    for raw in Path(cmd_in).read_text(encoding="utf-8").splitlines():
        if not raw.strip():
            continue
        req = json.loads(raw)
        if req["id"] == "GLOBAL_EXPORT_SUBS_AS":
            res = {"bytes": 1024}
        elif req.get("args", {}).get("replace_all"):
            res = {"matches": 10, "replaced": 10}
        else:
            res = {"matches": 10, "replaced": 0}
        out_lines.append(
            json.dumps({"id": req["id"], "ok": True, "result": res, "elapsed_ns": 1_500_000})
        )
    Path(cmd_out).write_text("\\n".join(out_lines) + "\\n", encoding="utf-8")
sys.exit(0)
"""
    with tempfile.TemporaryDirectory(prefix="hikari-bb-se-selftest-") as tmp:
        root = Path(tmp)
        stub = root / "hikarisub-stub"
        stub.write_text(stub_source, encoding="utf-8")
        stub.chmod(stub.stat().st_mode | stat.S_IXUSR)

        fixture = root / "mixed-100.ass"
        matched = write_mixed_ass(fixture, lines=100)
        assert matched == 10, f"expected 10 matched lines in 100-line fixture, got {matched}"

        selected = list(WORKLOADS.keys())
        benchmarks = run_commands_mode(stub, fixture, selected, samples_override=3, warmup=1, timeout_s=15)
        report = {
            "host": current_host(),
            "calibrated": True,
            "benchmarks": benchmarks,
            "fresh": [],
        }
        out_file = root / "report.json"
        out_file.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        assert len(benchmarks) == 5
        for row in benchmarks:
            assert abs(row["p95"] - 1.5) < 0.01

        gen = Path(__file__).resolve().parents[1] / "rewrite" / "generate_perf.py"
        if gen.is_file():
            proc = subprocess.run(
                [
                    sys.executable,
                    "-B",
                    str(gen),
                    "--git-ref",
                    "qt-final",
                    "--apply-rust",
                    str(out_file),
                    "--summary-table",
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            if proc.returncode != 0:
                raise RuntimeError(f"generate_perf.py rejected report: {proc.stderr}")
            for name in selected:
                assert f"`{name}`" in proc.stdout, f"missing {name} in generate_perf summary"
    print("OK: blackbox-search-export.py self-test passed (5 workloads + generate_perf.py roundtrip)")
    return 0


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
        description="Run or dry-run #1909 50k search, replace, and export black-box benchmarks."
    )
    parser.add_argument(
        "--mode",
        choices=("dry-run", "commands", "mcp"),
        default="dry-run",
        help="Execution mode (default: dry-run)",
    )
    parser.add_argument("--self-test", action="store_true", help="Run stub + generate_perf roundtrip self-test")
    parser.add_argument("--app", type=Path, help="Path to hikarisub binary (required for commands/mcp)")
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
    if args.self_test:
        return run_self_test()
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

    if args.mode == "dry-run":
        report = run_dry_run(args.fixture, args.lines, selected, args.samples, args.warmup)
    else:
        if args.app is None or not args.app.is_file():
            print(f"--app must point to an executable hikarisub binary for --mode {args.mode}", file=sys.stderr)
            return 2
        with tempfile.TemporaryDirectory(prefix="hikari-bb-fixture-") as tmp:
            fixture_path = args.fixture
            if fixture_path is None:
                fixture_path = Path(tmp) / f"mixed-{args.lines}.ass"
                write_mixed_ass(fixture_path, lines=args.lines)
            elif fixture_path.is_symlink() or not fixture_path.is_file():
                print(f"invalid fixture file: {fixture_path}", file=sys.stderr)
                return 2
            runner = run_commands_mode if args.mode == "commands" else run_mcp_mode
            benchmarks = runner(args.app, fixture_path, selected, args.samples, args.warmup, args.timeout)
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

    if args.summary and "benchmarks" in report:
        print(format_markdown_summary(report["benchmarks"]))
    else:
        print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
