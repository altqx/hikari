#!/usr/bin/env python3
"""Unit tests for tools/rust/check-fluent-ids.py."""
from __future__ import annotations

import importlib.util
import tempfile
import unittest
from pathlib import Path

MODULE_PATH = Path(__file__).resolve().parent / "check-fluent-ids.py"
SPEC = importlib.util.spec_from_file_location("check_fluent_ids", MODULE_PATH)
assert SPEC and SPEC.loader
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)


class CheckFluentIdsTests(unittest.TestCase):
    def scan(self, source: str) -> tuple[int, set[str], set[str]]:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            catalog = root / "i18n/locales/en/main-window.ftl"
            catalog.parent.mkdir(parents=True)
            catalog.write_text("main-window-file = &File\nmain-window-save = Save\n", encoding="utf-8")
            code = root / "src/core/src/lib.rs"
            code.parent.mkdir(parents=True)
            code.write_text(source, encoding="utf-8")
            refs, missing, raw = MOD.scan(root)
            return refs, set(missing), set(raw)

    def test_counts_known_references(self) -> None:
        source = '''
fn render(i18n: &I18n) {
    let _a = div().id("save-button").child(i18n.get("main-window-save"));
    let _c = TopMenu::new("file", "main-window-file", vec![]);
    let _d = MenuItem::command("GLOBAL_SAVE", "main-window-save");
}
'''
        self.assertEqual(self.scan(source), (3, set(), set()))

    def test_rejects_unknown_fluent_id(self) -> None:
        source = '''
fn render(i18n: &I18n) {
    let _ = i18n.get("main-window-does-not-exist");
    let _ = i18n.get("missing-in-core");
    let _ = settings.get("not-a-fluent-id");
    let _ = PanelDescriptor::new(PANEL, "panel-missing-title");
}
'''
        self.assertEqual(
            self.scan(source),
            (3, {"main-window-does-not-exist"}, {"missing-in-core", "panel-missing-title"}),
        )


if __name__ == "__main__":
    unittest.main()
