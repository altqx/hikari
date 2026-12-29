#!/usr/bin/env python3
"""Tests for tools/rewrite/generate_perf.py (#1909).

  python3 -B tests/tools/generate_perf_tests.py
"""
from __future__ import annotations

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TREE = Path(__file__).resolve().parents[2]
SCRIPT = TREE / "tools" / "rewrite" / "generate_perf.py"


def load_module():
    spec = importlib.util.spec_from_file_location("generate_perf", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    sys.modules["generate_perf"] = module
    spec.loader.exec_module(module)
    return module


GP = load_module()


def write(path: Path, content: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")


class GeneratePerfTests(unittest.TestCase):
    def test_extracts_literal_and_parametric_cpp_workloads(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write(root / "tests" / "fixtures" / "spelling" / "en_TEST.dic", "1\nword\n")
            write(root / "tests" / "fixtures" / "spelling" / "pl_TEST.dic", "1\nword\n")
            write(
                root / "tests" / "perf" / "CMakeLists.txt",
                (
                    "add_executable(hikari_sample_perf sample_perf.cpp)\n"
                    "foreach(mode keyed unkeyed)\n"
                    "endforeach()\n"
                ),
            )
            write(
                root / "tests" / "perf" / "sample_perf.cpp",
                """
// "ignored.comment.workload"
void runAll() {
    perf::FreshSpec spec;
    spec.name = flag ? "app.startup.cold" : "app.startup.new_user_folder";
    perf::run({"core.ass_load.50k_lines", 5, 200});
    perf::FreshResult tab{"app.tab_switch.50k", 0};
    perf::BenchmarkResult mem{"app.memory_cycle.G_V", 0};
    perf::run({"app.crash_reports.notice_3x10k_lines_" + std::string(mode), 5, 200});
    for (const Size size : {Size{"video_1080p", 1920, 1080}})
        perf::run({std::string("subtitles.heavy.") + size.name, 5, 200});
    for (const int lines : {5'000, 50'000})
        perf::run({"ui.editor.keystroke." + std::to_string(lines / 1000) + "k", 5, 200});
    for (const auto &symbol : dicts) {
        const std::string name = "spelling.load." + fs::path(symbol).string();
    }
}
""",
            )
            rows, cpp_count, blackbox_count = GP.collect_all(root)
            cpp_names = [r.workload for r in rows if not r.workload.startswith("blackbox.")]
            self.assertEqual(cpp_count, len(cpp_names))
            self.assertEqual(blackbox_count, len(GP.BLACK_BOX_SPECS))
            self.assertEqual(
                set(cpp_names),
                {
                    "app.startup.cold",
                    "app.startup.new_user_folder",
                    "core.ass_load.50k_lines",
                    "app.tab_switch.50k",
                    "app.memory_cycle.G_V",
                    "app.crash_reports.notice_3x10k_lines_keyed",
                    "app.crash_reports.notice_3x10k_lines_unkeyed",
                    "subtitles.heavy.video_1080p",
                    "ui.editor.keystroke.5k",
                    "ui.editor.keystroke.50k",
                    "spelling.load.en_TEST",
                    "spelling.load.pl_TEST",
                },
            )
            self.assertNotIn("app.crash_reports.notice_3x10k_lines_", cpp_names)
            self.assertNotIn("ignored.comment.workload", cpp_names)

    def test_floor_aim_and_gate_semantics(self) -> None:
        self.assertEqual(GP.compute_floor_aim("786.24 ms", "time"), ("≤ 393.12 ms", "≤ 262.08 ms"))
        self.assertEqual(GP.compute_floor_aim("219.38 MiB", "memory"), ("≤ 219.38 MiB", "< 219.38 MiB"))
        self.assertEqual(GP.compute_floor_aim("", "time"), ("½ × Qt", "⅓ × Qt"))
        self.assertEqual(GP.compute_floor_aim("", "memory"), ("≤ 1.0× Qt", "lower"))

        self.assertEqual(GP.classify_status("pass (aim)", "786.24 ms", "170.42 ms", "time"), "pass")
        self.assertEqual(GP.classify_status("pass", "1.00 ms", "400 µs", "time"), "pass")
        self.assertEqual(GP.classify_status("pass", "100.00 ms", "60.00 ms", "time"), "mismatch")
        self.assertEqual(GP.classify_status("pass", "219.38 MiB", "125.00 MiB", "memory"), "pass")
        self.assertEqual(GP.classify_status("pass", "219.38 MiB", "220.00 MiB", "memory"), "mismatch")
        self.assertEqual(GP.classify_status("under floor: FFmpeg decode", "10 ms", "8 ms", "time"), "under_floor")
        self.assertEqual(GP.classify_status("exception: FFmpeg decode (owner approved)", "10 ms", "8 ms", "time"), "exception")
        self.assertEqual(GP.classify_status("drop: legacy C++ comparison", "", "", "time"), "drop")
        self.assertEqual(GP.classify_status("", "", "", "time"), "open")

    def test_preserves_baselines_results_and_metadata_across_regeneration(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write(root / "tests" / "perf" / "CMakeLists.txt", "add_executable(hikari_core_perf core_perf.cpp)\n")
            write(
                root / "tests" / "perf" / "core_perf.cpp",
                'void f() { perf::run({"core.ass_load.50k_lines", 5, 200}); }\n',
            )
            out_md = root / "docs" / "rewrite" / "perf.md"
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--write"]), 0)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--check"]), 0)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--gate"]), 1)

            text = out_md.read_text(encoding="utf-8")
            text = text.replace(
                "- **Build SHA:** pending clean `qt-final` build",
                "- **Build SHA:** `deadbeef1`",
            )
            text = text.replace(
                "| `core.ass_load.50k_lines` | time (p95 µs) | `tests/perf/core_perf.cpp:1` |  | ½ × Qt | ⅓ × Qt |  |  |",
                "| `core.ass_load.50k_lines` | time (p95 µs) | `tests/perf/core_perf.cpp:1` | 100.00 µs | ½ × Qt | ⅓ × Qt | 30.00 µs | pass (aim) |",
            )
            out_md.write_text(text, encoding="utf-8")

            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--write"]), 0)
            updated = out_md.read_text(encoding="utf-8")
            self.assertIn("- **Build SHA:** `deadbeef1`", updated)
            self.assertIn(
                "| `core.ass_load.50k_lines` | time (p95 µs) | `tests/perf/core_perf.cpp:1` | 100.00 µs | ≤ 50.00 µs | ≤ 33.33 µs | 30.00 µs | pass (aim) |",
                updated,
            )
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--check"]), 0)

            all_done = []
            for line in updated.splitlines():
                if line.startswith("| `blackbox."):
                    parts = line.split("|")
                    parts[-2] = " exception: synthetic test (owner approved) "
                    line = "|".join(parts)
                all_done.append(line)
            out_md.write_text("\n".join(all_done) + "\n", encoding="utf-8")
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--gate"]), 0)

    def test_apply_rust_updates_results_status_and_summary_table(self) -> None:
        import io
        import json
        from contextlib import redirect_stdout

        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            out_md = root / "docs" / "rewrite" / "perf.md"
            write(root / "tests" / "perf" / "CMakeLists.txt", "add_executable(hikari_core_perf core_perf.cpp)\n")
            write(
                root / "tests" / "perf" / "core_perf.cpp",
                'perf::run({"core.ass_load.50k_lines", 5, 200});\n'
                'perf::run({"core.ass_save.50k_lines", 5, 200});\n'
                'residentHistory("core.edit_session.history.50k", 100);\n',
            )
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--write"]), 0)
            text = out_md.read_text(encoding="utf-8")
            text = text.replace(
                "| `core.ass_load.50k_lines` | time (p95 µs) | `tests/perf/core_perf.cpp:1` |  | ½ × Qt | ⅓ × Qt |  |  |",
                "| `core.ass_load.50k_lines` | time (p95 µs) | `tests/perf/core_perf.cpp:1` | 60000.00 µs | ≤ 30000.00 µs | ≤ 20000.00 µs |  |  |",
            )
            text = text.replace(
                "| `core.ass_save.50k_lines` | time (p95 µs) | `tests/perf/core_perf.cpp:2` |  | ½ × Qt | ⅓ × Qt |  |  |",
                "| `core.ass_save.50k_lines` | time (p95 µs) | `tests/perf/core_perf.cpp:2` | 600.00 µs | ≤ 300.00 µs | ≤ 200.00 µs |  |  |",
            )
            text = text.replace(
                "| `core.edit_session.history.50k` | memory (MiB) | `tests/perf/core_perf.cpp:3` |  | ≤ 1.0× Qt | lower |  |  |",
                "| `core.edit_session.history.50k` | memory (MiB) | `tests/perf/core_perf.cpp:3` | 6.00 MiB | ≤ 6.00 MiB | < 6.00 MiB |  |  |",
            )
            out_md.write_text(text, encoding="utf-8")

            report = root / "rust-report.json"
            report.write_text(
                json.dumps({
                    "benchmarks": [
                        {"name": "core.ass_load.50k_lines", "unit": "µs", "p50": 14000.0, "p95": 15000.0},
                        {"name": "core.ass_save.50k_lines", "unit": "µs", "p50": 240.0, "p95": 250.0},
                        {"name": "core.edit_session.history.50k", "unit": "MiB", "p50": 4.5, "p95": 4.5},
                    ]
                }),
                encoding="utf-8",
            )
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = GP.main([
                    "--root", str(root), "--output", str(out_md),
                    "--apply-rust", str(report), "--summary-table",
                ])
            self.assertEqual(rc, 0)
            summary = buf.getvalue()
            self.assertIn("pass (aim, 4.00× faster)", summary)
            self.assertIn("pass (floor, 2.40× faster)", summary)
            self.assertIn("pass (0.75× Qt)", summary)

            before_summary = GP.load_existing_summary(out_md)
            self.assertIsNotNone(before_summary)
            self.assertEqual(
                GP.main(["--root", str(root), "--output", str(out_md), "--apply-rust", str(report), "--write"]),
                0,
            )
            updated = out_md.read_text(encoding="utf-8")
            self.assertIn("15000.00 µs (p50 14000.00 µs) | pass (aim, 4.00× faster)", updated)
            self.assertIn("250.00 µs (p50 240.00 µs) | pass (floor, 2.40× faster)", updated)
            self.assertIn("4.50 MiB | pass (0.75× Qt)", updated)
            self.assertEqual(GP.load_existing_summary(out_md), before_summary)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--check"]), 0)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--summary", "--check"]), 1)

            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--summary", "--write"]), 0)
            self.assertNotEqual(GP.load_existing_summary(out_md), before_summary)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--summary", "--check"]), 0)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--check"]), 0)

            broken = out_md.read_text(encoding="utf-8").replace("≤ 30000.00 µs", "≤ 999.00 µs")
            out_md.write_text(broken, encoding="utf-8")
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--check"]), 1)

    def test_reads_the_reports_of_the_black_box_harnesses(self) -> None:
        for harness, workload in (
            ("blackbox-audio", "blackbox.audio.scrub"),
            ("blackbox-automation", "blackbox.karaoke.template_run"),
        ):
            script = TREE / "tools" / "perf" / f"{harness}.py"
            with tempfile.TemporaryDirectory() as td:
                report = Path(td) / "report.json"
                spec = importlib.util.spec_from_file_location(harness.replace("-", "_"), script)
                module = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(module)
                sample = module.summarize_samples(workload, [4.0, 6.0, 5.0], {})
                module.write_report(report, [sample])
                self.assertEqual(
                    GP.load_rust_results([report]), {workload: (6.0, "ms", "6.00 ms (p50 5.00 ms)")}, harness
                )

    def test_perf_exceptions_toml_persists_across_apply_rust_and_summary(self) -> None:
        import json

        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            out_md = root / "docs" / "rewrite" / "perf.md"
            exc_toml = root / "docs" / "rewrite" / "perf-exceptions.toml"
            write(root / "tests" / "perf" / "CMakeLists.txt", "add_executable(hikari_api_perf api_perf.cpp)\n")
            write(
                root / "tests" / "perf" / "api_perf.cpp",
                'perf::run({"api.catalog.read.20_plugins", 5, 200});\n',
            )
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--write"]), 0)
            text = out_md.read_text(encoding="utf-8").replace(
                "| `api.catalog.read.20_plugins` | time (p95 µs) | `tests/perf/api_perf.cpp:1` |  | ½ × Qt | ⅓ × Qt |  |  |",
                "| `api.catalog.read.20_plugins` | time (p95 µs) | `tests/perf/api_perf.cpp:1` | 321.19 µs | ≤ 160.59 µs | ≤ 107.06 µs |  |  |",
            )
            out_md.write_text(text, encoding="utf-8")

            write(
                exc_toml,
                '[[entry]]\nworkload = "api.catalog.read.20_plugins"\nkind = "exception"\n'
                'decision = "Q1155"\nreason = "1.73× vs qt-final (owner approved)"\n',
            )
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--check"]), 0)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--summary", "--check"]), 1)

            report = root / "rust-report.json"
            report.write_text(
                json.dumps({"benchmarks": [{"name": "api.catalog.read.20_plugins", "unit": "µs", "p50": 180.0, "p95": 185.0}]}),
                encoding="utf-8",
            )
            before_summary = GP.load_existing_summary(out_md)
            self.assertEqual(
                GP.main(["--root", str(root), "--output", str(out_md), "--apply-rust", str(report), "--write"]),
                0,
            )
            applied_md = out_md.read_text(encoding="utf-8")
            self.assertIn("185.00 µs (p50 180.00 µs) | exception: Q1155 — 1.73× vs qt-final (owner approved)", applied_md)
            self.assertEqual(GP.load_existing_summary(out_md), before_summary)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--check"]), 0)

            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--summary", "--write"]), 0)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--summary", "--check"]), 0)

            write(
                exc_toml,
                '[[entry]]\nworkload = "api.nonexistent"\nkind = "exception"\ndecision = "Q1155"\nreason = "bad"\n',
            )
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--check"]), 1)

    def test_helper_framing_batch_500_mid_frame_is_classified_as_memory_not_time(self) -> None:
        import json

        wl = "backends.helper_framing.batch_500_mid_frame"
        self.assertEqual(GP.classify_area(wl), "Video, Subtitles & Overlays")
        self.assertEqual(GP.infer_metric(wl, "tests/perf/video_perf.cpp"), ("memory (MiB)", "memory"))
        qt_cell = "0.12 MiB (peak RSS delta over 31.27 MiB stream)"
        self.assertEqual(GP.compute_floor_aim(qt_cell, "memory"), ("≤ 0.12 MiB", "< 0.12 MiB"))
        status = GP.evaluate_rust_status(qt_cell, 0.0, "MiB", "memory")
        self.assertEqual(status, "pass (0.00× Qt)")
        self.assertNotIn("inf", status)

        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            out_md = root / "docs" / "rewrite" / "perf.md"
            write(root / "tests" / "perf" / "CMakeLists.txt", "add_executable(hikari_video_perf video_perf.cpp)\n")
            write(
                root / "tests" / "perf" / "video_perf.cpp",
                'perf::BenchmarkResult r{"backends.helper_framing.batch_500_mid_frame", 0};\n',
            )
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--write"]), 0)
            text = out_md.read_text(encoding="utf-8")
            self.assertIn(
                f"| `{wl}` | memory (MiB) | `tests/perf/video_perf.cpp:1` |  | ≤ 1.0× Qt | lower |  |  |",
                text,
            )
            text = text.replace(
                f"| `{wl}` | memory (MiB) | `tests/perf/video_perf.cpp:1` |  | ≤ 1.0× Qt | lower |  |  |",
                f"| `{wl}` | memory (MiB) | `tests/perf/video_perf.cpp:1` | {qt_cell} | ≤ 0.12 MiB | < 0.12 MiB |  |  |",
            )
            out_md.write_text(text, encoding="utf-8")

            report = root / "rust-report.json"
            report.write_text(
                json.dumps({"benchmarks": [{"name": wl, "unit": "MiB", "p50": 0.0, "p95": 0.0}]}),
                encoding="utf-8",
            )
            self.assertEqual(
                GP.main(["--root", str(root), "--output", str(out_md), "--apply-rust", str(report), "--write"]),
                0,
            )
            applied = out_md.read_text(encoding="utf-8")
            self.assertIn(
                f"| `{wl}` | memory (MiB) | `tests/perf/video_perf.cpp:1` | {qt_cell} | ≤ 0.12 MiB | < 0.12 MiB | 0.00 MiB | pass (0.00× Qt) |",
                applied,
            )
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out_md), "--check"]), 0)

    def test_real_repo_perf_table_matches_and_covers_all_twenty_suites(self) -> None:
        perf_files = sorted((TREE / "tests" / "perf").glob("*_perf.cpp"))
        if not perf_files:
            tag = subprocess.run(
                ["git", "-C", str(TREE), "rev-parse", "--verify", "qt-final"],
                capture_output=True,
                text=True,
            )
            if tag.returncode == 0:
                git_check = subprocess.run(
                    [sys.executable, "-B", str(SCRIPT), "--root", str(TREE), "--check"],
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(git_check.returncode, 0, git_check.stderr + git_check.stdout)
            return
        check = subprocess.run(
            [sys.executable, "-B", str(SCRIPT), "--root", str(TREE), "--check"],
            capture_output=True,
            text=True,
        )
        self.assertEqual(check.returncode, 0, check.stderr + check.stdout)
        git_check = subprocess.run(
            [sys.executable, "-B", str(SCRIPT), "--root", str(TREE), "--git-ref", "HEAD", "--check"],
            capture_output=True,
            text=True,
        )
        self.assertEqual(git_check.returncode, 0, git_check.stderr + git_check.stdout)
        rows, cpp_count, blackbox_count = GP.collect_all(TREE)
        covered_files = {r.source.split(":")[0] for r in rows if r.source.startswith("tests/perf/")}
        self.assertEqual(len(perf_files), 20)
        self.assertEqual(covered_files, {p.relative_to(TREE).as_posix() for p in perf_files})
        self.assertEqual(cpp_count, 90)
        self.assertEqual(blackbox_count, len(GP.BLACK_BOX_SPECS))


if __name__ == "__main__":
    unittest.main()
