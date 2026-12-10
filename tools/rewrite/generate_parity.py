#!/usr/bin/env python3
"""Generate and check docs/rewrite/parity.md from today's C++ tests (#1869)."""
from __future__ import annotations

import argparse
import collections
import dataclasses
import difflib
import os
import io
import re
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from pathlib import Path

ACRONYMS = {
    "aac", "acp", "ai", "api", "ass", "bgra", "bom", "bt601", "bt709", "bt2020",
    "cfr", "cjk", "cli", "cpu", "crlf", "csri", "css", "db", "dpi", "dts", "ffms2",
    "ffmpeg", "fps", "ftl", "gpu", "hdr", "hsl", "hsv", "html", "http", "https",
    "i420", "i18n", "id", "ids", "ime", "ipc", "json", "jsonl", "kddw", "lf", "lrc",
    "ltr", "lua", "luajit", "mcp", "mkv", "mp4", "nv12", "os", "osc", "pcm", "pcre2",
    "png", "pr", "pts", "qc", "qml", "qt", "rgb", "rgb24", "rgba", "rtl", "scc",
    "sdr", "sha", "sql", "srt", "srv3", "ssa", "svg", "tls", "toml", "ts", "ttml",
    "txt", "ui", "uia", "uri", "url", "utf8", "utf16", "utf32", "vcs", "vfr", "vtt",
    "wav", "ws", "x11", "xml", "ycbcr", "yuv",
}

GENERIC_SHORT_CASES = {
    "basic", "case", "check", "default", "empty", "error", "errors", "invalid",
    "main", "none", "ok", "parse", "reads", "roundtrip", "scope", "simple",
    "smoke", "test", "valid", "works", "writes",
}

EXCLUDED_TOP_DIRS = {
    "fixtures", "packaging", "references", "runners", "support", "tools",
}

STANDALONE_SMOKE_FILES = [
    ("tests/dependency-load/luajit_load.cpp", "luajit-load"),
    ("tests/dependency-load/main.cpp", "dependency-load"),
    ("tests/modules/startup.cpp", "hikari_app_startup"),
]

DATA_ROOT_KINDS = [
    ("tests/fixtures", "fixture"),
    ("tests/references", "reference"),
    ("tests/api/scripts", "script"),
    ("tests/application/typesetting-graphs", "graph"),
    ("tests/plugins/fixtures", "fixture"),
    ("tests/backends/karaoke-corpus", "corpus"),
    ("tests/backends/karaoke-presets", "fixture"),
    ("tests/backends/lua-fixtures", "fixture"),
    ("tests/backends/macro-corpus", "corpus"),
    ("tests/api/reference-v1.json", "golden"),
    ("tests/perf/reference-hosts.json", "golden"),
    ("docs/fixtures", "fixture"),
]


@dataclasses.dataclass(frozen=True)
class TestRow:
    area: str
    test_name: str
    behaviour: str
    source_file: str
    line: int
    data: tuple[str, ...]
    kind: str


@dataclasses.dataclass(frozen=True)
class ScreenshotRow:
    test_name: str
    source_file: str
    line: int
    env_var: str


@dataclasses.dataclass(frozen=True)
class PerfBenchRow:
    target: str
    source_file: str
    workloads: tuple[str, ...]
    data: tuple[str, ...]


_CPP_TOKEN_RE = re.compile(
    r"//[^\n]*"
    r"|/\*[\s\S]*?\*/"
    r'|R"([^\s()\\]{0,16})\([\s\S]*?\)\1"'
    r'|"(?:\\.|[^"\\])*"'
    r"|\b\d[0-9a-zA-Z_']*"
    r"|'(?:\\.|[^'\\])*'"
)


def strip_cpp_noise(src: str) -> str:
    """Replace C++ comments and string/char literals with spaces while keeping newlines."""
    def _blank(m: re.Match[str]) -> str:
        s = m.group(0)
        if s[0].isdigit():
            return s
        return "\n" * s.count("\n") if "\n" in s else " " * len(s)

    return _CPP_TOKEN_RE.sub(_blank, src)


def split_identifier(ident: str) -> list[str]:
    raw_tokens: list[str] = []
    for chunk in ident.split("_"):
        if not chunk:
            continue
        for part in re.findall(r"[A-Z]+(?=[A-Z][a-z]|\d|$)|[A-Z]?[a-z]+|\d+", chunk):
            raw_tokens.append(part)
    tokens: list[str] = []
    i = 0
    while i < len(raw_tokens):
        if i + 2 < len(raw_tokens) and (raw_tokens[i] + raw_tokens[i + 1] + raw_tokens[i + 2]).lower() in ACRONYMS:
            tokens.append(raw_tokens[i] + raw_tokens[i + 1] + raw_tokens[i + 2])
            i += 3
            continue
        if i + 1 < len(raw_tokens) and (raw_tokens[i] + raw_tokens[i + 1]).lower() in ACRONYMS:
            tokens.append(raw_tokens[i] + raw_tokens[i + 1])
            i += 2
            continue
        tokens.append(raw_tokens[i])
        i += 1
    return tokens


def format_tokens(tokens: list[str], capitalize_first: bool = True) -> str:
    words: list[str] = []
    for idx, tok in enumerate(tokens):
        low = tok.lower()
        if low in ACRONYMS:
            words.append(low.upper())
        elif tok.isdigit():
            words.append(tok)
        elif idx == 0 and capitalize_first:
            words.append(low.capitalize())
        else:
            words.append(low)
    return " ".join(words)


def describe_gtest(suite: str, case: str, is_param: bool) -> str:
    suffix = " (param)" if is_param else ""
    tokens = split_identifier(case)
    alpha_tokens = [t for t in tokens if any(ch.isalpha() for ch in t)]
    if len(alpha_tokens) < 2:
        suite_tokens = split_identifier(suite)
        if len(alpha_tokens) == 1 and alpha_tokens[0].lower() in GENERIC_SHORT_CASES:
            return f"{suite}.{case}{suffix}"
        if len(suite_tokens) >= 2 and len(alpha_tokens) == 1:
            return f"{suite}: {format_tokens(tokens, capitalize_first=False)}{suffix}"
        return f"{suite}.{case}{suffix}"
    if len(alpha_tokens) == 2 and all(t.lower() in GENERIC_SHORT_CASES for t in alpha_tokens):
        return f"{suite}.{case}{suffix}"
    if len(tokens) <= 3:
        return f"{suite}: {format_tokens(tokens, capitalize_first=False)}{suffix}"
    return f"{format_tokens(tokens, capitalize_first=True)}{suffix}"


def describe_qttest(slot: str, is_data_driven: bool) -> str:
    suffix = " (data-driven)" if is_data_driven else ""
    tokens = split_identifier(slot)
    alpha_tokens = [t for t in tokens if any(ch.isalpha() for ch in t)]
    if len(alpha_tokens) < 2:
        return f"{slot}{suffix}"
    return f"{format_tokens(tokens, capitalize_first=True)}{suffix}"


def classify_area(rel_path: str, is_spix: bool = False) -> str:
    parts = Path(rel_path).parts
    top = parts[1] if len(parts) > 1 else ""
    stem = Path(rel_path).stem

    if top == "core":
        return "Core"
    if top == "backends":
        return "Backends"
    if top == "api":
        return "API"
    if top == "plugins":
        return "Plugins"
    if top in ("themes", "i18n", "regex", "minisign"):
        return "Themes, i18n, Regex & Minisign"
    if top in ("perf", "rust", "dependency-load", "modules"):
        return "Perf Harness, Rust Bridge & Smoke"

    if top == "application":
        if stem.startswith(("grid_", "fold_groups", "jump_target", "search_suggestions")):
            return "Application — Grid"
        if stem.startswith(("audio_", "karaoke_", "kanji_timer", "furigana", "lyrics_insert", "vocal_onsets", "template_preview")):
            return "Application — Audio & Karaoke"
        if stem.startswith(("video_", "visual_", "playback_pipeline", "seek_throttle", "position_commands", "gradient",
                            "shape_kernel", "frame_bake", "layer_builders", "motion_data", "perspective_tracking")):
            return "Application — Video & Visual Tools"
        if stem.startswith(("node_", "automation_", "compile_cache", "dependency_control", "macro_", "generated_runs",
                            "project_automation")):
            return "Application — Node Effects & Automation"
        if stem.startswith(("font_", "style_manager", "spell_checker")):
            return "Application — Fonts, Styles & Spelling"
        if stem.startswith(("workspace", "project", "explorer", "session_file", "recent_files", "recovery_store",
                            "legacy_", "associated_files", "write_coordinator", "export_steps", "matroska",
                            "settings", "setting_link", "options_dialog", "dialog_memory", "hotkeys", "side_bars",
                            "tiers", "getting_started", "whats_new", "update_", "ai_")):
            return "Application — Workspace, Settings, AI & App"
        return "Application — Document, Editing & Timing"

    if top == "ui":
        if is_spix:
            return "UI — Spix Workflows"
        if stem.startswith(("docking_", "side_bars_", "workspace_layout", "saved_layouts", "file_layouts",
                            "tab_layouts", "layout_migration", "file_session_popups", "karaoke_preset",
                            "translation_preset", "typesetting_preset", "preset_tiers")):
            return "UI — Docking, Layouts & Side Bars"
        if stem.startswith(("line_", "tag_", "colour_picker", "font_", "spelling_ui", "grammar_ui",
                            "problems_ui", "karaoke_report", "playing_frame", "split_render",
                            "export_dialog", "docs_export")):
            return "UI — Grid, Editor, Fonts & Spelling"
        if stem.startswith("node_"):
            return "UI — Node Effects"
        if stem.startswith(("automation_", "template_editor", "plugin_", "program_plugin",
                            "language_servers", "api_host")):
            return "UI — Automation & Plugins"
        if stem.startswith(("settings_", "theme", "contrast_", "icon_", "language_tests")):
            return "UI — Settings, Themes & Accessibility"
        if stem.startswith(("agent_panel", "ai_", "inline_ai", "cited_answer", "model_picker",
                            "update_", "crash_report", "analytics", "discord_presence")):
            return "UI — AI, Updates, Crash & Presence"
        return "UI — Shell, Chrome & Windows"

    return "Other"


AREA_ORDER = [
    "Core",
    "Application — Document, Editing & Timing",
    "Application — Grid",
    "Application — Audio & Karaoke",
    "Application — Video & Visual Tools",
    "Application — Node Effects & Automation",
    "Application — Fonts, Styles & Spelling",
    "Application — Workspace, Settings, AI & App",
    "Backends",
    "API",
    "Plugins",
    "Themes, i18n, Regex & Minisign",
    "UI — Shell, Chrome & Windows",
    "UI — Docking, Layouts & Side Bars",
    "UI — Grid, Editor, Fonts & Spelling",
    "UI — Node Effects",
    "UI — Automation & Plugins",
    "UI — Settings, Themes & Accessibility",
    "UI — AI, Updates, Crash & Presence",
    "UI — Spix Workflows",
    "Perf Harness, Rust Bridge & Smoke",
]


def normalize_data_path(raw: str, cmake_dir: Path, repo_root: Path) -> str | None:
    path = raw.replace("${PROJECT_SOURCE_DIR}", str(repo_root))
    path = path.replace("${CMAKE_SOURCE_DIR}", str(repo_root))
    path = path.replace("${CMAKE_CURRENT_SOURCE_DIR}", str(cmake_dir))
    if "${" in path or "$<" in path:
        return None
    try:
        rel = Path(path).resolve().relative_to(repo_root.resolve()).as_posix()
    except ValueError:
        return None
    prefixes = (
        "tests/fixtures",
        "tests/references",
        "tests/api/scripts",
        "tests/api/reference-v1.json",
        "tests/application/typesetting-graphs",
        "tests/plugins/fixtures",
        "tests/backends/karaoke-corpus",
        "tests/backends/karaoke-presets",
        "tests/backends/lua-fixtures",
        "tests/backends/macro-corpus",
        "tests/perf/reference-hosts.json",
        "docs/fixtures",
        "Automation/automation",
    )
    if any(rel == p or rel.startswith(p + "/") for p in prefixes):
        return rel
    return None


def parse_cmake_data_macros(repo_root: Path) -> dict[str, str]:
    macros: dict[str, str] = {}
    for cmake_file in sorted((repo_root / "tests").rglob("CMakeLists.txt")):
        txt = cmake_file.read_text(encoding="utf-8", errors="replace")
        for m in re.finditer(r'(HIKARI_[A-Z0-9_]+)\s*=\s*"([^"]+)"', txt):
            norm = normalize_data_path(m.group(2), cmake_file.parent, repo_root)
            if norm:
                macros[m.group(1)] = norm
    return macros


def short_data_label(rel_asset: str) -> str:
    for prefix in ("tests/fixtures/", "tests/references/", "tests/api/", "tests/application/",
                   "tests/plugins/fixtures/", "tests/backends/", "tests/perf/", "docs/fixtures/"):
        if rel_asset.startswith(prefix):
            return rel_asset[len(prefix):]
    return rel_asset


_DATA_LITERAL_RE = re.compile(
    r"(?:tests/(?:fixtures|references|api/scripts|application/typesetting-graphs|plugins/fixtures|"
    r"backends/(?:karaoke-corpus|karaoke-presets|lua-fixtures|macro-corpus))|docs/fixtures)/[A-Za-z0-9_./-]+"
)


def compile_macro_regex(macros: dict[str, str]) -> re.Pattern[str] | None:
    if not macros:
        return None
    return re.compile(r"\b(?:" + "|".join(re.escape(k) for k in sorted(macros, key=len, reverse=True)) + r")\b")


def extract_data_refs(
    text: str, macros: dict[str, str], macro_re: re.Pattern[str] | None = None
) -> tuple[str, ...]:
    found: set[str] = set()
    if macros:
        pat = macro_re if macro_re is not None else compile_macro_regex(macros)
        if pat is not None:
            for m in pat.finditer(text):
                found.add(macros[m.group(0)])
    for m in _DATA_LITERAL_RE.finditer(text):
        found.add(m.group(0).rstrip("/."))
    return tuple(sorted(found))


def slice_function_body(lines: list[str], start_idx: int) -> str:
    depth = 0
    started = False
    end_idx = start_idx
    for idx in range(start_idx, len(lines)):
        for ch in lines[idx]:
            if ch == "{":
                depth += 1
                started = True
            elif ch == "}":
                depth -= 1
        end_idx = idx
        if started and depth <= 0:
            break
    return "\n".join(lines[start_idx : end_idx + 1])


def parse_gtest_file(
    rel_path: str, raw: str, clean: str, macros: dict[str, str], macro_re: re.Pattern[str] | None = None
) -> tuple[list[TestRow], tuple[str, ...]]:
    rows: list[TestRow] = []
    area = classify_area(rel_path)
    file_data = extract_data_refs(raw, macros, macro_re)
    raw_lines = raw.splitlines()
    clean_lines = clean.splitlines()
    for m in re.finditer(r"^\s*(TEST(?:_F|_P)?)\s*\(\s*(\w+)\s*,\s*(\w+)\s*\)", clean, re.M):
        macro, suite, case = m.group(1), m.group(2), m.group(3)
        line_idx = clean[: m.start(1)].count("\n")
        body_clean = slice_function_body(clean_lines, line_idx)
        body_len = body_clean.count("\n") + 1
        body_raw = "\n".join(raw_lines[line_idx : line_idx + body_len])
        body_data = extract_data_refs(body_raw, macros, macro_re)
        rows.append(
            TestRow(
                area=area,
                test_name=f"{suite}.{case}",
                behaviour=describe_gtest(suite, case, macro == "TEST_P"),
                source_file=rel_path,
                line=line_idx + 1,
                data=body_data if body_data else (file_data if len(file_data) == 1 else ()),
                kind="gtest",
            )
        )
    return rows, file_data


def parse_qttest_file(
    rel_path: str, raw: str, clean: str, macros: dict[str, str], macro_re: re.Pattern[str] | None = None
) -> tuple[list[TestRow], list[ScreenshotRow], tuple[str, ...]]:
    m = re.search(
        r"\b(?:QTEST_(?:GUILESS_|APPLESS_)?MAIN|HIKARI_QTEST_MAIN_IN_PARTS)\s*\(\s*(\w+)\s*\)",
        clean,
    )
    cls = m.group(1) if m else None
    if not cls:
        m2 = re.search(
            r"(\w+)\s+(\w+)\s*(?:\([^)]*\))?\s*;[\s\S]{0,400}?\bqExec\s*\(\s*&\s*\2\b",
            clean,
        )
        if m2:
            cls = m2.group(1)
    if not cls:
        return [], [], ()

    cm = re.search(rf"^\s*(?:class|struct)\s+{re.escape(cls)}\b[^{{;]*\{{", clean, re.M)
    if not cm:
        return [], [], ()

    clean_lines = clean.splitlines()
    raw_lines = raw.splitlines()
    start_line = clean[: cm.start()].count("\n")
    depth = 0
    started = False
    in_priv_slots = False
    slot_entries: list[tuple[str, int]] = []
    data_funcs: set[str] = set()

    for idx in range(start_line, len(clean_lines)):
        line = clean_lines[idx]
        if started and depth == 1:
            if re.match(r"^\s*private\s+(?:Q_)?slots\s*:", line):
                in_priv_slots = True
            elif re.match(
                r"^\s*(?:private|public|protected|signals|Q_SIGNALS|"
                r"public\s+(?:Q_)?slots|protected\s+(?:Q_)?slots)\s*:",
                line,
            ):
                in_priv_slots = False
            elif in_priv_slots:
                fm = re.match(r"^\s*void\s+(\w+)\s*\(\s*\)", line)
                if fm:
                    name = fm.group(1)
                    if name.endswith("_data"):
                        data_funcs.add(name[:-5])
                    elif name not in ("initTestCase", "cleanupTestCase", "init", "cleanup"):
                        slot_entries.append((name, idx))
        for ch in line:
            if ch == "{":
                depth += 1
                started = True
            elif ch == "}":
                depth -= 1
        if started and depth == 0:
            break

    area = classify_area(rel_path)
    file_data = extract_data_refs(raw, macros, macro_re)
    rows: list[TestRow] = []
    shots: list[ScreenshotRow] = []
    for name, idx in slot_entries:
        body_clean = slice_function_body(clean_lines, idx)
        body_len = body_clean.count("\n") + 1
        body_raw_lines = raw_lines[idx : idx + body_len]
        body_raw = "\n".join(body_raw_lines)
        guard_snippet = "\n".join(body_raw_lines[:10])
        env_match = re.search(r"HIKARI_[A-Z0-9_]*SHOT[A-Z0-9_]*", guard_snippet)
        is_shot = (
            rel_path.endswith("release_screenshots_tests.cpp")
            or "Screenshots" in name
            or (env_match is not None and "QSKIP" in guard_snippet)
        )
        if is_shot:
            env_var = env_match.group(0) if env_match else "HIKARI_RELEASE_SHOT_DIR"
            shots.append(
                ScreenshotRow(
                    test_name=f"{cls}::{name}",
                    source_file=rel_path,
                    line=idx + 1,
                    env_var=env_var,
                )
            )
            continue
        body_data = extract_data_refs(body_raw, macros, macro_re)
        rows.append(
            TestRow(
                area=area,
                test_name=f"{cls}::{name}",
                behaviour=describe_qttest(name, name in data_funcs),
                source_file=rel_path,
                line=idx + 1,
                data=body_data if body_data else (file_data if len(file_data) == 1 else ()),
                kind="qttest",
            )
        )
    return rows, shots, file_data


def parse_spix_file(
    rel_path: str, raw: str, clean: str, macros: dict[str, str], macro_re: re.Pattern[str] | None = None
) -> tuple[list[TestRow], tuple[str, ...]]:
    if "spix::TestServer" not in clean:
        return [], ()
    m = re.search(r"^\s*(void)\s+executeTest\s*\(\s*\)", clean, re.M)
    line_num = (clean[: m.start(1)].count("\n") + 1) if m else 1
    stem = Path(rel_path).stem
    file_data = extract_data_refs(raw, macros, macro_re)
    row = TestRow(
        area=classify_area(rel_path, is_spix=True),
        test_name=stem,
        behaviour=stem,
        source_file=rel_path,
        line=line_num,
        data=file_data,
        kind="spix",
    )
    return [row], file_data


def parse_perf_benches(
    repo_root: Path, macros: dict[str, str], macro_re: re.Pattern[str] | None = None
) -> list[PerfBenchRow]:
    perf_cmake = repo_root / "tests" / "perf" / "CMakeLists.txt"
    if not perf_cmake.exists():
        return []
    txt = perf_cmake.read_text(encoding="utf-8", errors="replace")
    benches: list[PerfBenchRow] = []
    for m in re.finditer(r"add_executable\(\s*(\w+)\s+([^\s)]+\.cpp)", txt):
        target, src_name = m.group(1), m.group(2)
        src_path = repo_root / "tests" / "perf" / src_name
        if not src_path.exists():
            continue
        rel_src = f"tests/perf/{src_name}"
        raw = src_path.read_text(encoding="utf-8", errors="replace")
        no_includes = "\n".join(line for line in raw.splitlines() if not line.lstrip().startswith("#include"))
        workloads = sorted(
            set(
                re.findall(
                    r'"([a-z][a-z0-9_]*\.[a-z0-9_]+(?:\.[a-z0-9_]+)*)"',
                    no_includes,
                )
            )
        )
        workloads = [
            w for w in workloads
            if not w.endswith((".h", ".hpp", ".cpp", ".json", ".ass", ".mkv", ".wav", ".png",
                               ".toml", ".lua", ".ttf", ".txt", ".srt", ".stats", ".log", ".ini", ".xml", ".svg"))
            and not w.startswith(("hikari.", "qt.", "org.", "com."))
            and not w.endswith("_")
        ]
        data_set = set(extract_data_refs(raw, macros, macro_re))
        if "reference-hosts.json" in txt:
            data_set.add("tests/perf/reference-hosts.json")
        benches.append(
            PerfBenchRow(
                target=target,
                source_file=rel_src,
                workloads=tuple(workloads),
                data=tuple(sorted(data_set)),
            )
        )
    return sorted(benches, key=lambda b: b.target)


def collect_data_inventory(
    repo_root: Path, file_data_map: dict[str, set[str]], perf_benches: list[PerfBenchRow]
) -> list[tuple[str, str, tuple[str, ...]]]:
    asset_users: dict[str, set[str]] = collections.defaultdict(set)

    asset_kinds: dict[str, str] = {}
    for rel_root, kind in DATA_ROOT_KINDS:
        full = repo_root / rel_root
        if not full.exists():
            continue
        if full.is_file():
            asset_kinds[rel_root] = kind
        elif rel_root in ("tests/fixtures", "docs/fixtures"):
            for child in sorted(full.iterdir()):
                child_rel = child.relative_to(repo_root).as_posix()
                child_kind = "golden" if "golden" in child.name else kind
                asset_kinds[child_rel] = child_kind
        else:
            asset_kinds[rel_root] = kind

    def bucket_for(asset: str) -> str:
        for known in sorted(asset_kinds, key=len, reverse=True):
            if asset == known or asset.startswith(known + "/"):
                return known
        asset_kinds.setdefault(asset, "data")
        return asset

    for test_file, assets in file_data_map.items():
        for asset in assets:
            asset_users[bucket_for(asset)].add(test_file)
    for bench in perf_benches:
        for asset in bench.data:
            asset_users[bucket_for(asset)].add(bench.source_file)

    rows: list[tuple[str, str, tuple[str, ...]]] = []
    for asset in sorted(asset_kinds):
        rows.append((asset, asset_kinds[asset], tuple(sorted(asset_users.get(asset, set())))))
    return rows


def collect_all(
    repo_root: Path,
) -> tuple[list[TestRow], list[ScreenshotRow], list[tuple[str, str, tuple[str, ...]]], list[PerfBenchRow]]:
    macros = parse_cmake_data_macros(repo_root)
    macro_re = compile_macro_regex(macros)
    rows: list[TestRow] = []
    shots: list[ScreenshotRow] = []
    file_data_map: dict[str, set[str]] = collections.defaultdict(set)
    seen_files: set[str] = set()

    tests_dir = repo_root / "tests"
    for cpp_path in sorted(tests_dir.rglob("*")):
        if cpp_path.suffix not in (".cpp", ".cc"):
            continue
        rel_path = cpp_path.relative_to(repo_root).as_posix()
        parts = Path(rel_path).parts
        if len(parts) < 2 or parts[1] in EXCLUDED_TOP_DIRS:
            continue
        raw = cpp_path.read_text(encoding="utf-8", errors="replace")
        clean = strip_cpp_noise(raw)

        gt_rows, gt_data = parse_gtest_file(rel_path, raw, clean, macros, macro_re)
        qt_rows, qt_shots, qt_data = parse_qttest_file(rel_path, raw, clean, macros, macro_re)
        spix_rows, spix_data = parse_spix_file(rel_path, raw, clean, macros, macro_re)

        if gt_rows or qt_rows or qt_shots or spix_rows:
            seen_files.add(rel_path)
            rows.extend(gt_rows)
            rows.extend(qt_rows)
            rows.extend(spix_rows)
            shots.extend(qt_shots)
            for d in (*gt_data, *qt_data, *spix_data):
                file_data_map[rel_path].add(d)

    for rel_path, target_name in STANDALONE_SMOKE_FILES:
        full = repo_root / rel_path
        if not full.exists() or rel_path in seen_files:
            continue
        raw = full.read_text(encoding="utf-8", errors="replace")
        m = re.search(r"^\s*(int)\s+main\s*\(", raw, re.M)
        line_num = (raw[: m.start(1)].count("\n") + 1) if m else 1
        data = extract_data_refs(raw, macros, macro_re)
        for d in data:
            file_data_map[rel_path].add(d)
        rows.append(
            TestRow(
                area=classify_area(rel_path),
                test_name=target_name,
                behaviour=target_name,
                source_file=rel_path,
                line=line_num,
                data=data,
                kind="smoke",
            )
        )

    perf_benches = parse_perf_benches(repo_root, macros, macro_re)
    data_inventory = collect_data_inventory(repo_root, file_data_map, perf_benches)
    return rows, shots, data_inventory, perf_benches


def load_existing_mappings(
    parity_path: Path,
) -> tuple[dict[tuple[str, str], str], dict[tuple[str, str], str]]:
    """Read filled Rust test / Drop and screenshot recapture cells keyed by (source_file, name)."""
    if not parity_path.exists():
        return {}, {}
    mappings: dict[tuple[str, str], str] = {}
    shot_mappings: dict[tuple[str, str], str] = {}
    row_re = re.compile(
        r"^\|\s*`([^`]+)`\s*\|\s*[^|]*\|\s*`([^`:]+):\d+`\s*\|\s*[^|]*\|\s*(.*?)\s*\|$"
    )
    shot_re = re.compile(
        r"^\|\s*`([^`]+)`\s*\|\s*`([^`:]+):\d+`\s*\|\s*`[^`]+`\s*\|\s*(.*?)\s*\|$"
    )
    for line in parity_path.read_text(encoding="utf-8", errors="replace").splitlines():
        m = row_re.match(line)
        if m:
            test_name, source_file, rust_cell = m.group(1), m.group(2), m.group(3).strip()
            if rust_cell:
                mappings[(source_file, test_name)] = rust_cell
            continue
        sm = shot_re.match(line)
        if sm:
            shot_name, source_file, status_cell = sm.group(1), sm.group(2), sm.group(3).strip()
            if status_cell:
                shot_mappings[(source_file, shot_name)] = status_cell
    return mappings, shot_mappings


def escape_cell(text: str) -> str:
    return text.replace("|", "\\|")


def slugify(heading: str) -> str:
    slug = heading.lower()
    slug = re.sub(r"[^a-z0-9\s-]", "", slug)
    slug = re.sub(r"\s+", "-", slug.strip())
    return slug


def classify_mapping(cell: str) -> str:
    stripped = cell.strip()
    if not stripped:
        return "open"
    if stripped.upper().startswith("DROP"):
        return "drop"
    return "covered"


def render_markdown(
    rows: list[TestRow],
    shots: list[ScreenshotRow],
    data_inventory: list[tuple[str, str, tuple[str, ...]]],
    perf_benches: list[PerfBenchRow],
    existing: dict[tuple[str, str], str],
    existing_shots: dict[tuple[str, str], str] | None = None,
) -> str:
    grouped: dict[str, list[TestRow]] = collections.defaultdict(list)
    for r in rows:
        grouped[r.area].append(r)
    for area_rows in grouped.values():
        area_rows.sort(key=lambda r: (r.source_file, r.line, r.test_name))

    areas = [a for a in AREA_ORDER if a in grouped] + sorted(a for a in grouped if a not in AREA_ORDER)
    by_kind = collections.Counter(r.kind for r in rows)

    total_covered = total_drops = total_open = 0
    summary_lines = [
        "| Area | Files | Rows | Covered | Drops | Open |",
        "|---|---:|---:|---:|---:|---:|",
    ]
    for area in areas:
        area_rows = grouped[area]
        files = len({r.source_file for r in area_rows})
        cov = drp = opn = 0
        for r in area_rows:
            status = classify_mapping(existing.get((r.source_file, r.test_name), ""))
            if status == "covered":
                cov += 1
            elif status == "drop":
                drp += 1
            else:
                opn += 1
        total_covered += cov
        total_drops += drp
        total_open += opn
        summary_lines.append(
            f"| [{area}](#{slugify(area)}) | {files} | {len(area_rows)} | {cov} | {drp} | {opn} |"
        )
    total_files = len({r.source_file for r in rows})
    summary_lines.append(
        f"| **Total** | **{total_files}** | **{len(rows)}** | **{total_covered}** | **{total_drops}** | **{total_open}** |"
    )

    out: list[str] = [
        "# Rewrite parity checklist",
        "",
        "Release gate for beta.7 (owner Q1119, #1869): every row below must point to a Rust test or an owner-approved drop before a retired C++ suite is considered replaced.",
        "",
        "Generated by `python3 tools/rewrite/generate_parity.py`. Re-running preserves filled `Rust test / Drop` cells keyed by `(source file, test name)`. Verify zero drift with `--check` and check gate completion with `--gate`.",
        "",
        f"- **Behaviour rows:** {len(rows)} ({by_kind['gtest']} GTest, {by_kind['qttest']} QtTest, {by_kind['spix']} Spix workflows, {by_kind['smoke']} standalone C++ smoke binaries).",
        f"- **Release screenshots:** {len(shots)} capture slots listed separately below (not behaviour rows).",
        "- **Excluded:** `tests/runners/` harness self-tests and `tests/support/` test-helper objects.",
        f"- **Data kept as assets (Q1112):** {len(data_inventory)} fixture/golden/corpus locations and {len(perf_benches)} `tests/perf/` bench sources listed below.",
        "",
        "## Summary",
        "",
        *summary_lines,
        "",
    ]

    for area in areas:
        out.append(f"## {area}")
        out.append("")
        out.append("| Test | Behaviour | Source (`qt-final`) | Data | Rust test / Drop |")
        out.append("|---|---|---|---|---|")
        for r in grouped[area]:
            data_str = ", ".join(f"`{short_data_label(d)}`" for d in r.data)
            rust_cell = existing.get((r.source_file, r.test_name), "")
            out.append(
                f"| `{escape_cell(r.test_name)}` | {escape_cell(r.behaviour)} | "
                f"`{r.source_file}:{r.line}` | {data_str} | {rust_cell} |"
            )
        out.append("")

    out.append("## Release screenshots to recapture in the new app")
    out.append("")
    out.append("| Capture slot | Source (`qt-final`) | Trigger env var | Recaptured in GPUI |")
    out.append("|---|---|---|---|")
    shot_map = existing_shots or {}
    for s in sorted(shots, key=lambda x: (x.source_file, x.line, x.test_name)):
        recaptured = shot_map.get((s.source_file, s.test_name), "")
        out.append(f"| `{escape_cell(s.test_name)}` | `{s.source_file}:{s.line}` | `{s.env_var}` | {recaptured} |")
    out.append("")

    out.append("## Goldens, fixtures, and benches (Q1112)")
    out.append("")
    out.append("### Fixtures, goldens, scripts, and corpora")
    out.append("")
    out.append("| Asset path | Kind | Used by tests |")
    out.append("|---|---|---|")
    for asset, kind, users in data_inventory:
        used_str = ", ".join(f"`{u}`" for u in users) if users else "(support / runtime)"
        out.append(f"| `{asset}` | {kind} | {used_str} |")
    out.append("")

    out.append("### Performance benches (`tests/perf/`)")
    out.append("")
    out.append("| Target | Source (`qt-final`) | Workloads | Data |")
    out.append("|---|---|---|---|")
    for b in perf_benches:
        wl_str = ", ".join(f"`{w}`" for w in b.workloads) if b.workloads else "(see source)"
        data_str = ", ".join(f"`{short_data_label(d)}`" for d in b.data)
        out.append(f"| `{b.target}` | `{b.source_file}` | {wl_str} | {data_str} |")
    out.append("")

    return "\n".join(out)


def run_gate(parity_path: Path) -> int:
    if not parity_path.exists():
        print(f"missing {parity_path}", file=sys.stderr)
        return 1
    row_re = re.compile(
        r"^\|\s*`([^`]+)`\s*\|\s*[^|]*\|\s*`([^`:]+):\d+`\s*\|\s*[^|]*\|\s*(.*?)\s*\|$"
    )
    current_area = ""
    open_by_area: collections.Counter[str] = collections.Counter()
    total = covered = drops = open_rows = 0
    for line in parity_path.read_text(encoding="utf-8", errors="replace").splitlines():
        if line.startswith("## "):
            current_area = line[3:].strip()
            continue
        m = row_re.match(line)
        if not m:
            continue
        total += 1
        status = classify_mapping(m.group(3))
        if status == "covered":
            covered += 1
        elif status == "drop":
            drops += 1
        else:
            open_rows += 1
            open_by_area[current_area] += 1
    print(f"Parity gate: {covered} covered, {drops} drops, {open_rows} open ({total} total)")
    if open_rows > 0:
        for area, count in open_by_area.most_common():
            print(f"  open: {area}: {count}")
        return 1
    return 0


_PARITY_TAG_RE = re.compile(r"^\s*///?\s*parity:\s*(.+?)\s*$")
_RUST_MOD_OPEN_RE = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*\{")
_RUST_FN_RE = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(")
_RUST_TEST_ATTR_RE = re.compile(r"^\s*#\[(?:[A-Za-z0-9_]+::)*test(?:\b|\s*\()")


def _strip_rust_strings_and_line_comment(line: str) -> str:
    out: list[str] = []
    i = 0
    n = len(line)
    in_str = False
    while i < n:
        ch = line[i]
        if in_str:
            if ch == "\\" and i + 1 < n:
                i += 2
                continue
            if ch == '"':
                in_str = False
            i += 1
            continue
        if ch == "/" and i + 1 < n and line[i + 1] == "/":
            break
        if ch == '"':
            in_str = True
            i += 1
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def _file_module_segments(crate_dir: Path, rs_file: Path) -> list[str]:
    rel = rs_file.relative_to(crate_dir)
    parts = list(rel.parts)
    if parts and parts[0] == "src":
        parts = parts[1:]
    elif parts and parts[0] == "tests":
        parts = parts[1:]
    if not parts:
        return []
    stem = Path(parts[-1]).stem
    if stem in ("lib", "main", "mod"):
        return parts[:-1]
    return [*parts[:-1], stem]


def discover_rust_parity_tags(repo_root: Path) -> tuple[dict[str, list[str]], list[str]]:
    """Scan src/* Rust crates for `// parity: <TestId>` tags above `#[test]` functions.

    Returns (mapping of TestId -> sorted unique Rust test paths, list of syntax/placement errors).
    """
    src_dir = repo_root / "src"
    found: dict[str, list[str]] = collections.defaultdict(list)
    errors: list[str] = []
    if not src_dir.is_dir():
        return {}, errors

    for manifest in sorted(src_dir.glob("*/Cargo.toml")):
        crate_dir = manifest.parent
        try:
            data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        except tomllib.TOMLDecodeError as exc:
            errors.append(f"{manifest.relative_to(repo_root)}: invalid Cargo.toml ({exc})")
            continue
        crate_name = data.get("package", {}).get("name")
        if not crate_name:
            continue

        rs_files = sorted(
            [p for p in (crate_dir / "src").rglob("*.rs")] if (crate_dir / "src").is_dir() else []
        )
        if (crate_dir / "tests").is_dir():
            rs_files.extend(sorted((crate_dir / "tests").rglob("*.rs")))

        for rs_file in rs_files:
            rel_file = rs_file.relative_to(repo_root).as_posix()
            base_segs = _file_module_segments(crate_dir, rs_file)
            brace_depth = 0
            mod_stack: list[tuple[str, int]] = []
            pending_tags: list[tuple[int, str]] = []
            saw_test_attr = False

            for line_no, raw_line in enumerate(
                rs_file.read_text(encoding="utf-8", errors="replace").splitlines(), start=1
            ):
                stripped = raw_line.strip()
                tm = _PARITY_TAG_RE.match(raw_line)
                if tm:
                    raw_ids = [tok.strip() for tok in re.split(r"[,\s]+", tm.group(1)) if tok.strip()]
                    for tid in raw_ids:
                        pending_tags.append((line_no, tid))
                    continue

                if _RUST_TEST_ATTR_RE.match(raw_line):
                    saw_test_attr = True
                elif stripped.startswith("#[") or stripped.startswith("//") or not stripped:
                    pass
                else:
                    fm = _RUST_FN_RE.match(raw_line)
                    if fm and pending_tags:
                        if not saw_test_attr:
                            errors.append(
                                f"{rel_file}:{pending_tags[0][0]}: `// parity:` must annotate a #[test] function"
                            )
                        else:
                            fn_name = fm.group(1)
                            mod_segs = [m for m, _ in mod_stack]
                            rust_path = "::".join([crate_name, *base_segs, *mod_segs, fn_name])
                            for _, tid in pending_tags:
                                found[tid].append(rust_path)
                        pending_tags = []
                        saw_test_attr = False
                    else:
                        if pending_tags:
                            errors.append(
                                f"{rel_file}:{pending_tags[0][0]}: `// parity:` not followed by a #[test] fn"
                            )
                            pending_tags = []
                        saw_test_attr = False

                code = _strip_rust_strings_and_line_comment(raw_line)
                mm = _RUST_MOD_OPEN_RE.match(code)
                opens = code.count("{")
                closes = code.count("}")
                if mm:
                    mod_stack.append((mm.group(1), brace_depth + 1))
                brace_depth = max(0, brace_depth + opens - closes)
                while mod_stack and brace_depth < mod_stack[-1][1]:
                    mod_stack.pop()

            if pending_tags:
                errors.append(
                    f"{rel_file}:{pending_tags[0][0]}: dangling `// parity:` at end of file"
                )

    deduped = {tid: sorted(set(paths)) for tid, paths in found.items()}
    return deduped, errors


def merge_rust_parity_tags(
    rows: list[TestRow],
    existing: dict[tuple[str, str], str],
    rust_tags: dict[str, list[str]],
) -> tuple[dict[tuple[str, str], str], list[str], int]:
    """Validate and merge discovered Rust parity tags into existing mappings."""
    by_name: dict[str, list[TestRow]] = collections.defaultdict(list)
    for r in rows:
        by_name[r.test_name].append(r)

    merged = dict(existing)
    errors: list[str] = []
    synced = 0

    for tid, rust_paths in sorted(rust_tags.items()):
        source_filter: str | None = None
        lookup_name = tid
        if "#" in tid:
            source_filter, lookup_name = tid.split("#", 1)
        candidates = by_name.get(lookup_name, [])
        if source_filter is not None:
            candidates = [r for r in candidates if r.source_file == source_filter]
        if not candidates:
            errors.append(f"unknown parity test ID `{tid}` (not present in parity.md)")
            continue
        if len(candidates) > 1:
            files = ", ".join(r.source_file for r in candidates)
            errors.append(f"ambiguous parity test ID `{tid}` (matches {files}; qualify with file#Test)")
            continue

        row = candidates[0]
        key = (row.source_file, row.test_name)
        prev = merged.get(key, "").strip()
        if prev.upper().startswith("DROP"):
            errors.append(
                f"parity conflict for `{tid}`: marked `{prev}` in parity.md and tagged by {', '.join(rust_paths)}"
            )
            continue
        merged[key] = ", ".join(f"`{p}`" for p in rust_paths)
        synced += 1

    return merged, errors, synced


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--output", type=Path, default=None)
    parser.add_argument(
        "--git-ref",
        default=None,
        help="Read tests/ and docs/fixtures/ from a git ref (e.g. qt-final) instead of the working tree.",
    )
    parser.add_argument(
        "--sync-rust",
        action="store_true",
        help="Scan src/* crates for `// parity: <TestId>` tags and sync them into `Rust test / Drop`.",
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true", help="Write docs/rewrite/parity.md (default).")
    mode.add_argument("--check", action="store_true", help="Exit non-zero if docs/rewrite/parity.md is out of date.")
    mode.add_argument("--gate", action="store_true", help="Exit non-zero if any behaviour row is still open.")
    mode.add_argument("--stats", action="store_true", help="Print counts without writing.")
    args = parser.parse_args(argv)

    repo_root: Path = args.root.resolve()
    parity_path: Path = args.output.resolve() if args.output else (repo_root / "docs" / "rewrite" / "parity.md")

    if args.gate:
        return run_gate(parity_path)

    if args.git_ref:
        archive = subprocess.check_output(
            ["git", "-C", str(repo_root), "archive", "--format=tar", args.git_ref, "tests", "docs/fixtures"]
        )
        with tempfile.TemporaryDirectory() as tmp:
            tmp_root = Path(tmp)
            with tarfile.open(fileobj=io.BytesIO(archive), mode="r:") as tf:
                tf.extractall(tmp_root, filter="data")
            rows, shots, data_inventory, perf_benches = collect_all(tmp_root)
    else:
        rows, shots, data_inventory, perf_benches = collect_all(repo_root)
    existing, existing_shots = load_existing_mappings(parity_path)
    synced_rust = 0
    if args.sync_rust:
        rust_tags, tag_errors = discover_rust_parity_tags(repo_root)
        existing, merge_errors, synced_rust = merge_rust_parity_tags(rows, existing, rust_tags)
        all_errors = [*tag_errors, *merge_errors]
        if all_errors:
            for err in all_errors:
                print(f"error: {err}", file=sys.stderr)
            return 1
    rendered = render_markdown(rows, shots, data_inventory, perf_benches, existing, existing_shots)

    if args.stats:
        by_kind = collections.Counter(r.kind for r in rows)
        extra = f", rust_tags={synced_rust}" if args.sync_rust else ""
        print(
            f"rows={len(rows)} (gtest={by_kind['gtest']}, qttest={by_kind['qttest']}, "
            f"spix={by_kind['spix']}, smoke={by_kind['smoke']}), "
            f"screenshots={len(shots)}, data_assets={len(data_inventory)}, perf_benches={len(perf_benches)}{extra}"
        )
        return 0

    if args.check:
        if not parity_path.exists():
            print(f"{parity_path} does not exist; run tools/rewrite/generate_parity.py", file=sys.stderr)
            return 1
        current = parity_path.read_text(encoding="utf-8")
        if current != rendered:
            diff = list(
                difflib.unified_diff(
                    current.splitlines(keepends=True),
                    rendered.splitlines(keepends=True),
                    fromfile=str(parity_path),
                    tofile="generated",
                    n=1,
                )
            )
            sys.stderr.writelines(diff[:80])
            if len(diff) > 80:
                print(f"... ({len(diff) - 80} more diff lines)", file=sys.stderr)
            return 1
        by_kind = collections.Counter(r.kind for r in rows)
        extra = f", {synced_rust} Rust parity tags" if args.sync_rust else ""
        print(
            f"OK: {parity_path.relative_to(repo_root)} matches tests/ "
            f"({len(rows)} rows: {by_kind['gtest']} gtest, {by_kind['qttest']} qttest, "
            f"{by_kind['spix']} spix, {by_kind['smoke']} smoke; {len(shots)} screenshots; "
            f"{len(data_inventory)} data assets; {len(perf_benches)} benches{extra})"
        )
        return 0

    parity_path.parent.mkdir(parents=True, exist_ok=True)
    parity_path.write_text(rendered, encoding="utf-8")
    extra = f", {synced_rust} synced from Rust tags" if args.sync_rust else ""
    print(f"Wrote {parity_path} ({len(rows)} rows, {len(shots)} screenshots, {len(data_inventory)} data assets{extra})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
