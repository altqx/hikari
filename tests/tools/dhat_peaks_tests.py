#!/usr/bin/env python3
"""Tests tools/perf/dhat-peaks.py and its handoff into tools/perf/heap-compare.py.

  python3 -B tests/tools/dhat_peaks_tests.py
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest

TREE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
DHAT_PEAKS = os.path.join(TREE, "tools", "perf", "dhat-peaks.py")
HEAP_COMPARE = os.path.join(TREE, "tools", "perf", "heap-compare.py")
MIB = 1048576


def dhat_bench(function, bench_id, peak_bytes, old_bytes=None):
    return {
        "module_path": f"callgrind::ass::{function}",
        "id": bench_id,
        "profiles": [
            {
                "tool": "DHAT",
                "data": {
                    "total": {
                        "metrics": {
                            "TotalBytes": {"values": {"new": peak_bytes * 2, "old": None}},
                            "AtTGmaxBytes": {"values": {"new": peak_bytes, "old": old_bytes}},
                        },
                        "regressions": [],
                    }
                },
            }
        ],
    }


class DhatPeaksTest(unittest.TestCase):
    def run_dhat_peaks(self, benches, *extra):
        with tempfile.NamedTemporaryFile("w", suffix=".jsonl", delete=False) as file:
            for bench in benches:
                file.write(json.dumps(bench) + "\n")
        try:
            return subprocess.run(
                [sys.executable, "-I", DHAT_PEAKS, file.name, *extra],
                capture_output=True,
                text=True,
            )
        finally:
            os.remove(file.name)

    def test_extracts_at_t_gmax_bytes_and_feeds_heap_compare(self):
        base = self.run_dhat_peaks([
            dhat_bench("ass_load", "mixed_50k_lines", 10 * MIB),
            dhat_bench("ass_encode", "mixed_50k_lines", 4 * MIB),
        ])
        self.assertEqual(base.returncode, 0, base.stderr)
        self.assertEqual(
            base.stdout.splitlines(),
            [
                f"ass::ass_load mixed_50k_lines\t{10 * MIB}",
                f"ass::ass_encode mixed_50k_lines\t{4 * MIB}",
            ],
        )

        pr = self.run_dhat_peaks([
            dhat_bench("ass_load", "mixed_50k_lines", 12 * MIB),
            dhat_bench("ass_encode", "mixed_50k_lines", 4 * MIB),
        ])
        self.assertEqual(pr.returncode, 0, pr.stderr)

        with tempfile.TemporaryDirectory() as td:
            base_tsv = os.path.join(td, "base.tsv")
            pr_tsv = os.path.join(td, "pr.tsv")
            with open(base_tsv, "w", encoding="utf-8") as f:
                f.write(base.stdout)
            with open(pr_tsv, "w", encoding="utf-8") as f:
                f.write(pr.stdout)
            cmp = subprocess.run(
                [sys.executable, "-I", HEAP_COMPARE, pr_tsv, "--base", base_tsv],
                capture_output=True,
                text=True,
            )
            self.assertEqual(cmp.returncode, 1)
            self.assertIn("heap peak over +10 %: `ass::ass_load mixed_50k_lines`", cmp.stdout)

    def test_fails_on_empty_or_missing_metric(self):
        empty = self.run_dhat_peaks([])
        self.assertEqual(empty.returncode, 1)

        missing = self.run_dhat_peaks([{
            "module_path": "callgrind::ass::ass_load",
            "id": "x",
            "profiles": [{"tool": "DHAT", "data": {"total": {"metrics": {}}}}],
        }])
        self.assertEqual(missing.returncode, 1)


if __name__ == "__main__":
    unittest.main()
