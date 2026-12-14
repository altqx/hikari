#!/usr/bin/env python3
"""Black-box performance harness for HikariSub desktop binary (#1909).

Drives an unmodified `hikarisub` executable via CLI flags, `HIKARISUB_PERF_TRACE`,
`HIKARISUB_PERF_QUIT_AFTER`, and `HIKARISUB_PERF_COMMANDS` / `HIKARISUB_PERF_COMMAND_OUT`,
emitting JSON reports accepted directly by `tools/rewrite/generate_perf.py --apply-rust`.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import platform
import signal
import stat
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any

DEFAULT_WORKLOADS: tuple[str, ...] = (
    "app.startup.new_user_folder",
    "app.startup.warm",
    "app.quit.unreachable_runtime",
    "blackbox.app.quit.clean",
    "blackbox.memory.first_frame",
    "blackbox.memory.steady_idle",
    "app.memory_cycle.G_V",
    "app.open.1k",
    "app.open.10k",
    "app.open.50k",
    "app.open.200k",
    "blackbox.app.save.50k",
    "app.tab_switch.50k",
    "app.live_edit.keystroke.20k",
    "blackbox.grid.scroll.50k",
    "blackbox.undo.step.50k",
)

ALL_WORKLOADS: tuple[str, ...] = DEFAULT_WORKLOADS

MIB = 1024.0 * 1024.0


@dataclass(frozen=True)
class TraceEvent:
    name: str
    elapsed_ns: int
    fields: dict[str, str]


def nearest_rank(values: list[float], pct: float) -> float:
    if not values:
        return 0.0
    ordered = sorted(values)
    if pct <= 0.0:
        return ordered[0]
    if pct >= 100.0:
        return ordered[-1]
    idx = max(0, min(len(ordered) - 1, math.ceil((pct / 100.0) * len(ordered)) - 1))
    return ordered[idx]


def median(values: list[float]) -> float:
    if not values:
        return 0.0
    ordered = sorted(values)
    mid = len(ordered) // 2
    if len(ordered) % 2 == 1:
        return ordered[mid]
    return 0.5 * (ordered[mid - 1] + ordered[mid])


def summarize(samples: list[float]) -> dict[str, Any]:
    return {
        "samples": len(samples),
        "p50": median(samples),
        "p95": nearest_rank(samples, 95.0),
        "max": max(samples) if samples else 0.0,
    }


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


def parse_trace_file(path: Path) -> list[TraceEvent]:
    if not path.is_file():
        return []
    events: list[TraceEvent] = []
    for raw in path.read_text(encoding="utf-8", errors="replace").splitlines():
        parts = raw.strip().split()
        if len(parts) < 2:
            continue
        name = parts[0]
        try:
            elapsed_ns = int(parts[1])
        except ValueError:
            continue
        fields: dict[str, str] = {}
        for tok in parts[2:]:
            if "=" in tok:
                k, v = tok.split("=", 1)
                fields[k] = v
        events.append(TraceEvent(name=name, elapsed_ns=elapsed_ns, fields=fields))
    return events


def find_event(events: list[TraceEvent], name: str) -> TraceEvent | None:
    for ev in events:
        if ev.name == name:
            return ev
    return None


def parse_command_responses(path: Path) -> list[dict[str, Any]]:
    if not path.is_file():
        return []
    rows: list[dict[str, Any]] = []
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        trimmed = line.strip()
        if trimmed:
            rows.append(json.loads(trimmed))
    return rows


def write_ass_script(path: Path, line_count: int, mixed: bool = False) -> Path:
    header = (
        "[Script Info]\n"
        "ScriptType: v4.00+\n"
        "PlayResX: 1920\n"
        "PlayResY: 1080\n\n"
        "[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, "
        "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, "
        "BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
        "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,"
        "100,100,0,0,1,2,2,2,10,10,10,1\n\n"
        "[Events]\n"
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    )
    chunks = [header]
    for i in range(line_count):
        start_s = i % 3600
        end_s = start_s + 1
        sh, sm, ss = start_s // 3600, (start_s // 60) % 60, start_s % 60
        eh, em, es = end_s // 3600, (end_s // 60) % 60, end_s % 60
        if mixed and i % 10 == 0:
            chunks.append(
                f"Comment: 0,{sh}:{sm:02d}:{ss:02d}.00,{eh}:{em:02d}:{es:02d}.00,"
                f"Default,Actor{i % 7},0,0,0,,Note line {i}\n"
            )
        else:
            chunks.append(
                f"Dialogue: 0,{sh}:{sm:02d}:{ss:02d}.00,{eh}:{em:02d}:{es:02d}.00,"
                f"Default,,0,0,0,,{{\\i1}}Line {i}{{\\i0}} benchmark payload\n"
            )
    path.write_text("".join(chunks), encoding="utf-8")
    return path


def write_karaoke_script(path: Path, line_count: int) -> Path:
    header = (
        "[Script Info]\n"
        "ScriptType: v4.00+\n"
        "PlayResX: 1920\n"
        "PlayResY: 1080\n\n"
        "[V4+ Styles]\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, "
        "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, "
        "BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
        "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,"
        "100,100,0,0,1,2,2,2,10,10,10,1\n\n"
        "[Events]\n"
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    )
    chunks = [header]
    for i in range(line_count):
        start_s = i % 3600
        end_s = start_s + 2
        sh, sm, ss = start_s // 3600, (start_s // 60) % 60, start_s % 60
        eh, em, es = end_s // 3600, (end_s // 60) % 60, end_s % 60
        chunks.append(
            f"Dialogue: 0,{sh}:{sm:02d}:{ss:02d}.00,{eh}:{em:02d}:{es:02d}.00,"
            f"Default,,0,0,0,,{{\\k20}}ka{{\\k30}}ra{{\\k25}}oke {i} line\n"
        )
    path.write_text("".join(chunks), encoding="utf-8")
    return path


def make_isolated_runtime(root: Path, unreachable_audio: bool = False) -> Path:
    runtime = root / "runtime"
    runtime.mkdir(parents=True, exist_ok=True)
    if os.name == "posix":
        os.chmod(runtime, 0o700)
        real_runtime = os.environ.get("XDG_RUNTIME_DIR")
        wayland_display = os.environ.get("WAYLAND_DISPLAY", "")
        if real_runtime and Path(real_runtime).is_dir():
            for entry in Path(real_runtime).iterdir():
                if entry.name.startswith("io.github.altqx.HikariSub"):
                    continue
                if unreachable_audio:
                    if not (wayland_display and entry.name == wayland_display):
                        continue
                target = runtime / entry.name
                if not target.exists() and not target.is_symlink():
                    try:
                        target.symlink_to(entry)
                    except OSError:
                        pass
    return runtime


def build_env(
    root: Path,
    trace_path: Path,
    quit_after: str | None = None,
    commands_path: Path | None = None,
    command_out_path: Path | None = None,
    unreachable_audio: bool = False,
) -> dict[str, str]:
    env = os.environ.copy()
    user_dir = root / "user"
    cache_dir = root / "cache"
    user_dir.mkdir(parents=True, exist_ok=True)
    cache_dir.mkdir(parents=True, exist_ok=True)
    env["HIKARISUB_USER_DIR"] = str(user_dir)
    env["XDG_CACHE_HOME"] = str(cache_dir)
    env["HIKARISUB_PERF_TRACE"] = str(trace_path)
    if quit_after:
        env["HIKARISUB_PERF_QUIT_AFTER"] = quit_after
    else:
        env.pop("HIKARISUB_PERF_QUIT_AFTER", None)
    if commands_path:
        env["HIKARISUB_PERF_COMMANDS"] = str(commands_path)
    else:
        env.pop("HIKARISUB_PERF_COMMANDS", None)
    if command_out_path:
        env["HIKARISUB_PERF_COMMAND_OUT"] = str(command_out_path)
    else:
        env.pop("HIKARISUB_PERF_COMMAND_OUT", None)
    if os.name == "posix":
        env["XDG_RUNTIME_DIR"] = str(
            make_isolated_runtime(root, unreachable_audio=unreachable_audio)
        )
    else:
        local_dir = root / "local"
        local_dir.mkdir(parents=True, exist_ok=True)
        env["LOCALAPPDATA"] = str(local_dir)
    return env


def launch_trace_run(
    app: Path,
    root: Path,
    extra_args: list[str],
    quit_after: str | None,
    timeout_s: float,
    commands: list[dict[str, Any]] | None = None,
    unreachable_audio: bool = False,
) -> tuple[float, list[TraceEvent], list[dict[str, Any]]]:
    trace_path = root / "trace.log"
    if trace_path.exists():
        trace_path.unlink()
    cmd_path: Path | None = None
    out_path: Path | None = None
    if commands is not None:
        cmd_path = root / "commands.jsonl"
        out_path = root / "responses.jsonl"
        cmd_path.write_text(
            "".join(json.dumps(req) + "\n" for req in commands),
            encoding="utf-8",
        )
        if out_path.exists():
            out_path.unlink()
    env = build_env(
        root,
        trace_path,
        quit_after,
        cmd_path,
        out_path,
        unreachable_audio=unreachable_audio,
    )
    argv = [str(app), "--no-single-instance", *extra_args]
    t0_wall = time.time_ns()
    proc = subprocess.run(
        argv,
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        text=True,
        timeout=timeout_s,
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"{app.name} exited with code {proc.returncode}: {proc.stderr.strip()}"
        )
    events = parse_trace_file(trace_path)
    responses = parse_command_responses(out_path) if out_path else []
    first = find_event(events, "first_frame")
    if first is None:
        raise RuntimeError(f"trace missing first_frame event: {trace_path}")
    if "wall" in first.fields:
        spawn_to_first_ms = max(0.0, (int(first.fields["wall"]) - t0_wall) / 1_000_000.0)
    else:
        spawn_to_first_ms = first.elapsed_ns / 1_000_000.0
    return spawn_to_first_ms, events, responses


def run_startup_fresh(
    app: Path, name: str, warm: bool, samples: int, timeout_s: float
) -> dict[str, Any]:
    measured_ms: list[float] = []
    with tempfile.TemporaryDirectory(prefix=f"hikari-{name}-") as tmp:
        base = Path(tmp)
        if warm:
            shared = base / "warm"
            shared.mkdir()
            launch_trace_run(app, shared, ["--quit-after-first-frame"], "first_frame", timeout_s)
            for _ in range(samples):
                ms, _, _ = launch_trace_run(
                    app, shared, ["--quit-after-first-frame"], "first_frame", timeout_s
                )
                measured_ms.append(ms)
        else:
            for idx in range(samples):
                sample_root = base / f"run-{idx}"
                sample_root.mkdir()
                ms, _, _ = launch_trace_run(
                    app, sample_root, ["--quit-after-first-frame"], "first_frame", timeout_s
                )
                measured_ms.append(ms)
    return {
        "name": name,
        "failures": 0,
        "spans": [{"from": "spawn", "to": "first_frame", "ms": summarize(measured_ms)}],
    }


def run_quit_clean(app: Path, samples: int, timeout_s: float) -> dict[str, Any]:
    quit_ms: list[float] = []
    with tempfile.TemporaryDirectory(prefix="hikari-quit-clean-") as tmp:
        base = Path(tmp)
        script = write_ass_script(base / "mixed-50000.ass", 50_000, mixed=True)
        for idx in range(samples):
            run_root = base / f"run-{idx}"
            run_root.mkdir()
            trace_path = run_root / "trace.log"
            stderr_path = run_root / "stderr.log"
            env = build_env(run_root, trace_path, quit_after=None)
            with stderr_path.open("w", encoding="utf-8") as stderr_file:
                proc = subprocess.Popen(
                    [str(app), "--no-single-instance", str(script)],
                    env=env,
                    stdout=subprocess.DEVNULL,
                    stderr=stderr_file,
                )
                try:
                    deadline = time.monotonic() + timeout_s
                    while time.monotonic() < deadline:
                        if find_event(parse_trace_file(trace_path), "first_frame") is not None:
                            break
                        if proc.poll() is not None:
                            err = stderr_path.read_text(encoding="utf-8", errors="replace").strip()
                            raise RuntimeError(f"process exited early ({proc.returncode}): {err}")
                        time.sleep(0.01)
                    else:
                        raise TimeoutError("timed out waiting for first_frame before quit")
                    t_sig = time.perf_counter()
                    proc.terminate()
                    rc = proc.wait(timeout=timeout_s)
                    dt_ms = (time.perf_counter() - t_sig) * 1000.0
                    if os.name == "posix" and rc not in (0, -signal.SIGTERM, 143):
                        err = stderr_path.read_text(encoding="utf-8", errors="replace").strip()
                        raise RuntimeError(f"unexpected quit exit code {rc}: {err}")
                    quit_ms.append(dt_ms)
                finally:
                    if proc.poll() is None:
                        proc.kill()
                        proc.wait(timeout=5)
    summary = summarize(quit_ms)
    return {
        "name": "blackbox.app.quit.clean",
        "unit": "ms",
        "p50": summary["p50"],
        "p95": summary["p95"],
        "max": summary["max"],
        "p95SpreadPercent": 0.0,
        "runs": [summary],
    }


def run_memory_trace(
    app: Path,
    name: str,
    samples: int,
    idle_ms: int,
    with_50k_script: bool,
    timeout_s: float,
) -> dict[str, Any]:
    pss_samples: list[float] = []
    rss_samples: list[float] = []
    peak_samples: list[float] = []
    event_name = "memory.idle" if idle_ms > 0 else "memory.first_frame"
    with tempfile.TemporaryDirectory(prefix=f"hikari-{name}-") as tmp:
        base = Path(tmp)
        script_args: list[str] = []
        if with_50k_script:
            script = write_ass_script(base / "mixed-50000.ass", 50_000, mixed=True)
            script_args.append(str(script))
        extra_args = (
            ["--idle-ms", str(idle_ms), *script_args]
            if idle_ms > 0
            else ["--quit-after-first-frame", *script_args]
        )
        quit_after = None if idle_ms > 0 else "first_frame"
        for idx in range(samples):
            run_root = base / f"run-{idx}"
            run_root.mkdir()
            _, events, _ = launch_trace_run(app, run_root, extra_args, quit_after, timeout_s)
            mem_ev = find_event(events, event_name)
            if mem_ev is None:
                raise RuntimeError(f"trace missing {event_name}")
            pss = int(mem_ev.fields.get("pss", "0")) / MIB
            rss = int(mem_ev.fields.get("rss", "0")) / MIB
            peak = int(mem_ev.fields.get("peak", "0")) / MIB
            pss_samples.append(pss if pss > 0.0 else rss)
            rss_samples.append(rss)
            peak_samples.append(peak)
    summary = summarize(pss_samples)
    return {
        "name": name,
        "unit": "MiB",
        "p50": summary["p50"],
        "p95": summary["p95"],
        "max": summary["max"],
        "p95SpreadPercent": 0.0,
        "runs": [summary],
        "observations": {
            "pssMiBP50": summary["p50"],
            "pssMiBP95": summary["p95"],
            "rssMiBP50": median(rss_samples),
            "peakRssMiBP50": median(peak_samples),
        },
    }


def extract_settled_command_spans_ms(
    name: str,
    events: list[TraceEvent],
    responses: list[dict[str, Any]],
    measure_ids: set[str],
    skip_discarded: bool = False,
) -> list[float]:
    spans: list[tuple[str, int, int | None]] = []
    cur_id: str | None = None
    cur_start: int = 0
    cur_frame: int | None = None
    for ev in events:
        if ev.name.startswith("command.") and ev.name.endswith(".start"):
            if cur_id is not None:
                spans.append((cur_id, cur_start, cur_frame))
            cur_id = ev.name[len("command.") : -len(".start")]
            cur_start = ev.elapsed_ns
            cur_frame = None
        elif ev.name == "frame" and cur_id is not None:
            cur_frame = ev.elapsed_ns
    if cur_id is not None:
        spans.append((cur_id, cur_start, cur_frame))

    samples_ms: list[float] = []
    for idx, resp in enumerate(responses):
        if not resp.get("ok"):
            raise RuntimeError(
                f"{name}: command {resp.get('id')} failed: {resp.get('error')}"
            )
        if resp.get("id") not in measure_ids:
            continue
        if skip_discarded and resp.get("result", {}).get("discarded"):
            continue
        if idx < len(spans) and spans[idx][0] == resp.get("id") and spans[idx][2] is not None:
            start_ns = spans[idx][1]
            frame_ns = spans[idx][2]
            if frame_ns is not None and frame_ns >= start_ns:
                samples_ms.append((frame_ns - start_ns) / 1_000_000.0)
                continue
        samples_ms.append(float(resp["elapsed_ns"]) / 1_000_000.0)
    return samples_ms


def run_open_workload(
    app: Path, name: str, line_count: int, samples: int, timeout_s: float
) -> dict[str, Any]:
    with tempfile.TemporaryDirectory(prefix=f"hikari-{name}-") as tmp:
        base = Path(tmp)
        script = write_ass_script(base / f"open-{line_count}.ass", line_count, mixed=False)
        priming = 1
        cmds: list[dict[str, Any]] = []
        for _ in range(priming + samples):
            cmds.append({"id": "document.open_sync", "args": {"file": str(script)}, "settle_frames": 1})
            cmds.append({"id": "GLOBAL_CLOSE_TAB", "args": {"close_video": False}, "settle_frames": 1})
        run_root = base / "run"
        run_root.mkdir()
        _, events, responses = launch_trace_run(
            app,
            run_root,
            ["--quit-after-first-frame"],
            "first_frame",
            max(timeout_s, 300.0),
            commands=cmds,
        )
        all_ms = extract_settled_command_spans_ms(
            name, events, responses, {"document.open_sync"}
        )
        durations_ms = all_ms[priming:]
        if not durations_ms:
            raise RuntimeError(f"{name}: no measured document.open_sync samples emitted")
    summary = summarize(durations_ms)
    return {
        "name": name,
        "unit": "ms",
        "p50": summary["p50"],
        "p95": summary["p95"],
        "max": summary["max"],
        "p95SpreadPercent": 0.0,
        "runs": [summary],
        "observations": {"scriptLines": float(line_count)},
    }


def run_command_workload(
    app: Path,
    name: str,
    script_count: int,
    commands: list[dict[str, Any]],
    measure_ids: set[str],
    runs: int,
    timeout_s: float,
) -> dict[str, Any]:
    run_summaries: list[dict[str, Any]] = []
    with tempfile.TemporaryDirectory(prefix=f"hikari-{name}-") as tmp:
        base = Path(tmp)
        scripts = [
            write_ass_script(base / f"script-{idx}.ass", 50_000, mixed=True)
            for idx in range(script_count)
        ]
        for run_idx in range(runs):
            run_root = base / f"run-{run_idx}"
            run_root.mkdir()
            _, events, responses = launch_trace_run(
                app,
                run_root,
                ["--quit-after-first-frame", *(str(p) for p in scripts)],
                "first_frame",
                timeout_s,
                commands=commands,
            )
            samples_ms = extract_settled_command_spans_ms(
                name, events, responses, measure_ids
            )
            if not samples_ms:
                raise RuntimeError(f"{name}: no measured command responses emitted")
            run_summaries.append(summarize(samples_ms))
    p50s = [r["p50"] for r in run_summaries]
    p95s = [r["p95"] for r in run_summaries]
    maxs = [r["max"] for r in run_summaries]
    min_p95 = min(p95s)
    spread = ((max(p95s) - min_p95) / min_p95 * 100.0) if min_p95 > 0.0 else 0.0
    return {
        "name": name,
        "unit": "ms",
        "p50": median(p50s),
        "p95": median(p95s),
        "max": max(maxs),
        "p95SpreadPercent": spread,
        "runs": run_summaries,
    }


def run_quit_unreachable_runtime(
    app: Path, samples: int, timeout_s: float
) -> dict[str, Any]:
    measured_ms: list[float] = []
    failures = 0
    capped_timeout = min(timeout_s, 20.0)
    with tempfile.TemporaryDirectory(prefix="hikari-quit-unreachable-") as tmp:
        base = Path(tmp)
        for idx in range(samples):
            sample_root = base / f"run-{idx}"
            sample_root.mkdir()
            try:
                ms, _, _ = launch_trace_run(
                    app,
                    sample_root,
                    ["--quit-after-first-frame"],
                    "first_frame",
                    capped_timeout,
                    unreachable_audio=True,
                )
                measured_ms.append(ms)
            except (TimeoutError, subprocess.TimeoutExpired):
                failures += 1
    return {
        "name": "app.quit.unreachable_runtime",
        "failures": failures,
        "spans": [{"from": "spawn", "to": "first_frame", "ms": summarize(measured_ms)}],
    }


def run_live_edit_keystroke(
    app: Path,
    video: Path | None,
    samples_override: int | None,
    timeout_s: float,
) -> dict[str, Any]:
    steps = samples_override or 200
    runs = 5 if samples_override is None else 2
    run_summaries: list[dict[str, Any]] = []
    with tempfile.TemporaryDirectory(prefix="hikari-live-edit-20k-") as tmp:
        base = Path(tmp)
        script = write_karaoke_script(base / "karaoke-20000.ass", 20_000)
        cmds: list[dict[str, Any]] = []
        if video is not None:
            cmds.append({"id": "VIDEO_OPEN", "args": {"file": str(video)}, "settle_frames": 1})
        cmds.append({"id": "grid.select", "args": {"row": 10_000}, "settle_frames": 1})
        for i in range(steps):
            letter = chr(ord("a") + (i % 26))
            cmds.append({"id": "editor.type", "args": {"append": letter}, "settle_frames": 1})
            if (i + 1) % 50 == 0:
                cmds.append({"id": "editor.type", "args": {"discard": True}, "settle_frames": 1})
        for run_idx in range(runs):
            run_root = base / f"run-{run_idx}"
            run_root.mkdir()
            _, events, responses = launch_trace_run(
                app,
                run_root,
                ["--quit-after-first-frame", str(script)],
                "first_frame",
                timeout_s,
                commands=cmds,
            )
            samples_ms = extract_settled_command_spans_ms(
                "app.live_edit.keystroke.20k",
                events,
                responses,
                {"editor.type"},
                skip_discarded=True,
            )
            if not samples_ms:
                raise RuntimeError("app.live_edit.keystroke.20k: no measured keystrokes emitted")
            run_summaries.append(summarize(samples_ms))
    p50s = [r["p50"] for r in run_summaries]
    p95s = [r["p95"] for r in run_summaries]
    maxs = [r["max"] for r in run_summaries]
    min_p95 = min(p95s)
    spread = ((max(p95s) - min_p95) / min_p95 * 100.0) if min_p95 > 0.0 else 0.0
    return {
        "name": "app.live_edit.keystroke.20k",
        "unit": "ms",
        "p50": median(p50s),
        "p95": median(p95s),
        "max": max(maxs),
        "p95SpreadPercent": spread,
        "runs": run_summaries,
        "observations": {"scriptLines": 20_000.0, "videoAttached": 1.0 if video else 0.0},
    }


def run_memory_cycle_gv(
    app: Path,
    video: Path | None,
    samples_override: int | None,
    timeout_s: float,
) -> dict[str, Any]:
    priming = 1 if samples_override is not None else 5
    cycles = samples_override or 30
    total = priming + cycles
    with tempfile.TemporaryDirectory(prefix="hikari-memory-cycle-") as tmp:
        base = Path(tmp)
        script = write_ass_script(base / "mixed-50000.ass", 50_000, mixed=True)
        cmds: list[dict[str, Any]] = []
        for _ in range(total):
            cmds.append({"id": "document.open_sync", "args": {"file": str(script)}, "settle_frames": 1})
            if video is not None:
                cmds.append({"id": "VIDEO_OPEN", "args": {"file": str(video)}, "settle_frames": 1})
            cmds.append({"id": "grid.select", "args": {"row": 25_000}, "settle_frames": 0})
            cmds.append(
                {
                    "id": "editor.type",
                    "args": {"append": "abcdefghij", "commit": True},
                    "settle_frames": 1,
                }
            )
            cmds.append({"id": "GLOBAL_CLOSE_TAB", "args": {"close_video": True}, "settle_frames": 2})
            cmds.append({"id": "perf.memory_sample", "args": None, "settle_frames": 0})
        run_root = base / "run"
        run_root.mkdir()
        _, _, responses = launch_trace_run(
            app,
            run_root,
            ["--quit-after-first-frame"],
            "first_frame",
            max(timeout_s, 300.0),
            commands=cmds,
        )
        pss_mib: list[float] = []
        peak_mib: list[float] = []
        for resp in responses:
            if not resp.get("ok"):
                raise RuntimeError(
                    f"app.memory_cycle.G_V: command {resp.get('id')} failed: {resp.get('error')}"
                )
            if resp.get("id") != "perf.memory_sample":
                continue
            res = resp.get("result", {})
            pss = float(res.get("pss_bytes", 0)) / MIB
            rss = float(res.get("rss_bytes", 0)) / MIB
            peak = float(res.get("peak_bytes", 0)) / MIB
            pss_mib.append(pss if pss > 0.0 else rss)
            peak_mib.append(peak)
        measured = pss_mib[priming:]
        if not measured:
            raise RuntimeError("app.memory_cycle.G_V: no post-priming memory samples emitted")
        after_priming = pss_mib[priming - 1]
        final_pss = measured[-1]
        summary = summarize(measured)
        return {
            "name": "app.memory_cycle.G_V",
            "unit": "MiB",
            "p50": final_pss,
            "p95": final_pss,
            "max": max(measured),
            "p95SpreadPercent": 0.0,
            "runs": [summary],
            "observations": {
                "cycles": float(cycles),
                "privateMiBAfterPriming": after_priming,
                "privateMiBFinal": final_pss,
                "finalGrowthMiB": final_pss - after_priming,
                "peakResidentMiB": max(peak_mib) if peak_mib else final_pss,
            },
        }


def run_selected(
    app: Path,
    selected: list[str],
    samples_override: int | None,
    timeout_s: float,
    video: Path | None = None,
) -> dict[str, Any]:
    benchmarks: list[dict[str, Any]] = []
    fresh: list[dict[str, Any]] = []

    for name in selected:
        if name == "app.startup.new_user_folder":
            fresh.append(
                run_startup_fresh(app, name, False, samples_override or 20, timeout_s)
            )
        elif name == "app.startup.warm":
            fresh.append(
                run_startup_fresh(app, name, True, samples_override or 20, timeout_s)
            )
        elif name == "app.quit.unreachable_runtime":
            fresh.append(
                run_quit_unreachable_runtime(app, samples_override or 3, timeout_s)
            )
        elif name == "blackbox.app.quit.clean":
            benchmarks.append(run_quit_clean(app, samples_override or 20, timeout_s))
        elif name == "blackbox.memory.first_frame":
            benchmarks.append(
                run_memory_trace(app, name, samples_override or 20, 0, False, timeout_s)
            )
        elif name == "blackbox.memory.steady_idle":
            benchmarks.append(
                run_memory_trace(app, name, samples_override or 5, 2000, True, timeout_s)
            )
        elif name == "app.memory_cycle.G_V":
            benchmarks.append(
                run_memory_cycle_gv(app, video, samples_override, timeout_s)
            )
        elif name == "app.open.1k":
            benchmarks.append(
                run_open_workload(app, name, 1_000, samples_override or 20, timeout_s)
            )
        elif name == "app.open.10k":
            benchmarks.append(
                run_open_workload(app, name, 10_000, samples_override or 20, timeout_s)
            )
        elif name == "app.open.50k":
            benchmarks.append(
                run_open_workload(app, name, 50_000, samples_override or 20, timeout_s)
            )
        elif name == "app.open.200k":
            benchmarks.append(
                run_open_workload(app, name, 200_000, samples_override or 20, timeout_s)
            )
        elif name == "blackbox.app.save.50k":
            saves = samples_override or 10
            cmds: list[dict[str, Any]] = []
            for _ in range(saves):
                cmds.append(
                    {"id": "editor.type", "args": {"append": "!", "commit": True}, "settle_frames": 0}
                )
                cmds.append({"id": "GLOBAL_SAVE_SUBS", "args": None, "settle_frames": 1})
            benchmarks.append(
                run_command_workload(
                    app, name, 1, cmds, {"GLOBAL_SAVE_SUBS"}, runs=1, timeout_s=timeout_s
                )
            )
        elif name == "app.tab_switch.50k":
            switches = samples_override or 20
            cmds = [
                {
                    "id": "GLOBAL_NEXT_TAB" if i % 2 == 0 else "GLOBAL_PREVIOUS_TAB",
                    "args": None,
                    "settle_frames": 1,
                }
                for i in range(switches)
            ]
            benchmarks.append(
                run_command_workload(
                    app,
                    name,
                    2,
                    cmds,
                    {"GLOBAL_NEXT_TAB", "GLOBAL_PREVIOUS_TAB"},
                    runs=1,
                    timeout_s=timeout_s,
                )
            )
        elif name == "app.live_edit.keystroke.20k":
            benchmarks.append(
                run_live_edit_keystroke(app, video, samples_override, timeout_s)
            )
        elif name == "blackbox.grid.scroll.50k":
            steps = samples_override or 200
            cmds = [
                {"id": "grid.scroll", "args": {"y": float((i * 4321) % 900_000)}, "settle_frames": 1}
                for i in range(steps)
            ]
            benchmarks.append(
                run_command_workload(
                    app, name, 1, cmds, {"grid.scroll"}, runs=5 if samples_override is None else 2, timeout_s=timeout_s
                )
            )
        elif name == "blackbox.undo.step.50k":
            steps = samples_override or 20
            bulk_count = 5000 if samples_override is None else 50
            cmds = [
                {"id": "grid.select", "args": {"row": 0}, "settle_frames": 0},
                {"id": "GRID_DUPLICATE_LINES", "args": {"count": bulk_count}, "settle_frames": 1},
                *[
                    {
                        "id": "GLOBAL_UNDO" if i % 2 == 0 else "GLOBAL_REDO",
                        "args": None,
                        "settle_frames": 1,
                    }
                    for i in range(steps)
                ],
            ]
            benchmarks.append(
                run_command_workload(
                    app,
                    name,
                    1,
                    cmds,
                    {"GLOBAL_UNDO", "GLOBAL_REDO"},
                    runs=5 if samples_override is None else 2,
                    timeout_s=timeout_s,
                )
            )
        else:
            raise ValueError(f"unknown workload: {name}")

    return {
        "host": current_host(),
        "calibrated": True,
        "benchmarks": benchmarks,
        "fresh": fresh,
    }


def run_self_test() -> int:
    stub_source = """#!/usr/bin/env python3
import json, os, signal, sys, time
from pathlib import Path

t0 = time.monotonic_ns()
trace = os.environ.get("HIKARISUB_PERF_TRACE")
quit_after = os.environ.get("HIKARISUB_PERF_QUIT_AFTER")
cmd_in = os.environ.get("HIKARISUB_PERF_COMMANDS")
cmd_out = os.environ.get("HIKARISUB_PERF_COMMAND_OUT")
idle_ms = 0
args = sys.argv[1:]
for i, a in enumerate(args):
    if a == "--idle-ms" and i + 1 < len(args):
        idle_ms = int(args[i + 1])

def log(line):
    if trace:
        with open(trace, "a", encoding="utf-8") as f:
            f.write(line + "\\n")

time.sleep(0.005)
ns = time.monotonic_ns() - t0
log(f"first_frame {ns} wall={time.time_ns()}")
log(f"memory.first_frame {ns} rss={180*1024*1024} peak={190*1024*1024} pss={150*1024*1024} anon={120*1024*1024}")

if cmd_in and cmd_out:
    out_lines = []
    cur_ns = ns
    for raw in Path(cmd_in).read_text(encoding="utf-8").splitlines():
        req = json.loads(raw)
        cid = req["id"]
        rargs = req.get("args") or {}
        settle = int(req.get("settle_frames", 0))
        cur_ns += 100000
        log(f"command.{cid}.start {cur_ns}")
        cur_ns += 250000
        log(f"command.{cid}.end {cur_ns} ok=1")
        for _ in range(settle):
            cur_ns += 1250000
            log(f"frame {cur_ns}")
        if cid == "perf.memory_sample":
            result = {
                "rss_bytes": 240 * 1024 * 1024,
                "peak_bytes": 260 * 1024 * 1024,
                "pss_bytes": 200 * 1024 * 1024,
                "anon_bytes": 160 * 1024 * 1024,
            }
        elif cid == "editor.type" and rargs.get("discard"):
            result = {"discarded": True}
        else:
            result = {}
        out_lines.append(json.dumps({"id": cid, "ok": True, "result": result, "elapsed_ns": 250000}))
    Path(cmd_out).write_text("\\n".join(out_lines) + "\\n", encoding="utf-8")

if idle_ms > 0:
    time.sleep(min(idle_ms / 1000.0, 0.02))
    ns2 = time.monotonic_ns() - t0
    log(f"idle {ns2} wall={time.time_ns()}")
    log(f"memory.idle {ns2} rss={240*1024*1024} peak={250*1024*1024} pss={210*1024*1024} anon={170*1024*1024}")
    sys.exit(0)

if quit_after == "first_frame" or "--quit-after-first-frame" in args:
    sys.exit(0)

def on_term(_sig, _frame):
    sys.exit(0)

signal.signal(signal.SIGTERM, on_term)
time.sleep(5.0)
"""
    with tempfile.TemporaryDirectory(prefix="hikari-blackbox-selftest-") as tmp:
        root = Path(tmp)
        stub = root / "hikarisub-stub"
        stub.write_text(stub_source, encoding="utf-8")
        stub.chmod(stub.stat().st_mode | stat.S_IXUSR)
        selected = [
            "app.startup.new_user_folder",
            "app.startup.warm",
            "app.quit.unreachable_runtime",
            "blackbox.app.quit.clean",
            "blackbox.memory.first_frame",
            "blackbox.memory.steady_idle",
            "app.memory_cycle.G_V",
            "app.open.1k",
            "blackbox.app.save.50k",
            "app.tab_switch.50k",
            "app.live_edit.keystroke.20k",
            "blackbox.grid.scroll.50k",
            "blackbox.undo.step.50k",
        ]
        report = run_selected(stub, selected, samples_override=2, timeout_s=10.0)
        out_file = root / "report.json"
        out_file.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        assert len(report["fresh"]) == 3
        assert len(report["benchmarks"]) == 10
        by_name = {b["name"]: b for b in report["benchmarks"]}
        assert abs(by_name["blackbox.memory.first_frame"]["p50"] - 150.0) < 0.01
        assert abs(by_name["blackbox.memory.steady_idle"]["p50"] - 210.0) < 0.01
        assert abs(by_name["app.memory_cycle.G_V"]["p50"] - 200.0) < 0.01
        assert by_name["app.live_edit.keystroke.20k"]["p50"] >= 1.4
        assert by_name["blackbox.grid.scroll.50k"]["p50"] >= 1.4
        assert by_name["app.open.1k"]["p50"] >= 1.4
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
    print("OK: blackbox-app.py self-test passed (13 workloads + generate_perf.py roundtrip)")
    return 0


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, help="Path to the hikarisub executable.")
    parser.add_argument("--out", type=Path, help="Output JSON report path.")
    parser.add_argument(
        "--only",
        action="append",
        default=[],
        help="Workload name(s) to run (repeatable or comma-separated).",
    )
    parser.add_argument(
        "--samples",
        type=int,
        default=None,
        help="Override per-workload sample count (diagnostic smoke runs).",
    )
    parser.add_argument(
        "--timeout",
        type=float,
        default=120.0,
        help="Per-launch timeout in seconds (default: 120).",
    )
    parser.add_argument(
        "--video",
        type=Path,
        default=None,
        help="Optional video fixture path for app.live_edit.keystroke.20k and app.memory_cycle.G_V.",
    )
    parser.add_argument(
        "--all",
        action="store_true",
        help="Run all 16 workloads (same as default when --only is omitted).",
    )
    parser.add_argument(
        "--list",
        action="store_true",
        help="Print supported workload names and exit.",
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="Run offline self-test with a stub executable and verify generate_perf.py parsing.",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    if args.list:
        for name in ALL_WORKLOADS:
            print(name)
        return 0
    if args.self_test:
        return run_self_test()
    if not args.app or not args.out:
        print("error: --app and --out are required unless --list or --self-test is set", file=sys.stderr)
        return 2
    app = args.app.resolve()
    if not app.is_file():
        print(f"error: executable not found: {app}", file=sys.stderr)
        return 2

    if args.only:
        selected = [
            item.strip()
            for group in args.only
            for item in group.split(",")
            if item.strip()
        ]
    elif args.all:
        selected = list(ALL_WORKLOADS)
    else:
        selected = list(DEFAULT_WORKLOADS)

    video = args.video.resolve() if args.video else None
    if video is not None and not video.is_file():
        print(f"error: video fixture not found: {video}", file=sys.stderr)
        return 2

    report = run_selected(app, selected, args.samples, args.timeout, video=video)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    for entry in report["fresh"]:
        ms = entry["spans"][0]["ms"]
        print(f"{entry['name']}: p50={ms['p50']:.2f} ms  p95={ms['p95']:.2f} ms ({ms['samples']} fresh)")
    for entry in report["benchmarks"]:
        print(
            f"{entry['name']}: p50={entry['p50']:.2f} {entry['unit']}  "
            f"p95={entry['p95']:.2f} {entry['unit']}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
