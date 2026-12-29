#!/usr/bin/env python3
"""Generate and check docs/rewrite/perf.md from tests/perf/*_perf.cpp (#1909)."""
from __future__ import annotations

import argparse
import collections
import dataclasses
import difflib
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

QT_BASELINE_REF = "qt-final"

AREA_ORDER = [
    "Startup & Quit",
    "Memory (Resident & Cycle)",
    "Open, Save & Core Editing",
    "Grid, Editor, Tabs & Undo",
    "Search, Replace, Timing Tools & Export",
    "Video, Subtitles & Overlays",
    "Audio Waveform, Spectrum & Scrub",
    "Automation, Lua & Karaoke FX",
    "Spelling",
    "API, AI & Crash Reports",
]

MEMORY_WORKLOADS = {
    "core.edit_session.history.50k",
    "core.edit_session.history.50k_fonts",
    "app.memory_cycle.G_V",
    "blackbox.memory.first_frame",
    "blackbox.memory.steady_idle",
}

MEMORY_METRIC_WORKLOADS = MEMORY_WORKLOADS | {
    "backends.helper_framing.batch_500_mid_frame",
}


@dataclasses.dataclass(frozen=True)
class PerfRow:
    area: str
    workload: str
    metric: str
    kind: str
    source: str
    target: str


@dataclasses.dataclass(frozen=True)
class BlackBoxSpec:
    area: str
    workload: str
    metric: str
    kind: str
    driver: str
    procedure: str


BLACK_BOX_SPECS: tuple[BlackBoxSpec, ...] = (
    BlackBoxSpec(
        area="Startup & Quit",
        workload="blackbox.app.quit.clean",
        metric="time (p95 ms)",
        kind="time",
        driver="CLI + SIGTERM/Ctrl+Q + external wall clock",
        procedure=(
            "Launch `hikarisub` with a 50k-line ASS script and normal `XDG_RUNTIME_DIR`; "
            "wait for `first_frame` via `HIKARISUB_PERF_TRACE`, send Ctrl+Q (or `SIGTERM`), "
            "measure wall time to process exit across 20 fresh runs."
        ),
    ),
    BlackBoxSpec(
        area="Memory (Resident & Cycle)",
        workload="blackbox.memory.first_frame",
        metric="memory (Pss MiB)",
        kind="memory",
        driver="CLI + `HIKARISUB_PERF_TRACE` + `/proc/<pid>/smaps_rollup` (`PrivateMemorySize64` on Windows)",
        procedure=(
            "Launch `hikarisub` empty with `HIKARISUB_PERF_QUIT_AFTER=first_frame`; "
            "record `Pss` (and `VmRSS`) at `first_frame` across 20 fresh runs (median)."
        ),
    ),
    BlackBoxSpec(
        area="Memory (Resident & Cycle)",
        workload="blackbox.memory.steady_idle",
        metric="memory (Pss MiB)",
        kind="memory",
        driver="CLI + external memory sampler",
        procedure=(
            "Launch `hikarisub` with a 50k-line mixed ASS script, wait 2 s after `first_frame`, "
            "sample `Pss` (and `VmRSS`/`VmHWM`) across 5 fresh runs (median)."
        ),
    ),
    BlackBoxSpec(
        area="Open, Save & Core Editing",
        workload="blackbox.app.save.50k",
        metric="time (p95 ms)",
        kind="time",
        driver="MCP bridge (`document.apply` + `commands.run` save) + filesystem mtime/rename watch",
        procedure=(
            "Open a 50k-line mixed ASS script in a scratch dir; edit one line via `document.apply`, "
            "trigger Save via `commands.run` (or Ctrl+S), and time until the atomic write completes "
            "and dirty state clears (5 runs × 20 saves after warmup)."
        ),
    ),
    BlackBoxSpec(
        area="Grid, Editor, Tabs & Undo",
        workload="blackbox.grid.scroll.50k",
        metric="time (frame p95 ms)",
        kind="time",
        driver="OS input injection (`xdotool`/`xtest` on Linux X11, `SendInput` on Windows) on real GPU",
        procedure=(
            "Open a 50k-line mixed ASS script in a 1280×720 window on the real GPU; inject a scripted "
            "5 s wheel + scrollbar sweep across the grid and record frame-interval p95/p99 and dropped frames."
        ),
    ),
    BlackBoxSpec(
        area="Grid, Editor, Tabs & Undo",
        workload="blackbox.undo.step.50k",
        metric="time (p95 ms)",
        kind="time",
        driver="MCP bridge (`document.apply` + `commands.run` undo/redo)",
        procedure=(
            "Open a 50k-line mixed ASS script, commit 500 single-line edits via `document.apply`, "
            "then time 200 alternating undo and redo steps via `commands.run` (5 runs)."
        ),
    ),
    BlackBoxSpec(
        area="Search, Replace, Timing Tools & Export",
        workload="blackbox.search.plain.50k",
        metric="time (p95 ms)",
        kind="time",
        driver="MCP bridge (`lines.find`, plain substring)",
        procedure=(
            "Open a 50k-line mixed ASS script; run plain-text `lines.find` matching ~5,000 lines "
            "plus Find-next navigation (5 runs × 50 queries after warmup)."
        ),
    ),
    BlackBoxSpec(
        area="Search, Replace, Timing Tools & Export",
        workload="blackbox.search.regex.50k",
        metric="time (p95 ms)",
        kind="time",
        driver="MCP bridge (`lines.find`, regex)",
        procedure=(
            "Open a 50k-line mixed ASS script; run PCRE2/regex `lines.find` matching tagged dialogue "
            "lines across the script (5 runs × 50 queries after warmup)."
        ),
    ),
    BlackBoxSpec(
        area="Search, Replace, Timing Tools & Export",
        workload="blackbox.replace.all.50k",
        metric="time (p95 ms)",
        kind="time",
        driver="OS input injection on Find & Replace dialog (or `lines.find` + single-group `document.apply`)",
        procedure=(
            "Open a 50k-line mixed ASS script; replace a token appearing on 5,000 lines in one "
            "Replace All operation and time until commit + grid repaint settle (10 samples, undo between)."
        ),
    ),
    BlackBoxSpec(
        area="Search, Replace, Timing Tools & Export",
        workload="blackbox.export.ass_filters.50k",
        metric="time (p95 ms)",
        kind="time",
        driver="OS input injection on Export dialog (`commands.run` export) + output file completion",
        procedure=(
            "Open a 50k-line tagged ASS script; run Export with Clean Tags + Fix Styles to a scratch "
            "ASS file and time dialog confirm to output file complete (10 runs)."
        ),
    ),
    BlackBoxSpec(
        area="Search, Replace, Timing Tools & Export",
        workload="blackbox.export.srt.50k",
        metric="time (p95 ms)",
        kind="time",
        driver="OS input injection on Export dialog (`commands.run` export) + output file completion",
        procedure=(
            "Open a 50k-line mixed ASS script; export to `.srt` in a scratch folder and time dialog "
            "confirm to output file complete (10 runs)."
        ),
    ),
    BlackBoxSpec(
        area="Video, Subtitles & Overlays",
        workload="blackbox.video.playback.1080p",
        metric="time (frame p95 ms)",
        kind="time",
        driver="CLI open (`slowseek.mkv` + heavy ASS) + `commands.run` play/pause on real GPU",
        procedure=(
            "Open the 1080p fixture (`slowseek.mkv`) with `heavyScript` on the real GPU; play continuously "
            "for 10 s and record frame-interval p95/p99, dropped frames, and peak `Pss`."
        ),
    ),
    BlackBoxSpec(
        area="Audio Waveform, Spectrum & Scrub",
        workload="blackbox.audio.open_peaks",
        metric="time (p95 ms)",
        kind="time",
        driver="CLI open (`longaudio.mkv`) + MCP `audio.info` / `audio.peaks` poll",
        procedure=(
            "Launch `hikarisub` with a clean cache and open `longaudio.mkv`; time from open command "
            "until `audio.info` reports ready and `audio.peaks` returns the full waveform (10 fresh runs)."
        ),
    ),
    BlackBoxSpec(
        area="Audio Waveform, Spectrum & Scrub",
        workload="blackbox.audio.waveform_scroll_zoom",
        metric="time (frame p95 ms)",
        kind="time",
        driver="OS input injection over the audio panel on real GPU",
        procedure=(
            "With `longaudio.mkv` loaded in waveform mode on the real GPU, inject a 5 s horizontal scroll "
            "and zoom sweep; record frame-interval p95/p99."
        ),
    ),
    BlackBoxSpec(
        area="Audio Waveform, Spectrum & Scrub",
        workload="blackbox.audio.spectrum_render",
        metric="time (frame p95 ms)",
        kind="time",
        driver="`commands.run` spectrum mode + OS input pan sweep on real GPU",
        procedure=(
            "Switch the audio panel to spectrum mode on `longaudio.mkv`; time initial spectrum paint and "
            "record frame-interval p95/p99 plus peak `Pss` during a 5 s pan sweep."
        ),
    ),
    BlackBoxSpec(
        area="Audio Waveform, Spectrum & Scrub",
        workload="blackbox.audio.scrub",
        metric="time (p95 ms)",
        kind="time",
        driver="OS input drag-scrub + `commands.run` play-line on real GPU",
        procedure=(
            "With `longaudio.mkv` loaded, drag-scrub across 50 timeline positions and trigger play-line "
            "start/stop 20 times (null/dummy audio sink); measure scrub-to-paint and play-start latency."
        ),
    ),
    BlackBoxSpec(
        area="Automation, Lua & Karaoke FX",
        workload="blackbox.automation.macro.50k",
        metric="time (p95 ms)",
        kind="time",
        driver="MCP bridge (`automation.run_macro`)",
        procedure=(
            "Open a 50k-line mixed ASS script; execute a bundled Lua macro touching all dialogue lines "
            "via `automation.run_macro` and time call-to-completion (5 runs)."
        ),
    ),
    BlackBoxSpec(
        area="Automation, Lua & Karaoke FX",
        workload="blackbox.karaoke.template_run",
        metric="time (p95 ms)",
        kind="time",
        driver="MCP bridge (`karaoke.apply_template`)",
        procedure=(
            "Open a timed karaoke fixture script with template lines; run `karaoke.apply_template` "
            "(full `kara-templater` + text metrics + generated lines commit) across 5 runs."
        ),
    ),
)

_CPP_NOISE_RE = re.compile(
    r"//[^\n]*"
    r"|/\*[\s\S]*?\*/"
    r'|R"([^\s()\\]{0,16})\([\s\S]*?\)\1"'
    r"|'(?:\\.|[^'\\])*'"
)

_NUM_UNIT_RE = re.compile(
    r"^\s*(?:≤|<=|<)?\s*([0-9]+(?:\.[0-9]+)?)\s*(ns|µs|us|ms|s|KiB|MiB|GiB|B)\b"
)

_BASELINE_START = "<!-- qt-final-baseline:start -->"
_BASELINE_END = "<!-- qt-final-baseline:end -->"


def strip_cpp_comments(src: str) -> str:
    def _blank(m: re.Match[str]) -> str:
        s = m.group(0)
        if s.startswith("'") or s.startswith('R"'):
            return s
        return "\n" * s.count("\n") if "\n" in s else " " * len(s)

    return _CPP_NOISE_RE.sub(_blank, src)


def read_tree_files(repo_root: Path, git_ref: str | None) -> tuple[dict[str, str], list[str], str]:
    """Return ({rel_path: content} for tests/perf/*_perf.cpp, spelling dict stems, tests/perf/CMakeLists.txt)."""
    perf_dir = repo_root / "tests" / "perf"
    if git_ref is None and not any(perf_dir.glob("*_perf.cpp")):
        git_ref = QT_BASELINE_REF
    if git_ref:
        perf_paths = sorted(
            p
            for p in subprocess.check_output(
                ["git", "-C", str(repo_root), "ls-tree", "-r", "--name-only", git_ref, "--", "tests/perf/"],
                text=True,
            ).splitlines()
            if p.endswith("_perf.cpp")
        )
        perf_sources = {
            p: subprocess.check_output(
                ["git", "-C", str(repo_root), "show", f"{git_ref}:{p}"], text=True
            )
            for p in perf_paths
        }
        spelling_paths = subprocess.check_output(
            ["git", "-C", str(repo_root), "ls-tree", "--name-only", git_ref, "--", "tests/fixtures/spelling/"],
            text=True,
        ).splitlines()
        dict_stems = sorted(Path(p).stem for p in spelling_paths if p.endswith(".dic"))
        cmake_txt = subprocess.check_output(
            ["git", "-C", str(repo_root), "show", f"{git_ref}:tests/perf/CMakeLists.txt"], text=True
        )
        return perf_sources, dict_stems, cmake_txt

    perf_sources = {
        p.relative_to(repo_root).as_posix(): p.read_text(encoding="utf-8", errors="replace")
        for p in sorted(perf_dir.glob("*_perf.cpp"))
    }
    spelling_dir = repo_root / "tests" / "fixtures" / "spelling"
    dict_stems = sorted(p.stem for p in spelling_dir.glob("*.dic")) if spelling_dir.is_dir() else []
    cmake_path = perf_dir / "CMakeLists.txt"
    cmake_txt = cmake_path.read_text(encoding="utf-8", errors="replace") if cmake_path.exists() else ""
    return perf_sources, dict_stems, cmake_txt


def parse_cmake_targets(cmake_txt: str) -> tuple[dict[str, str], list[str]]:
    """Map tests/perf/<file>.cpp -> CMake target name, plus scrub_perf modes."""
    targets: dict[str, str] = {}
    for m in re.finditer(r"add_executable\(\s*(\w+)\s+([^\s)]+\.cpp)", cmake_txt):
        targets[f"tests/perf/{Path(m.group(2)).name}"] = m.group(1)
    scrub_modes: list[str] = []
    sm = re.search(r"foreach\(\s*mode\s+([^)]+)\)", cmake_txt)
    if sm:
        scrub_modes = sm.group(1).split()
    return targets, scrub_modes


def _line_no(text: str, pos: int) -> int:
    return text[:pos].count("\n") + 1


def _parse_int_list(raw: str) -> list[int]:
    return [int(tok.replace("'", "")) for tok in re.findall(r"\d[\d']*", raw)]


def extract_workloads_from_cpp(
    rel_path: str, raw_src: str, dict_stems: list[str], scrub_modes: list[str]
) -> list[tuple[str, int]]:
    """Extract (workload_name, 1-based line) pairs from one tests/perf/*_perf.cpp file."""
    src = strip_cpp_comments(raw_src)
    found: list[tuple[str, int]] = []
    seen: set[str] = set()

    def add(name: str, line: int) -> None:
        if name and name not in seen:
            seen.add(name)
            found.append((name, line))

    direct_patterns = [
        re.compile(r'\bperf::run\s*\(\s*\{\s*"([a-z][a-zA-Z0-9_]*(?:\.[a-zA-Z0-9_]+)+)"\s*,'),
        re.compile(r'\b(?:BenchmarkResult|FreshResult)\s+\w+\s*\{\s*"([a-z][a-zA-Z0-9_]*(?:\.[a-zA-Z0-9_]+)+)"\s*,'),
        re.compile(r'\.\s*name\s*=\s*"([a-z][a-zA-Z0-9_]*(?:\.[a-zA-Z0-9_]+)+)"\s*;'),
        re.compile(
            r'\.\s*name\s*=\s*[^;]*\?\s*"([a-z][a-zA-Z0-9_]*(?:\.[a-zA-Z0-9_]+)+)"\s*:\s*"([a-z][a-zA-Z0-9_]*(?:\.[a-zA-Z0-9_]+)+)"\s*;'
        ),
        re.compile(
            r'\b(?:once|benchTranslate|benchAgentDiscovery|guiBlocked|timeCommits|residentHistory)\s*\(\s*"([a-z][a-zA-Z0-9_]*(?:\.[a-zA-Z0-9_]+)+)"\s*,'
        ),
        re.compile(r'\bkeystrokes\s*\([^,]+,\s*"([a-z][a-zA-Z0-9_]*(?:\.[a-zA-Z0-9_]+)+)"\s*,'),
    ]
    matches: list[tuple[int, str, int]] = []
    for pat in direct_patterns:
        for m in pat.finditer(src):
            line = _line_no(src, m.start())
            for g in m.groups():
                if g:
                    matches.append((m.start(), g, line))

    for m in re.finditer(r'std::string\("([a-z][a-z0-9_.]+)"\)\s*\+\s*(\w+)\.name', src):
        prefix = m.group(1)
        line = _line_no(src, m.start())
        for sm in re.finditer(r'Size\s*\{\s*"([a-z0-9_.]+)"', src):
            matches.append((m.start(), prefix + sm.group(1), line))

    for m in re.finditer(r'std::string\("([a-z][a-z0-9_.]+)"\)\s*\+\s*name\b', src):
        prefix = m.group(1)
        line = _line_no(src, m.start())
        for pm in re.finditer(r'std::pair\s*\{\s*"([a-z0-9_]+)"', src):
            matches.append((m.start(), prefix + pm.group(1), line))

    for m in re.finditer(
        r'"([a-z][a-z0-9_.]+\.)"\s*\+\s*std::to_string\(\s*lines\s*/\s*1000\s*\)\s*\+\s*"k"', src
    ):
        prefix = m.group(1)
        line = _line_no(src, m.start())
        lm = re.search(r"for\s*\(\s*const\s+int\s+lines\s*:\s*\{([^}]+)\}\s*\)", src)
        if lm:
            for n in _parse_int_list(lm.group(1)):
                matches.append((m.start(), f"{prefix}{n // 1000}k", line))

    for m in re.finditer(
        r'"([a-z][a-z0-9_.]+\.)"\s*\+\s*tool\s*\+\s*"\."\s*\+\s*std::to_string\(\s*hz\s*\)\s*\+\s*"hz"', src
    ):
        prefix = m.group(1)
        line = _line_no(src, m.start())
        tools = re.findall(r'Family::\w+\s*,\s*"([a-z0-9_]+)"', src)
        rm = re.search(r"kRates\s*\[\s*\]\s*=\s*\{([^\n;]+)\};", src)
        rates = [int(r.replace("'", "")) for r in re.findall(r"\{\s*(\d[\d']*)\s*,", rm.group(1))] if rm else []
        for t in tools:
            for hz in rates:
                matches.append((m.start(), f"{prefix}{t}.{hz}hz", line))

    for m in re.finditer(r'"([a-z][a-z0-9_.]+\_)"\s*\+\s*std::string\(\s*mode\s*\)', src):
        prefix = m.group(1)
        line = _line_no(src, m.start())
        modes = scrub_modes or re.findall(r'mode\s*!=\s*"([a-z0-9_]+)"', src)
        for mode in modes:
            matches.append((m.start(), prefix + mode, line))

    for m in re.finditer(r'"(spelling\.load\.)"\s*\+\s*fs::path\(\s*symbol\s*\)\.string\(\)', src):
        prefix = m.group(1)
        line = _line_no(src, m.start())
        for stem in dict_stems:
            matches.append((m.start(), prefix + stem, line))

    for m in re.finditer(r'const\s+std::string\s+name\s*=\s*"([a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+)"', src):
        matches.append((m.start(), m.group(1), _line_no(src, m.start())))

    matches.sort(key=lambda item: (item[0], item[2]))
    for _, name, line in matches:
        add(name, line)
    return found


def classify_area(workload: str) -> str:
    if workload in MEMORY_WORKLOADS:
        return "Memory (Resident & Cycle)"
    if workload.startswith(("app.startup.", "app.quit.")):
        return "Startup & Quit"
    if workload.startswith(("app.open.", "core.", "application.keyframes.")):
        return "Open, Save & Core Editing"
    if workload.startswith(("ui.", "app.editor.", "app.live_edit.", "app.tab_switch.")):
        return "Grid, Editor, Tabs & Undo"
    if workload.startswith(("application.shift_times.", "application.resample.")):
        return "Search, Replace, Timing Tools & Export"
    if workload.startswith((
        "subtitles.", "application.video.", "application.overlay.",
        "backends.video.", "backends.overlay.", "backends.helper_framing.",
        "backends.media.", "app.overlay_drag.",
    )):
        return "Video, Subtitles & Overlays"
    if workload.startswith(("lualib.", "fx.")):
        return "Automation, Lua & Karaoke FX"
    if workload.startswith("spelling."):
        return "Spelling"
    return "API, AI & Crash Reports"


def infer_metric(workload: str, rel_path: str) -> tuple[str, str]:
    if workload in MEMORY_METRIC_WORKLOADS:
        return "memory (MiB)", "memory"
    if rel_path.endswith(("app_perf.cpp", "shell_perf.cpp", "spelling_perf.cpp", "overlay_zoom_perf.cpp")):
        if workload == "spelling.cached_line":
            return "time (p95 µs)", "time"
        if workload.startswith("app.overlay_drag."):
            return "time (frame/idle ms)", "time"
        return "time (p95 ms)", "time"
    if rel_path.endswith("subtitle_perf.cpp"):
        return "time (p95 ms)", "time"
    return "time (p95 µs)", "time"


def collect_all(repo_root: Path, git_ref: str | None = None) -> tuple[list[PerfRow], int, int]:
    perf_sources, dict_stems, cmake_txt = read_tree_files(repo_root, git_ref)
    targets, scrub_modes = parse_cmake_targets(cmake_txt)
    rows: list[PerfRow] = []
    seen: set[str] = set()
    cpp_count = 0

    for rel_path, src in sorted(perf_sources.items()):
        target = targets.get(rel_path, Path(rel_path).stem)
        for wl, line in extract_workloads_from_cpp(rel_path, src, dict_stems, scrub_modes):
            if wl in seen:
                continue
            seen.add(wl)
            metric, kind = infer_metric(wl, rel_path)
            rows.append(
                PerfRow(
                    area=classify_area(wl),
                    workload=wl,
                    metric=metric,
                    kind=kind,
                    source=f"{rel_path}:{line}",
                    target=target,
                )
            )
            cpp_count += 1

    blackbox_count = 0
    for spec in BLACK_BOX_SPECS:
        if spec.workload in seen:
            continue
        seen.add(spec.workload)
        rows.append(
            PerfRow(
                area=spec.area,
                workload=spec.workload,
                metric=spec.metric,
                kind=spec.kind,
                source="black-box (#1909)",
                target="hikarisub",
            )
        )
        blackbox_count += 1

    return rows, cpp_count, blackbox_count


def parse_numeric_value(cell: str) -> tuple[float, str] | None:
    m = _NUM_UNIT_RE.match(cell.strip())
    if not m:
        return None
    unit = "µs" if m.group(2) == "us" else m.group(2)
    return float(m.group(1)), unit


def to_base_unit(value: float, unit: str) -> tuple[float, str]:
    time_scale = {"ns": 1e-6, "µs": 1e-3, "ms": 1.0, "s": 1000.0}
    mem_scale = {"B": 1.0 / (1024 * 1024), "KiB": 1.0 / 1024.0, "MiB": 1.0, "GiB": 1024.0}
    if unit in time_scale:
        return value * time_scale[unit], "time"
    if unit in mem_scale:
        return value * mem_scale[unit], "memory"
    return value, unit


def format_target_value(value: float, unit: str, prefix: str = "") -> str:
    return f"{prefix}{value:.2f} {unit}"


def compute_floor_aim(qt_baseline: str, kind: str) -> tuple[str, str]:
    parsed = parse_numeric_value(qt_baseline)
    if parsed is None:
        return ("≤ 1.0× Qt" if kind == "memory" else "½ × Qt"), ("lower" if kind == "memory" else "⅓ × Qt")
    val, unit = parsed
    if kind == "memory":
        return format_target_value(val, unit, "≤ "), format_target_value(val, unit, "< ")
    return format_target_value(val / 2.0, unit, "≤ "), format_target_value(val / 3.0, unit, "≤ ")


@dataclasses.dataclass
class ExistingCell:
    qt_baseline: str = ""
    rust_result: str = ""
    status: str = ""


def load_existing(perf_path: Path) -> tuple[dict[str, ExistingCell], str | None]:
    """Preserve filled Qt baseline / Rust result / Status cells and qt-final build block."""
    cells: dict[str, ExistingCell] = {}
    baseline_block: str | None = None
    if not perf_path.exists():
        return cells, baseline_block

    text = perf_path.read_text(encoding="utf-8", errors="replace")
    bm = re.search(
        rf"{re.escape(_BASELINE_START)}\n([\s\S]*?)\n{re.escape(_BASELINE_END)}",
        text,
    )
    if bm:
        baseline_block = bm.group(1)

    row_re = re.compile(
        r"^\|\s*`([^`]+)`\s*\|[^|]*\|[^|]*\|\s*(.*?)\s*\|\s*[^|]*\|\s*[^|]*\|\s*(.*?)\s*\|\s*(.*?)\s*\|$"
    )
    for line in text.splitlines():
        m = row_re.match(line)
        if not m:
            continue
        wl, qt_b, rs_r, st = m.group(1), m.group(2).strip(), m.group(3).strip(), m.group(4).strip()
        if qt_b or rs_r or st:
            cells[wl] = ExistingCell(qt_baseline=qt_b, rust_result=rs_r, status=st)
    return cells, baseline_block


def classify_status(status: str, qt_baseline: str, rust_result: str, kind: str) -> str:
    """Return one of: pass, exception, drop, under_floor, mismatch, open."""
    s = status.strip()
    low = s.lower()
    if not low or low in ("open", "pending", "todo", "tbd"):
        return "open"
    if low.startswith("drop:") or low == "drop":
        return "drop"
    if low.startswith("exception:"):
        return "exception"
    if low.startswith("under floor"):
        return "under_floor"
    if low == "pass" or low.startswith(("pass (", "pass:")):
        qt_p = parse_numeric_value(qt_baseline)
        rs_p = parse_numeric_value(rust_result)
        if qt_p and rs_p:
            qt_v, qt_dim = to_base_unit(*qt_p)
            rs_v, rs_dim = to_base_unit(*rs_p)
            if qt_dim == rs_dim:
                limit = qt_v if kind == "memory" else qt_v / 2.0
                if rs_v > limit * 1.0001:
                    return "mismatch"
        return "pass"
    return "open"


def slugify_heading(title: str) -> str:
    slug = title.lower()
    slug = re.sub(r"[^a-z0-9 -]", "", slug)
    slug = re.sub(r"\s+", "-", slug.strip())
    return slug


def default_baseline_block() -> str:
    return (
        "- **Tag:** `qt-final` (pending tag creation; generated from `main`)\n"
        "- **Build SHA:** pending clean `qt-final` build\n"
        "- **Linux host (`sapphire`):** pending quiet owner window (`out/build/ph` + Qt 6.12.1 SDK)\n"
        "- **Windows host (`ruby`):** pending Winix VM window\n"
        "- **Binary SHA-256 hashes:** pending clean `qt-final` build"
    )


def load_existing_summary(perf_path: Path) -> list[str] | None:
    """Read the existing ## Summary section lines verbatim so PR writes do not churn it."""
    if not perf_path.exists():
        return None
    lines = perf_path.read_text(encoding="utf-8", errors="replace").splitlines()
    start: int | None = None
    for idx, line in enumerate(lines):
        if line.strip() == "## Summary":
            start = idx
            break
    if start is None:
        return None
    end = len(lines)
    for idx in range(start + 1, len(lines)):
        if lines[idx].startswith("## "):
            end = idx
            break
    section = lines[start:end]
    while section and not section[-1].strip():
        section.pop()
    return section if len(section) > 1 else None


def render_markdown(
    rows: list[PerfRow],
    cpp_count: int,
    blackbox_count: int,
    existing: dict[str, ExistingCell],
    baseline_block: str | None,
    existing_summary: list[str] | None = None,
) -> str:
    by_area: dict[str, list[PerfRow]] = {a: [] for a in AREA_ORDER}
    for r in rows:
        by_area.setdefault(r.area, []).append(r)

    counts: dict[str, collections.Counter[str]] = {}
    totals: collections.Counter[str] = collections.Counter()
    for area in AREA_ORDER:
        c: collections.Counter[str] = collections.Counter()
        for r in by_area.get(area, []):
            cell = existing.get(r.workload, ExistingCell())
            st = classify_status(cell.status, cell.qt_baseline, cell.rust_result, r.kind)
            c[st] += 1
            totals[st] += 1
        counts[area] = c

    out: list[str] = [
        "# Rewrite performance target checklist",
        "",
        "Release gate for beta.7 (owner 2026-12-11, #1909, tracker #1886): every user-visible operation in the Rust GPUI app must take at most half the time of `qt-final` on the same host (aim: a third), with peak and steady resident memory no higher than `qt-final`, while preserving full parity.",
        "",
        "Generated by `python3 tools/rewrite/generate_perf.py`, which reads the C++ workloads from the `qt-final` tag. Re-running preserves filled `Qt baseline`, `Rust result`, `Status`, and the `qt-final` build metadata block, and recomputes `Floor` and `Aim` automatically from numeric `Qt baseline` values. Verify zero drift with `--check` and check gate completion with `--gate`.",
        "",
        f"- **Workloads:** {len(rows)} ({cpp_count} from 20 `tests/perf/*_perf.cpp` suites, {blackbox_count} black-box rows for #1909 operations with no C++ workload).",
        "- **Build:** Rust rows are captured from `cargo build --profile dist --bin hikarisub`, the profile packages ship (owner 2026-12-14); Quiet Window 8 and earlier Rust rows used `--release`. `qt-final` baselines are unchanged.",
        "- **Floor / Aim rules:** time rows require `Rust <= 0.50 * Qt` (floor) and aim for `Rust <= 0.333 * Qt` (aim). Memory rows require `Rust <= 1.00 * Qt` (lower where possible).",
        "- **Status vocabulary:** `pass` (or `pass (aim)` / `pass (floor)`), `under floor: <reason>` (fails `--gate` until fixed or reviewed), `exception: <reason> (owner approved ...)` (allowed by `--gate`), `drop: <reason>` (owner-approved retired comparison such as `*_legacy_cpp`), or blank (open, fails `--gate`).",
        "",
        "## `qt-final` baseline build",
        "",
        _BASELINE_START,
        baseline_block if baseline_block is not None else default_baseline_block(),
        _BASELINE_END,
        "",
    ]
    if existing_summary is not None:
        out.extend(existing_summary)
        out.append("")
    else:
        out.extend([
            "## Summary",
            "",
            "| Area | Rows | Pass | Exceptions | Drops | Under floor | Open |",
            "|---|---:|---:|---:|---:|---:|---:|",
        ])
        for area in AREA_ORDER:
            area_rows = by_area.get(area, [])
            if not area_rows:
                continue
            c = counts[area]
            under = c["under_floor"] + c["mismatch"]
            out.append(
                f"| [{area}](#{slugify_heading(area)}) | {len(area_rows)} | {c['pass']} | "
                f"{c['exception']} | {c['drop']} | {under} | {c['open']} |"
            )
        out.append(
            f"| **Total** | **{len(rows)}** | **{totals['pass']}** | **{totals['exception']}** | "
            f"**{totals['drop']}** | **{totals['under_floor'] + totals['mismatch']}** | **{totals['open']}** |"
        )
        out.append("")

    for area in AREA_ORDER:
        area_rows = by_area.get(area, [])
        if not area_rows:
            continue
        out.append(f"## {area}")
        out.append("")
        out.append("| Workload | Metric | Source (`qt-final`) | Qt baseline | Floor | Aim | Rust result | Status |")
        out.append("|---|---|---|---|---|---|---|---|")
        for r in area_rows:
            cell = existing.get(r.workload, ExistingCell())
            floor_s, aim_s = compute_floor_aim(cell.qt_baseline, r.kind)
            out.append(
                f"| `{r.workload}` | {r.metric} | `{r.source}` | {cell.qt_baseline} | "
                f"{floor_s} | {aim_s} | {cell.rust_result} | {cell.status} |"
            )
        out.append("")

    out.extend([
        "## Black-box measurement plan (missing #1909 operations, zero new C++)",
        "",
        f"All {len(BLACK_BOX_SPECS)} black-box rows above are measured externally against the unmodified `qt-final` `hikarisub` binary and later against the Rust GPUI binary using the same scripted steps, fixtures, host, and GPU.",
        "",
        "### Reusable black-box surfaces already in `qt-final`",
        "",
        "- **CLI + trace hooks:** `hikarisub <script|video>`, `HIKARISUB_PERF_TRACE=1`, and `HIKARISUB_PERF_QUIT_AFTER=<event>` for startup/first-frame/quit timing.",
        "- **Local MCP / API bridge:** `hikarisub --mcp` attached to the isolated user folder's MCP endpoint for `commands.run`, `lines.find`, `document.apply`, `audio.info`, `audio.peaks`, `automation.run_macro`, `karaoke.apply_template`, and `video.info`.",
        "- **OS input injection (real GPU):** `xdotool`/`xtest` on Linux X11 (or compositor-native input in the quiet owner window) and `SendInput`/UIA on Windows (`ruby`) for interactive scroll, zoom, scrub, and dialog flows.",
        "- **External memory sampling:** `/proc/<pid>/smaps_rollup` (`Pss:`) plus `/proc/<pid>/status` (`VmRSS:`, `VmHWM:`) on Linux; `PrivateMemorySize64` and `WorkingSet64` on Windows.",
        "- **Clean-window rule:** all builds and background agent threads paused, real GPU (not `vx11` Xvfb readback for frame-interval rows), same generated fixtures (`mixed-50000.ass`, `heavyScript`, `slowseek.mkv`, `longaudio.mkv`, bundled karaoke fixture).",
        "",
        "### Per-row black-box procedures",
        "",
        "| Workload | Driver surface | Procedure |",
        "|---|---|---|",
    ])
    for spec in BLACK_BOX_SPECS:
        out.append(f"| `{spec.workload}` | {spec.driver} | {spec.procedure} |")
    out.append("")
    return "\n".join(out)


def load_perf_exceptions(
    exc_path: Path,
    known_workloads: set[str],
) -> tuple[dict[str, str], list[str]]:
    """Read owner-approved performance exceptions and drops from perf-exceptions.toml."""
    if not exc_path.exists():
        return {}, []
    try:
        data = tomllib.loads(exc_path.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as exc:
        return {}, [f"{exc_path.name}: invalid TOML ({exc})"]

    unknown_keys = sorted(set(data) - {"entry"})
    if unknown_keys:
        return {}, [f"{exc_path.name}: unexpected top-level key(s): {', '.join(unknown_keys)}"]
    entries = data.get("entry", [])
    if not isinstance(entries, list):
        return {}, [f"{exc_path.name}: `entry` must be an array of tables"]

    statuses: dict[str, str] = {}
    errors: list[str] = []
    for idx, entry in enumerate(entries, start=1):
        if not isinstance(entry, dict):
            errors.append(f"{exc_path.name}: entry[{idx}] must be a table")
            continue
        bad_fields = sorted(set(entry) - {"workload", "kind", "decision", "reason"})
        if bad_fields:
            errors.append(f"{exc_path.name}: entry[{idx}] has unknown field(s): {', '.join(bad_fields)}")
            continue
        workload = entry.get("workload")
        kind = entry.get("kind")
        decision = entry.get("decision")
        reason = entry.get("reason")
        if not isinstance(workload, str) or not workload.strip():
            errors.append(f"{exc_path.name}: entry[{idx}] requires non-empty string `workload`")
            continue
        wl = workload.strip()
        if wl not in known_workloads:
            errors.append(f"{exc_path.name}: unknown workload `{wl}`")
            continue
        if wl in statuses:
            errors.append(f"{exc_path.name}: duplicate entry for workload `{wl}`")
            continue
        if kind not in ("exception", "drop"):
            errors.append(f"{exc_path.name}: entry[{idx}] `kind` must be `exception` or `drop`")
            continue
        if not isinstance(decision, str) or not decision.strip():
            errors.append(f"{exc_path.name}: entry[{idx}] requires non-empty string `decision`")
            continue
        if not isinstance(reason, str) or not reason.strip():
            errors.append(f"{exc_path.name}: entry[{idx}] requires non-empty string `reason`")
            continue
        safe_reason = reason.strip().replace("|", "\\|")
        safe_decision = decision.strip().replace("|", "\\|")
        statuses[wl] = f"{kind}: {safe_decision} — {safe_reason}"

    return statuses, errors


def run_gate(perf_path: Path, exc_path: Path | None = None) -> int:
    if not perf_path.exists():
        print(f"missing {perf_path}", file=sys.stderr)
        return 1
    row_re = re.compile(
        r"^\|\s*`([^`]+)`\s*\|\s*([^|]*?)\s*\|\s*`[^`]+`\s*\|\s*(.*?)\s*\|\s*[^|]*\|\s*[^|]*\|\s*(.*?)\s*\|\s*(.*?)\s*\|$"
    )
    lines = perf_path.read_text(encoding="utf-8", errors="replace").splitlines()
    known_workloads = {m.group(1) for line in lines if (m := row_re.match(line))}
    eff_exc = exc_path if exc_path is not None else perf_path.with_name("perf-exceptions.toml")
    exc_statuses: dict[str, str] = {}
    if eff_exc.exists():
        exc_statuses, exc_errors = load_perf_exceptions(eff_exc, known_workloads)
        if exc_errors:
            for err in exc_errors:
                print(f"error: {err}", file=sys.stderr)
            return 1

    current_area = ""
    failures_by_area: dict[str, list[str]] = collections.defaultdict(list)
    totals: collections.Counter[str] = collections.Counter()
    total_rows = 0

    for line in lines:
        if line.startswith("## "):
            current_area = line[3:].strip()
            continue
        m = row_re.match(line)
        if not m:
            continue
        wl, metric, qt_b, rs_r, status = m.group(1), m.group(2), m.group(3), m.group(4), m.group(5)
        if wl in exc_statuses:
            status = exc_statuses[wl]
        kind = "memory" if "memory" in metric.lower() else "time"
        st = classify_status(status, qt_b, rs_r, kind)
        totals[st] += 1
        total_rows += 1
        if st in ("open", "under_floor", "mismatch"):
            failures_by_area[current_area].append(f"{wl} ({st})")

    if total_rows == 0:
        print(f"Perf gate: no rows parsed from {perf_path}", file=sys.stderr)
        return 1
    failed = totals["open"] + totals["under_floor"] + totals["mismatch"]
    print(
        f"Perf gate: {totals['pass']} pass, {totals['exception']} exceptions, "
        f"{totals['drop']} drops, {totals['under_floor']} under floor, "
        f"{totals['mismatch']} numeric mismatch, {totals['open']} open ({total_rows} total)"
    )
    if failed > 0:
        for area, items in failures_by_area.items():
            print(f"  blocking: {area}: {len(items)} ({', '.join(items[:5])}{'...' if len(items) > 5 else ''})")
        return 1
    return 0


def load_rust_results(paths: list[Path]) -> dict[str, tuple[float, str, str]]:
    """Parse one or more JSON reports from hikari-perf-rust / hikari-perf-app.

    Returns {workload: (primary_value, unit, formatted_cell)}.
    """
    results: dict[str, tuple[float, str, str]] = {}
    for path in paths:
        data = json.loads(path.read_text(encoding="utf-8"))
        for entry in data.get("benchmarks", []):
            name = entry.get("name")
            p95 = entry.get("p95")
            if not name or p95 is None:
                continue
            unit = "µs" if entry.get("unit") == "us" else str(entry.get("unit", "µs"))
            p50 = entry.get("p50")
            if unit == "MiB":
                val = float(p50 if p50 is not None else p95)
                cell = f"{val:.2f} MiB"
                results[name] = (val, unit, cell)
            else:
                val = float(p95)
                cell = f"{val:.2f} {unit} (p50 {float(p50):.2f} {unit})" if p50 is not None else f"{val:.2f} {unit}"
                results[name] = (val, unit, cell)

        for entry in data.get("fresh", []):
            name = entry.get("name")
            if not name or entry.get("failures", 0):
                continue
            spans = entry.get("spans", [])
            chosen = next(
                (s for s in spans if s.get("from") == "spawn" and s.get("to") == "first_frame"),
                spans[0] if spans else None,
            )
            if not chosen or not chosen.get("ms"):
                continue
            ms = chosen["ms"]
            p95 = float(ms["p95"])
            p50 = float(ms["p50"])
            samples = int(ms.get("samples", 0))
            cell = f"{p95:.2f} ms (p50 {p50:.2f} ms, {samples} fresh)"
            results[name] = (p95, "ms", cell)
    return results


def evaluate_rust_status(
    qt_baseline: str, rust_val: float, rust_unit: str, kind: str
) -> str:
    qt_parsed = parse_numeric_value(qt_baseline)
    if qt_parsed is None:
        return "observe-only (no Qt baseline)"
    qt_base, qt_dim = to_base_unit(*qt_parsed)
    rs_base, rs_dim = to_base_unit(rust_val, rust_unit)
    if qt_dim != rs_dim or qt_base <= 0:
        return "observe-only (unit mismatch)"
    if kind == "memory":
        ratio = rs_base / qt_base
        if rs_base <= qt_base * 1.0001:
            return f"pass ({ratio:.2f}× Qt)"
        return f"under floor: {ratio:.2f}× vs 1.00× limit"
    speedup = qt_base / rs_base if rs_base > 0 else float("inf")
    if rs_base <= (qt_base / 3.0) * 1.0001:
        return f"pass (aim, {speedup:.2f}× faster)"
    if rs_base <= (qt_base / 2.0) * 1.0001:
        return f"pass (floor, {speedup:.2f}× faster)"
    return f"under floor: {speedup:.2f}× vs 2.00× floor"


def apply_rust_results(
    rows: list[PerfRow],
    existing: dict[str, ExistingCell],
    rust_results: dict[str, tuple[float, str, str]],
    overwrite_status: bool = False,
) -> tuple[dict[str, ExistingCell], list[tuple[PerfRow, ExistingCell]]]:
    updated = {k: dataclasses.replace(v) for k, v in existing.items()}
    applied: list[tuple[PerfRow, ExistingCell]] = []
    for r in rows:
        if r.workload not in rust_results:
            continue
        val, unit, cell_text = rust_results[r.workload]
        cell = updated.get(r.workload, ExistingCell())
        cell.rust_result = cell_text
        prev_low = cell.status.strip().lower()
        keep_prev = (not overwrite_status) and prev_low.startswith(("exception:", "drop:"))
        if not keep_prev:
            cell.status = evaluate_rust_status(cell.qt_baseline, val, unit, r.kind)
        updated[r.workload] = cell
        applied.append((r, cell))
    return updated, applied


def format_summary_table(applied: list[tuple[PerfRow, ExistingCell]]) -> str:
    lines = [
        "## Rust vs `qt-final` performance summary",
        "",
        "| Workload | Metric | Qt baseline | Floor | Aim | Rust result | Status |",
        "|---|---|---|---|---|---|---|",
    ]
    for r, cell in applied:
        floor_s, aim_s = compute_floor_aim(cell.qt_baseline, r.kind)
        lines.append(
            f"| `{r.workload}` | {r.metric} | {cell.qt_baseline or '—'} | {floor_s} | {aim_s} | "
            f"{cell.rust_result or '—'} | {cell.status or '—'} |"
        )
    lines.append("")
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--output", type=Path, default=None)
    parser.add_argument(
        "--exceptions",
        type=Path,
        default=None,
        help="Path to durable owner exception/drop TOML (default: perf-exceptions.toml next to --output).",
    )
    parser.add_argument(
        "--git-ref",
        default=None,
        help="Read tests/perf/*_perf.cpp from this git ref (default: the working tree, or qt-final when it has none).",
    )
    parser.add_argument(
        "--apply-rust",
        type=Path,
        action="append",
        default=[],
        help="Apply Rust benchmark JSON report(s) into `Rust result` and `Status`.",
    )
    parser.add_argument(
        "--overwrite-status",
        action="store_true",
        help="With --apply-rust, overwrite existing exception:/drop: statuses too.",
    )
    parser.add_argument(
        "--summary",
        action="store_true",
        help="Recompute (or strictly verify with --check) the ## Summary table in docs/rewrite/perf.md.",
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true", help="Write docs/rewrite/perf.md (default).")
    mode.add_argument("--check", action="store_true", help="Exit non-zero if docs/rewrite/perf.md is out of date.")
    mode.add_argument("--gate", action="store_true", help="Exit non-zero if any row is open or under floor.")
    mode.add_argument("--stats", action="store_true", help="Print counts without writing.")
    mode.add_argument(
        "--summary-table",
        action="store_true",
        help="Print a Markdown Qt vs Rust summary table for applied Rust results without writing perf.md.",
    )
    args = parser.parse_args(argv)

    repo_root: Path = args.root.resolve()
    perf_path: Path = args.output.resolve() if args.output else (repo_root / "docs" / "rewrite" / "perf.md")
    exc_path: Path = args.exceptions.resolve() if args.exceptions else perf_path.with_name("perf-exceptions.toml")

    if args.gate:
        return run_gate(perf_path, exc_path)

    try:
        rows, cpp_count, blackbox_count = collect_all(repo_root, args.git_ref)
    except subprocess.CalledProcessError:
        ref = args.git_ref or QT_BASELINE_REF
        print(f"error: cannot read the C++ workloads from {ref}; fetch that ref first", file=sys.stderr)
        return 1
    existing, baseline_block = load_existing(perf_path)
    known = {r.workload for r in rows}
    exc_statuses, exc_errors = load_perf_exceptions(exc_path, known)
    if exc_errors:
        for err in exc_errors:
            print(f"error: {err}", file=sys.stderr)
        return 1

    preserve_summary = (not args.summary) and (bool(args.apply_rust) or args.check)
    if not preserve_summary:
        for wl, status_text in exc_statuses.items():
            cell = existing.get(wl, ExistingCell())
            cell.status = status_text
            existing[wl] = cell

    applied: list[tuple[PerfRow, ExistingCell]] = []
    if args.apply_rust:
        rust_results = load_rust_results(args.apply_rust)
        if not rust_results:
            print("error: no benchmark results in the Rust report(s)", file=sys.stderr)
            return 1
        unknown = sorted(set(rust_results) - known)
        if unknown:
            print(f"error: unknown workload(s) in Rust report: {', '.join(unknown)}", file=sys.stderr)
            return 1
        if preserve_summary and not args.overwrite_status:
            for wl in rust_results:
                if wl in exc_statuses:
                    cell = existing.get(wl, ExistingCell())
                    cell.status = exc_statuses[wl]
                    existing[wl] = cell
        existing, applied = apply_rust_results(
            rows, existing, rust_results, overwrite_status=args.overwrite_status
        )

    if args.summary_table:
        if not applied:
            applied = [
                (r, existing[r.workload])
                for r in rows
                if r.workload in existing and existing[r.workload].rust_result
            ]
        print(format_summary_table(applied))
        return 0

    existing_summary = load_existing_summary(perf_path) if preserve_summary else None
    rendered = render_markdown(
        rows,
        cpp_count,
        blackbox_count,
        existing,
        baseline_block,
        existing_summary=existing_summary,
    )

    if args.stats:
        by_kind = collections.Counter(r.kind for r in rows)
        print(
            f"rows={len(rows)} (cpp={cpp_count}, blackbox={blackbox_count}; "
            f"time={by_kind['time']}, memory={by_kind['memory']})"
        )
        return 0

    if args.check:
        if not perf_path.exists():
            print(f"{perf_path} does not exist; run tools/rewrite/generate_perf.py", file=sys.stderr)
            return 1
        current = perf_path.read_text(encoding="utf-8")
        if current != rendered:
            diff = list(
                difflib.unified_diff(
                    current.splitlines(keepends=True),
                    rendered.splitlines(keepends=True),
                    fromfile=str(perf_path),
                    tofile="generated",
                    n=1,
                )
            )
            sys.stderr.writelines(diff[:80])
            if len(diff) > 80:
                print(f"... ({len(diff) - 80} more diff lines)", file=sys.stderr)
            return 1
        print(f"OK: {perf_path.relative_to(repo_root)} matches tests/perf/ ({len(rows)} rows: {cpp_count} cpp, {blackbox_count} black-box)")
        return 0

    perf_path.parent.mkdir(parents=True, exist_ok=True)
    perf_path.write_text(rendered, encoding="utf-8")
    extra = f", {len(applied)} Rust results applied" if applied else ""
    print(f"Wrote {perf_path} ({len(rows)} rows: {cpp_count} cpp, {blackbox_count} black-box{extra})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
