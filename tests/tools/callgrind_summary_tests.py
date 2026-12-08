#!/usr/bin/env python3
"""Tests tools/perf/callgrind-summary.py with stand-in gungraun JSON lines.

  python3 -B tests/tools/callgrind_summary_tests.py
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest

TREE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPT = os.path.join(TREE, "tools", "perf", "callgrind-summary.py")


def metric(old, new):
    change = {"diff_pct": str((new / old - 1) * 100), "factor": str(new / old)} if old is not None else None
    return {"change": change, "values": {"new": new, "old": old}}


def bench(function, bench_id, old, new, limit=3.0):
    regressions = []
    if old is not None and (new / old - 1) * 100 > limit:
        regressions = [{"Soft": {"diff_pct": str((new / old - 1) * 100), "limit": str(limit),
                                 "metric": {"Callgrind": "Ir"}, "new": new, "old": old}}]
    return {"module_path": f"callgrind::ass::{function}", "id": bench_id,
            "profiles": [{"data": {"total": {"metrics": {"Ir": metric(old, new)}, "regressions": regressions}}}]}


class CallgrindSummaryTest(unittest.TestCase):
    def summarize(self, benches, *extra):
        with tempfile.NamedTemporaryFile("w", suffix=".jsonl", delete=False) as file:
            for b in benches:
                file.write(json.dumps(b) + "\n")
        try:
            return subprocess.run([sys.executable, "-I", SCRIPT, file.name, *extra], capture_output=True, text=True)
        finally:
            os.remove(file.name)

    def test_a_regression_fails_and_the_first_line_names_it(self):
        result = self.summarize([bench("ass_load", "mixed_50k_lines", 1_000_000, 1_040_000),
                                 bench("ass_encode", "mixed_50k_lines", 500_000, 500_000)])
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout.splitlines()[0],
                         "## perf-gate Callgrind: instructions over +3 %: `ass::ass_load mixed_50k_lines` "
                         "+4.00 % instructions (1,000,000 → 1,040,000)")
        self.assertIn("| `ass::ass_encode mixed_50k_lines` | 500,000 | 500,000 | +0.00 % | — | — | ok |", result.stdout)

    def test_changes_within_three_percent_pass(self):
        result = self.summarize([bench("ass_load", "mixed_50k_lines", 1_000_000, 1_029_000)],
                                "--base-note", "Base: abc1234.")
        self.assertEqual(result.returncode, 0)
        self.assertIn("pass: no benchmark over +3 % instructions", result.stdout.splitlines()[0])
        self.assertIn("Base: abc1234.", result.stdout)
        self.assertIn("+2.90 %", result.stdout)

    def test_without_base_numbers_it_is_observe_only(self):
        result = self.summarize([bench("ass_load", "mixed_50k_lines", None, 1_000_000)])
        self.assertEqual(result.returncode, 0)
        self.assertIn("observe-only", result.stdout.splitlines()[0])
        self.assertIn("| — | 1,000,000 | — |", result.stdout)


if __name__ == "__main__":
    unittest.main()
