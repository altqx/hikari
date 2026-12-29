#!/usr/bin/env python3
"""Audit Rust test suites to identify low-value, redundant, cosmetic, mock-heavy,
or flaky tests across the Hikari workspace."""

from __future__ import annotations

import argparse
import collections
import dataclasses
import pathlib
import re
import tomllib

REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]

CI_REQUIRED_TARGETS = {
    ("hikari-media-protocol", "conformance"),
    ("hikari-media-protocol", "goldens"),
    ("hikari-webview-addon-sys", "cdylib_loader"),
}

SECURITY_CRATES = {
    "hikari-minisign",
    "hikari-helper-framing",
    "hikari-helper-messages",
    "hikari-confine-helper",
    "hikari-crash-report",
}

NATIVE_FFI_CRATES = {
    "hikari-ffms2",
    "hikari-libass",
    "hikari-font-sys",
    "hikari-hunspell",
    "hikari-mecab",
    "hikari-pcre2",
    "hikari-luajit",
    "hikari-media-helper",
    "hikari-media-protocol",
    "hikari-webview-addon-sys",
    "hikari-webview-wry",
}

CORE_DATA_CRATES = {
    "hikari-ass",
    "hikari-document",
    "hikari-text-encoding",
    "hikari-export",
    "hikari-matroska",
    "hikari-hss",
    "hikari-override-tags",
    "hikari-subtitle",
    "hikari-base64",
    "hikari-keyframes",
    "hikari-shape",
    "hikari-motion-data",
    "hikari-peak-pyramid",
    "hikari-plugin-protocol",
    "hikari-plugin-host",
}

APP_CRATES = {"hikari-app"}

ASSERT_RE = re.compile(
    r"\b(?:assert|assert_eq|assert_ne|assert_matches|debug_assert|debug_assert_eq|"
    r"debug_assert_ne|panic|unreachable)\s*!"
    r"|\b(?:assert_[a-z0-9_]+|check_[a-z0-9_]+|verify_[a-z0-9_]+|expect_[a-z0-9_]+)\s*\("
)

WEAK_ASSERT_ONLY_RE = re.compile(
    r"\bassert!\s*\(\s*[^;,\n]*(?:\.is_some\(\)|\.is_ok\(\)|\.is_err\(\)|\.is_none\(\)|"
    r"\.is_empty\(\)|> 0(?:\.0)?|>= 0(?:\.0)?)\s*\)"
)

REAL_SLEEP_TIMING_RE = re.compile(
    r"\b(?:thread::sleep|std::thread::sleep|tokio::time::sleep|Instant::now|SystemTime::now)\b"
)

PROCESS_SPAWN_RE = re.compile(r"\bCommand::new\b")

MOCK_THEATER_RE = re.compile(
    r"\b(?:Fake[A-Z]\w*|Mock[A-Z]\w*|Stub[A-Z]\w*|Dummy[A-Z]\w*|"
    r"Scripted[A-Z]\w*|InMemory[A-Z]\w*|Null[A-Z]\w*|TestHost|TestController|"
    r"Recording[A-Z]\w*|Spy[A-Z]\w*)\b"
)

COSMETIC_CHROME_RE = re.compile(
    r"\b(?:tooltip|icon_name|icon_path|swatch|hex_color|rgba|hsla|padding|margin|"
    r"border_color|hover|focus_ring|status_text|window_title|menu_label|menu_items|"
    r"breadcrumb|placeholder|badge_text|shortcut_label|accelerator|tab_title|"
    r"section_title|header_title|contrast_ratio|luminance|pixel_width|pixel_height|"
    r"chrome_height|title_bar|toolbar_label)\b",
    re.IGNORECASE,
)

RENDER_SMOKE_NAME_RE = re.compile(r"(?:renders_cleanly|screenshots)$", re.IGNORECASE)

HIGH_SIGNAL_TERM = (
    r"(?:sandbox|traversal|escape|symlink|confin[a-z]*|signature|minisign|"
    r"redact|scrub|secret|token|api_key|capabilit[a-z]*|fuel|overflow|"
    r"malformed|corrupt|truncat[a-z]*|untrusted|atomic|crash|recovery|checksum|"
    r"roundtrip|round_trip|utf16|utf8|bom|shift_jis|encoding|undo|redo)"
)
HIGH_SIGNAL_NAME_RE = re.compile(rf"(?:^|_){HIGH_SIGNAL_TERM}(?:s|ed)?(?:_|$)", re.IGNORECASE)
HIGH_SIGNAL_BODY_RE = re.compile(rf"\b{HIGH_SIGNAL_TERM}\b", re.IGNORECASE)

TEST_ATTR_RE = re.compile(
    r"^#\[\s*(?:[a-zA-Z0-9_]+::)*test(?:\s*\([^]]*\))?\s*\]$"
)
FN_SIG_RE = re.compile(
    r"^(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+([a-zA-Z_][a-zA-Z0-9_]*)"
)
IDENT_RE = re.compile(r"[a-zA-Z_][a-zA-Z0-9_]*")

RUST_STOPWORDS = {
    "let", "mut", "fn", "pub", "use", "mod", "struct", "enum", "impl", "for", "in",
    "if", "else", "match", "while", "loop", "return", "true", "false", "as", "ref",
    "const", "static", "type", "where", "move", "async", "await", "crate", "self",
    "super", "Self", "Some", "None", "Ok", "Err", "Vec", "String", "str", "unwrap",
    "expect", "clone", "into", "from", "new", "default", "assert", "assert_eq",
    "assert_ne", "cx", "test", "gpui", "to_string", "to_owned", "as_str", "len",
}


@dataclasses.dataclass
class CrateInfo:
    name: str
    path: pathlib.Path
    is_gpui: bool


@dataclasses.dataclass
class TestFunction:
    crate: str
    rel_file: str
    target_name: str
    is_integration: bool
    is_gpui_crate: bool
    is_gpui_test: bool
    name: str
    start_line: int
    end_line: int
    should_panic: bool
    ignored: bool
    body: str
    sig: str
    tokens: frozenset[str]
    calls_assert_helper: bool = False
    score: int = 0
    reasons: list[tuple[str, int]] = dataclasses.field(default_factory=list)
    keep_reasons: list[tuple[str, int]] = dataclasses.field(default_factory=list)


def strip_comments_and_strings(src: str) -> str:
    """Replace string/char literals and comments with spaces while preserving line breaks."""
    out: list[str] = []
    i = 0
    n = len(src)
    while i < n:
        ch = src[i]
        nxt = src[i + 1] if i + 1 < n else ""
        if ch == "/" and nxt == "/":
            while i < n and src[i] != "\n":
                out.append(" ")
                i += 1
        elif ch == "/" and nxt == "*":
            depth = 1
            out.append("  ")
            i += 2
            while i < n and depth > 0:
                if src[i] == "/" and i + 1 < n and src[i + 1] == "*":
                    depth += 1
                    out.append("  ")
                    i += 2
                elif src[i] == "*" and i + 1 < n and src[i + 1] == "/":
                    depth -= 1
                    out.append("  ")
                    i += 2
                else:
                    out.append("\n" if src[i] == "\n" else " ")
                    i += 1
        elif ch == "r" and (nxt == '"' or nxt == "#") and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_")):
            j = i + 1
            hashes = 0
            while j < n and src[j] == "#":
                hashes += 1
                j += 1
            if j < n and src[j] == '"':
                out.append(" " * (j - i + 1))
                i = j + 1
                end_seq = '"' + "#" * hashes
                while i < n:
                    if src.startswith(end_seq, i):
                        out.append(" " * len(end_seq))
                        i += len(end_seq)
                        break
                    out.append("\n" if src[i] == "\n" else " ")
                    i += 1
            else:
                out.append(ch)
                i += 1
        elif ch == '"':
            out.append(" ")
            i += 1
            while i < n:
                if src[i] == "\\" and i + 1 < n:
                    out.append("\n" if src[i + 1] == "\n" else "  ")
                    i += 2
                elif src[i] == '"':
                    out.append(" ")
                    i += 1
                    break
                else:
                    out.append("\n" if src[i] == "\n" else " ")
                    i += 1
        elif ch == "'" and i + 1 < n:
            if src[i + 1] == "\\" and i + 2 < n:
                j = i + 2
                while j < n and src[j] != "'" and src[j] != "\n" and j - i <= 12:
                    j += 1
                if j < n and src[j] == "'":
                    out.append(" " * (j - i + 1))
                    i = j + 1
                    continue
            elif i + 2 < n and src[i + 2] == "'" and src[i + 1] != "\n":
                out.append("   ")
                i += 3
                continue
            out.append(ch)
            i += 1
        else:
            out.append(ch)
            i += 1
    return "".join(out)


def load_crates(root: pathlib.Path) -> dict[str, CrateInfo]:
    crates: dict[str, CrateInfo] = {}
    for toml_path in sorted(root.glob("src/*/Cargo.toml")):
        with toml_path.open("rb") as f:
            data = tomllib.load(f)
        pkg = data.get("package", {})
        name = pkg.get("name")
        if not name:
            continue
        deps: set[str] = set()
        for dep_name in data.get("dependencies", {}) or {}:
            deps.add(dep_name)
        for tgt in (data.get("target") or {}).values():
            if isinstance(tgt, dict):
                for dep_name in (tgt.get("dependencies") or {}):
                    deps.add(dep_name)
        for dep_name in (data.get("dev-dependencies") or {}):
            deps.add(dep_name)
        is_gpui = "gpui" in deps or any("gpui" in d for d in deps)
        crates[name] = CrateInfo(
            name=name,
            path=toml_path.parent,
            is_gpui=is_gpui,
        )
    return crates


def find_local_assert_helpers(raw_lines: list[str], clean_lines: list[str]) -> set[str]:
    helpers: set[str] = set()
    n = len(raw_lines)
    i = 0
    while i < n:
        m = FN_SIG_RE.match(raw_lines[i].strip())
        if not m:
            i += 1
            continue
        name = m.group(1)
        brace = 0
        found = False
        end = i
        for idx in range(i, n):
            for ch in clean_lines[idx]:
                if ch == "{":
                    brace += 1
                    found = True
                elif ch == "}":
                    brace -= 1
            if found and brace <= 0:
                end = idx
                break
        if found:
            body = "\n".join(raw_lines[i : end + 1])
            if ASSERT_RE.search(body):
                helpers.add(name)
            i = end + 1
        else:
            i += 1
    return helpers


def parse_tests_in_file(
    crate: CrateInfo,
    rs_path: pathlib.Path,
    root: pathlib.Path,
) -> list[TestFunction]:
    raw = rs_path.read_text(encoding="utf-8", errors="replace")
    clean = strip_comments_and_strings(raw)
    raw_lines = raw.splitlines()
    clean_lines = clean.splitlines()
    n = len(raw_lines)

    assert_helpers = find_local_assert_helpers(raw_lines, clean_lines)
    helper_call_re = (
        re.compile(r"\b(?:" + "|".join(re.escape(h) for h in sorted(assert_helpers)) + r")\s*\(")
        if assert_helpers
        else None
    )

    rel_to_crate = rs_path.relative_to(crate.path)
    is_integration = rel_to_crate.parts[0] == "tests"
    target_name = (
        rel_to_crate.stem
        if is_integration and len(rel_to_crate.parts) == 2
        else (rel_to_crate.parts[1] if is_integration and len(rel_to_crate.parts) > 2 else crate.name)
    )
    rel_file = str(rs_path.relative_to(root))

    results: list[TestFunction] = []
    i = 0
    while i < n:
        stripped = raw_lines[i].strip()
        if not TEST_ATTR_RE.match(stripped):
            i += 1
            continue

        is_gpui_test = "gpui::test" in stripped
        should_panic = False
        ignored = False

        attr_start = i
        j = i - 1
        while j >= 0:
            s = raw_lines[j].strip()
            if s.startswith("#!["):
                break
            if s.startswith("#[") or s.startswith("///"):
                attr_start = j
                j -= 1
            elif s.endswith("]") and not s.startswith("}") and not s.startswith(";"):
                depth = s.count("]") - s.count("[")
                m_idx = j - 1
                while m_idx >= 0 and depth > 0:
                    ms = raw_lines[m_idx].strip()
                    depth += ms.count("]") - ms.count("[")
                    if ms.startswith("#!["):
                        depth = -1
                        break
                    if ms.startswith("#[") and depth <= 0:
                        attr_start = m_idx
                        j = m_idx - 1
                        break
                    m_idx -= 1
                else:
                    break
                if depth < 0:
                    break
            else:
                break

        k = i + 1
        while k < n:
            s = raw_lines[k].strip()
            if s == "" or s.startswith("//"):
                k += 1
                continue
            if s.startswith("#["):
                if "should_panic" in s:
                    should_panic = True
                if "ignore" in s:
                    ignored = True
                if "gpui::test" in s:
                    is_gpui_test = True
                depth = s.count("[") - s.count("]")
                k += 1
                while k < n and depth > 0:
                    s2 = raw_lines[k].strip()
                    depth += s2.count("[") - s2.count("]")
                    k += 1
                continue
            break

        if k >= n:
            break

        fn_match = FN_SIG_RE.match(raw_lines[k].strip())
        if not fn_match:
            i = k + 1
            continue

        fn_name = fn_match.group(1)

        for idx in range(attr_start, k):
            s = raw_lines[idx].strip()
            if "should_panic" in s:
                should_panic = True
            if "ignore" in s:
                ignored = True
            if "gpui::test" in s:
                is_gpui_test = True

        brace_depth = 0
        found_open = False
        end_idx = k
        sig_lines: list[str] = []
        for idx in range(k, n):
            cline = clean_lines[idx]
            if not found_open:
                sig_lines.append(raw_lines[idx])
            for ch in cline:
                if ch == "{":
                    brace_depth += 1
                    found_open = True
                elif ch == "}":
                    brace_depth -= 1
            if found_open and brace_depth <= 0:
                end_idx = idx
                break
        if not found_open:
            i = k + 1
            continue

        sig_text = " ".join(s.strip() for s in sig_lines).split("{", 1)[0].strip()
        body_text = "\n".join(raw_lines[k : end_idx + 1])
        body_clean = "\n".join(clean_lines[k : end_idx + 1])
        body_inner = body_clean.split("{", 1)[-1]
        calls_helper = bool(helper_call_re and helper_call_re.search(body_inner))

        toks = frozenset(
            t for t in IDENT_RE.findall(body_clean) if t not in RUST_STOPWORDS and len(t) > 2
        )

        results.append(
            TestFunction(
                crate=crate.name,
                rel_file=rel_file,
                target_name=target_name,
                is_integration=is_integration,
                is_gpui_crate=crate.is_gpui,
                is_gpui_test=is_gpui_test,
                name=fn_name,
                start_line=k + 1,
                end_line=end_idx + 1,
                should_panic=should_panic,
                ignored=ignored,
                body=body_text,
                sig=sig_text,
                tokens=toks,
                calls_assert_helper=calls_helper,
            )
        )
        i = end_idx + 1

    return results


def unused_gpui_cx(fn: TestFunction) -> bool:
    if not fn.is_gpui_test:
        return False
    m = re.search(r"\(([^)]*)\)", fn.sig)
    if not m:
        return False
    for param in m.group(1).split(","):
        param = param.strip()
        if not param:
            continue
        pname = param.split(":")[0].strip().lstrip("mut ").strip()
        if pname.startswith("_"):
            return True
        if "TestAppContext" in param or pname == "cx":
            body_after_sig = fn.body.split("{", 1)[-1]
            if not re.search(rf"\b{re.escape(pname)}\b", body_after_sig):
                return True
    return False


def count_assertions(body: str) -> int:
    return len(ASSERT_RE.findall(body))


def score_tests(tests: list[TestFunction]) -> None:
    by_file: dict[str, list[TestFunction]] = collections.defaultdict(list)
    for t in tests:
        by_file[t.rel_file].append(t)

    for file_tests in by_file.values():
        file_mock_hits = sum(1 for t in file_tests if MOCK_THEATER_RE.search(t.body))
        file_is_mock_heavy = len(file_tests) >= 4 and (file_mock_hits / len(file_tests)) >= 0.40

        kept_token_sets: list[frozenset[str]] = []

        for t in file_tests:
            score = 0
            reasons: list[tuple[str, int]] = []
            keeps: list[tuple[str, int]] = []

            body_lines = [
                ln.strip()
                for ln in t.body.splitlines()[1:-1]
                if ln.strip() and not ln.strip().startswith("//")
            ]
            n_asserts = count_assertions(t.body)

            if n_asserts == 0 and not t.calls_assert_helper and not t.should_panic and not t.ignored:
                score += 90
                reasons.append(("NO_ASSERT", 90))
            elif n_asserts <= 2 and not t.calls_assert_helper and not t.should_panic:
                weak_hits = len(WEAK_ASSERT_ONLY_RE.findall(t.body))
                if weak_hits == n_asserts and len(body_lines) <= 12:
                    score += 45
                    reasons.append(("WEAK_ASSERT_ONLY", 45))

            if unused_gpui_cx(t):
                score += 65
                reasons.append(("UNUSED_GPUI_CX", 65))

            if RENDER_SMOKE_NAME_RE.search(t.name):
                score += 45
                reasons.append(("RENDER_SMOKE_ONLY", 45))

            if len(body_lines) <= 5 and not t.should_panic:
                score += 25
                reasons.append(("TRIVIAL_SHORT_BODY", 25))

            if REAL_SLEEP_TIMING_RE.search(t.body):
                w = 60 if PROCESS_SPAWN_RE.search(t.body) else 45
                score += w
                reasons.append(("REAL_SLEEP_FLAKY", w))

            if MOCK_THEATER_RE.search(t.body) or file_is_mock_heavy:
                w = 40 if MOCK_THEATER_RE.search(t.body) else 25
                score += w
                reasons.append(("MOCK_FAKE_THEATER", w))

            cosmetic_hits = len(COSMETIC_CHROME_RE.findall(t.body))
            if cosmetic_hits >= 2 or (t.is_gpui_crate and cosmetic_hits >= 1):
                w = 45 if cosmetic_hits >= 3 else 30
                score += w
                reasons.append(("COSMETIC_CHROME_ASSERT", w))

            if t.is_gpui_crate and t.crate not in APP_CRATES:
                score += 25
                reasons.append(("UI_PARITY_CRATE", 25))

            if t.is_gpui_crate and t.is_integration:
                score += 20
                reasons.append(("GPUI_BINARY_TAX", 20))

            if len(t.tokens) >= 6:
                max_sim = 0.0
                for prev in kept_token_sets:
                    inter = len(t.tokens & prev)
                    if inter == 0:
                        continue
                    union = len(t.tokens | prev)
                    sim = inter / union
                    if sim > max_sim:
                        max_sim = sim
                if max_sim >= 0.58:
                    score += 50
                    reasons.append(("NEAR_DUPLICATE_TEST", 50))

            if (t.crate, t.target_name) in CI_REQUIRED_TARGETS:
                score -= 250
                keeps.append(("CI_REQUIRED_TARGET", -250))

            if t.crate in APP_CRATES:
                score -= 120
                keeps.append(("APP_ENTRYPOINT", -120))

            if t.crate in SECURITY_CRATES:
                score -= 60
                keeps.append(("SECURITY_CRATE", -60))
            elif HIGH_SIGNAL_NAME_RE.search(t.name) or len(HIGH_SIGNAL_BODY_RE.findall(t.body)) >= 3:
                score -= 30
                keeps.append(("SECURITY_OR_INTEGRITY_INVARIANT", -30))

            if t.crate in NATIVE_FFI_CRATES:
                score -= 55
                keeps.append(("REAL_NATIVE_FFI", -55))

            if t.crate in CORE_DATA_CRATES:
                score -= 40
                keeps.append(("CORE_DATA_CRATE", -40))

            if not t.is_integration:
                score -= 30
                keeps.append(("NATIVE_UNIT_TEST", -30))

            t.score = score
            t.reasons = reasons
            t.keep_reasons = keeps

            if score < 50:
                kept_token_sets.append(t.tokens)


def collect_all_tests(root: pathlib.Path) -> tuple[dict[str, CrateInfo], list[TestFunction]]:
    crates = load_crates(root)
    all_tests: list[TestFunction] = []
    for _, info in sorted(crates.items()):
        for rs_path in sorted(info.path.rglob("*.rs")):
            rel = rs_path.relative_to(info.path)
            if rel.parts[0] in ("target", "benches", "examples"):
                continue
            all_tests.extend(parse_tests_in_file(info, rs_path, root))
    score_tests(all_tests)
    return crates, all_tests


def format_markdown_report(
    crates: dict[str, CrateInfo],
    tests: list[TestFunction],
    threshold: int,
) -> str:
    flagged = [t for t in tests if t.score >= threshold]
    kept = [t for t in tests if t.score < threshold]

    total_bins = {
        (t.crate, t.rel_file)
        for t in tests
        if t.is_integration and len(pathlib.Path(t.rel_file).parts) == 4
    }
    flagged_by_file: dict[str, list[TestFunction]] = collections.defaultdict(list)
    all_by_file: dict[str, list[TestFunction]] = collections.defaultdict(list)
    for t in tests:
        all_by_file[t.rel_file].append(t)
        if t.score >= threshold:
            flagged_by_file[t.rel_file].append(t)

    whole_purge_files = sorted(
        f for f, ft in all_by_file.items()
        if ft[0].is_integration and len(flagged_by_file[f]) == len(ft)
    )
    gpui_total = sum(1 for t in tests if t.is_gpui_crate)
    gpui_flagged = sum(1 for t in flagged if t.is_gpui_crate)

    rule_counts: collections.Counter[str] = collections.Counter()
    for t in flagged:
        for r, _ in t.reasons:
            rule_counts[r] += 1

    lines = [
        "# Low-Value Test Audit Report",
        "",
        f"- **Threshold:** `score >= {threshold}`",
        f"- **Total tests scanned:** {len(tests)}",
        f"- **Flagged low-value tests:** {len(flagged)} ({100.0 * len(flagged) / max(len(tests), 1):.1f}%)",
        f"- **Kept high-signal tests:** {len(kept)} ({100.0 * len(kept) / max(len(tests), 1):.1f}%)",
        f"- **GPUI crate tests flagged:** {gpui_flagged} / {gpui_total} ({100.0 * gpui_flagged / max(gpui_total, 1):.1f}%)",
        f"- **Integration test files 100% purgeable:** {len(whole_purge_files)} / {len(total_bins)}",
        "",
        "## Signal Breakdown (among flagged tests)",
        "",
        "| Signal | Flagged tests |",
        "|---|---:|",
    ]
    for rule, count in rule_counts.most_common():
        lines.append(f"| `{rule}` | {count} |")

    lines.extend([
        "",
        "## Per-Crate Summary (sorted by flagged count)",
        "",
        "| Crate | GPUI | Total | Flagged | Kept | Flagged % |",
        "|---|---:|---:|---:|---:|---:|",
    ])
    by_crate: dict[str, list[TestFunction]] = collections.defaultdict(list)
    for t in tests:
        by_crate[t.crate].append(t)

    crate_rows = []
    for cname, ctests in by_crate.items():
        cflag = sum(1 for t in ctests if t.score >= threshold)
        crate_rows.append((cflag, len(ctests), cname))
    for cflag, ctot, cname in sorted(crate_rows, reverse=True):
        if cflag == 0:
            continue
        info = crates[cname]
        pct = 100.0 * cflag / ctot
        lines.append(
            f"| `{cname}` | {'Y' if info.is_gpui else ''} | {ctot} | {cflag} | {ctot - cflag} | {pct:.0f}% |"
        )
    return "\n".join(lines) + "\n"


def self_test() -> int:
    sample_ui = '''
// parity: ShellTest::hoverShowsTooltip
#[gpui::test]
fn hover_shows_tooltip(_cx: &mut TestAppContext) {
    let fake = FakeTooltipHost::new();
    fake.hover("btn");
}
'''
    sample_core = '''
fn verify_roundtrip(raw: &str) {
    let parsed = parse_ass(raw).unwrap();
    assert_eq!(serialize_ass(&parsed), raw);
}

#[test]
fn roundtrip_ass_utf8_preserves_bom() {
    let raw = "\\u{feff}[Script Info]\\nTitle: Test\\n";
    let parsed = parse_ass(raw).unwrap();
    assert_eq!(parsed.events.len(), 0);
    assert_eq!(serialize_ass(&parsed), raw);
    verify_roundtrip(raw);
}
'''
    clean = strip_comments_and_strings(sample_ui)
    assert "FakeTooltipHost" in clean
    assert "hoverShowsTooltip" not in clean

    import tempfile
    with tempfile.TemporaryDirectory() as td:
        tmp = pathlib.Path(td)
        (tmp / "src/demo-ui/tests").mkdir(parents=True)
        (tmp / "src/demo-ui/Cargo.toml").write_text(
            '[package]\nname = "hikari-demo-ui"\n[dependencies]\ngpui = "0.1"\n',
            encoding="utf-8",
        )
        (tmp / "src/demo-ui/tests/ui_tests.rs").write_text(sample_ui, encoding="utf-8")

        (tmp / "src/ass/tests").mkdir(parents=True)
        (tmp / "src/ass/Cargo.toml").write_text(
            '[package]\nname = "hikari-ass"\n',
            encoding="utf-8",
        )
        (tmp / "src/ass/tests/roundtrip.rs").write_text(sample_core, encoding="utf-8")

        _, tests = collect_all_tests(tmp)
        assert len(tests) == 2, f"expected 2 tests, got {len(tests)}"
        by_name = {t.name: t for t in tests}
        assert by_name["hover_shows_tooltip"].score >= 150
        assert "NO_ASSERT" in dict(by_name["hover_shows_tooltip"].reasons)
        assert "UNUSED_GPUI_CX" in dict(by_name["hover_shows_tooltip"].reasons)
        assert by_name["roundtrip_ass_utf8_preserves_bom"].score < 0
        assert "SECURITY_OR_INTEGRITY_INVARIANT" in dict(by_name["roundtrip_ass_utf8_preserves_bom"].keep_reasons)
    print("audit_low_value_tests.py self-test OK")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=pathlib.Path, default=REPO_ROOT)
    parser.add_argument("--threshold", type=int, default=50)
    parser.add_argument("--list-purge", action="store_true")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    crates, tests = collect_all_tests(args.root)

    if args.list_purge:
        for t in sorted(tests, key=lambda x: (-x.score, x.rel_file, x.start_line)):
            if t.score >= args.threshold:
                reasons = ",".join(f"{r}({w:+d})" for r, w in t.reasons)
                print(f"{t.score}\t{t.crate}\t{t.rel_file}:{t.start_line}-{t.end_line}\t{t.name}\t{reasons}")
        return 0

    print(format_markdown_report(crates, tests, args.threshold))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
