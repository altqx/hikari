#!/usr/bin/env python3
"""Regenerates the menu-bar and shortcut tables in docs/rewrite/ui-command-matrix.md.

Reads qt-final's menu bar (Main.qml and the menu components) and hotkey defaults, the Rust
menu model (src/shell/src/menu_data.rs), hotkey defaults (src/hotkeys/src/data.rs) and
handler registrations, the hand-reviewed verdicts in docs/rewrite/ui-command-matrix-notes.toml
and, when given, a runtime sweep from tools/rewrite/ui_command_sweep.py.

    python3 tools/rewrite/ui_command_matrix.py [--sweep out/ui-sweep/results.jsonl] [--check]
"""

from __future__ import annotations

import argparse
import collections
import dataclasses
import json
import pathlib
import re
import sys
import tomllib

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import ui_matrix_sources as src  # noqa: E402
from ui_command_sweep import UI_WORDS  # noqa: E402

REPO = src.REPO_ROOT
DOC = REPO / "docs/rewrite/ui-command-matrix.md"
NOTES = REPO / "docs/rewrite/ui-command-matrix-notes.toml"
BASELINE_SWEEP = REPO / "docs/rewrite/ui-command-sweep-baseline.jsonl"
BLOCKS = ("summary", "detail")
HAND_TOTALS = {
    "Right-click menus (hand-reviewed, R1-R16)": {"partial": 1, "missing": 244},
    "⋯ menus (hand-reviewed, M1-M13)": {"partial": 2, "unwired": 2, "label-only": 1, "missing": 124},
}


def markers(block: str) -> tuple[str, str]:
    return f"<!-- BEGIN GENERATED {block}: ui_command_matrix.py -->", f"<!-- END GENERATED {block}: ui_command_matrix.py -->"
STATUSES = ("working", "partial", "stub", "unwired", "label-only", "missing")

PANEL_DOCKS = {
    "videoDock": "Video",
    "audioDock": "Audio",
    "gridDock": "Grid",
    "editorDock": "Line editor",
    "originalDock": "Original text",
    "referenceDock": "Reference",
    "timingDock": "Shift times",
    "postprocessorDock": "Timing postprocessor",
    "historyDock": "History",
    "searchDock": "Find",
    "spellDock": "Spellchecker",
    "stylesDock": "Styles",
    "qcNotesDock": "Problems",
    "templateDock": "Template editor",
    "automationDock": "Automation",
    "explorerDock": "Explorer",
    "logDock": "Log",
    "reviewDock": "Review",
    "agentDock": "Agent",
    "nodeGraphDock": "Graph",
    "nodeInspectorDock": "Node",
    "nodeSourcesDock": "Source lines",
}


def norm(label: str) -> str:
    label = src.clean_label(label).lower().replace("…", "").replace("...", "")
    return re.sub(r"[^\w%]+", " ", label).strip()


@dataclasses.dataclass
class Verdict:
    status: str
    evidence: str
    runtime: str = ""


class Matrix:
    def __init__(self, sweep_path: pathlib.Path | None):
        self.qt = src.QtMenus()
        self.qt_keys = src.QtHotkeys.load()
        self.ftl = src.load_ftl(REPO / "i18n/locales/en")
        self.rust_menus = src.parse_rust_menu_bar((REPO / "src/shell/src/menu_data.rs").read_text())
        self.rust_symbols, self.rust_defaults = src.load_rust_hotkeys(
            (REPO / "src/hotkeys/src/data.rs").read_text()
        )
        self.qt_id_to_symbol = {i: s for s, i in self.qt_keys.symbol_to_id.items()}
        menu_ids = {r.command for _, _, _, rows in self.rust_menus for r in rows if r.command}
        known = set(self.qt_keys.symbol_to_id) | set(self.rust_symbols) | menu_ids
        self.handlers = src.scan_handlers(REPO / "src", known)
        self.notes = tomllib.loads(NOTES.read_text()) if NOTES.exists() else {}
        self.sweep: dict[str, dict] = {}
        path = sweep_path or (BASELINE_SWEEP if BASELINE_SWEEP.exists() else None)
        self.sweep_source = path
        if path:
            for line in path.read_text().splitlines():
                if line.strip():
                    row = json.loads(line)
                    self.sweep[row["id"]] = row

    def rust_label(self, ftl_id: str) -> str:
        return src.clean_label(self.ftl.get(ftl_id, ftl_id))

    def qt_label_for(self, symbol: str | None) -> str:
        if not symbol or symbol not in self.qt_keys.symbol_to_id:
            return ""
        return self.qt_keys.names.get(self.qt_keys.symbol_to_id[symbol], "")

    def qt_accel(self, symbol: str | None) -> str:
        if not symbol or symbol not in self.qt_keys.symbol_to_id:
            return ""
        hid = self.qt_keys.symbol_to_id[symbol]
        return ", ".join(a for i, _, _, a in self.qt_keys.defaults if i == hid)

    def note(self, key: str) -> dict:
        return self.notes.get("commands", {}).get(key) or self.notes.get("rows", {}).get(key) or {}

    def verdict_for_command(self, cmd: str) -> Verdict:
        note = self.note(cmd)
        site = self.handlers.get(cmd)
        run = self.sweep.get(cmd) or {}
        runtime = run.get("outcome", "")
        if runtime == "ok" and run.get("visible_change") is not None:
            runtime = f"ok, {run['visible_change'] * 100:.2f}% changed"
        if note.get("status"):
            return Verdict(note["status"], note.get("why", ""), runtime)
        where = f"`{site.file}:{site.line}`" if site else ""
        outcome = run.get("outcome")
        if outcome in ("NotFound", "NoHandler") or (site is None and outcome in ("Disabled", None, "")):
            return Verdict("unwired", "no `register_handler`", runtime)
        if outcome == "ok-no-visible-change":
            if site and site.file.startswith(("src/panel-video/", "src/visual-overlay/")):
                return Verdict(
                    "partial",
                    f"{where}; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen",
                    runtime,
                )
            if UI_WORDS.search(cmd):
                return Verdict("stub", f"{where}; answers ok but nothing changes on screen", runtime)
            return Verdict("working", f"{where}; answers ok, no visible effect in the sweep's state", runtime)
        if outcome == "Disabled":
            return Verdict("partial", f"{where}; Disabled with a document open and a line selected", runtime)
        if outcome in ("crashed", "hung", "error"):
            return Verdict("partial", f"{where}; {outcome} in the sweep", runtime)
        if outcome == "Hidden":
            return Verdict("unwired", "Hidden (AI off) and no `register_handler`" if site is None else f"{where}; Hidden (AI off)", runtime)
        suffix = "" if outcome else " (not swept)"
        return Verdict("working", f"{where}{suffix}", runtime)

    def expand_qt_rows(self, rows: list[src.QtRow]) -> list[src.QtRow]:
        out: list[src.QtRow] = []
        sort_keys = re.findall(
            r'label:\s*qsTr\("([^"]+)"\),\s*all:\s*"(\w+)",\s*selected:\s*"(\w+)",\s*help:\s*qsTr\("([^"]+)"\)',
            re.sub(r"\s+", " ", self.qt.main_text),
        )
        for row in rows:
            if row.command in ("<dynamic: modelData.all>", "<dynamic: modelData.selected>"):
                which = 1 if row.command.endswith("all>") else 2
                for key in sort_keys:
                    out.append(dataclasses.replace(row, label=key[0], command=key[which], help=key[3], kind="item"))
                continue
            groups = re.match(r"\(one row per root\.panelMenuGroups\[(\d)\]\)", row.label)
            if groups:
                decl = re.search(r"panelMenuGroups: \[(.*?)\]\.map", re.sub(r"\s+", " ", self.qt.main_text))
                group = re.findall(r"\[([^\]]*)\]", decl.group(1))[int(groups.group(1))]
                for dock in [d.strip() for d in group.split(",")]:
                    name = PANEL_DOCKS.get(dock, dock)
                    out.append(dataclasses.replace(row, label=name, kind="submenu", trigger=""))
                    for verb, call in (("Show", "root.showPanel"), ("Float", "root.setPanelFloating"), ("Close", "root.closePanel")):
                        out.append(
                            dataclasses.replace(
                                row, path=row.path + [name], label=verb, kind="item", trigger=f"{call}({dock})", line=5114
                            )
                        )
                continue
            if row.kind == "item" and row.command and not row.label:
                row.label = self.qt_label_for(row.command)
            out.append(row)
        return out

    def build_menus(self):
        result = []
        rust_by_title = {norm(self.rust_label(f)): (mid, f, line, rows) for mid, f, line, rows in self.rust_menus}
        for title, qt_line, qt_rows in self.qt.top_menus():
            qt_rows = self.expand_qt_rows(qt_rows)
            rust = rust_by_title.get(norm(title))
            rust_rows = rust[3] if rust else []
            used: set[int] = set()
            by_cmd = {r.command: i for i, r in enumerate(rust_rows) if r.kind == "command"}
            by_path = collections.defaultdict(list)
            for i, r in enumerate(rust_rows):
                key = tuple(norm(self.rust_label(p)) for p in r.path) + (norm(self.rust_label(r.ftl)),)
                by_path[key].append(i)
            lines = []
            for row in qt_rows:
                if row.kind == "item" and row.label == "None" and not row.command:
                    row.kind = "placeholder"
                match = None
                if row.command and row.command in by_cmd and by_cmd[row.command] not in used:
                    match = by_cmd[row.command]
                else:
                    key = tuple(norm(p) for p in row.path[1:]) + (norm(row.label),)
                    for i in by_path.get(key, []):
                        if i not in used:
                            match = i
                            break
                if match is not None:
                    used.add(match)
                lines.append((row, rust_rows[match] if match is not None else None))
            extras = [r for i, r in enumerate(rust_rows) if i not in used]
            result.append((title, qt_line, rust, lines, extras))
        return result

    def row_verdict(self, row: src.QtRow, rust: src.RustMenuRow | None) -> Verdict:
        path_key = " ▸ ".join(row.path + [row.label])
        note = self.note(path_key)
        if note.get("status"):
            return Verdict(note["status"], note.get("why", ""))
        if rust is None:
            return Verdict("missing", "no Rust row")
        if rust.kind == "label-only":
            return Verdict("label-only", "`MenuItem::label_only`")
        if rust.kind == "submenu":
            return Verdict("present", "submenu")
        return self.verdict_for_command(rust.command)


def tidy_trigger(text: str) -> str:
    text = re.sub(r"^\[[^\]]*\]\s*", "", text or "")
    text = re.sub(r"checked = Qt\.binding\(\(\) => [^)]*\)\s*", "", text)
    text = re.sub(r"if \(!root\.(?:hotkey|grid)Gesture\([^)]*\)\)\s*", "", text)
    text = re.sub(r"\{\s*if \(root\.hotkeyGesture\([^)]*\)\)\s*return\s*", "", text)
    return text.strip(" {}")


def cell(text: str) -> str:
    return (text or "").replace("|", "\\|").replace("\n", " ")


def render(m: Matrix) -> dict[str, str]:
    menus = m.build_menus()
    out: list[str] = []
    totals = collections.Counter()
    summary_rows = []
    sections = []
    for title, qt_line, rust, lines, extras in menus:
        counts = collections.Counter()
        body = [
            f"### {title}",
            "",
            f"Qt: `Main.qml:{qt_line}`. Rust: "
            + (f"`src/shell/src/menu_data.rs:{rust[2]}` (`{rust[0]}`)" if rust else "no top-level menu"),
            "",
            "| Qt row | Shortcut | What Qt does | Rust command | Status | Evidence | Runtime |",
            "|---|---|---|---|---|---|---|",
        ]
        for row, rrow in lines:
            if row.kind == "placeholder":
                continue
            label = " ▸ ".join(row.path[1:] + [row.label]) if row.path[1:] else row.label
            if row.kind == "submenu":
                label += " ▸"
            v = m.row_verdict(row, rrow)
            if row.kind != "submenu" or v.status == "missing":
                counts[v.status] += 1
            qt_does = row.help or f"`{tidy_trigger(row.trigger)}`" if (row.help or row.trigger) else ""
            where = f"{row.file}:{row.line}"
            cmd = rrow.command if rrow and rrow.command else (row.command or "")
            if rrow and rrow.kind == "submenu":
                cmd = f"submenu `{rrow.command}`"
            elif cmd:
                cmd = f"`{cmd}`"
            body.append(
                f"| {cell(label)} | {cell(m.qt_accel(row.command))} | {cell(qt_does)} ([{where}]) | {cell(cmd)} | "
                f"**{v.status}** | {cell(v.evidence)} | {cell(v.runtime)} |"
            )
        if extras:
            body += ["", "Rust-only rows (no qt-final counterpart at that place):", ""]
            for r in extras:
                path = " ▸ ".join(m.rust_label(p) for p in r.path[1:] + [r.ftl])
                extra = f"`{r.command}`" if r.command else r.kind
                body.append(f"- {path} — {extra} (`menu_data.rs:{r.line}`)")
        body.append("")
        sections.append("\n".join(body))
        totals.update(counts)
        summary_rows.append((title, counts))
    shortcuts, shortcut_counts = render_shortcuts(m)
    summary = ["| Area | " + " | ".join(STATUSES) + " | rows |", "|---" * (len(STATUSES) + 2) + "|"]
    grand = collections.Counter()
    for title, counts in summary_rows + [("**Menu bar**", totals), ("**Default shortcuts**", shortcut_counts)] + [
        (f"**{k}**", collections.Counter(v)) for k, v in HAND_TOTALS.items()
    ]:
        if not title.startswith("**"):
            title = f"Menu bar ▸ {title}"
        else:
            grand.update(counts)
        summary.append(f"| {title} | " + " | ".join(str(counts.get(s, 0)) for s in STATUSES) + f" | {sum(counts.values())} |")
    summary.append("| **All rows** | " + " | ".join(f"**{grand.get(s, 0)}**" for s in STATUSES) + f" | **{sum(grand.values())}** |")
    out.append(
        "Sweep source: "
        + (f"`{m.sweep_source.relative_to(REPO) if m.sweep_source.is_relative_to(REPO) else m.sweep_source}`" if m.sweep_source else "none")
        + ". Submenu headers are not counted unless the whole submenu is missing."
    )
    out.append("")
    out.append("## Menu bar, row by row")
    out.append("")
    out += sections
    out.append(shortcuts)
    return {"summary": "\n".join(summary) + "\n", "detail": "\n".join(out)}


def render_shortcuts(m: Matrix) -> tuple[str, collections.Counter]:
    menu_cmds = {r.command for _, _, _, rows in m.rust_menus for r in rows if r.command}
    rust_defaults = {(i, w): a for i, w, _, a in m.rust_defaults}
    window_map = {"Global": "Global", "Grid": "Grid", "Editor": "Editor", "Video": "Video", "Audio": "Audio", "NodeGraph": "NodeGraph"}
    lines = [
        "## Default shortcuts",
        "",
        "Every row of qt-final `kMainDefaults` and `kAudioDefaults` (`src/application/hotkeys.cpp`) against Rust "
        "`MAIN_DEFAULTS`/`AUDIO_DEFAULTS` (`src/hotkeys/src/data.rs`). A shortcut only works when its command has a handler; "
        "the keymap resolves keys per panel scope and dispatches through `CommandRegistry`.",
        "",
        "| Scope | Shortcut | Qt action | Command | Rust default | In menu | Status | Evidence | Runtime |",
        "|---|---|---|---|---|---|---|---|---|",
    ]
    counts = collections.Counter()
    for hid, window, name, accel in m.qt_keys.defaults:
        symbol = m.qt_id_to_symbol.get(hid, str(hid))
        rust_window = "NodeGraph" if window == "NodeGraph" else ("Grid" if window == "Grid" else window)
        rust_accel = rust_defaults.get((hid, window_map.get(rust_window, rust_window)))
        if rust_accel is None:
            rust_accel_txt = "**none**"
        elif rust_accel == accel:
            rust_accel_txt = "same"
        else:
            rust_accel_txt = f"**{rust_accel}**"
        v = m.verdict_for_command(symbol)
        if rust_accel is None and v.status == "working":
            v = Verdict("missing", "no Rust default binding", v.runtime)
        counts[v.status] += 1
        lines.append(
            f"| {window} | `{cell(accel)}` | {cell(name)} | `{symbol}` | {rust_accel_txt} | "
            f"{'yes' if symbol in menu_cmds else ''} | **{v.status}** | {cell(v.evidence)} | {cell(v.runtime)} |"
        )
    lines.insert(
        2,
        "Totals: " + ", ".join(f"{s} {counts.get(s, 0)}" for s in STATUSES) + f" (of {sum(counts.values())}).\n",
    )
    return "\n".join(lines) + "\n", counts


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--sweep", type=pathlib.Path, help="results.jsonl from ui_command_sweep.py")
    ap.add_argument("--check", action="store_true", help="exit 1 if the doc is out of date")
    ap.add_argument("--stdout", action="store_true")
    args = ap.parse_args()
    generated = render(Matrix(args.sweep))
    if args.stdout:
        print("\n".join(generated.values()))
        return 0
    new = doc = DOC.read_text()
    for block in BLOCKS:
        begin, end = markers(block)
        head, rest = new.split(begin, 1)
        _, tail = rest.split(end, 1)
        new = f"{head}{begin}\n{generated[block]}\n{end}{tail}"
    if args.check:
        return 0 if new == doc else 1
    DOC.write_text(new)
    print(f"wrote {DOC.relative_to(REPO)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
