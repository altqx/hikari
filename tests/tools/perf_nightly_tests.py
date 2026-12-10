#!/usr/bin/env python3
"""Tests tools/perf/compare-nightly.py with stand-in summaries and histories.

  python3 -B tests/tools/perf_nightly_tests.py
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest

TREE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPT = os.path.join(TREE, "tools", "perf", "compare-nightly.py")
RUNNER = "AMD EPYC 7763 64-Core Processor"


def bench(name, p95s, contaminated=False, binary="perf.core"):
    return {"workload": name, "binaryRun": binary, "contention": {"contaminated": contaminated},
            "runs": [{"p95Ms": v} for v in p95s]}


def fresh(name, p95, samples=20, contaminated=False, binary="perf.app"):
    return {"workload": name, "run": f"nightly ({binary})", "failures": 0, "contention": {"contaminated": contaminated},
            "spans": [{"from": "spawn", "to": "first_frame",
                       "ms": {"samples": samples, "p50": p95 * 0.9, "p95": p95, "max": p95 * 1.1}}]}


def summary(benches=(), fresh_runs=(), cpu=RUNNER):
    return {"host": {"cpu": cpu}, "workloadRuns": list(benches), "freshRuns": list(fresh_runs)}


def night(metrics, cpu=RUNNER, contaminated=False):
    return {"date": "2026-12-01", "sha": "", "runId": "", "cpu": cpu,
            "metrics": {k: {"p95Ms": v, "contaminated": contaminated} for k, v in metrics.items()}}


class CompareNightlyTest(unittest.TestCase):
    def setUp(self):
        self.work = tempfile.TemporaryDirectory()
        self.history = os.path.join(self.work.name, "history", "nights.jsonl")

    def tearDown(self):
        self.work.cleanup()

    def seed(self, *nights):
        os.makedirs(os.path.dirname(self.history), exist_ok=True)
        with open(self.history, "w", encoding="utf-8") as file:
            for n in nights:
                file.write(json.dumps(n) + "\n")

    def compare(self, tonight):
        path = os.path.join(self.work.name, "summary.json")
        with open(path, "w", encoding="utf-8") as file:
            json.dump(tonight, file)
        markdown = os.path.join(self.work.name, "step-summary.md")
        if os.path.exists(markdown):
            os.remove(markdown)
        result = subprocess.run([sys.executable, "-I", SCRIPT, path, "--history", self.history, "--markdown", markdown,
                                 "--sha", "abc123", "--run-id", "42", "--date", "2026-12-09"],
                                capture_output=True, text=True)
        with open(markdown, encoding="utf-8") as file:
            self.assertEqual(file.read().strip(), result.stdout.strip())
        return result

    def stored(self):
        with open(self.history, encoding="utf-8") as file:
            return [json.loads(line) for line in file]

    def test_without_a_history_the_night_is_observe_only_and_starts_one(self):
        result = self.compare(summary([bench("core.ass_load.50k_lines", [70, 90, 80])]))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("observe-only", result.stdout.splitlines()[0])
        [stored] = self.stored()
        self.assertEqual(stored["cpu"], RUNNER)
        self.assertEqual(stored["sha"], "abc123")
        self.assertEqual(stored["metrics"]["perf.core:core.ass_load.50k_lines"], {"p95Ms": 80, "contaminated": False})

    def test_a_clean_p95_over_a_quarter_worse_fails_and_the_first_line_names_it(self):
        self.seed(*[night({"perf.core:core.ass_load.50k_lines": v}) for v in (9, 10, 11)])
        result = self.compare(summary([bench("core.ass_load.50k_lines", [13, 13, 13])]))
        self.assertEqual(result.returncode, 1)
        first = result.stdout.splitlines()[0]
        self.assertIn("p95 over 1.25× baseline", first)
        self.assertIn("`perf.core:core.ass_load.50k_lines` p95 13 ms against a baseline median of 10 ms (1.30×)", first)
        self.assertEqual(len(self.stored()), 4)

    def test_a_p95_within_a_quarter_passes(self):
        self.seed(*[night({"perf.core:core.ass_load.50k_lines": 10})] * 3)
        result = self.compare(summary([bench("core.ass_load.50k_lines", [12.4])]))
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertIn(": pass", result.stdout.splitlines()[0])
        self.assertIn("+24.0 %", result.stdout)

    def test_a_contaminated_night_is_reported_but_never_fails(self):
        self.seed(*[night({"perf.core:core.ass_load.50k_lines": 10})] * 3)
        result = self.compare(summary([bench("core.ass_load.50k_lines", [30], contaminated=True)]))
        self.assertEqual(result.returncode, 0)
        self.assertIn("over, contaminated (not failing)", result.stdout)
        self.assertIn("no failure, but 1 over the baseline on a contaminated night", result.stdout.splitlines()[0])

    def test_fewer_than_three_clean_nights_never_fail(self):
        self.seed(night({"perf.core:core.ass_load.50k_lines": 10}), night({"perf.core:core.ass_load.50k_lines": 10}),
                  *[night({"perf.core:core.ass_load.50k_lines": 10}, contaminated=True)] * 5)
        result = self.compare(summary([bench("core.ass_load.50k_lines", [30])]))
        self.assertEqual(result.returncode, 0)
        self.assertIn("observe-only", result.stdout.splitlines()[0])

    def test_nights_on_another_runner_cpu_are_not_a_baseline(self):
        self.seed(*[night({"perf.core:core.ass_load.50k_lines": 10}, cpu="Intel Xeon Platinum 8370C")] * 7)
        result = self.compare(summary([bench("core.ass_load.50k_lines", [30])]))
        self.assertEqual(result.returncode, 0)
        self.assertIn("observe-only", result.stdout.splitlines()[0])
        self.assertEqual(self.stored()[-1]["cpu"], RUNNER)

    def test_the_baseline_is_the_median_of_the_last_seven_clean_nights(self):
        self.seed(*[night({"perf.core:x": 100})] * 5, *[night({"perf.core:x": 10})] * 7)
        result = self.compare(summary([bench("x", [13])]))
        self.assertEqual(result.returncode, 1)
        self.assertIn("baseline median of 10 ms", result.stdout)

    def test_a_change_under_five_microseconds_is_not_a_regression(self):
        self.seed(*[night({"perf.core:core.frame_lookup.ntsc.x1000": 0.010})] * 3)
        self.assertEqual(self.compare(summary([bench("core.frame_lookup.ntsc.x1000", [0.014])])).returncode, 0)
        self.seed(*[night({"perf.core:core.frame_lookup.ntsc.x1000": 0.010})] * 3)
        self.assertEqual(self.compare(summary([bench("core.frame_lookup.ntsc.x1000", [0.016])])).returncode, 1)

    def test_the_two_startup_runners_are_compared_separately(self):
        self.seed(*[night({"perf.app:app.startup.warm": 800, "perf.app.rs:app.startup.warm": 1000})] * 3)
        result = self.compare(summary(fresh_runs=[fresh("app.startup.warm", 900),
                                                  fresh("app.startup.warm", 1100, binary="perf.app.rs")]))
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertIn("`perf.app:app.startup.warm` | 900 ms | 800 ms (3 nights)", result.stdout)
        self.assertIn("`perf.app.rs:app.startup.warm` | 1100 ms | 1000 ms (3 nights)", result.stdout)

    def test_fresh_workloads_with_fewer_than_twenty_samples_are_left_out(self):
        result = self.compare(summary(fresh_runs=[fresh("app.quit.unreachable_runtime", 1000, samples=3)]))
        self.assertEqual(result.returncode, 0)
        self.assertNotIn("app.quit", result.stdout)

    def test_observation_only_workloads_without_runs_are_left_out(self):
        result = self.compare(summary([bench("app.memory_cycle.G_V", [], binary="perf.shell")]))
        self.assertEqual(result.returncode, 0)
        self.assertEqual(self.stored()[-1]["metrics"], {})

    def test_the_history_keeps_the_last_sixty_nights(self):
        self.seed(*[night({"perf.core:x": 10})] * 60)
        self.compare(summary([bench("x", [10])]))
        stored = self.stored()
        self.assertEqual(len(stored), 60)
        self.assertEqual(stored[-1]["runId"], "42")

    def test_the_summary_counts_clean_nights_per_runner_cpu(self):
        other = "AMD EPYC 9V45 96-Core Processor"
        self.seed(night({"perf.core:x": 10, "perf.core:y": 5}), night({"perf.core:x": 10, "perf.core:y": 5}),
                  night({"perf.core:x": 10}, contaminated=True), night({"perf.core:x": 10}, cpu=other))
        result = self.compare(summary([bench("x", [10]), bench("y", [5], contaminated=True)]))
        line = next(l for l in result.stdout.splitlines() if l.startswith("Clean nights per runner CPU"))
        self.assertIn(f"{RUNNER}: 4 nights, 1 of 2 workloads with 3+ clean nights", line)
        self.assertIn(f"{other}: 1 night, 0 of 1 workloads with 3+ clean nights", line)


if __name__ == "__main__":
    unittest.main()
