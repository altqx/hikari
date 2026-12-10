#!/usr/bin/env python3
"""Tests tools/perf/heap-compare.py with stand-in peak files.

  python3 -B tests/tools/heap_compare_tests.py
"""
import os
import subprocess
import sys
import tempfile
import unittest

TREE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPT = os.path.join(TREE, "tools", "perf", "heap-compare.py")
MIB = 1048576


class HeapCompareTest(unittest.TestCase):
    def setUp(self):
        self.work = tempfile.TemporaryDirectory()

    def tearDown(self):
        self.work.cleanup()

    def write(self, name, peaks):
        path = os.path.join(self.work.name, name)
        with open(path, "w", encoding="utf-8") as file:
            for workload, value in peaks.items():
                file.write(f"{workload}\t{value}\n")
        return path

    def compare(self, pr, base=None):
        command = [sys.executable, "-I", SCRIPT, self.write("pr.tsv", pr)]
        if base is not None:
            command += ["--base", self.write("base.tsv", base), "--base-note", "Base: abc1234."]
        return subprocess.run(command, capture_output=True, text=True)

    def test_over_ten_percent_and_64_kib_fails_and_the_first_line_names_it(self):
        result = self.compare({"core.ass_load.50k_lines": 112 * MIB, "spelling.load.en_TEST": MIB},
                              {"core.ass_load.50k_lines": 100 * MIB, "spelling.load.en_TEST": MIB})
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout.splitlines()[0],
                         "## perf-heap: heap peak over +10 %: `core.ass_load.50k_lines` 100.00 MiB → 112.00 MiB (1.12×)")
        self.assertIn("| `spelling.load.en_TEST` | 1.00 MiB | 1.00 MiB | +0.00 % | ok |", result.stdout)

    def test_within_ten_percent_passes(self):
        result = self.compare({"core.ass_load.50k_lines": 109 * MIB}, {"core.ass_load.50k_lines": 100 * MIB})
        self.assertEqual(result.returncode, 0)
        self.assertIn("pass: no workload over +10 %", result.stdout.splitlines()[0])
        self.assertIn("Base: abc1234.", result.stdout)

    def test_a_small_peak_needs_64_kib_more_to_fail(self):
        self.assertEqual(self.compare({"spelling.load.ko_TEST": 300 * 1024}, {"spelling.load.ko_TEST": 250 * 1024})
                         .returncode, 0)
        self.assertEqual(self.compare({"spelling.load.ko_TEST": 320 * 1024}, {"spelling.load.ko_TEST": 250 * 1024})
                         .returncode, 1)

    def test_without_a_base_the_first_line_says_observe_only_not_a_pass(self):
        result = self.compare({"core.ass_load.50k_lines": 100 * MIB})
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stdout.splitlines()[0],
                         "## perf-heap: OBSERVE-ONLY, not a pass: no base peaks to compare with")


if __name__ == "__main__":
    unittest.main()
