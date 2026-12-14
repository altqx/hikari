#!/usr/bin/env python3
"""Tests tools/perf/blackbox-video-playback.py.

  python3 -B tests/tools/blackbox_video_playback_tests.py
"""
from __future__ import annotations

import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TREE = Path(__file__).resolve().parents[2]
SCRIPT = TREE / "tools" / "perf" / "blackbox-video-playback.py"


def load_module():
    spec = importlib.util.spec_from_file_location("blackbox_video_playback", SCRIPT)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class BlackboxVideoPlaybackTest(unittest.TestCase):
    def test_heavy_script_matches_qt_final_24_pairs(self) -> None:
        mod = load_module()
        script = mod.build_heavy_script()
        self.assertIn("PlayResX: 1920\nPlayResY: 1080\n", script)
        self.assertIn("Style: Sign,Titillium Web,64,", script)
        dialogues = [line for line in script.splitlines() if line.startswith("Dialogue:")]
        self.assertEqual(len(dialogues), 48)
        self.assertIn(r"\move(160,140,200,160)\blur2\frz-15\fad(300,300)", dialogues[0])
        self.assertIn("Sign 0 the heavy one", dialogues[0])
        self.assertIn(r"{\pos(160,200)\blur2\bord2\p1}", dialogues[1])
        self.assertIn("Sign 23 the heavy one", dialogues[-2])
        self.assertIn(r"{\pos(1760,980)\blur2\bord2\p1}", dialogues[-1])

    def test_parse_playback_trace_and_summarize_runs(self) -> None:
        mod = load_module()
        trace = (
            "first_frame 123456\n"
            "video.playback presented=238 dropped=1 samples=237 "
            "p50_ms=41.667 p95_ms=42.125 p99_ms=43.000 "
            "rss=104857600 peak=115343360 pss=83886080\n"
        )
        parsed = mod.parse_playback_trace(trace)
        self.assertIsNotNone(parsed)
        assert parsed is not None
        self.assertEqual(parsed["presented_frames"], 238)
        self.assertEqual(parsed["dropped_frames"], 1)
        self.assertEqual(parsed["sample_count"], 237)
        self.assertAlmostEqual(parsed["p95_ms"], 42.125)
        self.assertEqual(parsed["pss_bytes"], 83886080)

        runs = [
            {
                "exit_code": 0,
                "timed_out": False,
                "playback": parsed,
                "cpu_ms_per_video_frame": 2.9,
                "median_pss_mib": 78.0,
                "peak_pss_mib": 80.0,
            },
            {
                "exit_code": 0,
                "timed_out": False,
                "playback": {**parsed, "p95_ms": 42.5, "dropped_frames": 0},
                "cpu_ms_per_video_frame": 2.4,
                "median_pss_mib": 76.0,
                "peak_pss_mib": 79.0,
            },
            {
                "exit_code": 0,
                "timed_out": False,
                "playback": {**parsed, "p95_ms": 42.2, "dropped_frames": 0},
                "cpu_ms_per_video_frame": 2.6,
                "median_pss_mib": 77.0,
                "peak_pss_mib": 79.5,
            },
        ]
        summary = mod.summarize_runs(runs)
        self.assertEqual(summary["valid_runs"], 3)
        self.assertAlmostEqual(summary["median_cpu_ms_per_video_frame"], 2.6)
        self.assertAlmostEqual(summary["median_frame_interval_p95_ms"], 42.2)
        self.assertEqual(summary["median_dropped_frames"], 0)
        self.assertAlmostEqual(summary["peak_pss_mib"], 79.5)

    def test_print_heavy_script_cli_and_fake_runner_integration(self) -> None:
        out = subprocess.check_output(
            [sys.executable, str(SCRIPT), "--print-heavy-script"],
            text=True,
            shell=False,
        )
        self.assertEqual(len([l for l in out.splitlines() if l.startswith("Dialogue:")]), 48)

        with tempfile.TemporaryDirectory(prefix="hikari-bvp-test-") as td:
            td_path = Path(td)
            fake_app = td_path / "fake-hikarisub"
            fake_video = td_path / "slowseek.mkv"
            report_path = td_path / "report.json"
            fake_video.write_bytes(b"fake-mkv")
            fake_app.write_text(
                "#!/usr/bin/env python3\n"
                "import json, os, pathlib, sys\n"
                "req_lines = [l.strip() for l in pathlib.Path(os.environ['HIKARISUB_PERF_COMMANDS']).read_text(encoding='utf-8').splitlines() if l.strip()]\n"
                "assert len(req_lines) == 1, f'expected 1 JSONL line, got {req_lines!r}'\n"
                "req = json.loads(req_lines[0])\n"
                "assert isinstance(req, dict) and req['id'] == 'VIDEO_PLAY_PAUSE', req\n"
                "user_dir = pathlib.Path(os.environ['HIKARISUB_USER_DIR'])\n"
                "assert user_dir.is_dir() and os.environ['HIKARI_USER_FOLDER'] == str(user_dir)\n"
                "out_path = pathlib.Path(os.environ['HIKARISUB_PERF_COMMAND_OUT'])\n"
                "out_path.write_text(\n"
                "    json.dumps({'id': 'VIDEO_PLAY_PAUSE', 'ok': True, 'result': {'playing': True}, 'elapsed_ns': 123}) + '\\n'\n"
                "    + json.dumps({'id': 'VIDEO_PLAYBACK_STATS', 'ok': True, 'result': {'presented_frames': 238}, 'elapsed_ns': 45}) + '\\n',\n"
                "    encoding='utf-8',\n"
                ")\n"
                "trace = pathlib.Path(os.environ['HIKARISUB_PERF_TRACE'])\n"
                "trace.write_text(\n"
                "    'first_frame 1000\\n'\n"
                "    'video.playback presented=238 dropped=0 samples=237 '\n"
                "    'p50_ms=41.670 p95_ms=42.100 p99_ms=42.500 '\n"
                "    'rss=104857600 peak=115343360 pss=83886080\\n',\n"
                "    encoding='utf-8',\n"
                ")\n",
                encoding="utf-8",
            )
            os.chmod(fake_app, 0o755)
            proc = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT),
                    "--hikarisub",
                    str(fake_app),
                    "--video",
                    str(fake_video),
                    "--duration-ms",
                    "1000",
                    "--runs",
                    "1",
                    "--output",
                    str(report_path),
                ],
                capture_output=True,
                text=True,
                check=False,
                shell=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            report = json.loads(report_path.read_text(encoding="utf-8"))
            self.assertEqual(report["workload"], "blackbox.video.playback.1080p")
            self.assertEqual(report["summary"]["valid_runs"], 1)
            self.assertEqual(report["summary"]["median_presented_frames"], 238)
            self.assertEqual(len(report["runs"][0]["command_out"]), 2)
            self.assertEqual(report["runs"][0]["command_out"][0]["id"], "VIDEO_PLAY_PAUSE")
            self.assertEqual(len(report["benchmarks"]), 1)
            self.assertEqual(report["benchmarks"][0]["name"], "blackbox.video.playback.1080p")
            self.assertEqual(report["benchmarks"][0]["unit"], "ms")


if __name__ == "__main__":
    unittest.main()
