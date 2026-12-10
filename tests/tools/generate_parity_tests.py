#!/usr/bin/env python3
"""Tests for tools/rewrite/generate_parity.py (#1869).

  python3 -B tests/tools/generate_parity_tests.py
"""
from __future__ import annotations

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TREE = Path(__file__).resolve().parents[2]
SCRIPT = TREE / "tools" / "rewrite" / "generate_parity.py"


def load_module():
    spec = importlib.util.spec_from_file_location("generate_parity", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    sys.modules["generate_parity"] = module
    spec.loader.exec_module(module)
    return module


GP = load_module()


def write(path: Path, content: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")


class GenerateParityTests(unittest.TestCase):
    def test_behaviour_descriptions_preserve_acronyms_and_stay_honest(self) -> None:
        self.assertEqual(
            GP.describe_gtest("AssLoad", "ParsesUtf8WithBomAndCrlf", False),
            "Parses UTF8 with BOM and CRLF",
        )
        self.assertEqual(
            GP.describe_gtest("ApiScripts", "Reads", False),
            "ApiScripts.Reads",
        )
        self.assertEqual(
            GP.describe_gtest("PerfHarness", "NearestRankPercentiles", False),
            "PerfHarness: nearest rank percentiles",
        )
        self.assertEqual(
            GP.describe_gtest("Codec", "DecodesNv12Frame", True),
            "Codec: decodes NV12 frame (param)",
        )
        self.assertEqual(
            GP.describe_qttest("theFontCollectorAttachesOnlyToAss", False),
            "The font collector attaches only to ASS",
        )
        self.assertEqual(
            GP.describe_qttest("everyButtonIsInsideTheVideoPanel", True),
            "Every button is inside the video panel (data-driven)",
        )
        self.assertEqual(GP.describe_qttest("smoke", False), "smoke")

    def test_parses_gtest_qttest_spix_smoke_screenshots_and_fixtures(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write(root / "tests" / "fixtures" / "sample" / "in.ass", "[Script Info]\n")
            write(root / "tests" / "perf" / "reference-hosts.json", "{}\n")
            write(
                root / "tests" / "core" / "CMakeLists.txt",
                'hikari_add_gtest(sample_tests SOURCES sample_tests.cpp DEFINITIONS HIKARI_SAMPLE_DIR="${PROJECT_SOURCE_DIR}/tests/fixtures/sample")\n',
            )
            write(
                root / "tests" / "core" / "sample_tests.cpp",
                """
#include <gtest/gtest.h>
TEST(SampleSuite, LoadsAssFixtureFromDisk) {
    const char *dir = HIKARI_SAMPLE_DIR;
    (void)dir;
}
TEST_P(SampleSuite, RoundTrip) {
    int x = 1'000;
    (void)x;
}
""",
            )
            write(
                root / "tests" / "ui" / "widget_tests.cpp",
                """
class HelperObj : public QObject {
    Q_OBJECT
public slots:
    void helperShouldBeIgnored() {}
private slots:
    void privateHelperShouldBeIgnored() {}
};

class WidgetTests : public QObject {
    Q_OBJECT
    void helperWithTrickyTokens() {
        QString raw = R"~( { not a brace } )~";
        QString joined = list.join(u',');
    }
public slots:
    void publicSlotNotATest() {}
private slots:
    void initTestCase() {}
    void opensDialogWithKeyboard_data() {}
    void opensDialogWithKeyboard() {}
    void dialogScreenshots() {
        const QString out = qEnvironmentVariable("HIKARI_SURFACE_SHOT_DIR");
        if (out.isEmpty()) QSKIP("no shot dir");
    }
    void screenshots() {
        const QString out = qEnvironmentVariable("HIKARI_AREA_SHOT_DIR");
        if (out.isEmpty()) QSKIP("no shot dir");
    }
};
HIKARI_QTEST_MAIN_IN_PARTS(WidgetTests)
""",
            )
            write(
                root / "tests" / "ui" / "editor_workflow.cpp",
                """
class Workflow : public spix::TestServer {
protected:
    void executeTest() override {}
};
""",
            )
            write(
                root / "tests" / "runners" / "qt" / "qttest_controls.cpp",
                """
class RunnerControl : public QObject {
private slots:
    void ignoredRunnerSelfTest() {}
};
QTEST_MAIN(RunnerControl)
""",
            )
            write(
                root / "tests" / "support" / "fake_server.h",
                """
class FakeServer : public QObject {
private slots:
    void ignoredSupportHelper() {}
};
""",
            )
            write(
                root / "tests" / "perf" / "CMakeLists.txt",
                'add_executable(hikari_sample_perf sample_perf.cpp)\n# reference-hosts.json\n',
            )
            write(
                root / "tests" / "perf" / "sample_perf.cpp",
                '#include "perf_harness.h"\nint main() { wants({"core.sample.load_50k"}); }\n',
            )

            rows, shots, data_inventory, benches = GP.collect_all(root)
            names = {r.test_name for r in rows}
            self.assertEqual(
                names,
                {
                    "SampleSuite.LoadsAssFixtureFromDisk",
                    "SampleSuite.RoundTrip",
                    "WidgetTests::opensDialogWithKeyboard",
                    "editor_workflow",
                },
            )
            by_name = {r.test_name: r for r in rows}
            self.assertEqual(by_name["SampleSuite.LoadsAssFixtureFromDisk"].data, ("tests/fixtures/sample",))
            self.assertEqual(by_name["SampleSuite.RoundTrip"].behaviour, "SampleSuite: round trip (param)")
            self.assertEqual(
                by_name["WidgetTests::opensDialogWithKeyboard"].behaviour,
                "Opens dialog with keyboard (data-driven)",
            )
            self.assertEqual(by_name["editor_workflow"].behaviour, "editor_workflow")

            shot_names = {s.test_name for s in shots}
            self.assertEqual(shot_names, {"WidgetTests::dialogScreenshots", "WidgetTests::screenshots"})
            self.assertEqual(len(benches), 1)
            self.assertEqual(benches[0].workloads, ("core.sample.load_50k",))
            inv_map = {a: users for a, _, users in data_inventory}
            self.assertEqual(inv_map["tests/fixtures/sample"], ("tests/core/sample_tests.cpp",))
            self.assertEqual(inv_map["tests/perf/reference-hosts.json"], ("tests/perf/sample_perf.cpp",))

    def test_rerun_preserves_mappings_and_check_and_gate_modes(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            out = root / "docs" / "rewrite" / "parity.md"
            write(
                root / "tests" / "core" / "a_tests.cpp",
                "TEST(Alpha, ParsesOneLine) {}\nTEST(Alpha, RejectsBrokenLine) {}\n",
            )
            write(
                root / "tests" / "ui" / "b_tests.cpp",
                """
class BTests : public QObject {
private slots:
    void bScreenshots() {
        const QString out = qEnvironmentVariable("HIKARI_SURFACE_SHOT_DIR");
        if (out.isEmpty()) QSKIP("no shot dir");
    }
};
QTEST_MAIN(BTests)
""",
            )

            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--write"]), 0)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--check"]), 0)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--gate"]), 1)

            text = out.read_text(encoding="utf-8")
            text = text.replace(
                "| `Alpha.ParsesOneLine` | Alpha: parses one line | `tests/core/a_tests.cpp:1` |  |  |",
                "| `Alpha.ParsesOneLine` | Alpha: parses one line | `tests/core/a_tests.cpp:1` |  | `hikari_ass::parse::one_line` |",
            )
            text = text.replace(
                "| `Alpha.RejectsBrokenLine` | Alpha: rejects broken line | `tests/core/a_tests.cpp:2` |  |  |",
                "| `Alpha.RejectsBrokenLine` | Alpha: rejects broken line | `tests/core/a_tests.cpp:2` |  | DROP (Q1111: example) |",
            )
            text = text.replace(
                "| `BTests::bScreenshots` | `tests/ui/b_tests.cpp:4` | `HIKARI_SURFACE_SHOT_DIR` |  |",
                "| `BTests::bScreenshots` | `tests/ui/b_tests.cpp:4` | `HIKARI_SURFACE_SHOT_DIR` | recaptured |",
            )
            out.write_text(text, encoding="utf-8")

            write(
                root / "tests" / "core" / "a_tests.cpp",
                "\n\nTEST(Alpha, ParsesOneLine) {}\nTEST(Alpha, RejectsBrokenLine) {}\n",
            )
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--check"]), 1)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--write"]), 0)
            updated = out.read_text(encoding="utf-8")
            self.assertIn("`tests/core/a_tests.cpp:3` |  | `hikari_ass::parse::one_line` |", updated)
            self.assertIn("`tests/core/a_tests.cpp:4` |  | DROP (Q1111: example) |", updated)
            self.assertIn("| `BTests::bScreenshots` | `tests/ui/b_tests.cpp:4` | `HIKARI_SURFACE_SHOT_DIR` | recaptured |", updated)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--check"]), 0)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--gate"]), 0)

    def test_sync_rust_discovers_parity_tags_and_rejects_errors(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            out = root / "docs" / "rewrite" / "parity.md"
            write(
                root / "tests" / "core" / "a_tests.cpp",
                "TEST(Alpha, One) {}\nTEST(Alpha, Two) {}\nTEST(Alpha, Three) {}\n",
            )
            write(
                root / "src" / "alpha" / "Cargo.toml",
                '[package]\nname = "hikari-alpha"\nversion = "0.1.0"\nedition = "2024"\n',
            )
            write(
                root / "src" / "alpha" / "src" / "parser.rs",
                """
#[cfg(test)]
mod tests {
    // parity: Alpha.One
    // parity: Alpha.Two
    #[test]
    fn handles_one_and_two() {}
}
""",
            )
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--write", "--sync-rust"]), 0)
            text = out.read_text(encoding="utf-8")
            self.assertIn("`Alpha.One` | Alpha.One | `tests/core/a_tests.cpp:1` |  | `hikari-alpha::parser::tests::handles_one_and_two` |", text)
            self.assertIn("`Alpha.Two` | Alpha.Two | `tests/core/a_tests.cpp:2` |  | `hikari-alpha::parser::tests::handles_one_and_two` |", text)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--check", "--sync-rust"]), 0)

            write(
                root / "src" / "alpha" / "src" / "bad.rs",
                "// parity: Alpha.DoesNotExist\n#[test]\nfn bad() {}\n",
            )
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--check", "--sync-rust"]), 1)
            (root / "src" / "alpha" / "src" / "bad.rs").unlink()

            dropped = text.replace(
                "| `Alpha.One` | Alpha.One | `tests/core/a_tests.cpp:1` |  | `hikari-alpha::parser::tests::handles_one_and_two` |",
                "| `Alpha.One` | Alpha.One | `tests/core/a_tests.cpp:1` |  | DROP (owner approved) |",
            )
            out.write_text(dropped, encoding="utf-8")
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--check", "--sync-rust"]), 1)

    def test_checked_in_parity_checklist_matches_tests(self) -> None:
        cmd = [sys.executable, "-B", str(SCRIPT), "--check"]
        if not (TREE / "tests" / "core").is_dir():
            tag = subprocess.run(
                ["git", "-C", str(TREE), "rev-parse", "--verify", "qt-final"],
                capture_output=True,
                text=True,
            )
            if tag.returncode != 0:
                return
            cmd = [sys.executable, "-B", str(SCRIPT), "--git-ref", "qt-final", "--check", "--sync-rust"]
        run = subprocess.run(cmd, capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)


if __name__ == "__main__":
    unittest.main()
