#!/usr/bin/env python3
"""Tests that CPU used by a workload's own process tree never counts as contamination (tools/perf/sampler.sh and
tools/perf/summarize-observations.py).

  python3 -B tests/tools/perf_sampler_tests.py
"""
import importlib.util
import json
import os
import shutil
import subprocess
import tempfile
import time
import unittest

TREE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SAMPLER = os.path.join(TREE, "tools", "perf", "sampler.sh")
SPEC = importlib.util.spec_from_file_location("summarize_observations",
                                              os.path.join(TREE, "tools", "perf", "summarize-observations.py"))
summarize = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(summarize)

BUSY = "while :; do :; done"


def entry(pid, cpu, command, own=None):
    e = {"pid": pid, "cpu": cpu, "command": command}
    if own is not None:
        e["own"] = own
    return e


class ContentionTest(unittest.TestCase):
    def setUp(self):
        self.work = tempfile.TemporaryDirectory()
        os.makedirs(os.path.join(self.work.name, "raw"))

    def tearDown(self):
        self.work.cleanup()

    def contention(self, samples, pid=100):
        with open(os.path.join(self.work.name, "raw", "w-before.json"), "w") as f:
            json.dump({"load1": 0.5}, f)
        with open(os.path.join(self.work.name, "raw", "w-samples.jsonl"), "w") as f:
            for busiest in samples:
                f.write(json.dumps({"load1": 0.5, "busiest": busiest}) + "\n")
        return summarize.contention(self.work.name, "w", pid)

    def test_the_apps_own_children_do_not_count(self):
        result = self.contention([[entry(100, 99, "hikari_perf_app", True), entry(101, 180, "hikarisub", True),
                                   entry(102, 60, "hikari-media-he", True), entry(300, 10, "music", False)]] * 3)
        self.assertEqual(result["otherCpuPeak"], 10)
        self.assertFalse(result["contaminated"])
        self.assertEqual(result["busiestOthers"], [("music", 10)])

    def test_work_outside_the_tree_still_contaminates(self):
        result = self.contention([[entry(100, 99, "hikari_perf_app", True), entry(300, 150, "cc1plus", False)]] * 3)
        self.assertEqual(result["otherCpuPeak"], 150)
        self.assertTrue(result["contaminated"])

    def test_samples_recorded_before_the_tree_mark_exclude_only_the_workload_pid(self):
        result = self.contention([[entry(100, 99, "hikari_perf_app"), entry(101, 180, "hikarisub")]] * 3)
        self.assertEqual(result["otherCpuPeak"], 180)
        self.assertTrue(result["contaminated"])


@unittest.skipUnless(all(shutil.which(t) for t in ("top", "jq", "ps", "bash")), "needs top, jq and ps")
class SamplerTest(unittest.TestCase):
    def setUp(self):
        self.parent = subprocess.Popen(["bash", "-c", f"sh -c '{BUSY}' & wait"], start_new_session=True)
        self.stranger = subprocess.Popen(["sh", "-c", BUSY], start_new_session=True)
        time.sleep(0.5)

    def tearDown(self):
        for p in (self.parent, self.stranger):
            os.killpg(p.pid, 9)
            p.wait()

    def snapshot(self, root):
        result = subprocess.run(["bash", "-c", f'source "{SAMPLER}" && snapshot {root}'],
                                capture_output=True, text=True, check=True)
        return json.loads(result.stdout)

    def test_a_child_burning_cpu_is_marked_own_and_a_stranger_is_not(self):
        child = int(subprocess.run(["pgrep", "-P", str(self.parent.pid)], capture_output=True, text=True,
                                   check=True).stdout.split()[0])
        busiest = {e["pid"]: e for e in self.snapshot(self.parent.pid)["busiest"]}
        self.assertIn(child, busiest, "the busy child should be among the busiest processes")
        self.assertTrue(busiest[child]["own"])
        self.assertIn(self.stranger.pid, busiest)
        self.assertFalse(busiest[self.stranger.pid]["own"])

    def test_without_a_root_nothing_is_own(self):
        self.assertFalse(any(e["own"] for e in self.snapshot("")["busiest"]))


if __name__ == "__main__":
    unittest.main()
