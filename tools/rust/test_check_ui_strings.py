#!/usr/bin/env python3
"""Unit tests for tools/rust/check-ui-strings.py (#1963)."""
from __future__ import annotations

import importlib.util
import tempfile
import unittest
from pathlib import Path

MODULE_PATH = Path(__file__).resolve().parent / "check-ui-strings.py"
SPEC = importlib.util.spec_from_file_location("check_ui_strings", MODULE_PATH)
assert SPEC and SPEC.loader
MOD = importlib.util.module_from_spec(SPEC)
import sys
sys.modules[SPEC.name] = MOD
SPEC.loader.exec_module(MOD)


def make_fixture(root: Path, files: dict[str, str]) -> None:
    for rel, content in files.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")


class CheckUiStringsTests(unittest.TestCase):
    def _base_files(self) -> dict[str, str]:
        return {
            "i18n/locales/en/main-window.ftl": "main-window-file = &File\nmain-window-save = Save\n",
            "i18n/ui-strings-allow.tsv": "path\tliteral\treason\n",
            "src/panel/Cargo.toml": '[package]\nname = "hikari-panel"\n[dependencies]\ngpui = "0.3"\n',
        }

    def test_rejects_user_visible_literals_in_display_sinks(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            files = self._base_files()
            files["src/panel/src/lib.rs"] = '''
fn render() {
    let _a = div().child("Save file");
    let _b = SharedString::from("Cancel");
    let _c = div().tooltip("Open panel");
    let _d = div().child(format!("{} lines selected", 3));
    let _e = Spec { title: "Preferences".into(), label: Some("Apply".into()) };
}
'''
            make_fixture(root, files)
            problems, _ = MOD.check_repo(root)
            joined = "\n".join(problems)
            self.assertEqual(len(problems), 6, joined)
            for needle in ("Save file", "Cancel", "Open panel", "{} lines selected", "Preferences", "Apply"):
                self.assertIn(needle, joined)

    def test_allows_ftl_lookups_symbols_ids_and_cfg_test(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            files = self._base_files()
            files["src/panel/src/lib.rs"] = '''
fn render(i18n: &I18n) {
    let _a = div().id("save-button").child(i18n.get("main-window-save"));
    let _id1 = div().id(SharedString::from(format!("panel-row-{}", 1)));
    let _id2 = Button::new(SharedString::from(format!("panel-btn-{}", 1)));
    let _b = div().child("›").child("·").child(format!("{}", 42));
    let _c = TopMenu::new("file", "main-window-file", vec![]);
    let _d = MenuItem::command("GLOBAL_SAVE", "main-window-save");
}

#[cfg(test)]
mod tests {
    #[test]
    fn hardcoded_test_text_is_ignored() {
        let _ = div().child("Only in unit tests");
        let _ = SharedString::from("Test literal");
    }
}
'''
            make_fixture(root, files)
            problems, stats = MOD.check_repo(root)
            self.assertEqual(problems, [])
            self.assertEqual(stats["ftl_refs"], 3)

    def test_rejects_unknown_fluent_id(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            files = self._base_files()
            files["src/panel/src/lib.rs"] = '''
fn render(i18n: &I18n) {
    let _ = i18n.get("main-window-does-not-exist");
    let _ = PanelMeta::new("panel", "panel-missing-title");
}
'''
            make_fixture(root, files)
            problems, _ = MOD.check_repo(root)
            joined = "\n".join(problems)
            self.assertEqual(len(problems), 2, joined)
            self.assertIn("main-window-does-not-exist", joined)
            self.assertIn("panel-missing-title", joined)

    def test_allowlist_accepts_documented_literal_and_rejects_stale_or_reasonless(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            files = self._base_files()
            files["src/panel/src/lib.rs"] = '''
fn render() {
    let _ = div().child(format!("{:.1} ms", 1.2));
}
'''
            files["i18n/ui-strings-allow.tsv"] = (
                "path\tliteral\treason\n"
                "src/panel/src/lib.rs\t{:.1} ms\tdebug timing unit format string\n"
            )
            make_fixture(root, files)
            problems, _ = MOD.check_repo(root)
            self.assertEqual(problems, [])

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            files = self._base_files()
            files["src/panel/src/lib.rs"] = "fn render() {}\n"
            files["i18n/ui-strings-allow.tsv"] = (
                "path\tliteral\treason\n"
                "src/panel/src/lib.rs\tOld label\tno longer in code\n"
                "src/panel/src/lib.rs\tNo reason\t\n"
            )
            make_fixture(root, files)
            problems, _ = MOD.check_repo(root)
            joined = "\n".join(problems)
            self.assertIn("stale allowlist entry", joined)
            self.assertIn("expected 3 non-empty tab-separated columns", joined)

    def test_skips_non_ui_crates_for_literals_but_checks_fluent_ids(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            files = self._base_files()
            files["src/core/Cargo.toml"] = '[package]\nname = "hikari-core"\n[dependencies]\n'
            files["src/core/src/lib.rs"] = '''
fn helper(i18n: &I18n) {
    let _ = Obj { title: "Internal debug title" };
    let _ = i18n.get("missing-in-core");
}
'''
            make_fixture(root, files)
            problems, _ = MOD.check_repo(root)
            self.assertEqual(len(problems), 1, problems)
            self.assertIn("missing-in-core", problems[0])


if __name__ == "__main__":
    unittest.main()
