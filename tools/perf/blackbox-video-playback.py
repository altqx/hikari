#!/usr/bin/env python3
"""Black-box 1080p video + heavy ASS playback harness for blackbox.video.playback.1080p (#1909).

Matches the qt-final workload boundary: opens slowseek.mkv with the exact 24-pair
heavyScript from qt-final:tests/perf/heavy_script.cpp, starts continuous playback
via HIKARISUB_PERF_COMMANDS (VIDEO_PLAY_PAUSE), runs for 10 s (--duration-ms),
and records whole-tree CPU time per presented video frame, frame-interval
percentiles, dropped frames, and median/peak PSS.
"""
from __future__ import annotations

import argparse
import json
import math
import os
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any

PLAYBACK_TRACE_RE = re.compile(
    r"^video\.playback\s+"
    r"presented=(?P<presented>\d+)\s+"
    r"dropped=(?P<dropped>\d+)\s+"
    r"samples=(?P<samples>\d+)\s+"
    r"p50_ms=(?P<p50_ms>[0-9.]+)\s+"
    r"p95_ms=(?P<p95_ms>[0-9.]+)\s+"
    r"p99_ms=(?P<p99_ms>[0-9.]+)\s+"
    r"rss=(?P<rss>\d+)\s+"
    r"peak=(?P<peak>\d+)\s+"
    r"pss=(?P<pss>\d+)$"
)


def build_heavy_script() -> str:
    """Return the exact 24-pair ASS script from qt-final:tests/perf/heavy_script.cpp."""
    parts = [
        "[Script Info]\n"
        "ScriptType: v4.00+\n"
        "PlayResX: 1920\n"
        "PlayResY: 1080\n"
        "ScaledBorderAndShadow: yes\n\n"
        "[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, "
        "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, "
        "BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
        "Style: Sign,Titillium Web,64,&H00F0F0F0,&H000000FF,&H00202020,&H80000000,"
        "1,0,0,0,100,100,0,0,1,4,3,5,40,40,40,1\n\n"
        "[Events]\n"
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    ]
    for i in range(24):
        x = 160 + (i % 6) * 320
        y = 140 + (i // 6) * 260
        blur = 2 + (i % 4)
        frz = ((i * 7) % 30) - 15
        parts.append(
            f"Dialogue: 0,0:00:00.00,0:01:00.00,Sign,,0,0,0,,"
            f"{{\\move({x},{y},{x + 40},{y + 20})\\blur{blur}\\frz{frz}\\fad(300,300)"
            f"\\clip(m {x - 200} {y - 120} l {x + 200} {y - 100} {x + 180} {y + 120} {x - 180} {y + 100})}}"
            f"Sign {i} the heavy one\n"
            f"Dialogue: 1,0:00:00.00,0:01:00.00,Sign,,0,0,0,,"
            f"{{\\pos({x},{y + 60})\\blur2\\bord2\\p1}}m 0 0 b 40 -30 "
            f"120 -30 160 0 b 120 30 40 30 0 0{{\\p0}}\n"
        )
    return "".join(parts)


def read_loadavg() -> str:
    try:
        return " ".join(Path("/proc/loadavg").read_text(encoding="utf-8").split()[:3])
    except OSError:
        return "unknown"


def read_top_processes(limit: int = 8) -> list[str]:
    try:
        out = subprocess.check_output(
            ["ps", "-eo", "pid,pcpu,comm", "--sort=-pcpu"],
            text=True,
            timeout=5,
            shell=False,
        )
    except (OSError, subprocess.SubprocessError):
        return []
    lines = [line.strip() for line in out.splitlines() if line.strip()]
    return lines[: limit + 1]


def list_tree_pids(root_pid: int) -> set[int]:
    seen: set[int] = set()
    stack = [root_pid]
    while stack:
        pid = stack.pop()
        if pid in seen or pid <= 0:
            continue
        proc_dir = Path(f"/proc/{pid}")
        if not proc_dir.is_dir():
            continue
        seen.add(pid)
        task_dir = proc_dir / "task"
        try:
            for tid_entry in task_dir.iterdir():
                children_file = tid_entry / "children"
                try:
                    for tok in children_file.read_text(encoding="utf-8").split():
                        child = int(tok)
                        if child not in seen:
                            stack.append(child)
                except (OSError, ValueError):
                    continue
        except OSError:
            continue
    return seen


def read_pid_cpu_ticks(pid: int) -> int | None:
    try:
        raw = Path(f"/proc/{pid}/stat").read_text(encoding="utf-8")
    except OSError:
        return None
    rparen = raw.rfind(")")
    if rparen < 0:
        return None
    fields = raw[rparen + 2 :].split()
    if len(fields) < 13:
        return None
    try:
        utime = int(fields[11])
        stime = int(fields[12])
    except ValueError:
        return None
    return utime + stime


def read_pid_pss_bytes(pid: int) -> int:
    try:
        raw = Path(f"/proc/{pid}/smaps_rollup").read_text(encoding="utf-8")
    except OSError:
        return 0
    for line in raw.splitlines():
        if line.startswith("Pss:"):
            parts = line.split()
            if len(parts) >= 2:
                try:
                    return int(parts[1]) * 1024
                except ValueError:
                    return 0
    return 0


def parse_playback_trace(text: str) -> dict[str, Any] | None:
    for line in text.splitlines():
        m = PLAYBACK_TRACE_RE.match(line.strip())
        if m:
            return {
                "presented_frames": int(m.group("presented")),
                "dropped_frames": int(m.group("dropped")),
                "sample_count": int(m.group("samples")),
                "p50_ms": float(m.group("p50_ms")),
                "p95_ms": float(m.group("p95_ms")),
                "p99_ms": float(m.group("p99_ms")),
                "rss_bytes": int(m.group("rss")),
                "peak_bytes": int(m.group("peak")),
                "pss_bytes": int(m.group("pss")),
            }
    return None


def cleanup_process_tree(proc: subprocess.Popen[str], tracked_pids: set[int]) -> None:
    """Explicitly terminate and reap the spawned process and any tracked children."""
    descendants = sorted(p for p in (tracked_pids | list_tree_pids(proc.pid)) if p != proc.pid)
    if proc.poll() is None:
        try:
            proc.terminate()
        except OSError:
            pass
    for pid in descendants:
        try:
            os.kill(pid, signal.SIGTERM)
        except OSError:
            pass
    try:
        proc.wait(timeout=5.0)
    except subprocess.TimeoutExpired:
        try:
            proc.kill()
        except OSError:
            pass
        try:
            proc.wait(timeout=5.0)
        except subprocess.TimeoutExpired:
            pass
    for pid in descendants:
        try:
            os.kill(pid, signal.SIGKILL)
        except OSError:
            pass


def parse_jsonl(text: str) -> list[dict[str, Any]]:
    items: list[dict[str, Any]] = []
    for line in text.splitlines():
        trimmed = line.strip()
        if not trimmed or trimmed.startswith("#"):
            continue
        parsed = json.loads(trimmed)
        if isinstance(parsed, dict):
            items.append(parsed)
    return items


def run_once(
    hikarisub: Path,
    video: Path,
    duration_ms: int,
    sample_interval_s: float,
    keep_temp: bool,
    ass_out: Path | None,
) -> dict[str, Any]:
    clk_tck = float(os.sysconf("SC_CLK_TCK"))
    work_dir = Path(tempfile.mkdtemp(prefix="hikari-blackbox-video-"))
    try:
        ass_path = ass_out if ass_out is not None else work_dir / "heavy-script.ass"
        ass_path.parent.mkdir(parents=True, exist_ok=True)
        ass_path.write_text(build_heavy_script(), encoding="utf-8")

        commands_path = work_dir / "commands.jsonl"
        commands_path.write_text(
            json.dumps({"id": "VIDEO_PLAY_PAUSE", "args": {}}) + "\n",
            encoding="utf-8",
        )
        command_out_path = work_dir / "command-out.jsonl"
        trace_path = work_dir / "trace.log"

        env = os.environ.copy()
        env["HIKARISUB_PERF_TRACE"] = str(trace_path)
        env["HIKARISUB_PERF_COMMANDS"] = str(commands_path)
        env["HIKARISUB_PERF_COMMAND_OUT"] = str(command_out_path)
        user_dir = work_dir / "user"
        user_dir.mkdir(parents=True, exist_ok=True)
        env["HIKARISUB_USER_DIR"] = str(user_dir)
        env["HIKARI_USER_FOLDER"] = str(user_dir)
        for key, subdir in (
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_CACHE_HOME", "cache"),
            ("XDG_STATE_HOME", "state"),
        ):
            target = work_dir / subdir
            target.mkdir(parents=True, exist_ok=True)
            env[key] = str(target)

        cmd = [
            str(hikarisub),
            "--no-single-instance",
            "--quit-after-first-frame",
            "--idle-ms",
            str(duration_ms),
            str(video),
            str(ass_path),
        ]

        load_before = read_loadavg()
        top_before = read_top_processes()
        started_monotonic = time.monotonic()

        proc = subprocess.Popen(
            cmd,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env=env,
            shell=False,
        )
        max_ticks_by_pid: dict[int, int] = {}
        first_frame_ticks: int | None = None
        pss_samples: list[int] = []
        tracked_pids: set[int] = {proc.pid}
        timeout_s = max(30.0, duration_ms / 1000.0 + 30.0)
        timed_out = False

        try:
            while proc.poll() is None:
                if time.monotonic() - started_monotonic > timeout_s:
                    timed_out = True
                    break
                pids = list_tree_pids(proc.pid)
                tracked_pids.update(pids)
                pss_sum = 0
                for pid in pids:
                    ticks = read_pid_cpu_ticks(pid)
                    if ticks is not None:
                        prev = max_ticks_by_pid.get(pid, 0)
                        if ticks > prev:
                            max_ticks_by_pid[pid] = ticks
                    pss_sum += read_pid_pss_bytes(pid)
                if pss_sum > 0:
                    pss_samples.append(pss_sum)
                if first_frame_ticks is None and trace_path.exists():
                    try:
                        if "first_frame " in trace_path.read_text(encoding="utf-8", errors="replace"):
                            first_frame_ticks = sum(max_ticks_by_pid.values())
                    except OSError:
                        pass
                time.sleep(sample_interval_s)
        finally:
            cleanup_process_tree(proc, tracked_pids)

        try:
            stdout_text, stderr_text = proc.communicate(timeout=5.0)
        except subprocess.TimeoutExpired:
            proc.kill()
            stdout_text, stderr_text = proc.communicate()
        wall_ms = (time.monotonic() - started_monotonic) * 1000.0
        load_after = read_loadavg()
        top_after = read_top_processes()

        trace_text = trace_path.read_text(encoding="utf-8", errors="replace") if trace_path.exists() else ""
        playback = parse_playback_trace(trace_text) or parse_playback_trace(stdout_text)
        total_ticks = sum(max_ticks_by_pid.values())
        total_cpu_ms = total_ticks * 1000.0 / clk_tck
        playback_ticks = (
            max(0, total_ticks - first_frame_ticks) if first_frame_ticks is not None else total_ticks
        )
        playback_cpu_ms = playback_ticks * 1000.0 / clk_tck

        presented = playback["presented_frames"] if playback else 0
        cpu_ms_per_frame = (playback_cpu_ms / presented) if presented > 0 else math.nan
        total_cpu_ms_per_frame = (total_cpu_ms / presented) if presented > 0 else math.nan

        trace_pss = playback["pss_bytes"] if playback else 0
        if trace_pss > 0:
            pss_samples.append(trace_pss)
        median_pss_mib = (statistics.median(pss_samples) / (1024.0 * 1024.0)) if pss_samples else 0.0
        peak_pss_mib = (max(pss_samples) / (1024.0 * 1024.0)) if pss_samples else 0.0

        command_out: list[dict[str, Any]] | None = None
        if command_out_path.exists():
            try:
                command_out = parse_jsonl(command_out_path.read_text(encoding="utf-8"))
            except (OSError, json.JSONDecodeError):
                command_out = None

        return {
            "exit_code": proc.returncode,
            "timed_out": timed_out,
            "wall_ms": round(wall_ms, 3),
            "load_before": load_before,
            "load_after": load_after,
            "top_before": top_before,
            "top_after": top_after,
            "playback": playback,
            "command_out": command_out,
            "total_cpu_ms": round(total_cpu_ms, 3),
            "playback_cpu_ms": round(playback_cpu_ms, 3),
            "cpu_ms_per_video_frame": round(cpu_ms_per_frame, 4) if math.isfinite(cpu_ms_per_frame) else None,
            "total_cpu_ms_per_video_frame": (
                round(total_cpu_ms_per_frame, 4) if math.isfinite(total_cpu_ms_per_frame) else None
            ),
            "median_pss_mib": round(median_pss_mib, 2),
            "peak_pss_mib": round(peak_pss_mib, 2),
            "stderr_tail": stderr_text.splitlines()[-20:],
        }
    finally:
        if keep_temp:
            print(f"kept temp dir: {work_dir}", file=sys.stderr)
        else:
            shutil.rmtree(work_dir, ignore_errors=True)


def summarize_runs(runs: list[dict[str, Any]]) -> dict[str, Any]:
    valid = [
        r
        for r in runs
        if r["exit_code"] == 0
        and not r["timed_out"]
        and r["playback"] is not None
        and r["cpu_ms_per_video_frame"] is not None
    ]
    if not valid:
        return {"valid_runs": 0}
    cpu_per_frame = [r["cpu_ms_per_video_frame"] for r in valid]
    p50s = [r["playback"]["p50_ms"] for r in valid]
    p95s = [r["playback"]["p95_ms"] for r in valid]
    p99s = [r["playback"]["p99_ms"] for r in valid]
    presented = [r["playback"]["presented_frames"] for r in valid]
    dropped = [r["playback"]["dropped_frames"] for r in valid]
    med_pss = [r["median_pss_mib"] for r in valid]
    peak_pss = [r["peak_pss_mib"] for r in valid]
    return {
        "valid_runs": len(valid),
        "median_cpu_ms_per_video_frame": round(statistics.median(cpu_per_frame), 4),
        "median_frame_interval_p50_ms": round(statistics.median(p50s), 3),
        "median_frame_interval_p95_ms": round(statistics.median(p95s), 3),
        "median_frame_interval_p99_ms": round(statistics.median(p99s), 3),
        "median_presented_frames": int(statistics.median(presented)),
        "median_dropped_frames": int(statistics.median(dropped)),
        "median_pss_mib": round(statistics.median(med_pss), 2),
        "peak_pss_mib": round(statistics.median(peak_pss), 2),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Run blackbox.video.playback.1080p against a built hikarisub binary."
    )
    parser.add_argument("--hikarisub", type=Path, help="Path to the release hikarisub binary.")
    parser.add_argument("--video", type=Path, help="Path to the 1080p fixture (slowseek.mkv).")
    parser.add_argument("--duration-ms", type=int, default=10_000, help="Playback duration in ms (default: 10000).")
    parser.add_argument("--runs", type=int, default=1, help="Number of fresh runs (default: 1).")
    parser.add_argument(
        "--sample-interval-ms",
        type=int,
        default=100,
        help="/proc CPU & PSS sample interval in ms (default: 100).",
    )
    parser.add_argument("--output", type=Path, help="Write JSON report to this path.")
    parser.add_argument("--ass-out", type=Path, help="Optional path to write the generated heavyScript .ass file.")
    parser.add_argument("--keep-temp", action="store_true", help="Keep per-run temporary directories.")
    parser.add_argument(
        "--print-heavy-script",
        action="store_true",
        help="Print the exact qt-final heavyScript ASS to stdout and exit.",
    )
    args = parser.parse_args(argv)

    if args.print_heavy_script:
        sys.stdout.write(build_heavy_script())
        return 0

    if args.hikarisub is None or args.video is None:
        parser.error("--hikarisub and --video are required unless --print-heavy-script is set")
    if not args.hikarisub.is_file():
        print(f"error: hikarisub binary not found: {args.hikarisub}", file=sys.stderr)
        return 2
    if not args.video.is_file():
        print(f"error: video fixture not found: {args.video}", file=sys.stderr)
        return 2
    if args.duration_ms <= 0 or args.runs <= 0:
        parser.error("--duration-ms and --runs must be positive")

    sample_interval_s = max(0.02, args.sample_interval_ms / 1000.0)
    runs = [
        run_once(
            hikarisub=args.hikarisub,
            video=args.video,
            duration_ms=args.duration_ms,
            sample_interval_s=sample_interval_s,
            keep_temp=args.keep_temp,
            ass_out=args.ass_out,
        )
        for _ in range(args.runs)
    ]
    summary = summarize_runs(runs)
    benchmarks: list[dict[str, Any]] = []
    if summary.get("valid_runs", 0) > 0:
        benchmarks.append(
            {
                "name": "blackbox.video.playback.1080p",
                "unit": "ms",
                "p95": summary["median_cpu_ms_per_video_frame"],
            }
        )

    report = {
        "workload": "blackbox.video.playback.1080p",
        "metric": "cpu_ms/video_frame",
        "duration_ms": args.duration_ms,
        "hikarisub": str(args.hikarisub),
        "video": str(args.video),
        "benchmarks": benchmarks,
        "summary": summary,
        "runs": runs,
    }
    encoded = json.dumps(report, indent=2) + "\n"
    if args.output is not None:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(encoded, encoding="utf-8")
    sys.stdout.write(encoded)
    return 0 if summary.get("valid_runs", 0) == args.runs else 1


if __name__ == "__main__":
    raise SystemExit(main())
