"""User workflows, written once and run unchanged against the Qt reference and the GPUI app."""

from __future__ import annotations

import re
import time
from pathlib import Path

import fixtures
from driver import Degraded, StepFailed, StepMissing, content_box, diff_box, diff_fraction, mean_luma, run
from harness import Ctx, Scenario, summarize_events

GRID_PITCH = {"qt": 24, "rust": 21}


def cold_start(c: Ctx, *, keep_profile=False, args=(), gs_wait=20):
    """Launch, then dismiss Getting started (if any) the way a new user does: Skip setup."""
    app = c.app
    app.launch(*args, keep_profile=keep_profile)
    try:
        w = app.wait_window("^Getting started$", timeout=6 if keep_profile else gs_wait)
    except StepMissing:
        app.dismiss_noise()
        app.focus()
        return None
    app.click("gs_skip")
    if not app.wait_window_gone(w["wid"], timeout=5):
        app.focus(w["wid"])
        app.key("Escape")
        app.wait_window_gone(w["wid"], timeout=5)
    app.dismiss_noise()
    app.focus()
    app.wait_idle(timeout=8)
    return w


def file_dialog(c: Ctx, path: Path, before_shot: Path):
    """Answer whatever file dialog the app showed (Qt Quick's in-window one or the desktop portal's)."""
    app = c.app
    where = None
    deadline = time.time() + 15
    while time.time() < deadline and where is None:
        time.sleep(0.6)
        for w in app.other_windows():
            if re.search(r"open|save|export|select|choose|file", w["name"], re.I):
                app.focus(w["wid"])
                where = f"window '{w['name']}'"
                break
        else:
            changed = diff_fraction(before_shot, app.grab("_after-menu"), region=app.main_region())
            if app.kind == "qt" and changed > 0.002:
                time.sleep(0.8)
                where = "in-window dialog"
    if where is None:
        raise StepMissing("no file dialog appeared")
    app.key("ctrl+l", delay=0.5)
    app.key("ctrl+a", delay=0.2)
    app.type(str(path))
    app.key("Return", delay=1.5)
    return where


def open_subs_via_menu(c: Ctx, path: Path) -> dict:
    app = c.app
    app.focus()
    before = app.grab("_before-open")
    app.menu("f", "o")
    where = file_dialog(c, path, before)
    _answer_save_prompt(c, "dont-save")
    deadline = time.time() + 15
    while time.time() < deadline and path.name not in app.main_title():
        time.sleep(0.5)
    app.wait_idle(timeout=8)
    title = app.main_title()
    if path.name not in title:
        raise StepFailed(f"title is '{title}' after opening {path.name} ({where})")
    return {"title": title.replace(str(c.work), "<work>")}


def ensure_document(c: Ctx, path: Path | None = None) -> str:
    """Setup: cold start and open the fixture by File > Open; relaunch with it as an argument if that fails."""
    path = path or c.doc
    c.doc = path
    cold_start(c)
    try:
        open_subs_via_menu(c, path)
        return "opened with File > Open"
    except (StepFailed, StepMissing) as exc:
        c.app.events.append(f"File > Open failed ({exc}); relaunched with the file as an argument")
        c.app.launch(str(path), keep_profile=True)
        try:
            c.app.wait_window("^Getting started$", timeout=4)
            c.app.key("Escape")
        except StepMissing:
            pass
        c.app.dismiss_noise()
        c.app.focus()
        raise Degraded(f"File > Open failed: {exc}; continued with the file passed on the command line")


def _answer_save_prompt(c: Ctx, choice: str) -> str | None:
    """Answer a 'save changes?' prompt if one is up. Qt order: Save | Don't save | Cancel."""
    app = c.app
    try:
        w = app.wait_window(r"save|unsaved|changes|close|quit|exit|open subtitles", timeout=2)
    except StepMissing:
        return None
    if w["wid"] == app.wid:
        return None
    app.focus(w["wid"])
    if choice == "dont-save":
        app.key("Tab", "space")
    elif choice == "cancel":
        app.key("Escape")
    else:
        app.key("Return")
    app.wait_window_gone(w["wid"], timeout=5)
    return w["name"]


def save(c: Ctx, path: Path | None = None) -> list[dict]:
    path = path or c.doc
    mtime = path.stat().st_mtime if path.exists() else 0
    c.app.focus()
    c.app.key("ctrl+s", delay=1.0)
    deadline = time.time() + 6
    while time.time() < deadline and (not path.exists() or path.stat().st_mtime == mtime):
        time.sleep(0.3)
    if not path.exists() or path.stat().st_mtime == mtime:
        raise StepFailed(f"Ctrl+S did not write {path.name}")
    return c.read_events(path)


def select_row(c: Ctx, n: int):
    x, y = c.app.resolve("grid_row1")
    c.app.click((x, y + (n - 1) * GRID_PITCH[c.app.kind]))


def edit_text(c: Ctx, text: str):
    c.app.click("edit_text")
    c.app.key("ctrl+a")
    c.app.type(text)


def expect_change(c: Ctx, before: Path, what: str, threshold=0.0005):
    """For steps whose effect is only visible on screen (the document check comes later)."""
    c.app.wait_idle(timeout=4, stable_for=0.5)
    if diff_fraction(before, c.app.grab("_after-action"), region=c.app.main_region()) < threshold:
        raise StepFailed(f"nothing changed on screen after {what}")


def doc_observation(rows: list[dict]) -> dict:
    return {"events": summarize_events(rows)}


def s_cold_start(step):
    @step("Launch with a fresh profile", critical=True)
    def _(c: Ctx):
        c.app.launch()
        return {"title": c.app.main_title()}

    @step("Getting started appears")
    def _(c: Ctx):
        c.vars["gs"] = c.app.wait_window("^Getting started$", timeout=30)

    @step("Skip setup closes it")
    def _(c: Ctx):
        w = c.vars.get("gs") or c.app.wait_window("^Getting started$", timeout=2)
        c.app.click("gs_skip")
        if not c.app.wait_window_gone(w["wid"], timeout=6):
            raise StepFailed("Getting started is still open after Skip setup")
        c.app.dismiss_noise()

    @step("Home page is shown")
    def _(c: Ctx):
        c.app.focus()
        c.app.wait_idle(timeout=8)
        if not c.app.sees("home_new"):
            raise StepMissing("Home page (New / Open… cards) not visible")


def s_open(step):
    @step("Cold start", critical=True)
    def _(c: Ctx):
        cold_start(c)

    @step("File > Open subtitles opens a file dialog and loads the file")
    def _(c: Ctx):
        return open_subs_via_menu(c, c.doc)

    @step("Grid shows the six fixture lines")
    def _(c: Ctx):
        if not c.app.sees("grid_first_line"):
            raise StepFailed("first fixture line not visible in the grid")


def s_edit(step):
    @step("Open the fixture", critical=True)
    def _(c: Ctx):
        return ensure_document(c)

    @step("Select line 2 in the grid")
    def _(c: Ctx):
        before = c.app.grab("_before-action")
        select_row(c, 2)
        expect_change(c, before, "clicking line 2")

    @step("Edit the text in the line editor")
    def _(c: Ctx):
        before = c.app.grab("_before-action")
        edit_text(c, "Edited second line")
        expect_change(c, before, "typing in the line editor")

    @step("Change the style to Alt")
    def _(c: Ctx):
        before = c.app.grab("_before-action")
        c.app.click("edit_style")
        time.sleep(0.6)
        c.app.click("edit_style_first_item")
        expect_change(c, before, "picking a style")

    @step("Commit (Ctrl+Enter) and save")
    def _(c: Ctx):
        c.app.click("edit_text")
        c.app.key("ctrl+Return", delay=0.8)
        rows = save(c)
        c.expect(len(rows) == 6, f"expected 6 lines, found {len(rows)}")
        c.expect(rows[1]["Text"] == "Edited second line", f"line 2 text is {rows[1]['Text']!r}")
        c.expect(rows[1]["Style"] == "Alt", f"line 2 style is {rows[1]['Style']!r}")
        return doc_observation(rows)

    @step("Edit > Undo restores the line")
    def _(c: Ctx):
        c.app.menu("e", "u")
        rows = save(c)
        c.expect(rows[1]["Text"] == "Second line here", f"after undo line 2 is {rows[1]['Text']!r}")
        c.expect(rows[1]["Style"] == "Default", f"after undo line 2 style is {rows[1]['Style']!r}")
        return doc_observation(rows)

    @step("Edit > Redo re-applies it")
    def _(c: Ctx):
        c.app.menu("e", "r")
        rows = save(c)
        c.expect(rows[1]["Text"] == "Edited second line", f"after redo line 2 is {rows[1]['Text']!r}")
        return doc_observation(rows)


def s_lines(step):
    @step("Open the fixture", critical=True)
    def _(c: Ctx):
        return ensure_document(c)

    @step("Duplicate line 3 (Ctrl+D in the grid)")
    def _(c: Ctx):
        select_row(c, 3)
        c.app.key("ctrl+d", delay=0.8)
        rows = save(c)
        c.expect(len(rows) == 7, f"expected 7 lines after duplicate, found {len(rows)}")
        c.expect(rows[2]["Text"] == rows[3]["Text"], "lines 3 and 4 differ after duplicate")
        return doc_observation(rows)

    @step("Join lines 3-4 (grid context menu > Join > Join)")
    def _(c: Ctx):
        select_row(c, 3)
        x, y = c.app.resolve("grid_row1")
        row4 = (x, y + 3 * GRID_PITCH[c.app.kind])
        c.app.display.x("keydown", "shift")
        c.app.click(row4)
        c.app.display.x("keyup", "shift")
        c.app.click(row4, button=3)
        time.sleep(0.8)
        c.app.click("ctx_join")
        time.sleep(0.5)
        c.app.key("Right", "Return", delay=0.8)
        try:
            rows = save(c)
        except StepFailed:
            c.app.key("Escape", "Escape")
            raise StepFailed("Right and Enter in the open Join submenu joined nothing") from None
        c.expect(len(rows) == 6, f"expected 6 lines after join, found {len(rows)}")
        return doc_observation(rows)

    @step("Split line 1 at the cursor (Ctrl+Alt+Enter)")
    def _(c: Ctx):
        before = len(c.read_events())
        select_row(c, 1)
        c.app.click("edit_text")
        c.app.key("ctrl+End", "ctrl+Left", "ctrl+Left")
        c.app.key("ctrl+alt+Return", delay=0.8)
        rows = save(c)
        c.expect(len(rows) == before + 1, f"expected {before + 1} lines after split, found {len(rows)}")
        c.expect(rows[0]["Text"] == "First line", f"line 1 is {rows[0]['Text']!r} after the split")
        return doc_observation(rows)


def _video_box(c: Ctx, shot: Path):
    x, y, w, h = c.app.resolve_region("video_panel")
    return content_box(shot, (x, y, w, h))


def s_video(step):
    @step("Open the video fixture script", critical=True)
    def _(c: Ctx):
        return ensure_document(c, c.media["video_ass"])

    @step("Video > Open video loads the clip", critical=True)
    def _(c: Ctx):
        before = c.app.grab("_before-video")
        menu_problem = None
        c.app.menu("v", "o")
        try:
            file_dialog(c, c.media["video"], before)
        except StepMissing as exc:
            menu_problem = exc
            c.app.key("Escape", "Escape", "Escape")
            c.app.key("ctrl+shift+o")
            file_dialog(c, c.media["video"], before)
        box = None
        deadline = time.time() + 40
        while time.time() < deadline and box is None:
            time.sleep(2)
            c.app.dismiss_noise()
            box = _video_box(c, c.app.grab("_video"))
        c.app.wait_idle(timeout=10)
        if box is None:
            raise StepFailed("no video frame visible in the video panel")
        c.vars["box"] = box
        if menu_problem:
            raise Degraded(f"Video > Open video by its menu letters: {menu_problem}; opened with Ctrl+Shift+O")
        return {"frame_box": f"{box[2]}x{box[3]}"}

    @step("Select line 2 and drag its move handle (Text positioning tool)")
    def _(c: Ctx):
        select_row(c, 2)
        time.sleep(1.0)
        region = c.app.resolve_region("video_panel")
        before = c.app.grab("_tool-a")
        handle = None
        for _ in range(2):
            c.app.click("video_tool_position")
            time.sleep(1.5)
            handle = diff_box(before, c.app.grab("_tool-b"), region)
            if handle:
                break
        if handle is None:
            raise StepMissing("no move handle appeared after choosing the Text positioning tool")
        hx, hy = handle[0] + handle[2] // 2, handle[1] + handle[3] // 2
        c.app.drag((hx, hy), (hx + 50, hy + 30))
        rows = save(c)
        text = rows[1]["Text"]
        c.expect("\\pos(" in text and "\\pos(192,108)" not in text, f"line 2 is {text!r} after the drag")
        return {"line2_moved": True}

    @step("Play (Alt+Space) advances frames")
    def _(c: Ctx):
        region = c.app.resolve_region("video_panel")
        a = c.app.grab("_play-a")
        c.app.key("alt+space", delay=0.2)
        time.sleep(1.5)
        b = c.app.grab("_play-b")
        c.expect(diff_fraction(a, b, region=region) > 0.01, "video frame did not change while playing")

    @step("Pause (Alt+Space) stops on a frame")
    def _(c: Ctx):
        region = c.app.resolve_region("video_panel")
        c.app.key("alt+space", delay=0.6)
        a = c.app.grab("_pause-a")
        time.sleep(1.0)
        b = c.app.grab("_pause-b")
        c.expect(diff_fraction(a, b, region=region) < 0.002, "video keeps changing after pause")

    @step("Seek by clicking the seek bar")
    def _(c: Ctx):
        region = c.app.resolve_region("video_panel")
        a = c.app.grab("_seek-a")
        x, y = c.app.resolve("video_seek_start")
        x2, _ = c.app.resolve("video_seek_end")
        c.app.click((x + int((x2 - x) * 0.7), y))
        time.sleep(1.0)
        b = c.app.grab("_seek-b")
        c.expect(diff_fraction(a, b, region=region) > 0.01, "frame did not change after clicking the seek bar")

def s_audio(step):
    @step("Open the fixture", critical=True)
    def _(c: Ctx):
        return ensure_document(c)

    @step("Audio > Open audio loads the WAV", critical=True)
    def _(c: Ctx):
        region = c.app.resolve_region("audio_panel")
        before = c.app.grab("_before-audio")
        c.app.menu("u", "o")
        file_dialog(c, c.media["audio"], before)
        deadline = time.time() + 30
        changed = 0.0
        while time.time() < deadline and changed <= 0.05:
            time.sleep(2)
            changed = diff_fraction(before, c.app.grab("_audio"), region=region)
        c.app.wait_idle(timeout=10)
        c.expect(changed > 0.05, "audio panel did not change (no waveform)")

    @step("Play the line (Up in the audio panel)")
    def _(c: Ctx):
        region = c.app.resolve_region("audio_panel")
        c.app.click("audio_header")
        a = c.app.grab("_aplay-a")
        c.app.key("Up", delay=0.1)
        time.sleep(0.7)
        b = c.app.grab("_aplay-b")
        c.expect(diff_fraction(a, b, region=region) > 0.0005, "no playback cursor moved in the audio panel")

    @step("Drag the end-time marker of line 1 right and commit")
    def _(c: Ctx):
        region = c.app.resolve_region("audio_panel")
        shot = c.app.grab("_markers")
        cols = marker_columns(shot, region)
        if len(cols) < 2:
            raise StepMissing(f"could not find start/end markers in the audio panel (found {cols})")
        x_end = cols[-1]
        y = region[1] + region[3] // 2
        c.app.drag((x_end, y), (x_end + 40, y))
        c.app.key("Return", delay=0.8)
        rows = save(c)
        end = rows[0]["End"]
        c.expect(fixtures.ass_time_cs(end) > fixtures.ass_time_cs("0:00:02.00"), f"line 1 end is {end}")
        return {"line1_end": end}


def sidebar_changed(c: Ctx, before: Path) -> bool:
    region = c.app.resolve_region("side_panel")
    return diff_fraction(before, c.app.grab("_after-hotkey"), region=region) > 0.002


def checkbox_checked(c: Ctx, name: str) -> bool:
    """A ticked checkbox is filled with the accent colour; an empty one is mostly background."""
    x, y = c.app.resolve(name)
    shot = c.app.grab("_checkbox")
    sat = run(["magick", shot, "-crop", f"10x10+{x - 5}+{y - 5}", "+repage", "-colorspace", "HSL",
               "-channel", "G", "-separate", "-format", "%[fx:mean]", "info:"]).stdout
    return float(sat or 0) > 0.25


def marker_columns(shot: Path, region) -> list[int]:
    """x positions of saturated red vertical lines (timing markers) across the audio panel's middle row."""
    import subprocess

    x, y, w, h = region
    row = y + h // 2
    out = subprocess.run(
        ["magick", str(shot), "-crop", f"{w}x1+{x}+{row}", "+repage", "-depth", "8", "txt:-"],
        capture_output=True, text=True,
    ).stdout
    cols = []
    for line in out.splitlines()[1:]:
        try:
            pos, rest = line.split(":", 1)
            px = int(pos.split(",")[0])
            rgb = rest[rest.index("(") + 1: rest.index(")")].split(",")
            r, g, b = (float(v) for v in rgb[:3])
        except (ValueError, IndexError):
            continue
        if r > 110 and g < 70 and b < 70:
            if not cols or x + px - cols[-1] > 4:
                cols.append(x + px)
    return cols


def s_find_replace(step):
    @step("Open the fixture", critical=True)
    def _(c: Ctx):
        return ensure_document(c)

    @step("Edit > Replace opens Find & replace")
    def _(c: Ctx):
        before = c.app.grab("_before-replace")
        c.app.menu("e", "p")
        time.sleep(1)
        if not sidebar_changed(c, before):
            raise StepMissing("nothing opened for Edit > Replace")

    @step("Replace all 'apple' with 'pear'")
    def _(c: Ctx):
        c.app.click("find_field")
        c.app.key("ctrl+a")
        c.app.type("apple")
        c.app.click("replace_field")
        c.app.key("ctrl+a")
        c.app.type("pear")
        c.app.click("replace_all")
        time.sleep(0.8)
        rows = save(c)
        texts = [r["Text"] for r in rows]
        c.expect(not any("apple" in t for t in texts), f"'apple' still present: {texts}")
        c.expect(sum("pear" in t for t in texts) == 2, f"expected 2 lines with 'pear': {texts}")
        return doc_observation(rows)


def s_shift(step):
    @step("Open the fixture", critical=True)
    def _(c: Ctx):
        return ensure_document(c)

    @step("Subtitles > Shift times opens the tool")
    def _(c: Ctx):
        before = c.app.grab("_before-shift")
        c.app.menu("s", "t")
        time.sleep(1)
        if not sidebar_changed(c, before):
            raise StepMissing("nothing opened for Subtitles > Shift times")

    @step("Shift all lines by 1 s and apply")
    def _(c: Ctx):
        c.app.click("shift_amount")
        c.app.key("ctrl+a")
        c.app.type("0:00:01.00")
        c.app.click("shift_apply")
        time.sleep(0.8)
        rows = save(c)
        base = [fixtures.ass_time_cs(s) for s, _, _, _ in fixtures.LINES]
        got = [fixtures.ass_time_cs(r["Start"]) for r in rows]
        shifted = any(g == b + 100 for g, b in zip(got, base)) and all(g == b + 100 for g, b in zip(got, base))
        shifted |= all(g == max(0, b - 100) for g, b in zip(got, base))
        c.expect(len(rows) == 6 and shifted, f"starts are {[r['Start'] for r in rows]}")
        return doc_observation(rows)


def s_styles(step):
    @step("Open the fixture", critical=True)
    def _(c: Ctx):
        return ensure_document(c)

    @step("Subtitles > Style manager opens")
    def _(c: Ctx):
        c.app.menu("s", "m")
        c.vars["sm"] = c.app.wait_window("style", timeout=8)

    @step("Set Default's size to 60 and OK")
    def _(c: Ctx):
        c.app.click("sm_size", double=True)
        c.app.key("ctrl+a")
        c.app.type("60")
        c.app.key("Tab")
        c.app.click("sm_ok")
        c.app.wait_window_gone(c.vars["sm"]["wid"], timeout=5)
        save(c)
        styles = fixtures.parse_styles(c.doc)
        size = styles.get("Default", {}).get("Fontsize")
        c.expect(size == "60", f"Default font size is {size}")
        return {"Default.Fontsize": size}


def s_export(step):
    @step("Open the fixture", critical=True)
    def _(c: Ctx):
        return ensure_document(c)

    @step("File > Export as opens the export dialog")
    def _(c: Ctx):
        c.app.menu("f", "e")
        c.vars["ex"] = c.app.wait_window("export", timeout=8)

    @step("Export to SRT")
    def _(c: Ctx):
        target = c.work / "exported.srt"
        c.app.click("export_path", double=True)
        c.app.key("ctrl+a")
        c.app.type(str(target))
        c.app.click("export_go")
        time.sleep(1.5)
        try:
            c.app.wait_window(r"save|export|file", timeout=2)
            c.app.key("ctrl+l", "ctrl+a")
            c.app.type(str(target))
            c.app.key("Return", delay=1.5)
        except StepMissing:
            pass
        c.expect(target.exists(), "exported.srt was not written")
        cues = fixtures.parse_srt(target)
        c.expect(len(cues) == 6, f"expected 6 cues, found {len(cues)}")
        c.expect(cues[0][2] == "First line of dialogue", f"first cue is {cues[0][2]!r}")
        return {"cues": [f"{a} --> {b} {t}" for a, b, t in cues]}


def s_save_as(step):
    @step("Open the fixture", critical=True)
    def _(c: Ctx):
        return ensure_document(c)

    @step("Edit line 1 and commit")
    def _(c: Ctx):
        select_row(c, 1)
        before = c.app.grab("_before-action")
        edit_text(c, "Saved as copy")
        c.app.key("ctrl+Return", delay=0.8)
        expect_change(c, before, "editing and committing line 1")

    @step("File > Save as writes a new file")
    def _(c: Ctx):
        target = c.work / "saved-as.ass"
        before = c.app.grab("_before-saveas")
        c.app.menu("f", "a")
        file_dialog(c, target, before)
        deadline = time.time() + 6
        while time.time() < deadline and not target.exists():
            time.sleep(0.3)
        c.expect(target.exists(), "saved-as.ass was not written")
        rows = c.read_events(target)
        c.expect(rows and rows[0]["Text"] == "Saved as copy", f"line 1 is {rows[0]['Text'] if rows else None!r}")
        c.expect(target.name in c.app.main_title(), f"title is '{c.app.main_title()}'")
        return doc_observation(rows)

    @step("Reopen it after a restart")
    def _(c: Ctx):
        target = c.work / "saved-as.ass"
        cold_start(c, keep_profile=True)
        return open_subs_via_menu(c, target)


def s_settings(step):
    @step("Open the fixture", critical=True)
    def _(c: Ctx):
        return ensure_document(c)

    @step("File > Settings opens the settings window", critical=True)
    def _(c: Ctx):
        c.vars["luma_before"] = mean_luma(c.app.grab("_luma0"), c.app.main_region())
        c.app.menu("f", "n")
        c.vars["st"] = c.app.wait_window("^settings", timeout=8)

    @step("Map Shift times to Ctrl+Alt+J")
    def _(c: Ctx):
        x, y = c.app.resolve("st_sidebar")
        c.app.display.x("mousemove", x, y)
        for _ in range(8):
            c.app.display.x("click", 5)
            time.sleep(0.15)
        time.sleep(0.5)
        c.app.click("st_nav_shortcuts")
        time.sleep(0.8)
        c.app.click("st_shortcut_search")
        c.app.type("Shift times")
        time.sleep(0.8)
        c.app.click("st_shortcut_row1")
        c.app.click("st_map_shortcut")
        time.sleep(0.6)
        c.app.key("ctrl+alt+j", delay=0.8)

    @step("Pick the Light theme; it applies live")
    def _(c: Ctx):
        c.app.click("st_search")
        c.app.key("ctrl+a")
        c.app.type("theme")
        time.sleep(0.8)
        if checkbox_checked(c, "st_follow_system"):
            c.app.click("st_follow_system")
        c.app.click("st_light")
        time.sleep(1.0)
        luma = mean_luma(c.app.grab("_luma1"), c.app.main_region())
        c.expect(luma > c.vars["luma_before"] + 0.25, f"main window mean luma {luma:.2f} (was {c.vars['luma_before']:.2f})")
        return {"theme": "light"}

    @step("Close settings; Ctrl+Alt+J opens Shift times live")
    def _(c: Ctx):
        c.app.click("st_close")
        c.app.wait_window_gone(c.vars["st"]["wid"], timeout=5)
        c.app.focus()
        c.app.click("grid_row1")
        before = c.app.grab("_before-hotkey")
        c.app.key("ctrl+alt+j", delay=1.5)
        c.expect(sidebar_changed(c, before), "Shift times did not open on Ctrl+Alt+J")

    @step("Quit (File > Exit) and relaunch with the same profile")
    def _(c: Ctx):
        c.app.focus()
        c.app.menu("f", "x")
        _answer_save_prompt(c, "dont-save")
        if not c.app.wait_exit(15):
            raise StepFailed("app did not exit on File > Exit")
        cold_start(c, keep_profile=True)

    @step("Light theme persisted")
    def _(c: Ctx):
        luma = mean_luma(c.app.grab("_luma2"), c.app.main_region())
        c.expect(luma > c.vars["luma_before"] + 0.25, f"main window mean luma {luma:.2f} after restart")

    @step("Ctrl+Alt+J persisted")
    def _(c: Ctx):
        open_subs_via_menu(c, c.doc)
        c.app.click("grid_row1")
        c.app.key("ctrl+f", delay=0.8)
        c.app.click("grid_row1")
        before = c.app.grab("_before-hotkey2")
        c.app.key("ctrl+alt+j", delay=1.5)
        c.expect(sidebar_changed(c, before), "Shift times did not open on Ctrl+Alt+J after restart")


def s_plugins(step):
    @step("Open the fixture", critical=True)
    def _(c: Ctx):
        return ensure_document(c)

    @step("Automation > Plugins opens the plugin manager")
    def _(c: Ctx):
        before = c.app.grab("_before-plugins")
        c.app.menu("a", "u")
        time.sleep(1.5)
        try:
            w = c.app.wait_window("plugin", timeout=4)
            c.app.key("Escape")
            c.app.wait_window_gone(w["wid"], timeout=3)
            return {"shown_as": "window"}
        except StepMissing:
            if not sidebar_changed(c, before):
                c.app.key("Escape", "Escape")
                raise StepMissing("nothing opened for Automation > Plugins")
            return {"shown_as": "panel"}

    @step("Run the bundled 'Make fullwidth' macro on line 1")
    def _(c: Ctx):
        c.app.focus()
        select_row(c, 1)
        c.app.menu("a")
        time.sleep(0.5)
        c.app.click("macro_fullwidth")
        time.sleep(2.0)
        c.app.key("Escape", "Escape")
        select_row(c, 2)
        c.app.dismiss_noise()
        rows = save(c)
        text = rows[0]["Text"]
        c.expect(text != "First line of dialogue" and any(ord(ch) > 0xFF00 for ch in text),
                 f"line 1 is {text!r} after the macro")
        return {"line1": text}


def s_help(step):
    @step("Cold start", critical=True)
    def _(c: Ctx):
        cold_start(c)

    @step("Help > Check for updates (record what is shown)")
    def _(c: Ctx):
        for attempt in range(2):
            if attempt:
                time.sleep(5)
            before = c.app.grab("_before-update")
            c.app.menu("h")
            c.app.key("u", delay=0.2)
            deadline = time.time() + 8
            while time.time() < deadline:
                shot = c.app.grab("_after-update")
                if diff_fraction(before, shot) > 0.002:
                    c.keep_shot(shot)
                    return {"shown": "in-window notice"}
                for w in c.app.other_windows():
                    if re.search(r"update|version|up to date", w["name"], re.I):
                        c.app.focus(w["wid"])
                        return {"shown": w["name"]}
        raise StepMissing("nothing visible happened for Help > Check for updates")

    @step("Help > About")
    def _(c: Ctx):
        c.app.menu("h", "a")
        w = c.app.wait_window("about", timeout=8)
        c.vars["about"] = w
        return {"window": w["name"]}


def s_quit_unsaved(step):
    @step("Open the fixture", critical=True)
    def _(c: Ctx):
        return ensure_document(c)

    @step("Make an unsaved edit")
    def _(c: Ctx):
        select_row(c, 1)
        before = c.app.grab("_before-action")
        edit_text(c, "Unsaved change")
        c.app.key("ctrl+Return", delay=0.8)
        expect_change(c, before, "editing and committing line 1")

    @step("File > Exit asks to save")
    def _(c: Ctx):
        c.app.focus()
        c.app.menu("f", "x")
        try:
            c.vars["prompt"] = c.app.wait_window(r".", timeout=6)
        except StepMissing:
            if not c.app.alive():
                raise StepFailed("the app quit without asking to save") from None
            raise
        return {"prompt": c.vars["prompt"]["name"]}

    @step("Don't save quits and leaves the file untouched")
    def _(c: Ctx):
        prompt = c.vars.get("prompt")
        if prompt is None:
            if c.app.alive():
                raise StepMissing("no save prompt to answer; the app is still running")
            raise StepFailed("the app quit without asking to save")
        c.app.focus(prompt["wid"])
        c.app.key("Tab", "space")
        if not c.app.wait_exit(15):
            raise StepFailed("app still running after Don't save")
        rows = c.read_events()
        c.expect(rows[0]["Text"] == "First line of dialogue", f"line 1 on disk is {rows[0]['Text']!r}")


SCENARIOS = [
    Scenario("cold-start", "Cold start: Getting started → Skip → Home", s_cold_start),
    Scenario("open", "Open .ass via File > Open", s_open),
    Scenario("edit", "Select, edit text, change style, commit, undo/redo", s_edit),
    Scenario("lines", "Duplicate, join and split lines", s_lines),
    Scenario("video", "Open video, play/pause, seek, drag a move handle", s_video),
    Scenario("audio", "Open audio, play, drag a timing marker", s_audio),
    Scenario("find-replace", "Find & replace across the file", s_find_replace),
    Scenario("shift-times", "Shift times", s_shift),
    Scenario("style-manager", "Style manager edit", s_styles),
    Scenario("export-srt", "Export to SRT", s_export),
    Scenario("save-as", "Save as and reopen", s_save_as),
    Scenario("settings", "Settings: light theme and a shortcut, live and after restart", s_settings),
    Scenario("plugins", "Plugins manager and a bundled macro", s_plugins),
    Scenario("help", "Help > About and Check for updates", s_help),
    Scenario("quit-unsaved", "Quit with unsaved changes", s_quit_unsaved),
]
