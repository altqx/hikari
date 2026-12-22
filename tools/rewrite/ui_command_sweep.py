#!/usr/bin/env python3
"""Runs every command of the app and records what each one answers.

    python3 tools/rewrite/ui_command_sweep.py --binary target/debug/hikarisub --out out/ui-sweep

See "UI sweep" in docs/testing.md.
"""

from __future__ import annotations

import argparse
import dataclasses
import json
import os
import pathlib
import re
import shlex
import shutil
import signal
import subprocess
import sys
import time

REPO = pathlib.Path(__file__).resolve().parents[2]
UI_XVFB = pathlib.Path(os.environ.get("UI_XVFB") or REPO / "tools/rewrite/ui_xvfb")
SAMPLE_ASS = """[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080
WrapStyle: 0

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,60,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,3,0,2,40,40,40,1
Style: Sign,Arial,48,&H0000FFFF,&H000000FF,&H00000000,&H00000000,1,0,0,0,100,100,0,0,1,2,0,8,40,40,40,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.50,0:00:02.00,Default,Ann,0,0,0,,First line of the sweep sample.
Dialogue: 0,0:00:02.10,0:00:04.00,Default,Bo,0,0,0,,{\\i1}Second{\\i0} line with a tag.
Dialogue: 1,0:00:04.20,0:00:06.00,Sign,,0,0,0,,{\\pos(960,200)}A sign
Comment: 0,0:00:06.10,0:00:07.00,Default,,0,0,0,,A comment line
Dialogue: 0,0:00:07.20,0:00:09.00,Default,Ann,0,0,0,karaoke,{\\k20}ka{\\k30}ra{\\k25}o{\\k40}ke
"""

LINK_OPENERS = ("xdg-open", "gio", "gnome-open", "kde-open", "kde-open6", "wslview", "firefox", "chromium", "google-chrome", "google-chrome-stable")
LAST = (
    "GLOBAL_REMOVE_SUBS",
    "GLOBAL_CLOSE_PAGE",
    "GLOBAL_CLOSE_TAB",
    "GLOBAL_CLOSE_PROJECT",
    "GLOBAL_NEW_WINDOW",
    "GLOBAL_CLOSE_WINDOW",
    "GLOBAL_QUIT",
)
UI_WORDS = re.compile(r"OPEN|SHOW|SETTINGS|PALETTE|HELP|ABOUT|HELPERS|ANSI|HISTORY|SEARCH|FIND_REPLACE|JUMP_TO|DETAILS|PLUGINS|MANAGER|PROPERTIES|COLLECTOR|ATTACHMENTS|RESAMPLE|GETTING_STARTED|EXPLORER|NODE_EFFECTS|FULL_SCREEN|SPELL|KANJI|QC_NOTES|ASPECT|DUMMY|TIMING_ASSISTANT|BLUR_AND_GLOW_LAYERS$|TYPESETTING_GRAPH|ALIGN_TO_VIDEO|TRACK_COLOUR|FIND_FADE|APPLY_MOTION|PERSPECTIVE|EXTEND_TRACKED|SET_NEW_FPS|SUBS_FROM_MKV|IMPORT|SAVE_.*AS|EXPORT|CHECK_FOR_UPDATES|AUTOMATION_LOAD_SCRIPT|TOGGLE_.*SIDE_BAR|GRID_TAGS|EDITOR_HIDE_TAGS|RENDER_COST|ZOOM|LOCK_LAYOUT")


@dataclasses.dataclass
class CommandInfo:
    id: str
    menu: str
    shortcut: str
    ui: bool


def clean_label(label: str) -> str:
    return re.sub(r"&(?!&)", "", label).replace("&&", "&").strip()


@dataclasses.dataclass
class MenuRow:
    path: list[str]
    kind: str
    command: str | None
    ftl: str
    line: int


def parse_menu_bar(text: str) -> list[tuple[str, str, int, list[MenuRow]]]:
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
    menus: list[tuple[str, str, int, list[MenuRow]]] = []
    stack: list[str] = []
    pending: str | None = None
    for m in tokens:
        line = text.count("\n", 0, m.start()) + 1
        tok = m.group(0)
        if tok.startswith("TopMenu::new"):
            menus.append((m.group(1), m.group(2), line, []))
            pending = m.group(2)
        elif tok.startswith("MenuItem::command"):
            menus[-1][3].append(MenuRow(list(stack), "command", m.group(3), m.group(4), line))
        elif tok.startswith("MenuItem::label_only"):
            menus[-1][3].append(MenuRow(list(stack), "label-only", None, m.group(5), line))
        elif tok.startswith("MenuItem::submenu"):
            menus[-1][3].append(MenuRow(list(stack), "submenu", m.group(6), m.group(7), line))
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


def load_hotkeys(data_rs: str) -> tuple[dict[int, str], list[tuple[int, str]]]:
    actions = re.findall(r'symbol:\s*"(\w+)",\s*id:\s*(\d+)', data_rs)
    defaults = re.findall(
        r'id:\s*(\d+),\s*window:\s*HotkeyWindow::\w+,\s*name:\s*"(?:[^"\\]|\\.)*",\s*accel:\s*"((?:[^"\\]|\\.)*)"',
        data_rs,
    )
    return {int(i): s for s, i in actions}, [(int(i), a) for i, a in defaults]


def command_catalogue(menu_only: bool) -> list[CommandInfo]:
    menus = parse_menu_bar((REPO / "src/shell/src/menu_data.rs").read_text())
    ftl = load_ftl(REPO / "i18n/locales/en")
    symbols, defaults = load_hotkeys((REPO / "src/hotkeys/src/data.rs").read_text())
    accel: dict[str, str] = {}
    for hid, key in defaults:
        if sym := symbols.get(hid):
            accel[sym] = ", ".join(filter(None, [accel.get(sym), key]))
    seen: dict[str, CommandInfo] = {}
    for _mid, title_ftl, _line, rows in menus:
        for r in rows:
            if r.kind != "command" or r.command in seen:
                continue
            path = [clean_label(ftl.get(title_ftl, title_ftl))]
            path += [clean_label(ftl.get(p, p)) for p in r.path[1:]]
            path.append(clean_label(ftl.get(r.ftl, r.ftl)))
            seen[r.command] = CommandInfo(r.command, " ▸ ".join(path), accel.get(r.command, ""), bool(UI_WORDS.search(r.command)))
    if not menu_only:
        for sym in symbols.values():
            if sym not in seen:
                seen[sym] = CommandInfo(sym, "", accel.get(sym, ""), bool(UI_WORDS.search(sym)))
    ordered = [c for c in seen.values() if c.id not in LAST]
    ordered += [seen[i] for i in LAST if i in seen]
    return ordered


def classify(resp: dict | None) -> tuple[str, str]:
    if resp is None:
        return "missing", ""
    if resp.get("ok"):
        result = resp.get("result")
        text = json.dumps(result, ensure_ascii=False) if result is not None else ""
        return "ok", text[:160]
    err = resp.get("error") or ""
    for pattern, outcome in (
        (r"^unknown command", "NotFound"),
        (r"has no handler$", "NoHandler"),
        (r"is disabled$", "Disabled"),  # MUST KILL: the registry reports "no handler, no probe" as Disabled
        (r"is hidden$", "Hidden"),
        (r"requires a window$", "WindowRequired"),
        (r"^invalid command arguments", "InvalidArgs"),
    ):
        if re.search(pattern, err):
            return outcome, err
    return "error", err[:200]


class Display:
    def __init__(self, number: int):
        self.number = number

    def ensure(self) -> None:
        if not UI_XVFB.exists():
            sys.exit(f"{UI_XVFB} is missing; this harness drives displays through it")
        subprocess.run([str(UI_XVFB), "start", str(self.number)], check=True)

    def env(self, profile: pathlib.Path) -> dict[str, str]:
        outer = {k: v for k, v in os.environ.items() if k != "DBUS_SESSION_BUS_ADDRESS"}
        res = subprocess.run([str(UI_XVFB), "run", str(self.number), "env", "-0"], env=outer, capture_output=True, text=True)
        env = dict(entry.split("=", 1) for entry in res.stdout.split("\0") if "=" in entry)
        if res.returncode or not env.get("DBUS_SESSION_BUS_ADDRESS"):
            sys.exit(f"display :{self.number} has no D-Bus session of its own: {res.stderr.strip()}")
        env["HIKARISUB_USER_DIR"] = str(profile)
        return env

    def shot(self, path: pathlib.Path) -> bool:
        res = subprocess.run([str(UI_XVFB), "shot", str(self.number), str(path)], capture_output=True, text=True)
        return res.returncode == 0 and path.exists()


@dataclasses.dataclass
class Run:
    responses: dict[str, dict]
    started: list[str]
    ended: list[str]
    exit_code: int | None
    hung: bool
    log: str


class Sweep:
    def __init__(self, args):
        self.args = args
        self.out: pathlib.Path = args.out
        self.out.mkdir(parents=True, exist_ok=True)
        (self.out / "shots").mkdir(exist_ok=True)
        self.sample = self.out / "sweep-sample.ass"
        self.sample.write_text(SAMPLE_ASS, encoding="utf-8")
        self.display = Display(args.display)
        self.private = self.isolate()
        self.run_no = 0
        self.setup_notes: list[str] = []

    def isolate(self) -> dict[str, str]:
        shims = self.out / "link-openers"
        shims.mkdir(exist_ok=True)
        for name in LINK_OPENERS:
            shim = shims / name
            shim.write_text(f"#!/bin/sh\nprintf '%s\\n' \"$*\" >> {shlex.quote(str(self.out / 'opened-links.txt'))}\n")
            shim.chmod(0o755)
        env = {"PATH": f"{shims}:{os.environ['PATH']}", "BROWSER": str(shims / "xdg-open")}
        for var, name in (("XDG_CACHE_HOME", "cache"), ("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data")):
            (self.out / name).mkdir(exist_ok=True)
            env[var] = str(self.out / name)
        return env

    def preamble(self) -> list[dict]:
        reqs = [{"id": "perf.memory_sample", "settle_frames": self.args.warmup}]
        if self.args.video:
            reqs.append({"id": "VIDEO_OPEN", "args": {"file": str(self.args.video.resolve())}, "settle_frames": self.args.warmup})
        reqs.append({"id": "grid.select", "args": {"row": 1}, "settle_frames": self.args.warmup})
        return reqs

    def launch(self, requests: list[dict], timeout: float, keep_open: bool = False):
        self.run_no += 1
        tag = f"run{self.run_no:03d}"
        work = self.out / "runs" / tag
        if work.exists():
            shutil.rmtree(work)
        work.mkdir(parents=True)
        cmd_file, out_file, trace = work / "commands.jsonl", work / "responses.jsonl", work / "trace.txt"
        cmd_file.write_text("".join(json.dumps(r) + "\n" for r in requests))
        profile = work / "profile"
        profile.mkdir()
        env = {**self.display.env(profile), **self.private}
        env["HIKARISUB_PERF_COMMANDS"] = str(cmd_file)
        env["HIKARISUB_PERF_COMMAND_OUT"] = str(out_file)
        env["HIKARISUB_PERF_TRACE"] = str(trace)
        if not keep_open:
            env["HIKARISUB_PERF_QUIT_AFTER"] = "first_frame"
        log = open(work / "app.log", "w")
        proc = subprocess.Popen(
            [str(self.args.binary), "--no-single-instance", str(self.sample)],
            env=env,
            stdout=log,
            stderr=subprocess.STDOUT,
            start_new_session=True,
            cwd=work,
        )
        self.select_line_by_click(proc, env, trace)
        return proc, work, out_file, trace

    # MUST KILL: the grid.select perf command does not load the line editor; only a real click does
    def select_line_by_click(self, proc: subprocess.Popen, env: dict[str, str], trace: pathlib.Path) -> None:
        if not self.args.click_row:
            return
        x, y = self.args.click_row
        deadline = time.monotonic() + self.args.timeout
        while time.monotonic() < deadline and proc.poll() is None:
            if "grid.select" in self.trace_events(trace)[1]:
                break
            time.sleep(0.2)
        wid = ""
        while time.monotonic() < deadline and proc.poll() is None and not wid:
            res = subprocess.run(
                ["xdotool", "search", "--onlyvisible", "--pid", str(proc.pid), "--name", "HikariSub"],
                env=env, capture_output=True, text=True,
            )
            wid = res.stdout.split()[0] if res.stdout.split() else ""
            time.sleep(0.2)
        if not wid:
            return
        for cmd in (["windowmove", wid, "0", "0"], ["windowsize", wid, "1280", "800"]):
            subprocess.run(["xdotool", *cmd], env=env, capture_output=True)
        time.sleep(1.0)
        subprocess.run(["xdotool", "mousemove", str(x), str(y), "click", "1", "mousemove", "1590", "990"], env=env, capture_output=True)

    @staticmethod
    def kill(proc: subprocess.Popen) -> None:
        if proc.poll() is None:
            try:
                os.killpg(proc.pid, signal.SIGTERM)
                proc.wait(timeout=5)
            except (ProcessLookupError, subprocess.TimeoutExpired):
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                proc.wait()

    @staticmethod
    def preamble_report(run: "Run") -> list[str]:
        notes = []
        for rid in ("VIDEO_OPEN", "grid.select"):
            r = run.responses.get(rid)
            if r and not r.get("ok"):
                notes.append(f"{rid} failed: {r.get('error')}")
        return notes

    @staticmethod
    def trace_events(trace: pathlib.Path) -> tuple[list[str], list[str], int]:
        started, ended, frames = [], [], 0
        if trace.exists():
            for line in trace.read_text(errors="replace").splitlines():
                m = re.match(r"command\.(.+)\.(start|end) ", line)
                if m:
                    (started if m.group(2) == "start" else ended).append(m.group(1))
                elif line.startswith("frame "):
                    frames += 1
        return started, ended, frames

    def batch(self, ids: list[str]) -> Run:
        reqs = self.preamble() + [{"id": i, "settle_frames": self.args.batch_settle} for i in ids]
        proc, work, out_file, trace = self.launch(reqs, self.args.timeout)
        deadline = time.monotonic() + self.args.timeout
        last_progress, last_count = time.monotonic(), -1
        hung = False
        while proc.poll() is None:
            time.sleep(0.25)
            started, ended, frames = self.trace_events(trace)
            progress = len(started) + len(ended) + frames
            if progress != last_count:
                last_count, last_progress = progress, time.monotonic()
            if time.monotonic() > deadline or time.monotonic() - last_progress > self.args.stall:
                hung = True
                self.kill(proc)
                break
        started, ended, _ = self.trace_events(trace)
        responses = {}
        if out_file.exists():
            for line in out_file.read_text().splitlines():
                if line.strip():
                    row = json.loads(line)
                    responses[row["id"]] = row
        return Run(responses, started, ended, proc.returncode, hung, str(work / "app.log"))

    def sweep_results(self, catalogue: list[CommandInfo]) -> dict[str, dict]:
        pending = [c.id for c in catalogue]
        results: dict[str, dict] = {}
        for attempt in range(self.args.max_reruns + 1):
            if not pending:
                break
            run = self.batch(pending)
            if attempt == 0:
                self.setup_notes = self.preamble_report(run)
            if run.responses and all(i in run.responses for i in pending):
                for i in pending:
                    outcome, detail = classify(run.responses[i])
                    results[i] = {"outcome": outcome, "detail": detail, "elapsed_ms": round(run.responses[i]["elapsed_ns"] / 1e6, 2)}
                pending = []
                break
            culprit = next((i for i in reversed(run.started) if i not in run.ended and i in pending), None)
            if culprit is None and run.started:
                culprit = next((i for i in pending if i not in run.started), None)
            if culprit is None:
                print(f"sweep: run {attempt} died before any command (exit {run.exit_code}); see {run.log}", file=sys.stderr)
                for i in pending:
                    results[i] = {"outcome": "not-run", "detail": f"app died before commands; {run.log}"}
                return results
            kind = "hung" if run.hung else "crashed"
            results[culprit] = {"outcome": kind, "detail": f"exit {run.exit_code}; {run.log}"}
            print(f"sweep: {culprit} {kind}; re-running without it", file=sys.stderr)
            pending = [i for i in pending if i != culprit]
        for i in pending:
            results.setdefault(i, {"outcome": "not-run", "detail": "too many crashes"})
        return results

    def capture(self, request: dict | None, name: str) -> pathlib.Path | None:
        reqs = self.preamble()
        if request:
            reqs.append(request)
        reqs.append({"id": "perf.memory_sample", "settle_frames": 1})
        proc, work, _out, trace = self.launch(reqs, self.args.timeout, keep_open=True)
        deadline = time.monotonic() + self.args.timeout
        shot = self.out / "shots" / f"{name}.png"
        try:
            while time.monotonic() < deadline and proc.poll() is None:
                _started, ended, _ = self.trace_events(trace)
                if ended.count("perf.memory_sample") >= 2:
                    break
                time.sleep(0.1)
            else:
                return None
            time.sleep(self.args.shot_delay)
            return shot if self.display.shot(shot) else None
        finally:
            self.kill(proc)

    @staticmethod
    def changed_fraction(a: pathlib.Path, b: pathlib.Path) -> float | None:
        try:
            from PIL import Image, ImageChops
        except ImportError:
            return None
        with Image.open(a) as ia, Image.open(b) as ib:
            if ia.size != ib.size:
                return 1.0
            diff = ImageChops.difference(ia.convert("RGB"), ib.convert("RGB")).convert("L").point(lambda v: 255 if v > 24 else 0)
            hist = diff.histogram()
            return hist[255] / float(ia.size[0] * ia.size[1])


def write_table(out: pathlib.Path, catalogue: list[CommandInfo], results: dict[str, dict], meta: dict) -> None:
    counts: dict[str, int] = {}
    for r in results.values():
        counts[r["outcome"]] = counts.get(r["outcome"], 0) + 1
    with open(out / "results.jsonl", "w") as fh:
        for c in catalogue:
            row = {"id": c.id, "menu": c.menu, "shortcut": c.shortcut}
            fh.write(json.dumps({**row, **results.get(c.id, {})}, ensure_ascii=False) + "\n")
    lines = [
        "# UI command sweep",
        "",
        f"Binary `{meta['binary']}` at `{meta['rev']}`, {meta['date']}; sample document {'and video ' + meta['video'] if meta['video'] else 'only'}.",
        "",
        "Outcomes: " + ", ".join(f"{k} {v}" for k, v in sorted(counts.items(), key=lambda kv: -kv[1])) + f" (of {len(results)}).",
        "",
        *(f"Setup: {n}" for n in meta.get("setup", [])),
        "",
        "| Command | Menu row | Shortcut | Outcome | Detail | Visible change | Shot |",
        "|---|---|---|---|---|---|---|",
    ]
    for c in catalogue:
        r = results.get(c.id, {})
        vis = r.get("visible_change")
        vis_txt = "" if vis is None else f"{vis * 100:.2f}%"
        shot = f"[png](shots/{c.id}.png)" if r.get("shot") else ""
        detail = (r.get("detail") or "").replace("|", "\\|")
        lines.append(f"| `{c.id}` | {c.menu} | {c.shortcut} | **{r.get('outcome', '')}** | {detail} | {vis_txt} | {shot} |")
    (out / "results.md").write_text("\n".join(lines) + "\n")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--binary", type=pathlib.Path, default=REPO / "target/debug/hikarisub")
    ap.add_argument("--out", type=pathlib.Path, default=REPO / "out/ui-sweep")
    ap.add_argument("--display", type=int, default=114)
    ap.add_argument("--video", type=pathlib.Path, default=REPO / "tests/fixtures/webm/vp9-opus.webm", help="opened with VIDEO_OPEN before the sweep; pass '' for none")
    ap.add_argument("--ids", nargs="*", help="only these command ids")
    ap.add_argument("--menu-only", action="store_true", help="only the commands in the menu bar")
    ap.add_argument("--no-shots", action="store_true")
    ap.add_argument("--shots-for", choices=("ui", "ok"), default="ui", help="screenshot ok commands that should open UI, or every ok command")
    ap.add_argument("--settle", type=int, default=30, help="frames to settle after each screenshot command")
    ap.add_argument("--batch-settle", type=int, default=2)
    ap.add_argument("--warmup", type=int, default=240, help="frames to wait (twice) for the launch document and the row click before commands")
    ap.add_argument("--click-row", type=lambda v: tuple(int(n) for n in v.split(",")) if v else None, default=(700, 555),
                    help="x,y of sample row 2 in a 1280x800 window at 0,0; clicked during warm-up so the line editor loads it ('' to skip)")
    ap.add_argument("--shot-delay", type=float, default=0.5)
    ap.add_argument("--timeout", type=float, default=240)
    ap.add_argument("--stall", type=float, default=30, help="seconds without trace progress before a run counts as hung")
    ap.add_argument("--max-reruns", type=int, default=25)
    ap.add_argument("--visible-threshold", type=float, default=0.0003, help="changed-pixel fraction below which an ok counts as no visible change")
    args = ap.parse_args()
    if args.video is not None and str(args.video) in ("", "."):
        args.video = None
    args.binary = args.binary.resolve()
    args.out = args.out.resolve()
    if not args.binary.exists():
        sys.exit(f"binary {args.binary} not found; build hikarisub first (gpui-slot ... build -p hikari-app)")

    sweep = Sweep(args)
    sweep.display.ensure()
    catalogue = command_catalogue(args.menu_only)
    if args.ids:
        wanted = set(args.ids)
        catalogue = [c for c in catalogue if c.id in wanted] + [CommandInfo(i, "", "", True) for i in args.ids if i not in {c.id for c in catalogue}]
    print(f"sweep: {len(catalogue)} commands on :{args.display}", file=sys.stderr)
    results = sweep.sweep_results(catalogue)
    off = [c for c in catalogue if results[c.id]["outcome"] in ("Disabled", "error")]
    print(f"sweep: {len(off)} commands again in a fresh app", file=sys.stderr)
    results.update(sweep.sweep_results(off))

    if not args.no_shots:
        baseline = sweep.capture(None, "_baseline")
        for c in catalogue:
            r = results.get(c.id, {})
            if r.get("outcome") not in ("ok", "error") or (args.shots_for == "ui" and not c.ui):
                continue
            shot = sweep.capture({"id": c.id, "settle_frames": args.settle}, c.id)
            r["shot"] = bool(shot)
            if shot and baseline:
                frac = sweep.changed_fraction(baseline, shot)
                r["visible_change"] = frac
                if r["outcome"] == "ok" and frac is not None and frac < args.visible_threshold:
                    r["outcome"] = "ok-no-visible-change"
            print(f"sweep: shot {c.id} -> {r.get('outcome')} {r.get('visible_change')}", file=sys.stderr)

    rev = subprocess.run(["git", "rev-parse", "--short", "HEAD"], cwd=REPO, capture_output=True, text=True).stdout.strip()
    meta = {
        "binary": str(args.binary),
        "rev": rev,
        "date": time.strftime("%Y-%m-%d %H:%M"),
        "setup": sweep.setup_notes,
        "video": str(args.video.relative_to(REPO)) if args.video and args.video.is_relative_to(REPO) else (str(args.video) if args.video else ""),
    }
    write_table(args.out, catalogue, results, meta)
    print(f"wrote {args.out / 'results.md'} and results.jsonl", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
