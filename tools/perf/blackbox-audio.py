#!/usr/bin/env python3
"""Black-box Audio performance harness (#1909).

Measures the four `blackbox.audio.*` rows in `docs/rewrite/perf.md` against a
release `hikarisub` binary via `HIKARISUB_PERF_COMMANDS`,
`HIKARISUB_PERF_COMMAND_OUT`, and `HIKARISUB_PERF_TRACE`:

  - `blackbox.audio.open_peaks`
  - `blackbox.audio.waveform_scroll_zoom`
  - `blackbox.audio.spectrum_render`
  - `blackbox.audio.scrub`
"""
from __future__ import annotations

import argparse
import json
import math
import os
import re
import struct
import subprocess
import sys
import tempfile
import threading
from pathlib import Path
from typing import Any

DEFAULT_OPEN_RUNS = 10
DEFAULT_SWEEP_STEPS = 120
DEFAULT_SCRUB_STEPS = 50
DEFAULT_PLAY_REPS = 20

PSS_RE = re.compile(r"^Pss:\s+(\d+)\s+kB$", re.MULTILINE)


def percentile(values: list[float], pct: float) -> float:
    if not values:
        raise ValueError("no samples")
    ordered = sorted(values)
    idx = max(0, min(len(ordered) - 1, math.ceil(pct / 100.0 * len(ordered)) - 1))
    return ordered[idx]


def parse_smaps_rollup_pss_mib(text: str) -> float | None:
    match = PSS_RE.search(text)
    if not match:
        return None
    return round(int(match.group(1)) / 1024.0, 2)


def read_proc_pss_mib(pid: int) -> float | None:
    path = Path(f"/proc/{pid}/smaps_rollup")
    try:
        return parse_smaps_rollup_pss_mib(path.read_text(encoding="utf-8"))
    except OSError:
        return None


def write_sine_wav(path: Path, sample_rate: int = 48_000, duration_s: float = 30.0) -> None:
    total_frames = max(1, int(sample_rate * duration_s))
    data_bytes = total_frames * 2
    if data_bytes > 0xFFFF_FFFF - 36:
        raise ValueError("WAV payload exceeds 4 GiB RIFF limit")
    header = struct.pack(
        "<4sI4s4sIHHIIHH4sI",
        b"RIFF",
        36 + data_bytes,
        b"WAVE",
        b"fmt ",
        16,
        1,
        1,
        sample_rate,
        sample_rate * 2,
        2,
        16,
        b"data",
        data_bytes,
    )
    chunk_frames = 4096
    omega = 2.0 * math.pi * 440.0 / sample_rate
    with path.open("wb") as fh:
        fh.write(header)
        written = 0
        while written < total_frames:
            n = min(chunk_frames, total_frames - written)
            samples = [
                int(math.sin((written + i) * omega) * 20_000.0)
                for i in range(n)
            ]
            fh.write(struct.pack(f"<{n}h", *samples))
            written += n


def build_command_lines(requests: list[dict[str, Any]]) -> str:
    return "\n".join(json.dumps(req) for req in requests) + "\n"


def parse_command_responses(
    text: str,
    expected_ids: list[str],
) -> list[dict[str, Any]]:
    rows = [json.loads(line) for line in text.splitlines() if line.strip()]
    if len(rows) != len(expected_ids):
        raise RuntimeError(
            f"expected {len(expected_ids)} command responses, got {len(rows)}"
        )
    for idx, (row, expected) in enumerate(zip(rows, expected_ids)):
        if row.get("id") != expected:
            raise RuntimeError(
                f"response {idx}: expected id {expected!r}, got {row.get('id')!r}"
            )
        if not row.get("ok"):
            raise RuntimeError(f"response {idx} ({expected}) failed: {row.get('error')}")
        elapsed = row.get("elapsed_ns")
        if not isinstance(elapsed, int) or elapsed < 0:
            raise RuntimeError(f"response {idx} ({expected}): invalid elapsed_ns {elapsed!r}")
    return rows


def parse_perf_trace_frame_intervals_ms(text: str) -> list[float]:
    timestamps_ns: list[int] = []
    for raw in text.splitlines():
        parts = raw.strip().split()
        if len(parts) < 2:
            continue
        event = parts[0]
        if event in ("frame", "first_frame", "audio.frame"):
            try:
                timestamps_ns.append(int(parts[1]))
            except ValueError:
                continue
    intervals: list[float] = []
    for prev, cur in zip(timestamps_ns, timestamps_ns[1:]):
        if cur >= prev:
            intervals.append((cur - prev) / 1_000_000.0)
    return intervals


def summarize_samples(
    name: str,
    samples_ms: list[float],
    extra: dict[str, Any],
) -> dict[str, Any]:
    return {
        "name": name,
        "unit": "ms",
        "runs": len(samples_ms),
        "p50": round(percentile(samples_ms, 50.0), 2),
        "p95": round(percentile(samples_ms, 95.0), 2),
        "p99": round(percentile(samples_ms, 99.0), 2),
        "samples_ms": [round(v, 2) for v in samples_ms],
        **extra,
    }


def build_launch_spec(
    binary: Path,
    req_path: Path,
    out_path: Path,
    trace_path: Path,
    user_dir: Path,
    cache_dir: Path | None = None,
    null_audio: bool = False,
) -> tuple[list[str], dict[str, str]]:
    env = os.environ.copy()
    env["HIKARISUB_USER_DIR"] = str(user_dir)
    env["HIKARISUB_PERF_COMMANDS"] = str(req_path)
    env["HIKARISUB_PERF_COMMAND_OUT"] = str(out_path)
    env["HIKARISUB_PERF_TRACE"] = str(trace_path)
    env["HIKARISUB_PERF_QUIT_AFTER"] = "first_frame"
    if cache_dir is not None:
        env["XDG_CACHE_HOME"] = str(cache_dir)
    if null_audio:
        alsa_config = user_dir / "null-audio.conf"
        alsa_config.write_text("pcm.!default { type null }\n", encoding="utf-8")
        env["ALSA_CONFIG_PATH"] = str(alsa_config)
    return [str(binary), "--no-single-instance"], env


def run_app_commands(
    binary: Path,
    requests: list[dict[str, Any]],
    work_dir: Path,
    label: str,
    timeout_s: float,
    clean_cache: bool = False,
    null_audio: bool = False,
) -> tuple[list[dict[str, Any]], list[float], float | None]:
    req_path = work_dir / f"{label}.requests.jsonl"
    out_path = work_dir / f"{label}.responses.jsonl"
    trace_path = work_dir / f"{label}.trace.log"
    req_path.write_text(build_command_lines(requests), encoding="utf-8")

    user_dir = work_dir / f"{label}.user"
    user_dir.mkdir(parents=True, exist_ok=True)
    cache_dir: Path | None = None
    if clean_cache:
        cache_dir = work_dir / f"{label}.cache"
        cache_dir.mkdir(parents=True, exist_ok=True)
    argv, env = build_launch_spec(
        binary=binary,
        req_path=req_path,
        out_path=out_path,
        trace_path=trace_path,
        user_dir=user_dir,
        cache_dir=cache_dir,
        null_audio=null_audio,
    )

    proc = subprocess.Popen(
        argv,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    peak_pss: list[float] = []
    stop_poll = threading.Event()

    def poll_pss() -> None:
        while not stop_poll.is_set() and proc.poll() is None:
            sample = read_proc_pss_mib(proc.pid)
            if sample is not None:
                peak_pss.append(sample)
            stop_poll.wait(0.05)

    sampler = threading.Thread(target=poll_pss, daemon=True)
    sampler.start()
    try:
        stdout, stderr = proc.communicate(timeout=timeout_s)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.communicate()
        raise RuntimeError(f"hikarisub timed out after {timeout_s}s for {label}")
    finally:
        stop_poll.set()
        sampler.join(timeout=1.0)

    if proc.returncode != 0:
        raise RuntimeError(
            f"hikarisub exited {proc.returncode} for {label}\n"
            f"stdout:\n{stdout}\nstderr:\n{stderr}"
        )
    if not out_path.is_file():
        raise RuntimeError(f"missing command response file {out_path}")

    expected_ids = [str(req["id"]) for req in requests]
    rows = parse_command_responses(out_path.read_text(encoding="utf-8"), expected_ids)
    frame_intervals = (
        parse_perf_trace_frame_intervals_ms(trace_path.read_text(encoding="utf-8"))
        if trace_path.is_file()
        else []
    )
    pss_max = round(max(peak_pss), 2) if peak_pss else None
    return rows, frame_intervals, pss_max


def run_open_peaks(
    binary: Path,
    media_path: Path,
    runs: int,
    work_dir: Path,
    timeout_s: float,
) -> dict[str, Any]:
    samples_ms: list[float] = []
    for run_idx in range(runs):
        requests = [
            {"id": "audio.open", "args": {"path": str(media_path)}, "settle_frames": 1},
            {"id": "audio.info", "args": {}, "settle_frames": 0},
            {"id": "audio.peaks", "args": {"buckets": 1024}, "settle_frames": 0},
        ]
        rows, _, _ = run_app_commands(
            binary=binary,
            requests=requests,
            work_dir=work_dir,
            label=f"open_peaks_{run_idx}",
            timeout_s=timeout_s,
            clean_cache=True,
        )
        total_ns = sum(row["elapsed_ns"] for row in rows)
        samples_ms.append(total_ns / 1_000_000.0)
    return summarize_samples("blackbox.audio.open_peaks", samples_ms, {"fresh_cache": True})


def run_waveform_scroll_zoom(
    binary: Path,
    media_path: Path,
    steps: int,
    work_dir: Path,
    timeout_s: float,
) -> dict[str, Any]:
    requests: list[dict[str, Any]] = [
        {"id": "audio.open", "args": {"path": str(media_path)}, "settle_frames": 2},
        {"id": "audio.set_spectrum", "args": {"enabled": False}, "settle_frames": 1},
    ]
    for i in range(steps):
        requests.append(
            {
                "id": "audio.scroll_zoom",
                "args": {"scroll_ms": i * 250, "zoom_percent": 20 + (i % 60)},
                "settle_frames": 1,
            }
        )
    rows, frame_intervals, pss_max = run_app_commands(
        binary=binary,
        requests=requests,
        work_dir=work_dir,
        label="waveform_scroll_zoom",
        timeout_s=timeout_s,
    )
    sweep_ms = [row["elapsed_ns"] / 1_000_000.0 for row in rows[2:]]
    measured_frames = frame_intervals[-steps:] if len(frame_intervals) > steps else frame_intervals
    samples = measured_frames if measured_frames else sweep_ms
    return summarize_samples(
        "blackbox.audio.waveform_scroll_zoom",
        samples,
        {
            "steps": steps,
            "frames": len(measured_frames),
            "peak_pss_mib": pss_max,
        },
    )


def run_spectrum_render(
    binary: Path,
    media_path: Path,
    steps: int,
    work_dir: Path,
    timeout_s: float,
) -> dict[str, Any]:
    requests: list[dict[str, Any]] = [
        {"id": "audio.open", "args": {"path": str(media_path)}, "settle_frames": 2},
        {"id": "audio.set_spectrum", "args": {"enabled": True}, "settle_frames": 1},
    ]
    for i in range(steps):
        requests.append(
            {
                "id": "audio.scroll_zoom",
                "args": {"scroll_ms": i * 250, "zoom_percent": 25},
                "settle_frames": 1,
            }
        )
    rows, frame_intervals, pss_max = run_app_commands(
        binary=binary,
        requests=requests,
        work_dir=work_dir,
        label="spectrum_render",
        timeout_s=timeout_s,
    )
    initial_paint_ms = round(rows[1]["elapsed_ns"] / 1_000_000.0, 2)
    sweep_ms = [row["elapsed_ns"] / 1_000_000.0 for row in rows[2:]]
    measured_frames = frame_intervals[-steps:] if len(frame_intervals) > steps else frame_intervals
    samples = measured_frames if measured_frames else sweep_ms
    return summarize_samples(
        "blackbox.audio.spectrum_render",
        samples,
        {
            "steps": steps,
            "frames": len(measured_frames),
            "initial_paint_ms": initial_paint_ms,
            "peak_pss_mib": pss_max,
        },
    )


def run_scrub(
    binary: Path,
    media_path: Path,
    scrub_steps: int,
    play_reps: int,
    work_dir: Path,
    timeout_s: float,
) -> dict[str, Any]:
    requests: list[dict[str, Any]] = [
        {"id": "audio.open", "args": {"path": str(media_path)}, "settle_frames": 2},
    ]
    for i in range(scrub_steps):
        requests.append(
            {"id": "audio.scrub", "args": {"ms": i * 400}, "settle_frames": 1}
        )
    for _ in range(play_reps):
        requests.append({"id": "audio.play_line", "args": {}, "settle_frames": 1})
        requests.append({"id": "audio.stop", "args": {}, "settle_frames": 0})
    rows, _, pss_max = run_app_commands(
        binary=binary,
        requests=requests,
        work_dir=work_dir,
        label="scrub",
        timeout_s=timeout_s,
        null_audio=True,
    )
    scrub_rows = rows[1 : 1 + scrub_steps]
    play_rows = [row for row in rows[1 + scrub_steps :] if row["id"] == "audio.play_line"]
    scrub_ms = [row["elapsed_ns"] / 1_000_000.0 for row in scrub_rows]
    play_ms = [row["elapsed_ns"] / 1_000_000.0 for row in play_rows]
    return summarize_samples(
        "blackbox.audio.scrub",
        scrub_ms,
        {
            "drags": scrub_steps,
            "play_reps": len(play_ms),
            "play_start_p50_ms": round(percentile(play_ms, 50.0), 2) if play_ms else None,
            "play_start_p95_ms": round(percentile(play_ms, 95.0), 2) if play_ms else None,
            "peak_pss_mib": pss_max,
        },
    )


def write_report(path: Path, results: list[dict[str, Any]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"benchmarks": results}, indent=2) + "\n", encoding="utf-8")


def self_test() -> None:
    with tempfile.TemporaryDirectory(prefix="hikari-bb-audio-test-") as tmp:
        wav_path = Path(tmp) / "tone.wav"
        write_sine_wav(wav_path, sample_rate=8000, duration_s=0.25)
        raw = wav_path.read_bytes()
        assert raw[:4] == b"RIFF" and raw[8:12] == b"WAVE"
        assert len(raw) == 44 + 8000 // 4 * 2

    reqs = [
        {"id": "audio.open", "args": {"path": "/tmp/a.wav"}, "settle_frames": 1},
        {"id": "audio.peaks", "args": {"buckets": 512}, "settle_frames": 0},
    ]
    jsonl = build_command_lines(reqs)
    parsed = [json.loads(line) for line in jsonl.splitlines()]
    assert len(parsed) == 2 and parsed[1]["id"] == "audio.peaks"

    resp_text = "\n".join(
        json.dumps({"id": cid, "ok": True, "result": {}, "elapsed_ns": ns})
        for cid, ns in (("audio.open", 5_000_000), ("audio.peaks", 2_500_000))
    )
    rows = parse_command_responses(resp_text, ["audio.open", "audio.peaks"])
    assert len(rows) == 2 and rows[0]["elapsed_ns"] == 5_000_000

    trace = (
        "first_frame 10000000\n"
        "frame 12000000\n"
        "frame 15000000\n"
        "frame 16500000\n"
    )
    intervals = parse_perf_trace_frame_intervals_ms(trace)
    assert intervals == [2.0, 3.0, 1.5], f"unexpected intervals {intervals}"

    pss = parse_smaps_rollup_pss_mib("Rss: 65536 kB\nPss: 439040 kB\n")
    assert pss == 428.75

    with tempfile.TemporaryDirectory(prefix="hikari-bb-audio-test-") as tmp:
        user_dir = Path(tmp)
        argv, env = build_launch_spec(
            binary=Path("/usr/bin/hikarisub"),
            req_path=Path("/tmp/req.jsonl"),
            out_path=Path("/tmp/out.jsonl"),
            trace_path=Path("/tmp/trace.log"),
            user_dir=user_dir,
            cache_dir=Path("/tmp/cache"),
            null_audio=True,
        )
        assert "type null" in Path(env["ALSA_CONFIG_PATH"]).read_text(encoding="utf-8")
        assert env["HIKARISUB_USER_DIR"] == str(user_dir)
    assert argv == ["/usr/bin/hikarisub", "--no-single-instance"]
    assert env["HIKARISUB_PERF_QUIT_AFTER"] == "first_frame"
    assert env["HIKARISUB_PERF_COMMANDS"] == "/tmp/req.jsonl"
    assert env["HIKARISUB_PERF_COMMAND_OUT"] == "/tmp/out.jsonl"

    summary = summarize_samples("blackbox.audio.scrub", [4.0, 6.0, 5.0, 8.0, 7.0], {"drags": 5})
    assert summary["p50"] == 6.0
    assert summary["p95"] == 8.0
    assert summary["p99"] == 8.0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, help="Path to release hikarisub binary")
    parser.add_argument(
        "--workload",
        choices=("all", "open_peaks", "waveform_scroll_zoom", "spectrum_render", "scrub"),
        default="all",
    )
    parser.add_argument(
        "--media",
        type=Path,
        help="Optional audio/media file (synthesizes a 30s 48 kHz WAV if omitted)",
    )
    parser.add_argument("--open-runs", type=int, default=DEFAULT_OPEN_RUNS)
    parser.add_argument("--sweep-steps", type=int, default=DEFAULT_SWEEP_STEPS)
    parser.add_argument("--scrub-steps", type=int, default=DEFAULT_SCRUB_STEPS)
    parser.add_argument("--play-reps", type=int, default=DEFAULT_PLAY_REPS)
    parser.add_argument("--timeout", type=float, default=300.0)
    parser.add_argument("--out", type=Path, help="Optional JSON summary output path")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()

    if args.self_test:
        self_test()
        print("blackbox-audio.py self-test ok")
        return 0

    if not args.binary or not args.binary.is_file():
        parser.error("--binary must point to an executable hikarisub binary")

    results: list[dict[str, Any]] = []
    with tempfile.TemporaryDirectory(prefix="hikari-bb-audio-") as tmp:
        work_dir = Path(tmp)
        media_path = args.media
        if media_path is None:
            media_path = work_dir / "longaudio.wav"
            write_sine_wav(media_path, sample_rate=48_000, duration_s=30.0)
        elif not media_path.is_file():
            raise RuntimeError(f"missing media fixture: {media_path}")

        if args.workload in ("all", "open_peaks"):
            results.append(
                run_open_peaks(
                    binary=args.binary,
                    media_path=media_path,
                    runs=args.open_runs,
                    work_dir=work_dir,
                    timeout_s=args.timeout,
                )
            )
        if args.workload in ("all", "waveform_scroll_zoom"):
            results.append(
                run_waveform_scroll_zoom(
                    binary=args.binary,
                    media_path=media_path,
                    steps=args.sweep_steps,
                    work_dir=work_dir,
                    timeout_s=args.timeout,
                )
            )
        if args.workload in ("all", "spectrum_render"):
            results.append(
                run_spectrum_render(
                    binary=args.binary,
                    media_path=media_path,
                    steps=args.sweep_steps,
                    work_dir=work_dir,
                    timeout_s=args.timeout,
                )
            )
        if args.workload in ("all", "scrub"):
            results.append(
                run_scrub(
                    binary=args.binary,
                    media_path=media_path,
                    scrub_steps=args.scrub_steps,
                    play_reps=args.play_reps,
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
