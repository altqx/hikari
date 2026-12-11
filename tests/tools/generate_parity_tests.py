#!/usr/bin/env python3
"""Tests for tools/rewrite/generate_parity.py (#1869).

  python3 -B tests/tools/generate_parity_tests.py
"""
from __future__ import annotations

import importlib.util
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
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

    def test_check_tags_rules_and_stale_parity_md(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            out = root / "docs" / "rewrite" / "parity.md"
            write(
                root / "tests" / "core" / "a_tests.cpp",
                "TEST(Alpha, One) {}\nTEST(Alpha, Two) {}\nTEST(Alpha, Three) {}\n",
            )
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--write"]), 0)

            write(
                root / "src" / "alpha" / "Cargo.toml",
                '[package]\nname = "hikari-alpha"\nversion = "0.1.0"\nedition = "2024"\n',
            )
            write(
                root / "src" / "alpha" / "src" / "lib.rs",
                """
#[cfg(test)]
mod tests {
    // parity: Alpha.One
    #[cfg(unix)] #[test]
    fn one_a() {}

    // parity: Alpha.One
    #[test]
    fn one_b() {}
}
""",
            )
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = GP.main(["--root", str(root), "--output", str(out), "--check-tags"])
            self.assertEqual(rc, 0, buf.getvalue())
            self.assertIn("1 rows across 1 crates, 2 tests", buf.getvalue())

            write(
                root / "src" / "beta" / "Cargo.toml",
                '[package]\nname = "hikari-beta"\nversion = "0.1.0"\nedition = "2024"\n',
            )
            write(
                root / "src" / "beta" / "src" / "lib.rs",
                "// parity: tests/core/a_tests.cpp#Alpha.One\n#[test]\nfn dup() {}\n",
            )
            err = io.StringIO()
            with redirect_stderr(err):
                rc = GP.main(["--root", str(root), "--output", str(out), "--check-tags"])
            self.assertEqual(rc, 1)
            self.assertIn("cross-crate double-claim", err.getvalue())
            (root / "src" / "beta" / "src" / "lib.rs").unlink()

            write(
                root / "src" / "beta" / "src" / "lib.rs",
                "// parity: Alpha.Two\n#[test]\n#[ignore = \"later\"]\nfn ignored_test() {}\n",
            )
            err = io.StringIO()
            with redirect_stderr(err):
                rc = GP.main(["--root", str(root), "--output", str(out), "--check-tags"])
            self.assertEqual(rc, 1)
            self.assertIn("#[ignore]", err.getvalue())

            write(
                root / "src" / "beta" / "src" / "lib.rs",
                "// parity: Alpha.Two\n#[cfg(target_os = \"macos\")]\n#[test]\nfn mac_only() {}\n",
            )
            err = io.StringIO()
            with redirect_stderr(err):
                rc = GP.main(["--root", str(root), "--output", str(out), "--check-tags"])
            self.assertEqual(rc, 1)
            self.assertIn("neither Linux nor Windows", err.getvalue())

            write(
                root / "src" / "beta" / "src" / "lib.rs",
                "// parity: Alpha.Two\n#[cfg(all(unix, windows))]\n#[test]\nfn impossible() {}\n",
            )
            err = io.StringIO()
            with redirect_stderr(err):
                rc = GP.main(["--root", str(root), "--output", str(out), "--check-tags"])
            self.assertEqual(rc, 1)
            self.assertIn("neither Linux nor Windows", err.getvalue())

    def test_parity_drops_toml_persists_and_blocks_tags(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            out = root / "docs" / "rewrite" / "parity.md"
            drops = root / "docs" / "rewrite" / "parity-drops.toml"
            write(
                root / "tests" / "core" / "a_tests.cpp",
                "TEST(Alpha, One) {}\nTEST(Alpha, Two) {}\nTEST(Alpha, Three) {}\n",
            )
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--write"]), 0)

            write(
                root / "src" / "alpha" / "Cargo.toml",
                '[package]\nname = "hikari-alpha"\nversion = "0.1.0"\nedition = "2024"\n',
            )
            write(
                root / "src" / "alpha" / "src" / "lib.rs",
                "// parity: Alpha.One\n#[test]\nfn one() {}\n",
            )
            write(
                drops,
                '[[drop]]\ndecision = "Q1153"\nreason = "backend removed"\nids = ["Alpha.Two"]\n\n'
                '[[drop]]\ndecision = "Q1154"\nreason = "legacy removed"\nid = "Alpha.Three"\n',
            )
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--check-tags"]), 0)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--write", "--sync-rust"]), 0)
            text = out.read_text(encoding="utf-8")
            self.assertIn("| `Alpha.Two` | Alpha.Two | `tests/core/a_tests.cpp:2` |  | DROP (Q1153: backend removed) |", text)
            self.assertIn("| `Alpha.Three` | Alpha.Three | `tests/core/a_tests.cpp:3` |  | DROP (Q1154: legacy removed) |", text)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--check", "--sync-rust"]), 0)
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--gate"]), 0)

            write(
                root / "src" / "alpha" / "src" / "lib.rs",
                "// parity: Alpha.One\n#[test]\nfn one() {}\n// parity: Alpha.Two\n#[test]\nfn two() {}\n",
            )
            err = io.StringIO()
            with redirect_stderr(err):
                rc = GP.main(["--root", str(root), "--output", str(out), "--check-tags"])
            self.assertEqual(rc, 1)
            self.assertIn("parity conflict for `Alpha.Two`", err.getvalue())

            write(
                root / "src" / "alpha" / "src" / "lib.rs",
                "// parity: Alpha.One\n#[test]\nfn one() {}\n",
            )
            write(drops, '[[drop]]\ndecision = "Q1153"\nreason = "bad"\nid = "Alpha.Nope"\n')
            err = io.StringIO()
            with redirect_stderr(err):
                rc = GP.main(["--root", str(root), "--output", str(out), "--check-tags"])
            self.assertEqual(rc, 1)
            self.assertIn("unknown parity test ID `Alpha.Nope`", err.getvalue())

            write(
                drops,
                '[[drop]]\ndecision = "Q1153"\nreason = "dup"\nids = ["Alpha.Two", "Alpha.Two"]\n',
            )
            err = io.StringIO()
            with redirect_stderr(err):
                rc = GP.main(["--root", str(root), "--output", str(out), "--check-tags"])
            self.assertEqual(rc, 1)
            self.assertIn("duplicate DROP entry", err.getvalue())

    def test_verify_nextest_linux_and_windows_os_coverage(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            out = root / "docs" / "rewrite" / "parity.md"
            write(
                root / "tests" / "core" / "a_tests.cpp",
                (
                    "TEST(Alpha, Common) {}\n"
                    "TEST(Alpha, PosixOnly) {}\n"
                    "TEST(Alpha, WinOnly) {}\n"
                    "TEST(Alpha, WinExtMod) {}\n"
                    "TEST(Alpha, BogusCfg) {}\n"
                ),
            )
            self.assertEqual(GP.main(["--root", str(root), "--output", str(out), "--write"]), 0)

            write(
                root / "src" / "alpha" / "Cargo.toml",
                '[package]\nname = "hikari-alpha"\nversion = "0.1.0"\nedition = "2024"\n',
            )
            write(
                root / "src" / "alpha" / "src" / "lib.rs",
                """
#[cfg(windows)]
mod win_ext;

#[cfg(test)]
mod tests {
    // parity: Alpha.Common
    #[test]
    fn common_test() {}
}
""",
            )
            write(
                root / "src" / "alpha" / "src" / "win_ext.rs",
                """
#[cfg(test)]
mod tests {
    // parity: Alpha.WinExtMod
    #[test]
    fn win_ext_test() {}
}
""",
            )
            write(
                root / "src" / "alpha" / "tests" / "os_checks.rs",
                """
// parity: Alpha.PosixOnly
#[cfg(unix)]
#[test]
fn posix_test() {}

// parity: Alpha.WinOnly
#[cfg(target_os = "windows")]
#[test]
fn win_test() {}
""",
            )

            linux_json = root / "nextest-linux.json"
            linux_json.write_text(
                json.dumps(
                    {
                        "rust-suites": {
                            "hikari-alpha": {
                                "package-name": "hikari-alpha",
                                "binary-name": "hikari-alpha",
                                "kind": "lib",
                                "testcases": {
                                    "tests::common_test": {
                                        "ignored": False,
                                        "filter-match": {"status": "matches"},
                                    }
                                },
                            },
                            "hikari-alpha::os_checks": {
                                "package-name": "hikari-alpha",
                                "binary-name": "os_checks",
                                "kind": "test",
                                "testcases": {
                                    "posix_test": {
                                        "ignored": False,
                                        "filter-match": {"status": "matches"},
                                    }
                                },
                            },
                        }
                    }
                ),
                encoding="utf-8",
            )
            win_json = root / "nextest-win.json"
            win_json.write_text(
                "\ufeff"
                + json.dumps(
                    {
                        "rust-suites": {
                            "hikari-alpha": {
                                "package-name": "hikari-alpha",
                                "binary-name": "hikari-alpha",
                                "kind": "lib",
                                "testcases": {
                                    "tests::common_test": {"ignored": False},
                                    "win_ext::tests::win_ext_test": {"ignored": False},
                                },
                            },
                            "hikari-alpha::os_checks": {
                                "package-name": "hikari-alpha",
                                "binary-name": "os_checks",
                                "kind": "test",
                                "testcases": {
                                    "win_test": {"ignored": False},
                                },
                            },
                        }
                    }
                ),
                encoding="utf-8",
            )

            self.assertEqual(
                GP.main(
                    [
                        "--root", str(root),
                        "--output", str(out),
                        "--check-tags",
                        "--verify-nextest", str(linux_json),
                        "--target-os", "linux",
                    ]
                ),
                0,
            )
            self.assertEqual(
                GP.main(
                    [
                        "--root", str(root),
                        "--output", str(out),
                        "--check-tags",
                        "--verify-nextest", str(win_json),
                        "--target-os", "windows",
                    ]
                ),
                0,
            )

            win_missing = root / "nextest-win-missing.json"
            win_missing.write_text(
                json.dumps(
                    {
                        "rust-suites": {
                            "hikari-alpha": {
                                "package-name": "hikari-alpha",
                                "binary-name": "hikari-alpha",
                                "kind": "lib",
                                "testcases": {
                                    "tests::common_test": {"ignored": False},
                                    "win_ext::tests::win_ext_test": {"ignored": False},
                                },
                            }
                        }
                    }
                ),
                encoding="utf-8",
            )
            err = io.StringIO()
            with redirect_stderr(err):
                rc = GP.main(
                    [
                        "--root", str(root),
                        "--output", str(out),
                        "--check-tags",
                        "--verify-nextest", str(win_missing),
                        "--target-os", "windows",
                    ]
                )
            self.assertEqual(rc, 1)
            self.assertIn("hikari-alpha::os_checks::win_test", err.getvalue())

            write(
                root / "src" / "alpha" / "tests" / "bogus.rs",
                '// parity: Alpha.BogusCfg\n#[cfg(feature = "bogus")]\n#[test]\nfn bogus() {}\n',
            )
            for target_os, json_path in (("linux", linux_json), ("windows", win_json)):
                err = io.StringIO()
                with redirect_stderr(err):
                    rc = GP.main(
                        [
                            "--root", str(root),
                            "--output", str(out),
                            "--check-tags",
                            "--verify-nextest", str(json_path),
                            "--target-os", target_os,
                        ]
                    )
                self.assertEqual(rc, 1)
                self.assertIn("hikari-alpha::bogus::bogus", err.getvalue())

    def test_diff_base_and_sync_parity_main_script(self) -> None:
        sync_script = TREE / "tools" / "rewrite" / "sync-parity-main.sh"
        with tempfile.TemporaryDirectory() as td:
            base = Path(td)
            bare = base / "origin.git"
            repo = base / "repo"
            subprocess.run(["git", "init", "--bare", "-b", "main", str(bare)], check=True, capture_output=True)
            subprocess.run(["git", "clone", str(bare), str(repo)], check=True, capture_output=True)
            git_env = {
                **os.environ,
                "GIT_AUTHOR_NAME": "Test",
                "GIT_AUTHOR_EMAIL": "test@example.com",
                "GIT_COMMITTER_NAME": "Test",
                "GIT_COMMITTER_EMAIL": "test@example.com",
            }
            perf_script = TREE / "tools" / "rewrite" / "generate_perf.py"
            write(repo / "tools" / "rewrite" / "generate_parity.py", SCRIPT.read_text(encoding="utf-8"))
            write(repo / "tools" / "rewrite" / "generate_perf.py", perf_script.read_text(encoding="utf-8"))
            write(
                repo / "tests" / "core" / "a_tests.cpp",
                "TEST(Alpha, One) {}\nTEST(Alpha, Two) {}\n",
            )
            write(repo / "tests" / "perf" / "CMakeLists.txt", "add_executable(hikari_core_perf core_perf.cpp)\n")
            write(
                repo / "tests" / "perf" / "core_perf.cpp",
                'perf::run({"core.ass_load.50k_lines", 5, 200});\n',
            )
            write(repo / "docs" / "fixtures" / "README.md", "# fixtures\n")
            write(
                repo / "src" / "alpha" / "Cargo.toml",
                '[package]\nname = "hikari-alpha"\nversion = "0.1.0"\nedition = "2024"\n',
            )
            write(
                repo / "src" / "alpha" / "src" / "lib.rs",
                "#[cfg(test)]\nmod tests {\n    // parity: Alpha.One\n    #[test]\n    fn one() {}\n}\n",
            )
            subprocess.run(
                [sys.executable, "-B", str(repo / "tools" / "rewrite" / "generate_parity.py"), "--sync-rust", "--write"],
                check=True,
                capture_output=True,
            )
            subprocess.run(
                [sys.executable, "-B", str(repo / "tools" / "rewrite" / "generate_perf.py"), "--write"],
                check=True,
                capture_output=True,
            )
            perf_md = repo / "docs" / "rewrite" / "perf.md"
            perf_md.write_text(
                perf_md.read_text(encoding="utf-8").replace(
                    "| `core.ass_load.50k_lines` | time (p95 µs) | `tests/perf/core_perf.cpp:1` |  | ½ × Qt | ⅓ × Qt |  |  |",
                    "| `core.ass_load.50k_lines` | time (p95 µs) | `tests/perf/core_perf.cpp:1` | 60000.00 µs | ≤ 30000.00 µs | ≤ 20000.00 µs |  |  |",
                ),
                encoding="utf-8",
            )
            subprocess.run(
                [sys.executable, "-B", str(repo / "tools" / "rewrite" / "generate_perf.py"), "--summary", "--write"],
                check=True,
                capture_output=True,
            )
            subprocess.run(["git", "-C", str(repo), "add", "-A"], check=True, env=git_env)
            subprocess.run(["git", "-C", str(repo), "commit", "-m", "initial"], check=True, env=git_env, capture_output=True)
            subprocess.run(["git", "-C", str(repo), "tag", "qt-final"], check=True, env=git_env)
            subprocess.run(["git", "-C", str(repo), "push", "-u", "origin", "main", "--tags"], check=True, env=git_env, capture_output=True)

            (repo / "tests" / "core" / "a_tests.cpp").unlink()
            (repo / "tests" / "perf" / "CMakeLists.txt").unlink()
            (repo / "tests" / "perf" / "core_perf.cpp").unlink()
            report = base / "rust-report.json"
            report.write_text(
                json.dumps({"benchmarks": [{"name": "core.ass_load.50k_lines", "unit": "µs", "p50": 14000.0, "p95": 15000.0}]}),
                encoding="utf-8",
            )
            subprocess.run(
                [
                    sys.executable, "-B",
                    str(repo / "tools" / "rewrite" / "generate_perf.py"),
                    "--git-ref", "qt-final",
                    "--apply-rust", str(report),
                    "--write",
                ],
                cwd=repo,
                check=True,
                capture_output=True,
            )
            write(
                repo / "src" / "alpha" / "src" / "lib.rs",
                (
                    "#[cfg(test)]\nmod tests {\n"
                    "    // parity: Alpha.One\n    #[test]\n    fn one() {}\n"
                    "    // parity: Alpha.Two\n    #[test]\n    fn two() {}\n"
                    "}\n"
                ),
            )
            diff_run = subprocess.run(
                [
                    sys.executable, "-B",
                    str(repo / "tools" / "rewrite" / "generate_parity.py"),
                    "--check-tags",
                    "--diff-base", "origin/main",
                ],
                cwd=repo,
                capture_output=True,
                text=True,
            )
            self.assertEqual(diff_run.returncode, 0, diff_run.stdout + diff_run.stderr)
            self.assertIn("parity: +1 rows (--check-tags --diff-base origin/main)", diff_run.stdout)
            self.assertIn("+ Alpha.Two -> hikari-alpha::tests::two", diff_run.stdout)

            subprocess.run(["git", "-C", str(repo), "add", "-A"], check=True, env=git_env)
            subprocess.run(["git", "-C", str(repo), "commit", "-m", "add Alpha.Two tag"], check=True, env=git_env, capture_output=True)
            subprocess.run(["git", "-C", str(repo), "push", "origin", "main"], check=True, env=git_env, capture_output=True)

            sync_run = subprocess.run(
                ["bash", str(sync_script), "--repo", str(repo), "--remote", "origin"],
                capture_output=True,
                text=True,
                env=git_env,
            )
            self.assertEqual(sync_run.returncode, 0, sync_run.stdout + sync_run.stderr)
            self.assertIn("Sync parity checklist and perf summary: +1 parity rows (1 -> 2), perf.md summary updated", sync_run.stdout)

            subject = subprocess.check_output(
                ["git", "-C", str(bare), "log", "-1", "--format=%s", "main"], text=True
            ).strip()
            self.assertEqual(subject, "Sync parity checklist and perf summary")
            changed = sorted(
                subprocess.check_output(
                    ["git", "-C", str(bare), "diff-tree", "--no-commit-id", "--name-only", "-r", "main"],
                    text=True,
                ).strip().splitlines()
            )
            self.assertEqual(changed, ["docs/rewrite/parity.md", "docs/rewrite/perf.md"])

            sync_again = subprocess.run(
                ["bash", str(sync_script), "--repo", str(repo), "--remote", "origin"],
                capture_output=True,
                text=True,
                env=git_env,
            )
            self.assertEqual(sync_again.returncode, 0, sync_again.stdout + sync_again.stderr)
            self.assertIn("Sync parity checklist: +0 rows (2 total; perf summary unchanged;", sync_again.stdout)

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
            cmd = [sys.executable, "-B", str(SCRIPT), "--git-ref", "qt-final", "--check-tags"]
        run = subprocess.run(cmd, capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)


if __name__ == "__main__":
    unittest.main()
