#!/usr/bin/env python3
"""Check UI crates for user-visible literals outside .ftl (#1963)."""
from __future__ import annotations

import argparse
import dataclasses
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
UI_DEPS = {"gpui", "gpui-component", "hikari-shell", "hikari-dock"}
ALLOWLIST_REL = Path("i18n/ui-strings-allow.tsv")

DISPLAY_METHODS = {
    "child",
    "children",
    "label",
    "title",
    "placeholder",
    "tooltip",
    "aria_label",
    "with_detail",
    "with_action",
}
DISPLAY_FIELDS = {
    "title",
    "label",
    "text",
    "message",
    "body",
    "placeholder",
    "tooltip",
    "caption",
    "heading",
    "description",
    "empty_text",
    "dock_back",
    "float_panel",
    "empty_sidebar",
    "floating_window_prefix",
    "confirm_label",
    "cancel_label",
}
TEXT_CTORS = {
    "SharedString": {"from", "new", "new_static"},
    "EmptyStateView": {"new"},
}

STRING_OPEN_RE = re.compile(r'[bc]?(?:r(#*))?"')
FMT_PLACEHOLDER_RE = re.compile(r"\{[^{}]*\}")
SETTING_OR_PATH_RE = re.compile(r"^[a-z][a-z0-9_]*(\.[a-zA-Z0-9_]+)+$")
UPPER_CONST_RE = re.compile(r"^[A-Z][A-Z0-9_]{2,}$")
FILE_EXT_RE = re.compile(r"^\*?(\.[a-zA-Z0-9]{1,8})+$")
URL_OR_SCHEME_RE = re.compile(r"^[a-z][a-z0-9+.-]*://")
NON_UI_ATTR_NAMES = {"id", "name", "icon", "command", "command_id"}


@dataclasses.dataclass(frozen=True)
class Token:
    kind: str  # ident, str, punct, num
    value: str
    line: int


@dataclasses.dataclass(frozen=True)
class AllowRow:
    path: str
    literal: str
    reason: str
    line: int


def unescape_tsv(text: str) -> str:
    out: list[str] = []
    i = 0
    while i < len(text):
        if text[i] == "\\" and i + 1 < len(text):
            nxt = text[i + 1]
            if nxt == "n":
                out.append("\n")
            elif nxt == "t":
                out.append("\t")
            elif nxt == "r":
                out.append("\r")
            elif nxt == "\\":
                out.append("\\")
            else:
                out.append("\\" + nxt)
            i += 2
        else:
            out.append(text[i])
            i += 1
    return "".join(out)


def decode_rust_string(raw: str) -> str:
    out: list[str] = []
    i = 0
    n = len(raw)
    while i < n:
        ch = raw[i]
        if ch != "\\" or i + 1 >= n:
            out.append(ch)
            i += 1
            continue
        nxt = raw[i + 1]
        if nxt == "n":
            out.append("\n")
            i += 2
        elif nxt == "r":
            out.append("\r")
            i += 2
        elif nxt == "t":
            out.append("\t")
            i += 2
        elif nxt == "0":
            out.append("\0")
            i += 2
        elif nxt in ('"', "'", "\\"):
            out.append(nxt)
            i += 2
        elif nxt == "\n":
            i += 2
            while i < n and raw[i] in (" ", "\t", "\r", "\n"):
                i += 1
        elif nxt == "u" and i + 2 < n and raw[i + 2] == "{":
            end = raw.find("}", i + 3)
            if end != -1:
                try:
                    out.append(chr(int(raw[i + 3 : end].replace("_", ""), 16)))
                    i = end + 1
                    continue
                except ValueError:
                    pass
            out.append(ch)
            i += 1
        elif nxt == "x" and i + 3 < n:
            try:
                out.append(chr(int(raw[i + 2 : i + 4], 16)))
                i += 4
                continue
            except ValueError:
                pass
            out.append(ch)
            i += 1
        else:
            out.append(nxt)
            i += 2
    return "".join(out)


def tokenize_rust(source: str) -> list[Token]:
    tokens: list[Token] = []
    i = 0
    n = len(source)
    line = 1

    while i < n:
        ch = source[i]
        if ch == "\n":
            line += 1
            i += 1
            continue
        if ch in (" ", "\t", "\r"):
            i += 1
            continue
        if ch == "/" and i + 1 < n and source[i + 1] == "/":
            end = source.find("\n", i + 2)
            i = n if end == -1 else end
            continue
        if ch == "/" and i + 1 < n and source[i + 1] == "*":
            depth = 1
            i += 2
            while i < n and depth > 0:
                if source[i] == "\n":
                    line += 1
                    i += 1
                elif source[i : i + 2] == "/*":
                    depth += 1
                    i += 2
                elif source[i : i + 2] == "*/":
                    depth -= 1
                    i += 2
                else:
                    i += 1
            continue
        opening = STRING_OPEN_RE.match(source, i)
        if opening:
            start = end = opening.end()
            hashes = opening[1]
            if hashes is None:
                while end < n and source[end] != '"':
                    end += 2 if source[end] == "\\" else 1
                val = decode_rust_string(source[start:end])
                i = end + 1
            else:
                end = source.find('"' + hashes, start)
                if end == -1:
                    end = n
                val = source[start:end]
                i = end + 1 + len(hashes)
            tokens.append(Token("num", "bytes", line) if ch in ("b", "c") else Token("str", val, line))
            line += source.count("\n", start, end)
            continue
        if ch == "'":
            if i + 1 < n and source[i + 1] == "\\":
                end = source.find("'", i + 2)
                if end != -1 and end - i <= 12:
                    i = end + 1
                    tokens.append(Token("num", "char", line))
                    continue
            elif i + 2 < n and source[i + 2] == "'":
                i += 3
                tokens.append(Token("num", "char", line))
                continue
            i += 1
            while i < n and (source[i].isalnum() or source[i] == "_"):
                i += 1
            tokens.append(Token("punct", "'", line))
            continue
        if ch.isalpha() or ch == "_":
            start = i
            while i < n and (source[i].isalnum() or source[i] == "_"):
                i += 1
            tokens.append(Token("ident", source[start:i], line))
            continue
        if ch.isdigit():
            start = i
            while i < n and (source[i].isalnum() or source[i] in ("_", ".")):
                i += 1
            tokens.append(Token("num", source[start:i], line))
            continue
        if source[i : i + 2] in ("::", "->", "=>", ".."):
            tokens.append(Token("punct", source[i : i + 2], line))
            i += 2
            continue
        tokens.append(Token("punct", ch, line))
        i += 1

    return tokens


def strip_cfg_test_items(tokens: list[Token]) -> list[Token]:
    """Drops items annotated with #[cfg(test)] (including mod tests { ... })."""
    out: list[Token] = []
    i = 0
    n = len(tokens)
    while i < n:
        if (
            tokens[i].kind == "punct"
            and tokens[i].value == "#"
            and i + 5 < n
            and tokens[i + 1].value == "["
            and tokens[i + 2].kind == "ident"
            and tokens[i + 2].value == "cfg"
            and tokens[i + 3].value == "("
        ):
            j = i + 4
            depth = 1
            cfg_idents: list[str] = []
            while j < n and depth > 0:
                if tokens[j].value == "(":
                    depth += 1
                elif tokens[j].value == ")":
                    depth -= 1
                elif tokens[j].kind == "ident":
                    cfg_idents.append(tokens[j].value)
                j += 1
            is_cfg_test = cfg_idents == ["test"] and j < n and tokens[j].value == "]"
            if is_cfg_test:
                j += 1
                while j + 1 < n and tokens[j].value == "#" and tokens[j + 1].value == "[":
                    j += 2
                    bdepth = 1
                    while j < n and bdepth > 0:
                        if tokens[j].value == "[":
                            bdepth += 1
                        elif tokens[j].value == "]":
                            bdepth -= 1
                        j += 1
                while j < n:
                    if tokens[j].value == ";":
                        j += 1
                        break
                    if tokens[j].value == "{":
                        brace = 1
                        j += 1
                        while j < n and brace > 0:
                            if tokens[j].value == "{":
                                brace += 1
                            elif tokens[j].value == "}":
                                brace -= 1
                            j += 1
                        break
                    j += 1
                i = j
                continue
        out.append(tokens[i])
        i += 1
    return out


def is_user_visible_literal(text: str) -> bool:
    stripped = FMT_PLACEHOLDER_RE.sub("", text).strip()
    if sum(ch.isalpha() for ch in stripped) < 2:
        return False
    if SETTING_OR_PATH_RE.match(stripped):
        return False
    if UPPER_CONST_RE.match(stripped):
        return False
    if FILE_EXT_RE.match(stripped):
        return False
    if URL_OR_SCHEME_RE.match(stripped):
        return False
    return True


def is_string_expr(tokens: list[Token], pos: int) -> tuple[bool, int, int]:
    """Matches `"..."` or `format!("...", ...)` with optional `.into()`/`.to_string()`/`.to_owned()`.

    Returns `(matched, string_token_index, end_index)`.
    """
    n = len(tokens)
    if pos >= n:
        return False, pos, pos
    if tokens[pos].kind == "str":
        str_idx = pos
        end = pos + 1
    elif (
        pos + 4 < n
        and tokens[pos].kind == "ident"
        and tokens[pos].value == "format"
        and tokens[pos + 1].value == "!"
        and tokens[pos + 2].value == "("
        and tokens[pos + 3].kind == "str"
    ):
        str_idx = pos + 3
        depth = 1
        j = pos + 3
        while j < n and depth > 0:
            if tokens[j].value == "(":
                depth += 1
            elif tokens[j].value == ")":
                depth -= 1
            j += 1
        if depth != 0:
            return False, pos, pos
        end = j
    else:
        return False, pos, pos

    if (
        end + 3 < n
        and tokens[end].value == "."
        and tokens[end + 1].kind == "ident"
        and tokens[end + 1].value in ("into", "to_string", "to_owned")
        and tokens[end + 2].value == "("
        and tokens[end + 3].value == ")"
    ):
        end += 4
    return True, str_idx, end


def find_user_visible_literals(tokens: list[Token]) -> list[tuple[int, str, str]]:
    """Returns (line, literal, sink_description) for hardcoded UI literals."""
    hits: list[tuple[int, str, str]] = []
    seen: set[tuple[int, str]] = set()
    n = len(tokens)

    def record(tok: Token, sink: str) -> None:
        if not is_user_visible_literal(tok.value):
            return
        key = (tok.line, tok.value)
        if key not in seen:
            seen.add(key)
            hits.append((tok.line, tok.value, sink))

    i = 0
    while i < n:
        t = tokens[i]

        if (
            t.kind == "punct"
            and t.value == "."
            and i + 3 < n
            and tokens[i + 1].kind == "ident"
            and (
                tokens[i + 1].value in DISPLAY_METHODS
                or tokens[i + 1].value.startswith("a11y_")
            )
            and tokens[i + 2].value == "("
        ):
            method = tokens[i + 1].value
            arg_idx = i + 3
            if method == "children" and arg_idx < n and tokens[arg_idx].value == "[":
                j = arg_idx + 1
                depth = 1
                while j < n and depth > 0:
                    if tokens[j].value == "[":
                        depth += 1
                    elif tokens[j].value == "]":
                        depth -= 1
                    elif depth == 1:
                        ok, sidx, end = is_string_expr(tokens, j)
                        if ok:
                            record(tokens[sidx], f".{method}([...])")
                            j = end
                            continue
                    j += 1
            else:
                ok, sidx, end = is_string_expr(tokens, arg_idx)
                if ok and end < n and tokens[end].value in (")", ","):
                    record(tokens[sidx], f".{method}(...)")

        if (
            t.kind == "ident"
            and t.value in TEXT_CTORS
            and i + 5 < n
            and tokens[i + 1].value == "::"
            and tokens[i + 2].kind == "ident"
            and tokens[i + 2].value in TEXT_CTORS[t.value]
            and tokens[i + 3].value == "("
            and not _is_element_id_arg(tokens, i)
        ):
            ok, sidx, end = is_string_expr(tokens, i + 4)
            if ok and end < n and tokens[end].value == ")":
                record(tokens[sidx], f"{t.value}::{tokens[i + 2].value}(...)")

        if (
            t.kind == "ident"
            and t.value in DISPLAY_FIELDS
            and i + 2 < n
            and tokens[i + 1].value == ":"
            and (i == 0 or tokens[i - 1].value in ("{", ","))
        ):
            val_idx = i + 2
            if (
                val_idx + 2 < n
                and tokens[val_idx].kind == "ident"
                and tokens[val_idx].value == "Some"
                and tokens[val_idx + 1].value == "("
            ):
                ok, sidx, end = is_string_expr(tokens, val_idx + 2)
                if ok and end < n and tokens[end].value == ")":
                    record(tokens[sidx], f"{t.value}: Some(...)")
            else:
                ok, sidx, end = is_string_expr(tokens, val_idx)
                if ok and end < n and tokens[end].value in (",", "}"):
                    record(tokens[sidx], f"{t.value}: ...")

        i += 1

    return hits


def _is_element_id_arg(tokens: list[Token], pos: int) -> bool:
    if pos < 2 or tokens[pos - 1].value != "(":
        return False
    if pos >= 3 and tokens[pos - 3].value == "." and tokens[pos - 2].value == "id":
        return True
    if (
        pos >= 4
        and tokens[pos - 3].value == "::"
        and (
            (tokens[pos - 4].value == "ElementId" and tokens[pos - 2].value == "Name")
            or (tokens[pos - 4].value == "Button" and tokens[pos - 2].value == "new")
        )
    ):
        return True
    return False


def read_allowlist(path: Path) -> tuple[list[AllowRow], list[str]]:
    errors: list[str] = []
    rows: list[AllowRow] = []
    if not path.exists():
        return rows, [f"missing allowlist: {path}"]
    seen_header = False
    seen_keys: set[tuple[str, str]] = set()
    for lineno, raw_line in enumerate(path.read_text(encoding="utf-8").splitlines(), start=1):
        if not raw_line.strip() or raw_line.startswith("#"):
            continue
        if not seen_header:
            if raw_line != "path\tliteral\treason":
                errors.append(f"{path}:{lineno}: expected header `path\\tliteral\\treason`")
                return [], errors
            seen_header = True
            continue
        parts = raw_line.split("\t")
        if len(parts) != 3 or not parts[0].strip() or not parts[1] or not parts[2].strip():
            errors.append(f"{path}:{lineno}: expected 3 non-empty tab-separated columns (path, literal, reason)")
            continue
        rel_path = parts[0].strip().replace("\\", "/")
        literal = unescape_tsv(parts[1])
        reason = parts[2].strip()
        key = (rel_path, literal)
        if key in seen_keys:
            errors.append(f"{path}:{lineno}: duplicate allowlist entry for ({rel_path}, {literal!r})")
            continue
        seen_keys.add(key)
        rows.append(AllowRow(rel_path, literal, reason, lineno))
    if not seen_header:
        errors.append(f"{path}: missing header `path\\tliteral\\treason`")
    return rows, errors


def discover_ui_crates(root: Path) -> list[Path]:
    ui_crates: list[Path] = []
    for manifest in sorted((root / "src").glob("*/Cargo.toml")):
        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        deps = set(data.get("dependencies", {}).keys())
        if deps & UI_DEPS:
            ui_crates.append(manifest.parent)
    return ui_crates


def check_repo(root: Path) -> tuple[list[str], dict[str, int]]:
    problems: list[str] = []
    allow_rows, allow_errors = read_allowlist(root / ALLOWLIST_REL)
    problems.extend(allow_errors)
    allow_lookup = {(r.path, r.literal): r for r in allow_rows}
    used_allows: set[tuple[str, str]] = set()

    ui_crates = discover_ui_crates(root)
    ui_files_checked = 0

    for crate_dir in ui_crates:
        for rs_file in sorted((crate_dir / "src").rglob("*.rs")):
            rel = rs_file.relative_to(root).as_posix()
            tokens = strip_cfg_test_items(tokenize_rust(rs_file.read_text(encoding="utf-8")))

            ui_files_checked += 1
            for line, literal, sink in find_user_visible_literals(tokens):
                key = (rel, literal)
                if key in allow_lookup:
                    used_allows.add(key)
                    continue
                problems.append(
                    f"{rel}:{line}: user-visible literal {literal!r} in `{sink}` "
                    f"(move to i18n/locales/en/*.ftl or add to {ALLOWLIST_REL.as_posix()} with a reason)"
                )

    for row in allow_rows:
        if (row.path, row.literal) not in used_allows:
            problems.append(
                f"{ALLOWLIST_REL}:{row.line}: "
                f"stale allowlist entry ({row.path}, {row.literal!r}) matches no UI literal"
            )

    stats = {
        "ui_crates": len(ui_crates),
        "ui_files": ui_files_checked,
        "allow_entries": len(allow_rows),
    }
    return problems, stats


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    args = parser.parse_args(argv)
    problems, stats = check_repo(args.root.resolve())
    if problems:
        for p in problems:
            print(p, file=sys.stderr)
        print(f"check-ui-strings failed ({len(problems)} issue(s))", file=sys.stderr)
        return 1
    print(
        f"OK: {stats['ui_crates']} UI crates ({stats['ui_files']} files, "
        f"{stats['allow_entries']} allowlisted)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
