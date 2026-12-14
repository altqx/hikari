"""Readers for the qt-final menus and hotkeys and the Rust menu, hotkey and handler tables."""

from __future__ import annotations

import dataclasses
import pathlib
import re
import subprocess

REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]
QT_TAG = "qt-final"
QT_MENU_BAR_FIRST_LINE = 3378


def git_show(path: str, rev: str = QT_TAG) -> str:
    return subprocess.run(
        ["git", "show", f"{rev}:{path}"],
        cwd=REPO_ROOT,
        check=True,
        capture_output=True,
        text=True,
    ).stdout


@dataclasses.dataclass
class QmlNode:
    type: str
    line: int
    props: dict[str, tuple[str, int]] = dataclasses.field(default_factory=dict)
    children: list["QmlNode"] = dataclasses.field(default_factory=list)
    slot: str | None = None

    def prop(self, name: str) -> str | None:
        hit = self.props.get(name)
        return hit[0] if hit else None

    def walk(self):
        yield self
        for child in self.children:
            yield from child.walk()


class _QmlScanner:
    def __init__(self, text: str, first_line: int = 1):
        self.text = text
        self.pos = 0
        self.first_line = first_line
        self.line_starts = [0] + [m.end() for m in re.finditer("\n", text)]

    def line_of(self, pos: int) -> int:
        lo, hi = 0, len(self.line_starts) - 1
        while lo < hi:
            mid = (lo + hi + 1) // 2
            if self.line_starts[mid] <= pos:
                lo = mid
            else:
                hi = mid - 1
        return lo + self.first_line

    def skip_ws(self, newlines: bool = True) -> None:
        t = self.text
        while self.pos < len(t):
            c = t[self.pos]
            if c == "/" and t.startswith("//", self.pos):
                end = t.find("\n", self.pos)
                self.pos = len(t) if end < 0 else end
            elif c == "/" and t.startswith("/*", self.pos):
                end = t.find("*/", self.pos)
                self.pos = len(t) if end < 0 else end + 2
            elif c in " \t\r;" or (newlines and c == "\n"):
                self.pos += 1
            else:
                return

    def skip_string(self) -> None:
        quote = self.text[self.pos]
        self.pos += 1
        while self.pos < len(self.text):
            c = self.text[self.pos]
            if c == "\\":
                self.pos += 2
                continue
            self.pos += 1
            if c == quote:
                return

    def read_expression(self) -> str:
        t = self.text
        start = self.pos
        depth = 0
        while self.pos < len(t):
            c = t[self.pos]
            if c in "\"'`":
                self.skip_string()
                continue
            if t.startswith("//", self.pos):
                end = t.find("\n", self.pos)
                self.pos = len(t) if end < 0 else end
                continue
            if t.startswith("/*", self.pos):
                end = t.find("*/", self.pos)
                self.pos = len(t) if end < 0 else end + 2
                continue
            if c in "([{":
                depth += 1
            elif c in ")]}":
                if depth == 0:
                    break
                depth -= 1
            elif depth == 0 and c in "\n;":
                tail = t[start : self.pos].rstrip()
                nxt = re.match(r"\s*(\S)", t[self.pos :])
                continues = tail.endswith(("?", ":", "&&", "||", "+", "-", ",", "(", "=", "!"))
                continues |= bool(nxt and nxt.group(1) in "?:.&|+")
                if c == ";" or not continues:
                    break
            self.pos += 1
            if depth == 0 and t[self.pos - 1] == "}" and t[start] == "{":
                break
        return t[start : self.pos].strip()

    def parse_body(self, node: QmlNode) -> None:
        t = self.text
        while True:
            self.skip_ws()
            if self.pos >= len(t):
                return
            if t[self.pos] == "}":
                self.pos += 1
                return
            m = re.compile(
                r"(?:(?:readonly|required|default)\s+)*property\s+[\w<>.]+\s+(\w+)\s*(:)?"
                r"|(signal|function|enum|component)\s+(\w+)"
                r"|([A-Z][\w.]*)\s*\{"
                r"|([\w.]+)\s*:"
                r"|(\w[\w.]*)\s+on\s+[\w.]+\s*\{"
            ).match(t, self.pos)
            if not m:
                end = t.find("\n", self.pos)
                self.pos = len(t) if end < 0 else end + 1
                continue
            line = self.line_of(self.pos)
            if m.group(1):
                self.pos = m.end()
                if m.group(2):
                    self.skip_ws(newlines=False)
                    self._value(node, m.group(1), line)
            elif m.group(3):
                self.pos = m.end()
                if m.group(3) == "component":
                    self.skip_ws()
                    if t.startswith(":", self.pos):
                        self.pos += 1
                    self.skip_ws()
                    cm = re.compile(r"[A-Z][\w.]*\s*\{").match(t, self.pos)
                    if cm:
                        self.pos = cm.end()
                        self.parse_body(QmlNode("component", line))
                    continue
                brace = t.find("{", self.pos)
                newline = t.find("\n", self.pos)
                if m.group(3) in ("function", "enum") and brace >= 0:
                    self.pos = brace
                    body = self.read_expression()
                    if m.group(3) == "function":
                        node.props["function " + m.group(4)] = (body, line)
                else:
                    self.pos = len(t) if newline < 0 else newline
            elif m.group(5):
                self.pos = m.end()
                child = QmlNode(m.group(5), line)
                self.parse_body(child)
                node.children.append(child)
            elif m.group(6):
                self.pos = m.end()
                self.skip_ws(newlines=False)
                self._value(node, m.group(6), line)
            else:
                self.pos = m.end()
                self.parse_body(QmlNode("behavior", line))

    def _value(self, node: QmlNode, name: str, line: int) -> None:
        om = re.compile(r"([A-Z][\w.]*)\s*\{").match(self.text, self.pos)
        if om:
            self.pos = om.end()
            child = QmlNode(om.group(1), self.line_of(om.start()), slot=name)
            self.parse_body(child)
            node.children.append(child)
            return
        node.props[name] = (self.read_expression(), line)


def parse_qml(text: str, first_line: int = 1) -> QmlNode:
    root = QmlNode("<root>", first_line)
    scanner = _QmlScanner(text, first_line)
    scanner.parse_body(root)
    return root


_TR = re.compile(r"""qsTr(?:anslate)?\(\s*(?:"[^"]*"\s*,\s*)?"((?:[^"\\]|\\.)*)"\s*""")


def qs_text(expr: str | None) -> str | None:
    if not expr:
        return None
    m = _TR.search(expr)
    if m:
        return m.group(1)
    m = re.fullmatch(r'"((?:[^"\\]|\\.)*)"', expr.strip())
    return m.group(1) if m else None


def clean_label(label: str | None) -> str:
    if not label:
        return ""
    return re.sub(r"&(?!&)", "", label).replace("&&", "&").replace("\\u2026", "…").strip()


@dataclasses.dataclass
class QtRow:
    path: list[str]
    label: str
    command: str | None
    help: str
    trigger: str
    line: int
    kind: str
    enabled: str | None = None
    checkable: bool = False
    file: str = "Main.qml"


def _short(expr: str | None, limit: int = 140) -> str:
    if not expr:
        return ""
    expr = re.sub(r"\s+", " ", expr).strip()
    if expr.startswith("{") and expr.endswith("}"):
        expr = expr[1:-1].strip()
    return expr if len(expr) <= limit else expr[: limit - 1] + "…"


class QtMenus:
    def __init__(self):
        self.main_text = git_show("src/ui/Main.qml")
        self.main = parse_qml(self.main_text)
        self.actions = {
            n.prop("id"): n for n in self.main.walk() if n.type == "Action" and n.prop("id")
        }
        lines = self.main_text.splitlines(keepends=True)
        lo = QT_MENU_BAR_FIRST_LINE
        self.menu_bar = parse_qml("".join(lines[lo - 1 :]), lo)
        self._component_cache: dict[str, QmlNode | None] = {}

    def component(self, name: str) -> QmlNode | None:
        if name not in self._component_cache:
            try:
                root = parse_qml(git_show(f"src/ui/{name}.qml"))
                self._component_cache[name] = root.children[0] if root.children else None
            except subprocess.CalledProcessError:
                self._component_cache[name] = None
        return self._component_cache[name]

    def top_menus(self) -> list[tuple[str, int, list[QtRow]]]:
        out = []
        bars = [n for n in self.menu_bar.walk() if n.type == "TitleBarMenus"]
        for item in bars[0].children:
            if item.type == "TitleBarMenuItem":
                menu = next((c for c in item.children if c.slot == "menu"), None)
            elif item.type == "ShellMenu":
                menu = item
            else:
                continue
            if menu is None:
                continue
            title = clean_label(qs_text(menu.prop("title")))
            rows: list[QtRow] = []
            self._collect(menu, [title], rows, depth=0)
            out.append((title, menu.line, rows))
        return out

    def _items_of(self, menu: QmlNode) -> list[QmlNode]:
        items = []
        for child in menu.children:
            if child.slot == "lazyContent" or child.type == "MenuContent":
                items.extend(child.children)
            elif child.slot in (None, "lazyContent"):
                items.append(child)
        return items

    def _row(self, node: QmlNode, path: list[str], kind: str) -> QtRow:
        action = next((c for c in node.children if c.slot == "action"), None)
        action = action or self.actions.get(node.prop("action") or "")
        label = qs_text(node.prop("text")) or qs_text(node.prop("title"))
        if not label and action is not None:
            label = qs_text(action.prop("text"))
        help_text = qs_text(node.prop("help")) or (qs_text(action.prop("help")) if action else None)
        trigger = node.prop("onTriggered")
        if not trigger and action is not None:
            trigger = action.prop("onTriggered")
            if trigger:
                trigger = f"[{node.prop('action')}] {trigger}"
        checkable = (node.prop("checkable") or "").strip() == "true" or bool(
            action is not None and (action.prop("checkable") or "").strip() == "true"
        )
        command = node.prop("command")
        if command and not command.startswith('"'):
            command = f"<dynamic: {command}>"
        elif command:
            command = command.strip('"')
        return QtRow(
            path=path,
            label=clean_label(label),
            command=command,
            help=help_text or "",
            trigger=_short(trigger),
            line=node.line,
            kind=kind,
            enabled=node.prop("enabled"),
            checkable=checkable,
        )

    def _collect(self, menu: QmlNode, path: list[str], rows: list[QtRow], depth: int) -> None:
        for node in self._items_of(menu):
            t = node.type
            if t in ("MenuSeparator", "MenuHeading"):
                continue
            if t.endswith("Item"):
                rows.append(self._row(node, path, "item"))
            elif t in ("ShellMenu", "Menu") or t.endswith("Menu"):
                title = clean_label(qs_text(node.prop("title")))
                comp = None if t in ("ShellMenu", "Menu") else self.component(t)
                if not title and comp is not None:
                    title = clean_label(qs_text(comp.prop("title")))
                title = title or t
                sub = self._row(node, path, "submenu")
                sub.label = title
                rows.append(sub)
                own = self._items_of(node)
                if own:
                    self._collect(node, path + [title], rows, depth + 1)
                elif comp is not None and depth < 3:
                    before = len(rows)
                    self._collect(comp, path + [title], rows, depth + 1)
                    for r in rows[before:]:
                        r.file = f"{t}.qml"
            elif t == "Instantiator":
                delegate = next((c for c in node.children if c.slot == "delegate"), None)
                model = _short(node.prop("model"), 60)
                if delegate is None:
                    continue
                if delegate.type in ("ShellMenu", "Menu"):
                    row = self._row(delegate, path, "dynamic")
                    row.label = row.label or f"(one submenu per {model})"
                    rows.append(row)
                    self._collect(delegate, path + [row.label], rows, depth + 1)
                else:
                    row = self._row(delegate, path, "dynamic")
                    row.label = f"(one row per {model})" + (f" — {row.label}" if row.label else "")
                    rows.append(row)
            elif t in ("Repeater",):
                continue
            else:
                comp = self.component(t)
                if comp is not None and depth < 3:
                    before = len(rows)
                    self._collect(comp, path, rows, depth + 1)
                    if len(rows) == before:
                        rows.append(QtRow(path, f"({t} entries)", None, "", "", node.line, "dynamic"))
                    else:
                        for r in rows[before:]:
                            r.file = f"{t}.qml"


@dataclasses.dataclass
class QtHotkeys:
    symbol_to_id: dict[str, int]
    names: dict[int, str]
    defaults: list[tuple[int, str, str, str]]

    @classmethod
    def load(cls) -> "QtHotkeys":
        src = git_show("src/application/hotkeys.cpp")
        actions = src[src.index("kActions[]") : src.index("kNames[]")]
        names_block = src[src.index("kNames[]") : src.index("struct DefaultRow")]
        symbol_to_id = {s: int(i) for s, i in re.findall(r'\{"(\w+)",\s*(\d+)\}', actions)}
        names = {int(i): n for i, n in re.findall(r'\{(\d+),\s*"((?:[^"\\]|\\.)*)"\}', names_block)}
        defaults = [
            (int(i), w.removesuffix("Hotkey"), n, a)
            for i, w, n, a in re.findall(
                r'\{(\d+),\s*(\w+Hotkey),\s*"((?:[^"\\]|\\.)*)",\s*"((?:[^"\\]|\\.)*)"\}', src
            )
        ]
        return cls(symbol_to_id, names, defaults)


@dataclasses.dataclass
class RustMenuRow:
    path: list[str]
    kind: str
    command: str | None
    ftl: str
    line: int


def parse_rust_menu_bar(text: str) -> list[tuple[str, str, int, list[RustMenuRow]]]:
    tokens = re.finditer(
        r'TopMenu::new\(\s*"([^"]+)",\s*"([^"]+)"'
        r'|MenuItem::command\(\s*"([^"]+)",\s*"([^"]+)"'
        r'|MenuItem::label_only\(\s*"([^"]+)"'
        r'|MenuItem::submenu\(\s*"([^"]+)",\s*"([^"]+)"'
        r"|MenuItem::Separator"
        r"|vec!\["
        r"|\]",
        text,
    )
    menus: list[tuple[str, str, int, list[RustMenuRow]]] = []
    stack: list[str] = []
    pending: str | None = None
    for m in tokens:
        line = text.count("\n", 0, m.start()) + 1
        tok = m.group(0)
        if tok.startswith("TopMenu::new"):
            menus.append((m.group(1), m.group(2), line, []))
            pending = m.group(2)
        elif tok.startswith("MenuItem::command"):
            menus[-1][3].append(RustMenuRow(list(stack), "command", m.group(3), m.group(4), line))
        elif tok.startswith("MenuItem::label_only"):
            menus[-1][3].append(RustMenuRow(list(stack), "label-only", None, m.group(5), line))
        elif tok.startswith("MenuItem::submenu"):
            menus[-1][3].append(RustMenuRow(list(stack), "submenu", m.group(6), m.group(7), line))
            pending = m.group(7)
        elif tok == "vec![":
            stack.append(pending or "?")
            pending = None
        elif tok == "]" and stack:
            stack.pop()
    for _, _, _, rows in menus:
        for r in rows:
            r.path = r.path[2:]
    return menus


def load_ftl(locale_dir: pathlib.Path) -> dict[str, str]:
    out: dict[str, str] = {}
    for path in sorted(locale_dir.glob("*.ftl")):
        key = None
        for line in path.read_text(encoding="utf-8").splitlines():
            m = re.match(r"^([A-Za-z][\w-]*)\s*=\s*(.*)$", line)
            if m:
                key = m.group(1)
                out[key] = m.group(2).strip()
            elif key and line.startswith((" ", "\t")) and not out[key] and not line.strip().startswith(("[", "*", ".")):
                out[key] = line.strip()
            elif not line.startswith((" ", "\t")):
                key = None
    return out


def load_rust_hotkeys(data_rs: str) -> tuple[dict[str, int], list[tuple[int, str, str, str]]]:
    actions = re.findall(r'symbol:\s*"(\w+)",\s*id:\s*(\d+)', data_rs)
    defaults = re.findall(
        r'id:\s*(\d+),\s*window:\s*HotkeyWindow::(\w+),\s*name:\s*"((?:[^"\\]|\\.)*)",\s*accel:\s*"((?:[^"\\]|\\.)*)"',
        data_rs,
    )
    return {s: int(i) for s, i in actions}, [(int(i), w, n, a) for i, w, n, a in defaults]


@dataclasses.dataclass
class HandlerSite:
    file: str
    line: int


def _strip_test_modules(text: str) -> str:
    cut = re.search(r"#\[cfg\(test\)\]\s*mod \w+", text)
    return text[: cut.start()] if cut else text


def _loop_tables(text: str, registrars: list[str]):
    for m in re.finditer(r"for\s+[^{;]*?\s+in\s+(\[|&?\[|\w+)", text):
        if m.group(1).endswith("["):
            depth, i = 0, m.end() - 1
            while i < len(text):
                depth += text[i] == "["
                depth -= text[i] == "]"
                i += 1
                if depth == 0:
                    break
            table = text[m.end() : i]
        else:
            table_def = re.search(rf"(?:const|static|let)\s+{m.group(1)}\s*(?::[^=]*)?=\s*&?\[(.*?)\];", text, re.S)
            if not table_def:
                continue
            table, i = table_def.group(1), m.end()
        body_open = text.find("{", i)
        depth, j = 0, body_open
        while 0 <= j < len(text):
            depth += text[j] == "{"
            depth -= text[j] == "}"
            j += 1
            if depth == 0:
                break
        if any(f"{r}(" in text[body_open:j] for r in registrars):
            yield table, text.count("\n", 0, m.start()) + 1


def scan_handlers(src_root: pathlib.Path, known_ids: set[str]) -> dict[str, HandlerSite]:
    consts: dict[str, str] = {}
    files = [p for p in src_root.rglob("*.rs") if "/tests/" not in p.as_posix() and "/target/" not in p.as_posix()]
    texts = {}
    for path in files:
        text = _strip_test_modules(path.read_text(encoding="utf-8", errors="replace"))
        texts[path] = text
        for name, value in re.findall(r'const\s+(\w+)\s*:\s*&(?:\'static\s+)?str\s*=\s*"([^"]+)"', text):
            consts.setdefault(name, value)
    out: dict[str, HandlerSite] = {}
    for path, text in texts.items():
        if "register_handler(" not in text or path.as_posix().endswith("shell/src/commands.rs"):
            continue
        rel = path.relative_to(REPO_ROOT).as_posix()
        for m in re.finditer(r"register_handler\(\s*(\"[^\"]+\"|\w+)", text):
            arg = m.group(1)
            ident = arg.strip('"') if arg.startswith('"') else consts.get(arg)
            if ident:
                out.setdefault(ident, HandlerSite(rel, text.count("\n", 0, m.start()) + 1))
        helpers = [
            h for h in re.findall(r"fn (\w+)\s*(?:<[^>]*>)?\(", text)
            if re.search(rf"fn {h}\b[^{{]*\{{(?:(?!\nfn ).)*?register_handler\(\s*id\b", text, re.S)
        ]
        for helper in helpers:
            for m in re.finditer(rf"\b{helper}\(\s*[^;]*?\"([A-Z][A-Z0-9_]+)\"", text):
                if m.group(1) in known_ids:
                    out.setdefault(m.group(1), HandlerSite(rel, text.count("\n", 0, m.start()) + 1))
        for table, line in _loop_tables(text, ["register_handler", *helpers]):
            for lit in re.findall(r'"([A-Za-z][\w.]+)"', table):
                if lit in known_ids:
                    out.setdefault(lit, HandlerSite(rel, line))
            for name in re.findall(r"\b([A-Z][A-Z0-9_]+)\b", table):
                if consts.get(name) in known_ids:
                    out.setdefault(consts[name], HandlerSite(rel, line))
    for table_file, pattern, rel, line in INDIRECT_TABLES:
        text = (REPO_ROOT / table_file).read_text(encoding="utf-8")
        for ident in re.findall(pattern, text):
            if ident in known_ids:
                out.setdefault(ident, HandlerSite(rel, line))
    return out


INDIRECT_TABLES = [
    ("src/visual-tools/src/tools.rs", r'hotkey:\s*"(\w+)"', "src/visual-overlay/src/commands.rs", 24),
]
