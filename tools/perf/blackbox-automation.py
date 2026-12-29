#!/usr/bin/env python3
"""Black-box Automation macro & Karaoke templater harness (#1909).

Measures `blackbox.automation.macro.50k` (bench_touch_all.lua on 50k lines) and
`blackbox.karaoke.template_run` (kara-templater-hikari.lua on ke4.ass) against
the real `hikarisub` binary via `HIKARISUB_PERF_COMMANDS` /
`HIKARISUB_PERF_COMMAND_OUT`.
"""
from __future__ import annotations

import argparse
import json
import math
import os
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any

BENCH_TOUCH_ALL_LUA = """\
script_name = "Bench Touch All"
script_description = "Touches every dialogue line for blackbox.automation.macro.50k"

local function touch_all(subs)
    for i = 1, #subs do
        local line = subs[i]
        if line.class == "dialogue" and not line.comment then
            line.text = line.text .. " "
            subs[i] = line
        end
    end
end

aegisub.register_macro("Bench Touch All", script_description, touch_all)
"""


def build_mixed_ass(line_count: int) -> str:
    """Return a deterministic mixed ASS script with `line_count` dialogue lines."""
    parts = [
        "[Script Info]\n"
        "ScriptType: v4.00+\n"
        "PlayResX: 1920\n"
        "PlayResY: 1080\n"
        "ScaledBorderAndShadow: yes\n\n"
        "[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, "
        "OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, "
        "ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, "
        "MarginL, MarginR, MarginV, Encoding\n"
        "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,"
        "0,0,0,0,100,100,0,0,1,2,2,2,20,20,20,1\n\n"
        "[Events]\n"
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    ]
    for i in range(line_count):
        start_cs = i * 10
        end_cs = start_cs + 80
        sh, sm, ss, sc = (
            start_cs // 360000,
            (start_cs // 6000) % 60,
            (start_cs // 100) % 60,
            start_cs % 100,
        )
        eh, em, es, ec = (
            end_cs // 360000,
            (end_cs // 6000) % 60,
            (end_cs // 100) % 60,
            end_cs % 100,
        )
        prefix = r"{\an8}" if i % 4 == 0 else ""
        parts.append(
            f"Dialogue: 0,{sh}:{sm:02d}:{ss:02d}.{sc:02d},"
            f"{eh}:{em:02d}:{es:02d}.{ec:02d},Default,,0,0,0,,{prefix}Line {i}\n"
        )
    return "".join(parts)


def percentile(values: list[float], pct: float) -> float:
    if not values:
        raise ValueError("no samples")
    ordered = sorted(values)
    idx = max(0, min(len(ordered) - 1, math.ceil(pct / 100.0 * len(ordered)) - 1))
    return ordered[idx]


def build_command_lines(command_id: str, args: dict[str, Any], total_runs: int) -> str:
    return "\n".join(
        json.dumps({"id": command_id, "args": args, "settle_frames": 1})
        for _ in range(total_runs)
    ) + "\n"


def parse_command_responses(text: str, expected_id: str, expected_count: int) -> list[dict[str, Any]]:
    rows = [json.loads(line) for line in text.splitlines() if line.strip()]
    if len(rows) != expected_count:
        raise RuntimeError(
            f"expected {expected_count} command responses for {expected_id}, got {len(rows)}"
        )
    for i, row in enumerate(rows):
        if row.get("id") != expected_id:
            raise RuntimeError(f"response {i}: expected id {expected_id!r}, got {row.get('id')!r}")
        if not row.get("ok"):
            raise RuntimeError(f"response {i} failed: {row.get('error')}")
        if not isinstance(row.get("elapsed_ns"), int) or row["elapsed_ns"] < 0:
            raise RuntimeError(f"response {i}: invalid elapsed_ns {row.get('elapsed_ns')!r}")
    return rows


def summarize_samples(name: str, samples_ms: list[float], extra: dict[str, Any]) -> dict[str, Any]:
    return {
        "name": name,
        "unit": "ms",
        "runs": len(samples_ms),
        "p50": round(percentile(samples_ms, 50.0), 2),
        "p95": round(percentile(samples_ms, 95.0), 2),
        "samples_ms": [round(v, 2) for v in samples_ms],
        **extra,
    }


def run_app_workload(
    binary: Path,
    doc_path: Path,
    command_id: str,
    command_args: dict[str, Any],
    warmup: int,
    runs: int,
    work_dir: Path,
    timeout_s: float,
) -> list[dict[str, Any]]:
    total = warmup + runs
    req_path = work_dir / f"{command_id}.requests.jsonl"
    out_path = work_dir / f"{command_id}.responses.jsonl"
    req_path.write_text(build_command_lines(command_id, command_args, total), encoding="utf-8")

    user_dir = work_dir / f"{command_id}.user"
    cache_dir = work_dir / f"{command_id}.cache"
    user_dir.mkdir(parents=True, exist_ok=True)
    cache_dir.mkdir(parents=True, exist_ok=True)

    env = os.environ.copy()
    env["HIKARISUB_USER_DIR"] = str(user_dir)
    env["HIKARI_USER_FOLDER"] = str(user_dir)
    env["XDG_CACHE_HOME"] = str(cache_dir)
    env["HIKARISUB_PERF_COMMANDS"] = str(req_path)
    env["HIKARISUB_PERF_COMMAND_OUT"] = str(out_path)
    env["HIKARISUB_PERF_QUIT_AFTER"] = "first_frame"

    proc = subprocess.run(
        [
            str(binary),
            "--no-single-instance",
            "--quit-after-first-frame",
            str(doc_path),
        ],
        env=env,
        capture_output=True,
        text=True,
        timeout=timeout_s,
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"hikarisub exited {proc.returncode} for {command_id}\n"
            f"stdout:\n{proc.stdout}\nstderr:\n{proc.stderr}"
        )
    if not out_path.is_file():
        raise RuntimeError(f"missing command response file {out_path}")
    rows = parse_command_responses(out_path.read_text(encoding="utf-8"), command_id, total)
    return rows[warmup:]


def run_macro_workload(
    binary: Path,
    lines: int,
    warmup: int,
    runs: int,
    work_dir: Path,
    timeout_s: float,
) -> dict[str, Any]:
    doc_path = work_dir / "bench_50k.ass"
    script_path = work_dir / "bench_touch_all.lua"
    doc_path.write_text(build_mixed_ass(lines), encoding="utf-8")
    script_path.write_text(BENCH_TOUCH_ALL_LUA, encoding="utf-8")

    measured = run_app_workload(
        binary=binary,
        doc_path=doc_path,
        command_id="automation.run_macro",
        command_args={"script": str(script_path), "macro": "Bench Touch All"},
        warmup=warmup,
        runs=runs,
        work_dir=work_dir,
        timeout_s=timeout_s,
    )
    for i, row in enumerate(measured):
        after = row.get("result", {}).get("lines_after")
        if after != lines:
            raise RuntimeError(f"macro run {i}: expected {lines} lines_after, got {after!r}")
    samples_ms = [row["elapsed_ns"] / 1_000_000.0 for row in measured]
    return summarize_samples("blackbox.automation.macro.50k", samples_ms, {"lines": lines})


def run_karaoke_workload(
    binary: Path,
    ke4_path: Path,
    templater_path: Path,
    warmup: int,
    runs: int,
    work_dir: Path,
    timeout_s: float,
) -> dict[str, Any]:
    if not ke4_path.is_file():
        raise RuntimeError(f"missing karaoke fixture: {ke4_path}")
    if not templater_path.is_file():
        raise RuntimeError(f"missing karaoke templater: {templater_path}")
    doc_copy = work_dir / "ke4.ass"
    doc_copy.write_bytes(ke4_path.read_bytes())

    measured = run_app_workload(
        binary=binary,
        doc_path=doc_copy,
        command_id="karaoke.apply_template",
        command_args={"script": str(templater_path)},
        warmup=warmup,
        runs=runs,
        work_dir=work_dir,
        timeout_s=timeout_s,
    )
    fx_counts = [row.get("result", {}).get("generated_fx_lines", 0) for row in measured]
    if any(c <= 0 for c in fx_counts):
        raise RuntimeError(f"expected generated_fx_lines > 0, got {fx_counts}")
    samples_ms = [row["elapsed_ns"] / 1_000_000.0 for row in measured]
    return summarize_samples(
        "blackbox.karaoke.template_run",
        samples_ms,
        {"generated_fx_lines": fx_counts[-1]},
    )


def write_report(path: Path, results: list[dict[str, Any]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"benchmarks": results}, indent=2) + "\n", encoding="utf-8")


def self_test() -> None:
    ass = build_mixed_ass(12)
    assert ass.count("Dialogue:") == 12
    assert r"{\an8}Line 0" in ass
    reqs = build_command_lines("automation.run_macro", {"script": "/tmp/a.lua"}, 3)
    parsed_reqs = [json.loads(line) for line in reqs.splitlines()]
    assert len(parsed_reqs) == 3 and parsed_reqs[0]["id"] == "automation.run_macro"
    raw = "\n".join(
        json.dumps(
            {
                "id": "karaoke.apply_template",
                "ok": True,
                "result": {"generated_fx_lines": 42},
                "elapsed_ns": ns,
            }
        )
        for ns in (12_000_000, 15_000_000, 11_000_000, 20_000_000, 14_000_000)
    )
    rows = parse_command_responses(raw, "karaoke.apply_template", 5)
    summary = summarize_samples(
        "blackbox.karaoke.template_run",
        [r["elapsed_ns"] / 1_000_000.0 for r in rows],
        {"generated_fx_lines": 42},
    )
    assert summary["p50"] == 14.0
    assert summary["p95"] == 20.0


def main() -> int:
    repo_root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, help="Path to release hikarisub binary")
    parser.add_argument(
        "--workload",
        choices=("all", "macro", "karaoke"),
        default="all",
    )
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--warmup", type=int, default=1)
    parser.add_argument("--lines", type=int, default=50_000)
    parser.add_argument(
        "--ke4",
        type=Path,
        default=repo_root / "tests/backends/karaoke-corpus/ke4.ass",
    )
    parser.add_argument(
        "--templater",
        type=Path,
        default=repo_root / "tests/backends/karaoke-corpus/kara-templater-hikari.lua",
    )
    parser.add_argument("--timeout", type=float, default=300.0)
    parser.add_argument("--out", type=Path, help="Optional JSON summary output path")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()

    if args.self_test:
        self_test()
        print("blackbox-automation.py self-test ok")
        return 0

    if not args.binary or not args.binary.is_file():
        parser.error("--binary must point to an executable hikarisub binary")

    results: list[dict[str, Any]] = []
    with tempfile.TemporaryDirectory(prefix="hikari-bb-auto-") as tmp:
        work_dir = Path(tmp)
        if args.workload in ("all", "macro"):
            results.append(
                run_macro_workload(
                    binary=args.binary,
                    lines=args.lines,
                    warmup=args.warmup,
                    runs=args.runs,
                    work_dir=work_dir,
                    timeout_s=args.timeout,
                )
            )
        if args.workload in ("all", "karaoke"):
            results.append(
                run_karaoke_workload(
                    binary=args.binary,
                    ke4_path=args.ke4,
                    templater_path=args.templater,
                    warmup=args.warmup,
                    runs=args.runs,
                    work_dir=work_dir,
                    timeout_s=args.timeout,
                )
            )

    if args.out:
        write_report(args.out, results)
    for item in results:
        print(
            f"{item['name']}: p95 {item['p95']:.2f} ms "
            f"(p50 {item['p50']:.2f} ms, runs={item['runs']})"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
