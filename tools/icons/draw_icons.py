#!/usr/bin/env python3
"""Draws the icon set into assets/icons/ (SVGs and manifest.json) under docs/ux/icons.md's rules.

  python3 tools/icons/draw_icons.py [out-dir]
"""

import json
import math
import os
import re
import sys
from collections import namedtuple

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
ICONS_DIR = os.path.join(ROOT, "assets", "icons")


def q(v):
    """Snap to the quarter-unit grid and print without trailing zeros."""
    v = round(v * 4) / 4
    if v == int(v):
        return str(int(v))
    return ("%.2f" % v).rstrip("0")


def stroke(d):
    return '<path d="%s"/>' % d


def fill(d, rule=None):
    extra = ' fill-rule="evenodd"' if rule == "evenodd" else ""
    return '<path d="%s" fill="currentColor" stroke="none"%s/>' % (d, extra)


def solid(d):
    """A filled shape whose outline keeps the round joins (filled and stroked)."""
    return '<path d="%s" fill="currentColor"/>' % d


def rect(x, y, w, h, r=1):
    return '<rect x="%s" y="%s" width="%s" height="%s" rx="%s"/>' % (q(x), q(y), q(w), q(h), q(r))


def frect(x, y, w, h, r=0):
    rx = ' rx="%s"' % q(r) if r else ""
    return '<rect x="%s" y="%s" width="%s" height="%s"%s fill="currentColor" stroke="none"/>' % (
        q(x), q(y), q(w), q(h), rx)


def circle(cx, cy, r):
    return '<circle cx="%s" cy="%s" r="%s"/>' % (q(cx), q(cy), q(r))


def dot(cx, cy, r):
    return '<circle cx="%s" cy="%s" r="%s" fill="currentColor" stroke="none"/>' % (q(cx), q(cy), q(r))


def accent(*parts):
    return '<g id="accent">' + "".join(parts) + "</g>"


FONT = {
    "A": ["010", "101", "111", "101", "101"],
    "S": ["111", "100", "111", "001", "111"],
    "R": ["110", "101", "110", "101", "101"],
    "T": ["111", "010", "010", "010", "010"],
    "M": ["101", "111", "111", "101", "101"],
    "P": ["110", "101", "110", "100", "100"],
    "D": ["110", "101", "101", "101", "110"],
    "V": ["101", "101", "101", "101", "010"],
    "L": ["100", "100", "100", "100", "111"],
    "2": ["110", "001", "010", "100", "111"],
    "F": ["111", "100", "110", "100", "100"],
    "X": ["101", "101", "010", "101", "101"],
    "Y": ["101", "101", "010", "010", "010"],
}


def letters(text, x, y):
    """Filled pixel letters starting at (x, y); 3 wide, 1 apart."""
    d = []
    for i, ch in enumerate(text):
        rows = FONT[ch]
        for r, row in enumerate(rows):
            c = 0
            while c < 3:
                if row[c] == "1":
                    run = 1
                    while c + run < 3 and row[c + run] == "1":
                        run += 1
                    d.append("M%s %sh%sv1h-%sz" % (q(x + i * 4 + c), q(y + r), run, run))
                    c += run
                else:
                    c += 1
    return fill("".join(d))


def page(cut=False):
    """A sheet with a folded corner; cut leaves the lower right for a badge."""
    if cut:
        return stroke("M8.5 14.5h-3a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2h4l3 3v4") + stroke("M9.5 1.5v3h3")
    return stroke("M9.5 1.5h-4a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h5a2 2 0 0 0 2-2v-8z") + stroke("M9.5 1.5v3h3")


def floppy(cut=False):
    if cut:
        return (stroke("M8.5 13.5h-6v-11h9l2 2v4") + stroke("M5.5 2.5v3h5v-3")
                + stroke("M4.5 13.5v-4h4"))
    return (stroke("M2.5 2.5h9l2 2v9h-11z") + stroke("M5.5 2.5v3h5v-3")
            + stroke("M4.5 13.5v-4h7v4"))


def film(x=1.5, y=2.5, w=11, h=8, strip=3):
    """A film frame: a rectangle with perforated side strips strip wide."""
    x2, y2 = x + w, y + h
    s = q(strip)
    return (rect(x, y, w, h, 1) + stroke("M%s %sv%s M%s %sv%s" % (q(x + strip), q(y), q(h), q(x2 - strip), q(y), q(h)))
            + stroke("M%s %sh%s M%s %sh%s M%s %sh-%s M%s %sh-%s" % (
                q(x), q(y + h / 3), s, q(x), q(y + 2 * h / 3), s, q(x2), q(y + h / 3), s, q(x2), q(y + 2 * h / 3), s)))


def video_film(right=8, bottom=8.5, divider=10):
    """The video icons' film frame, open at its lower right for a badge."""
    return (stroke("M11.5 %sV3.5a1 1 0 0 0-1-1h-8a1 1 0 0 0-1 1V9a1 1 0 0 0 1 1H%s" % (q(right), q(bottom)))
            + stroke("M4.5 2.5V10M8.5 2.5V%s" % q(divider)) + stroke("M1.5 5h3M1.5 7.5h3M11.5 5h-3M11.5 7.5h-3"))


NOTE_OUTLINE = (
    ("M", (97.173, 322.156)),
    ("C", (132.927, 323.03), (164.444, 310.579), (181.654, 291.351)),
    ("C", (187.765, 284.506), (191.728, 276.419), (192.49, 274.824)),
    ("C", (192.938, 273.875), (193.315, 272.869), (193.639, 271.827)),
    ("L", (238.807, 123.003)),
    ("C", (241.485, 114.221), (248.798, 112.461), (254.785, 119.426)),
    ("C", (259.414, 124.818), (264.391, 130.933), (269.444, 137.73)),
    ("C", (290.267, 165.698), (291.946, 202.49), (280.841, 232.169)),
    ("C", (269.729, 261.836), (248.73, 270.215), (255.466, 279.605)),
    ("C", (262.223, 289.023), (288.692, 265.631), (305.919, 237.812)),
    ("C", (323.131, 209.988), (325.055, 163.458), (309.522, 125.367)),
    ("C", (293.982, 87.268), (271.352, 62.775), (267.036, 42.9)),
    ("C", (266.767, 41.628), (266.491, 40.377), (266.215, 39.163)),
    ("C", (265.762, 37.103), (265.946, 33.589), (266.644, 31.326)),
    ("L", (267.886, 27.221)),
    ("C", (271.277, 16.075), (264.996, 4.299), (253.828, 0.914)),
    ("C", (242.687, -2.47), (230.913, 3.828), (227.531, 14.966)),
    ("L", (172.77, 195.409)),
    ("C", (170.097, 204.193), (161.886, 206.89), (153.628, 202.903)),
    ("C", (138.472, 195.578), (120.18, 191.086), (100.392, 190.6)),
    ("C", (47.005, 189.289), (3.015, 217.686), (2.125, 254.026)),
    ("C", (1.235, 290.35), (43.784, 320.862), (97.173, 322.156)),
    ("Z",),
)


def note(x, y, size):
    """A filled eighth note in a size-unit square with its top left at x, y."""
    s = size / 322.199
    out, last = [], None
    for segment in NOTE_OUTLINE:
        if segment[0] == "Z":
            out.append("z")
            continue
        points = ["%s %s" % (q(x + px * s), q(y + py * s)) for px, py in segment[1:]]
        if segment[0] == "M":
            out.append("M" + points[0])
        elif any(p != last for p in points):
            out.append(segment[0] + " ".join(points))
        else:
            continue
        last = points[-1]
    return fill("".join(out))


def magnifier(cx=6.5, cy=6.5, r=4.5, handle=4.5):
    h = r * math.sqrt(0.5)
    return circle(cx, cy, r) + stroke("M%s %sl%s %s" % (q(cx + h), q(cy + h), q(handle), q(handle)))


def diamond(cx, cy, r):
    return stroke("M%s %sl%s %s-%s %s-%s-%sz" % (q(cx), q(cy - r), q(r), q(r), q(r), q(r), q(r), q(r)))


def plus_badge():
    return accent(stroke("M12 9.5v5M9.5 12h5"))


def cross_badge():
    return accent(stroke("M10 10l4 4M14 10l-4 4"))


def save_badge():
    return accent(stroke("M12 9v5M9.75 11.75L12 14l2.25-2.25"))


def clock_badge():
    return accent(circle(12, 12, 3), stroke("M12 10.5V12l1 1"))


def timecodes_ruler():
    """A time ruler whose uneven ticks stand for variable frame times, open at its lower right for a badge."""
    return (stroke("M8.5 10.5h-6a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1h11a1 1 0 0 1 1 1V8")
            + stroke("M3.5 3.5v3.5M8.5 3.5v3.5") + stroke("M5.5 3.5v2M10.5 3.5v2M12.5 3.5v2"))


def waveform(x=1.5, top=4.5, bottom=11.5):
    mid = (top + bottom) / 2
    heights = [1, 3, 2, 3.5, 1.5, 2.5, 1]
    d = []
    for i, hgt in enumerate(heights):
        d.append("M%s %sv%s" % (q(x + i * 2), q(mid - hgt), q(2 * hgt)))
    return stroke("".join(d))


RELOAD_CW = stroke("M13.5 8a5.5 5.5 0 1 1-5.5-5.5") + stroke("M6.5 1L8 2.5 6.5 4")
RELOAD_CCW = stroke("M2.5 8a5.5 5.5 0 1 0 5.5-5.5") + stroke("M9.5 1L8 2.5 9.5 4")
RELOAD_BADGE = accent(stroke("M14 13a2 2 0 1 1-2-2"), stroke("M11 10l1 1-1 1"))
REPEAT_BADGE = accent(stroke("M14.5 11.75a1.25 1.25 0 0 0-1.25-1.25H10"), stroke("M11 9.5l-1 1 1 1"),
                      stroke("M9.5 13a1.25 1.25 0 0 0 1.25 1.25H14"), stroke("M13 13.25l1 1-1 1"))


def triangle(x, y, w, h, right=True):
    """A filled play triangle in the box (x, y, w, h)."""
    if right:
        return solid("M%s %sv%sl%s-%sz" % (q(x), q(y), q(h), q(w), q(h / 2)))
    return solid("M%s %sv%sl-%s-%sz" % (q(x + w), q(y), q(h), q(w), q(h / 2)))


def gear():
    teeth, ro, ri = 8, 6.75, 5
    pts = []
    for i in range(teeth):
        a = 2 * math.pi * i / teeth
        for da, r in ((-0.2, ri), (-0.12, ro), (0.12, ro), (0.2, ri)):
            pts.append((8 + r * math.cos(a + da), 8 + r * math.sin(a + da)))
    d = "M" + " ".join("%s %s" % (q(x), q(y)) for x, y in pts) + "z"
    return stroke(d) + circle(8, 8, 2)


def letter_a(x=2, top=1.5, base=10.5, width=9):
    """A stroked capital A between top and base."""
    mid = x + width / 2
    bar = top + (base - top) * 0.65
    return stroke("M%s %sL%s %sl%s %s" % (q(x), q(base), q(mid), q(top), q(width / 2), q(base - top))) + stroke(
        "M%s %sh%s" % (q(x + width * 0.2), q(bar), q(width * 0.6)))


def roboto_a():
    """The colour buttons' capital A in Roboto's proportions."""
    return stroke("M4.5 9.5L7.5 1.5H8.5L11.5 9.5") + stroke("M5.75 6.5H10.25")


def time_insert(start):
    """Insert start / end time from video."""
    if start:
        return (film(6.5, 1.5, 8, 6, 2) + stroke("M5.5 10.5h8a1 1 0 0 1 1 1v2a1 1 0 0 1-1 1h-8")
                + stroke("M10.5 10.5v4")
                + accent(stroke("M6.5 4.5h-3V9M1.5 7l2 2 2-2"),
                         fill("M2 10h4v5H2a1 1 0 0 1-1-1v-3a1 1 0 0 1 1-1z")))
    return (film(1.5, 1.5, 8, 6, 2) + stroke("M10.5 10.5h-8a1 1 0 0 0-1 1v2a1 1 0 0 0 1 1h8")
            + stroke("M5.5 10.5v4")
            + accent(stroke("M9.5 4.5h3V9M10.5 7l2 2 2-2"),
                     fill("M14 10h-4v5h4a1 1 0 0 0 1-1v-3a1 1 0 0 0-1-1z")))


def layout(*regions):
    """A window with panels; each region adds its contents."""
    return rect(1.5, 2.5, 13, 11, 1) + "".join(regions)


ICONS = []


def icon(role, label, legacy, surfaces, body, mirror=False):
    ICONS.append({
        "role": role,
        "label": label,
        "legacy": legacy,
        "surfaces": surfaces,
        "mirror": mirror,
        "body": body,
    })


FILE, EDIT, SUBS, TIMING, VIDEO, AUDIO, VIEW, AUTO, HELP = (
    "menu:file", "menu:edit", "menu:subtitles", "menu:timing", "menu:video", "menu:audio", "menu:view",
    "menu:automation", "menu:help")
TRANSPORT, FULLSCREEN, AUDIOBOX, EDITOR, VISUAL, PICKER, TABS = (
    "video-transport", "video-fullscreen", "audio-box", "line-editor", "visual-tools", "colour-picker",
    "document-tabs")
AUTOPANEL = "automation-panel"
TEMPLATEPANEL = "template-editor"

icon("open-subtitles", "Open subtitles", ["opensubs.png"], [FILE, "video-context-menu", "explorer"], page(True) + plus_badge())
icon("save", "Save", ["Save.png"], [FILE, "tab-menu", "shift-times-panel"], floppy())
icon("save-all", "Save all subtitles", ["SaveAll.png"], [FILE, "tab-menu"],
     stroke("M4.5 3.5v-2h8l2 2v8h-2") + stroke("M1.5 4.5h9l2 2v8h-11z") + stroke("M4.5 4.5v2.5h4V4.5")
     + stroke("M3.5 14.5v-3h6v3"))
icon("save-as", "Save as", ["SaveAs.png"], [FILE],
     floppy(True) + accent(stroke("M9.5 14.5l.5-2 3.5-3.5 1.5 1.5-3.5 3.5z")))
icon("save-translation", "Save translation", ["SaveTl.png"], [FILE],
     floppy(True) + accent(stroke("M10 10.5h4.5M12.25 10.5v4")))
icon("recent-subtitles", "Recently opened subtitles", ["RecentSubs.png"], [FILE, "video-context-menu"], page(True) + clock_badge())
icon("close-subtitles", "Remove subtitles from the editor", ["Close.png"], [FILE], page(True) + cross_badge())
icon("save-with-video-name", "Save subtitles with video name", ["SaveWithVideoName.png"], [FILE],
     floppy(True) + accent(rect(9.5, 9.5, 5, 5, 1), stroke("M11.5 9.5v5")))
icon("last-session", "Load last session", ["Last Session.png"], [FILE],
     stroke("M5.5 4.5v-2h9v7h-2") + rect(1.5, 6.5, 11, 7, 1) + stroke("M1.5 8.5h11")
     + accent(stroke("M5 11.5h4M7.5 10l1.5 1.5L7.5 13")), mirror=True)
icon("settings", "Settings", ["Settings.png"], [FILE, "settings-dialog", "font-catalog", "explorer"], gear())
icon("exit", "Exit", ["Exit.png"], [FILE],
     stroke("M8 1.5v6") + stroke("M4.5 4a5.5 5.5 0 1 0 7 0"))

UNDO = stroke("M5.5 3.5l-3 3 3 3") + stroke("M2.5 6.5h7a3.5 3.5 0 0 1 0 7h-3")
icon("undo", "Undo", ["Undo.png"], [EDIT], UNDO, mirror=True)
icon("redo", "Redo", ["Redo.png"], [EDIT],
     stroke("M10.5 3.5l3 3-3 3") + stroke("M13.5 6.5h-7a3.5 3.5 0 0 0 0 7h3"), mirror=True)
icon("undo-to-last-save", "Undo to last save", ["UndoToLastSave.png"], [EDIT],
     stroke("M7.5 4.5l-3 3 3 3") + stroke("M4.5 7.5h5.5a3 3 0 0 1 0 6h-2") + accent(stroke("M1.5 2.5v10")),
     mirror=True)
icon("history", "History", ["History.png"], [EDIT, "history-panel"],
     RELOAD_CCW + stroke("M8 5.5v3l2.5 1.5"))
icon("find-replace", "Find and replace", ["FindReplace.png"], [EDIT, "search-tool"],
     magnifier(6, 6, 4, 2) + accent(stroke("M8.5 12.5h6M12.5 10.5l2 2-2 2")), mirror=True)
icon("search", "Find", ["Search.png"], [EDIT, "search-tool"], magnifier(6.5, 6.5, 4.5, 4))
icon("quick-open", "Quick Open", [], [FILE, "quick-pick"], page(True) + accent(magnifier(11, 11, 2.5, 1.75)))
icon("command-palette", "Command palette", [], [VIEW, "quick-pick"],
     rect(1.5, 2.5, 13, 11, 1) + accent(stroke("M4.5 6l2 2-2 2")) + stroke("M8.5 10h3"), mirror=True)
icon("sort", "Sort lines", ["Sort.png"], [EDIT, "style-manager"],
     stroke("M1.5 4.5h7M1.5 8h5M1.5 11.5h3") + accent(stroke("M12 2.5v11M9.5 11l2.5 2.5 2.5-2.5")), mirror=True)
icon("sort-selected", "Sort selected lines", ["SortSel.png"], [EDIT],
     stroke("M4 4.5h5M4 8h3.5M4 11.5h2") + stroke("M12 2.5v11M9.5 11l2.5 2.5 2.5-2.5")
     + accent(stroke("M1.5 3v10")), mirror=True)
icon("select-lines", "Select lines", ["Sellines.png"], [EDIT, "select-lines"],
     stroke("M7.5 4h7M7.5 8h7M7.5 12h7") + accent(frect(2, 3, 3, 2), frect(2, 11, 3, 2)) + rect(2.5, 7, 2, 2, 0),
     mirror=True)

icon("open-video", "Open video", ["openvideo.png"], [VIDEO, "video-context-menu", "dummy-video", "explorer"],
     video_film() + accent(stroke("M12.5 10.5v4M10.5 12.5h4")))
icon("recent-video", "Recently opened videos", ["RecentVideo.png"], [VIDEO, "video-context-menu"],
     video_film(7.5, 7.5, 8.5)
     + accent(stroke("M11.5 9.5h2a4 4 0 0 1 2 2v2a4 4 0 0 1-2 2h-2a4 4 0 0 1-2-2v-2a4 4 0 0 1 2-2z"),
              stroke("M12.5 11.5v1h1")))
icon("open-keyframes", "Open keyframes", ["OpenKeyframes.png"], [VIDEO, "explorer"], diamond(6, 6.5, 4.5) + plus_badge())
icon("save-keyframes", "Save keyframes", [], [VIDEO], diamond(6, 6.5, 4.5) + accent(stroke("M12 9.5v4.5M10 12l2 2 2-2")))
icon("close-keyframes", "Close keyframes", [], [VIDEO], diamond(6, 6.5, 4.5) + cross_badge())
icon("recent-keyframes", "Recently opened keyframes", ["RecentKeyframes.png"], [VIDEO],
     diamond(6, 6.5, 4.5) + clock_badge())
icon("open-timecodes", "Open timecodes", [], [VIDEO, "explorer"], timecodes_ruler() + plus_badge())
icon("recent-timecodes", "Recently opened timecodes", [], [VIDEO], timecodes_ruler() + clock_badge())
icon("save-timecodes", "Save timecodes", [], [VIDEO], timecodes_ruler() + accent(stroke("M12 9.5v4.5M10 12l2 2 2-2")))
icon("close-timecodes", "Close timecodes", [], [VIDEO], timecodes_ruler() + cross_badge())
icon("set-start-time", "Insert start time from video", ["SetStartTime.png"], [VIDEO],
     time_insert(start=True))
icon("set-end-time", "Insert end time from video", ["SetEndTime.png"], [VIDEO],
     time_insert(start=False))
icon("frame-previous", "Previous frame", ["PrevFrame.png"], [VIDEO, TRANSPORT, FULLSCREEN],
     rect(6.5, 3.5, 8, 9, 1) + stroke("M9.5 3.5v9M11.5 3.5v9") + accent(stroke("M4 5.5L1.5 8 4 10.5")))
icon("frame-next", "Next frame", ["NextFrame.png"], [VIDEO, TRANSPORT, FULLSCREEN],
     rect(1.5, 3.5, 8, 9, 1) + stroke("M4.5 3.5v9M6.5 3.5v9") + accent(stroke("M12 5.5L14.5 8 12 10.5")))
icon("keyframe-previous", "Go to previous keyframe", ["PrevKeyframe.png"], [VIDEO, TRANSPORT],
     diamond(10.5, 8, 4) + accent(stroke("M4 5.5L1.5 8 4 10.5")))
icon("keyframe-next", "Go to next keyframe", ["NextKeyframe.png"], [VIDEO, TRANSPORT],
     diamond(5.5, 8, 4) + accent(stroke("M12 5.5L14.5 8 12 10.5")))
icon("video-to-start-time", "Go to start time", ["videoonstime.png"], [VIDEO, AUDIOBOX],
     stroke("M5.5 2.5h-2v11h2") + accent(stroke("M14.5 8h-8M9 5.5L6.5 8 9 10.5")))
icon("video-to-end-time", "Go to end time of line", ["videoonetime.png"], [VIDEO, AUDIOBOX],
     stroke("M10.5 2.5h2v11h-2") + accent(stroke("M1.5 8h8M7 5.5L9.5 8 7 10.5")))
icon("audio-to-selection-start", "Go to selection start", [], [AUDIOBOX],
     stroke("M6.5 7v2M8.5 5v6M10.5 6v4M12.5 4.5v7M14.5 6.5v3") + accent(stroke("M3.5 2.5v11M1.5 2.5h4M1.5 13.5h4")))
icon("audio-to-selection-end", "Go to selection end", [], [AUDIOBOX],
     stroke("M1.5 6.5v3M3.5 4.5v7M5.5 6v4M7.5 5v6M9.5 7v2") + accent(stroke("M12.5 2.5v11M10.5 2.5h4M10.5 13.5h4")))
icon("audio-to-video-time", "Set audio position to video time", ["SetVideoTimeOnAudio.png"], [VIDEO],
     waveform(1.5, 4.5, 11.5) + accent(stroke("M8 1.5v13")))
icon("audio-marker-to-video-time", "Set audio marker to video time", ["SetVideoTimeOnAudioMark.png"],
     [VIDEO], waveform(1.5, 4.5, 11.5) + accent(stroke("M10.5 14.5v-13h3.5l-1 1.5 1 1.5h-3.5")))
icon("zoom", "Zoom video", ["Zoom.png"], [VIDEO],
     magnifier(6.5, 6.5, 4.5, 4) + accent(stroke("M6.5 4.5v4M4.5 6.5h4")))

icon("media-play", "Play", ["play.png", "play1.png", "PlayMenu.png"], [TRANSPORT, FULLSCREEN, VIDEO, "video-context-menu",
                                                                        AUTOPANEL],
     triangle(4.5, 2.5, 9, 11))
icon("media-pause", "Pause", ["pause.png", "pause1.png", "PauseMenu.png"], [TRANSPORT, FULLSCREEN, VIDEO, "video-context-menu"],
     frect(3.5, 2.5, 3, 11, 0.5) + frect(9.5, 2.5, 3, 11, 0.5))
icon("media-stop", "Stop", ["stop.png", "stop1.png", "button_stop.png"], [TRANSPORT, FULLSCREEN, AUDIOBOX, "video-context-menu", AUTOPANEL],
     frect(3, 3, 10, 10, 1))
icon("play-line", "Play the current line", ["playline.png", "playline1.png", "button_playsel.png"],
     [TRANSPORT, FULLSCREEN, AUDIOBOX],
     stroke("M3.5 2.5h-2v11h2M12.5 2.5h2v11h-2") + triangle(5.5, 4.5, 6, 7))
icon("media-previous-file", "Previous file", ["backward.png", "backward1.png"], [TRANSPORT],
     frect(1, 2, 2, 12, 0.5) + triangle(4.5, 2.5, 9, 11, right=False))
icon("media-next-file", "Next file", ["forward.png", "forward1.png"], [TRANSPORT],
     triangle(2.5, 2.5, 9, 11) + frect(13, 2, 2, 12, 0.5))
icon("show-toolbar", "Full screen bar", [], [FULLSCREEN, "settings-dialog"],
     layout(stroke("M1.5 9.5h13"), frect(3.5, 10.75, 2, 1.5, 0.25), frect(7, 10.75, 2, 1.5, 0.25),
            frect(10.5, 10.75, 2, 1.5, 0.25)))

icon("open-audio", "Open audio", ["OpenAudio.png"], [AUDIO, "explorer"], note(.75, 1, 10) + plus_badge())
icon("recent-audio", "Recently opened audio", ["RecentAudio.png"], [AUDIO], note(.75, 1, 10) + clock_badge())
icon("audio-from-video", "Open audio from video", ["OpenAudioFromVideo.png"], [AUDIO],
     video_film() + accent(note(8.5, 8, 6.5)))
icon("close-audio", "Close audio", ["CloseAudio.png"], [AUDIO], note(.75, 1, 10) + cross_badge())
icon("save-audio", "Save audio of selected lines", [], [AUDIO, "grid-menu"], note(.75, 1, 10) + save_badge())

icon("audio-previous-line", "Previous line", ["button_prev.png"], [AUDIOBOX],
     solid("M7.5 3.5v9L2 8z") + solid("M14 3.5v9L8.5 8z"))
icon("audio-next-line", "Next line", ["button_next.png"], [AUDIOBOX],
     solid("M8.5 3.5v9L14 8z") + solid("M2 3.5v9L7.5 8z"))
icon("audio-play", "Play", ["button_PlayLine.png"], [AUDIOBOX],
     triangle(4.5, 3, 8, 10))
icon("play-before-mark", "Play before the tag", ["button_playbefore.png"], [AUDIOBOX],
     triangle(2, 4, 6, 8) + accent(stroke("M11.5 2v12")))
icon("play-after-mark", "Play after the tag", ["button_playafter.png"], [AUDIOBOX],
     accent(stroke("M4.5 2v12")) + triangle(8, 4, 6, 8))
icon("play-before-start", "Play 500ms before the start time", ["button_playfivehbefore.png"], [AUDIOBOX],
     triangle(1.5, 4.5, 5, 7) + stroke("M12.5 2.5h-2v11h2"))
icon("play-after-start", "Play 500 ms after the start time", ["button_playfirstfiveh.png"], [AUDIOBOX],
     stroke("M5.5 2.5h-2v11h2") + triangle(9, 4.5, 5, 7))
icon("play-before-end", "Play 500ms before the end time", ["button_playlastfiveh.png"], [AUDIOBOX],
     triangle(2, 4.5, 5, 7) + stroke("M10.5 2.5h2v11h-2"))
icon("play-after-end", "Play 500ms after the end time", ["button_playfivehafter.png"], [AUDIOBOX],
     stroke("M3.5 2.5h2v11h-2") + triangle(9, 4.5, 5, 7))
icon("play-to-end", "Play to the end", ["button_playtoend.png"], [AUDIOBOX],
     triangle(2, 3.5, 7, 9) + stroke("M11.5 3.5v9M14 3.5v9"))
icon("lead-in", "Add lead-in to the active line", ["button_leadin.png"], [AUDIOBOX],
     stroke("M13.5 2.5h-2v11h2") + accent(stroke("M9.5 8h-8M4 5.5L1.5 8 4 10.5")))
icon("lead-out", "Add lead-out to the active line", ["button_leadout.png"], [AUDIOBOX],
     stroke("M2.5 2.5h2v11h-2") + accent(stroke("M6.5 8h8M12 5.5l2.5 2.5-2.5 2.5")))
icon("commit", "Commit", ["button_audio_commit.png"], [AUDIOBOX], stroke("M2.5 8.5l3.5 3.5 7.5-8"))
icon("go-to-selection", "Go to selection", ["button_audio_go.png"], [AUDIOBOX, "reference-tray"],
     stroke("M1.5 8h6M5.5 6l2 2-2 2") + accent(stroke("M11 3.5H9.5v9H11M12.5 3.5H14v9h-1.5")))
icon("karaoke", "Karaoke mode", ["button_karaoke.png"], [AUDIOBOX],
     rect(1.5, 4.5, 13, 7, 1) + stroke("M5.5 4.5v7M10.5 4.5v7") + accent(frect(2, 5, 3, 6)))
icon("karaoke-split", "Karaoke split mode", ["button_auto_split.png"], [AUDIOBOX],
     rect(1.5, 4.5, 13, 7, 1) + stroke("M5.5 4.5v7") + accent(stroke("M10.5 1.5v13")))
icon("auto-commit", "Auto commit", ["button_auto_commit.png"], [AUDIOBOX],
     stroke("M1.5 7l3 3 6-6.5") + accent(letters("A", 11, 10)))
icon("next-after-commit", "Go to the next line after commit", ["button_go_next_after_commit.png"], [AUDIOBOX],
     stroke("M1.5 7.5l2.5 2.5 5-5.5") + accent(stroke("M9.5 11.5h5M12.5 9.5l2 2-2 2")))
icon("auto-scroll", "Scroll to the active line", ["button_auto_go.png"], [AUDIOBOX],
     stroke("M1.5 6h5M4.5 4l2 2-2 2") + stroke("M9.5 2.5H8v7h1.5M12.5 2.5H14v7h-1.5") + accent(letters("A", 3, 10)))
icon("spectrum", "Spectrum mode", ["button_spectrum.png"], [AUDIOBOX],
     stroke("M2.5 13.5v-3M5 13.5v-7M7.5 13.5v-10M10 13.5v-6M12.5 13.5v-8"))
icon("spectrum-nonlinear", "Non-linear spectrum", ["SpectrumNonLinear.png"], [AUDIOBOX],
     stroke("M2.5 13.5v-3M5 13.5v-7M7.5 13.5v-10M10 13.5v-6M12.5 13.5v-8")
     + accent(stroke("M1.5 12.5C6 12.5 11 9 14.5 2.5")))
icon("link", "Link", ["button_link.png", "ScaleLink.png"], [AUDIOBOX, VISUAL, "script-properties", "settings-dialog"],
     stroke("M7 4.5l1.5-1.5a2.5 2.5 0 0 1 3.5 3.5L10.5 8M9 11.5l-1.5 1.5a2.5 2.5 0 0 1-3.5-3.5L5.5 8")
     + stroke("M6.5 9.5l3-3"))

icon("tag-font", "Font selection", ["Font.png"], [EDITOR, "font-dialog", "explorer"],
     fill("M5 2h6v2H7v3h3v2H7v5H5z"))
icon("tag-bold", "Bold", ["Bold.png"], [EDITOR],
     fill("M4 2h6a2 2 0 0 1 2 2v1.5c0 .75-.25 1.5-1 2 1.25.25 2 1.25 2 2.5v1.5a2.5 2.5 0 0 1-2.5 2.5H4z"
          "M6 4h3.25a.75.75 0 0 1 .75.75v1.5a.75.75 0 0 1-.75.75H6zM6 9h4.25a.75.75 0 0 1 .75.75v1.5a.75.75 0 0 1-.75.75H6z",
          "evenodd"))
icon("tag-italic", "Italic", ["Italic.png"], [EDITOR], stroke("M7 2.5h5M4 13.5h5M9.5 2.5l-3 11"))
icon("tag-underline", "Underline", ["Under.png"], [EDITOR],
     stroke("M4.5 2.5V7a3.5 3.5 0 0 0 7 0V2.5") + accent(stroke("M3.5 13.5h9")))
icon("tag-strikeout", "Strikethrough", ["Strike.png"], [EDITOR],
     stroke("M11.25 4.25C10.75 3 9.5 2.5 8 2.5c-2 0-3.25 1-3.25 2.5 0 1.25.75 2 2 2.5M10.25 9.25c.5.5.75 1 .75 1.75 0 1.5-1.25 2.5-3 2.5-1.75 0-3-.75-3.5-2")
     + accent(stroke("M2.5 8h11")))
icon("colour-primary", "Primary color", ["kolor1.png"], [EDITOR], roboto_a() + accent(frect(4, 12, 8, 3, 0.5)))
icon("colour-secondary", "Secondary color for karaoke", ["kolor2.png"], [EDITOR],
     roboto_a() + rect(4.5, 12.5, 7, 2, 0.5) + accent(frect(4, 12, 4, 3, 0.5)))
icon("colour-outline", "Border color", ["kolor3.png"], [EDITOR],
     roboto_a() + accent(rect(4.5, 12.5, 7, 2, 0.5)))
icon("colour-shadow", "Shadow color", ["kolor4.png"], [EDITOR],
     roboto_a() + rect(4.5, 11.5, 6, 2, 0.5) + accent(fill("M11 12h1v3H5v-1h6z")))
ALIGN_CELLS = {7: (3, 3), 8: (8, 3), 9: (13, 3), 4: (3, 8), 5: (8, 8), 6: (13, 8), 1: (3, 13), 2: (8, 13), 3: (13, 13)}
ALIGN_NAMES = {1: "Bottom-left", 2: "Bottom-center", 3: "Bottom-right", 4: "Middle-left", 5: "Center",
               6: "Middle-right", 7: "Top-left", 8: "Top-center", 9: "Top-right"}


def alignment_grid(chosen=None):
    cells = "".join(frect(x - 1, y - 1, 2, 2) for n, (x, y) in sorted(ALIGN_CELLS.items()) if n != chosen)
    if chosen is None:
        return cells
    x, y = ALIGN_CELLS[chosen]
    return cells + accent(frect(x - 1.5, y - 1.5, 3, 3, 0.5))


for n in range(1, 10):
    icon("alignment-%d" % n, "%s (an%d)" % (ALIGN_NAMES[n], n), [], [EDITOR], alignment_grid(n))
icon("alignment-mixed", "Text position (mixed)", [], [EDITOR], alignment_grid())
icon("margin-left", "Left margin", [], [EDITOR],
     stroke("M2.5 2v12") + stroke("M13.5 5.5h-6v5h6") + accent(stroke("M3.5 8h3M5 6.5l1.5 1.5-1.5 1.5")))
icon("margin-right", "Right margin", [], [EDITOR],
     stroke("M13.5 2v12") + stroke("M2.5 5.5h6v5h-6") + accent(stroke("M12.5 8h-3M11 6.5l-1.5 1.5 1.5 1.5")))
icon("margin-vertical", "Vertical margin", [], [EDITOR],
     stroke("M2 2.5h12M2 13.5h12") + stroke("M5.5 6.5h5v3h-5z") + accent(stroke("M8 3.5v2M8 10.5v2")))

icon("editor", "Line editor", ["editor.png"], ["video-context-menu", "settings-dialog"],
     rect(1.5, 2.5, 13, 11, 1) + stroke("M4 6.5h5M4 9.5h7") + accent(stroke("M11.5 5v3")), mirror=True)
icon("script-properties", "ASS file properties", ["Assprops.png"], [SUBS, "script-properties", "settings-dialog"],
     page() + stroke("M5.5 7.5h1M8 7.5h2.5M5.5 10h1M8 10h2.5M5.5 12.5h1M8 12.5h2.5"), mirror=True)
icon("styles", "Style manager", ["Style.png"], [SUBS, "style-manager", "search-tool", "select-lines", "grid-menu",
                                                "tab-menu"],
     stroke("M8 1.5a6.5 6.5 0 1 0 0 13c1 0 1.5-.75 1.5-1.5s-.5-1-.5-1.75.75-1.25 1.5-1.25H12a2.5 2.5 0 0 0 2.5-2.5C14.5 4 11.5 1.5 8 1.5z")
     + accent(dot(4.75, 7.5, 1), dot(6.75, 4.5, 1), dot(10, 4.5, 1)))
icon("convert", "Convert", ["Convert.png"], ["settings-dialog"],
     stroke("M2.5 5.5h10M10 3l2.5 2.5L10 8") + stroke("M13.5 10.5h-10M6 8l-2.5 2.5L6 13"))
icon("shift-times", "Shift times", ["Time.png"], [TIMING, SUBS, VIDEO],
     circle(6.5, 6.5, 5) + stroke("M6.5 4v2.5l2 1.5") + accent(stroke("M9.5 12.5h5M12.5 10.5l2 2-2 2")))
icon("resample", "Resample subtitles", ["subsResample.png"], [SUBS, VISUAL, "resample"],
     rect(1.5, 8.5, 6, 6, 1) + stroke("M1.5 5.5v-3a1 1 0 0 1 1-1h11a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1h-3")
     + accent(stroke("M6 10l6-6M8.5 4H12v3.5")))
icon("font-collector", "Font collector", ["FontCollector.png"], [SUBS, "font-collector", "grid-menu"],
     stroke("M1.5 9.5h3l1 2h5l1-2h3v4a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z")
     + accent(stroke("M5.5 7L8 1.5 10.5 7M6.5 5h3")))
icon("spellchecker", "Check spelling", ["Spellchecker.png"], [SUBS, "spell-checker", "text-field-menu", "settings-dialog"],
     stroke("M1.5 3.5h9M1.5 7h6") + accent(stroke("M1.5 11l1.5-1.5 1.5 1.5 1.5-1.5L7.5 11"))
     + stroke("M8.5 11l2 2 4-4.5"), mirror=True)
icon("hide-tags", "Hide tags", ["HideTags.png"], [SUBS, EDITOR],
     stroke("M5.5 2.5h-1a1 1 0 0 0-1 1v3L2.5 8l1 1.5v3a1 1 0 0 0 1 1h1")
     + stroke("M10.5 2.5h1a1 1 0 0 1 1 1v3l1 1.5-1 1.5v3a1 1 0 0 1-1 1h-1") + accent(stroke("M10 4l-4 8")))

icon("automation", "Load script", ["Automation.png"], [AUTO, AUTOPANEL],
     page() + accent(stroke("M6.5 7.5L5 9.25 6.5 11M9.5 7.5L11 9.25 9.5 11")))
icon("help", "HikariSub website", ["Help.png"], [HELP],
     circle(8, 8, 6.5) + stroke("M6 6.25a2 2 0 1 1 3 1.75c-.5.25-1 .5-1 1.25v.5") + dot(8, 11.5, 0.75))
icon("report-issue", "Report an issue", ["Nazi.png"], [HELP],
     stroke("M5.5 6.5a2.5 2.5 0 0 1 5 0v4a2.5 2.5 0 0 1-5 0z") + stroke("M6.5 4.5l-1-2M9.5 4.5l1-2")
     + stroke("M2.5 7.5h3M10.5 7.5h3M2.5 11h3M10.5 11h3") + accent(stroke("M8 6.5v6")))
icon("check-updates", "Check for updates", ["About.png"], [HELP],
     RELOAD_CW + accent(stroke("M8 5.5v5M6 8.5l2 2 2-2")))
icon("about", "About", ["About.png"], [HELP, "about", "translation-matching"],
     circle(8, 8, 6.5) + stroke("M8 7.5v4") + dot(8, 5, 0.75))
icon("credits", "Credits", ["Helpers.png"], [HELP, "credits"],
     circle(6, 5, 2.5) + stroke("M1.5 13.5a4.5 4.5 0 0 1 9 0") + accent(circle(11.5, 5.5, 2), stroke("M12 9.5a3 3 0 0 1 2.5 3")))
icon("whats-new", "What's new", [], [HELP, "home"],
     stroke("M9.5 2.5h-6v11h9v-6") + stroke("M5.5 9.5h5M5.5 11.5h3") + accent(stroke("M12.5 1v4M10.5 3h4")))

icon("notice-warning", "Warning", [], ["dialogs", FULLSCREEN],
     stroke("M8 2l6.5 11.5h-13z") + accent(stroke("M8 6.5v3.5"), dot(8, 11.75, 0.75)))
icon("notice-error", "Error", [], ["dialogs", "notices"],
     stroke("M5.5 1.5h5l4 4v5l-4 4h-5l-4-4v-5z") + accent(stroke("M8 4.75v4"), dot(8, 11.25, 0.75)))
icon("calendar", "Choose a date", [], ["date-picker"],
     rect(1.5, 2.5, 13, 12, 1) + stroke("M1.5 6h13M5 1v3M11 1v3")
     + accent(stroke("M4.5 9h1M7.5 9h1M10.5 9h1M4.5 11.5h1M7.5 11.5h1")))
icon("chevron-left", "Previous", [], ["date-picker"], stroke("M9.5 4.5L6 8l3.5 3.5"), mirror=True)
icon("chevron-right", "Next", [], ["date-picker", "dialogs"], stroke("M6.5 4.5L10 8l-3.5 3.5"), mirror=True)
icon("chevron-down", "Expanded", [], ["dialogs", "status-bar"],stroke("M4.5 6.5L8 10l3.5-3.5"))
icon("chevron-up", "Previous AI change", [], [EDIT], stroke("M4.5 9.5L8 6l3.5 3.5"))

icon("run-busy", "Running", [], ["automation", "notices"],
     stroke("M8 1.5a6.5 6.5 0 1 0 6.5 6.5") + accent(stroke("M8 1.5a6.5 6.5 0 0 1 6.5 6.5")))
icon("run-applied", "Applied", [], ["automation", "notices"],
     circle(8, 8, 6.5) + accent(stroke("M5 8.25l2 2 4-4.5")))
icon("run-cancelled", "Cancelled", [], ["automation", "notices", AUTO],
     circle(8, 8, 6.5) + accent(stroke("M4.5 11.5L11.5 4.5")))

LAYOUT_CUT = (stroke("M8.5 13.5h-6a1 1 0 0 1-1-1v-9a1 1 0 0 1 1-1h11a1 1 0 0 1 1 1v5") + stroke("M1.5 6h13M6 6v7.5"))
icon("layout", "Layout", [], [VIEW, "status-bar"],
     rect(1.5, 1.5, 5, 5, 1) + rect(9.5, 1.5, 5, 5, 1) + rect(1.5, 9.5, 5, 5, 1)
     + stroke("M1.5 3.5h5M9.5 3.5h5M1.5 11.5h5") + accent(rect(9.5, 9.5, 5, 5, 1), stroke("M9.5 11.5h5")))
icon("layout-save", "Save layout as", [], [VIEW, "status-bar", "save-layout"],
     LAYOUT_CUT + accent(stroke("M12.5 9.5v5M10 12h5")))
icon("layout-reset", "Reset this layout", [], [VIEW, "status-bar"],
     LAYOUT_CUT + RELOAD_BADGE)
icon("layout-manage", "Manage layouts", [], [VIEW, "status-bar", "manage-layouts"],
     LAYOUT_CUT + accent(stroke("M10 10.5h4.5M10 12.5h4.5M10 14.5h4.5")))
icon("layout-lock", "Lock layout", [], [VIEW, "status-bar", "dock-headers"],
     rect(3.5, 7.5, 9, 7) + stroke("M5.5 7.5V5a2.5 2.5 0 0 1 5 0v2.5") + accent(stroke("M8 10.5v1.5")))

icon("window-minimize", "Minimise", [], ["title-bar"], stroke("M3.5 8.5h9"))
icon("window-maximize", "Maximise", [], ["title-bar"], rect(3.5, 3.5, 9, 9, 0.5))
icon("window-restore", "Restore", [], ["title-bar"],
     rect(3.5, 5.5, 7, 7, 0.5) + stroke("M5.5 5.5v-2h7v7h-2"))
icon("window-close", "Close", [], ["title-bar"], stroke("M3.5 3.5l9 9M12.5 3.5l-9 9"))

icon("tool-crosshair", "Position pointer", ["Cross.png"], [VISUAL],
     circle(8, 8, 4) + stroke("M8 1.5v3M8 11.5v3M1.5 8h3M11.5 8h3") + accent(dot(8, 8, 1)))
ARROWS4 = stroke("M8 1.5v13M1.5 8h13M6 3.5l2-2 2 2M6 12.5l2 2 2-2M3.5 6l-2 2 2 2M12.5 6l2 2-2 2")
icon("tool-position", "Text positioning", ["Position.png"], [VISUAL, FULLSCREEN], ARROWS4 + accent(dot(8, 8, 1.75)))
icon("tool-move", "Text moving", ["Move.png"], [VISUAL],
     accent(circle(3.5, 8, 2)) + stroke("M6.5 8h8M12.5 6l2 2-2 2"))
icon("tool-scale", "Text scaling", ["Scale.png"], [VISUAL],
     rect(1.5, 8.5, 6, 6, 1) + stroke("M7.5 8.5l6-6M10 2.5h3.5V6") + accent(stroke("M1.5 5.5v-3a1 1 0 0 1 1-1h3M14.5 10.5v3a1 1 0 0 1-1 1h-3")))
icon("tool-rotate-z", "Text Z rotation", ["FRZ.png"], [VISUAL],
     RELOAD_CW + accent(dot(8, 8, 1.5)))
icon("tool-rotate-xy", "Text X / Y rotation", ["FRXY.png"], [VISUAL],
     stroke("M8 1.5v13") + stroke("M11 4.5c2.25.5 3.5 1.5 3.5 2.5 0 1.75-3 3-6.5 3S1.5 8.75 1.5 7c0-1.25 1.75-2.25 4.25-2.75")
     + accent(stroke("M4.25 3l1.5 1.25L4.5 5.75")))
icon("tool-perspective", "Perspective", [], [VISUAL],
     stroke("M4.5 3.5l8-1.5 2 11.5-12.5-1.5z") + stroke("M8.5 2.75L8.25 12.75M3.25 7.75l10.25-.5")
     + accent(dot(4.5, 3.5, 1.5), dot(12.5, 2, 1.5), dot(14.5, 13.5, 1.5), dot(2, 12, 1.5)))
icon("tool-clip-rect", "Rectangle clipping", ["cliprect.png"], [VISUAL],
     stroke("M4 2.5h8M4 13.5h8M2.5 4v8M13.5 4v8") + accent(frect(1, 1, 3, 3), frect(12, 1, 3, 3), frect(1, 12, 3, 3),
                                                       frect(12, 12, 3, 3)))
icon("tool-clip-vector", "Vector clipping", ["clip.png"], [VISUAL],
     stroke("M3 3.5l9.5 1.5 1 8-9 1.5z") + accent(frect(1.5, 2, 3, 3), frect(11, 3.5, 3, 3), frect(12, 11.5, 3, 3),
                                                  frect(3, 12.5, 3, 3)))
icon("tool-drawing", "Vector drawing", ["drawing.png"], [VISUAL],
     stroke("M8 1.5l4.5 6.5-1.5 6.5h-6L3.5 8z") + stroke("M8 1.5v6") + accent(dot(8, 9, 1.25)))
icon("tool-move-all", "Position shifter", ["MoveAll.png"], [VISUAL],
     rect(5.5, 5.5, 5, 5, 1) + stroke("M8 3.5v-2M6.5 3L8 1.5 9.5 3M8 12.5v2M6.5 13L8 14.5 9.5 13M3.5 8h-2M3 6.5L1.5 8 3 9.5M12.5 8h2M13 6.5l1.5 1.5-1.5 1.5")
     + accent(dot(8, 8, 1)))
icon("tool-all-tags", "Hydra (all tags)", ["AllTags.png"], [VISUAL],
     stroke("M4.5 2.5h-1a1 1 0 0 0-1 1v3l-1 1.5 1 1.5v3a1 1 0 0 0 1 1h1")
     + stroke("M11.5 2.5h1a1 1 0 0 1 1 1v3l1 1.5-1 1.5v3a1 1 0 0 1-1 1h-1")
     + accent(stroke("M8 5v6M5.5 6.5l5 3M10.5 6.5l-5 3")))
icon("tool-scale-rotation", "Scale and rotation shifter", ["ScaleRotation.png"], [VISUAL],
     circle(8, 8, 6) + accent(stroke("M5 11l6-6M7.5 5H11v3.5M8.5 11H5V7.5")))

icon("vector-drag", "Move points", ["VectorDrag.png"], [VISUAL],
     accent(frect(6, 6, 4, 4)) + stroke("M6 3.5l2-2 2 2M6 12.5l2 2 2-2M3.5 6l-2 2 2 2M12.5 6l2 2-2 2"))
icon("vector-line", "Add line", ["VectorLine.png"], [VISUAL],
     stroke("M4 12l8-8") + accent(rect(1.5, 11.5, 3, 3, 0), rect(11.5, 1.5, 3, 3, 0)))
icon("vector-bezier", "Add Bézier curve", ["VectorBezier.png"], [VISUAL],
     stroke("M3 11.5C3 5 13 11 13 4.5") + stroke("M3 11.5l3-8M13 4.5l-3 8")
     + accent(rect(1.5, 11.5, 3, 3, 0), rect(11.5, 1.5, 3, 3, 0)))
icon("vector-bspline", "Add B-spline", ["VectorBspline.png"], [VISUAL],
     accent(stroke("M2.5 13.5l3-11 5 11 3-11")) + stroke("M2.5 13.5C4 6 5.5 5 8 8s4 2 5.5-5.5"))
icon("vector-freehand", "Freehand", [], [VISUAL],
     stroke("M1.5 12C3 8 4.5 6.5 6 8.5S8 12 9.5 9.5 11 5 12.5 3.5") + accent(dot(12.5, 3.5, 2)))
icon("vector-point", "Add separate point", ["VectorMove.png"], [VISUAL],
     accent(frect(2, 9, 5, 5)) + stroke("M11.5 2.5v6M8.5 5.5h6"))
icon("vector-delete", "Delete point", ["VectorDelete.png"], [VISUAL],
     stroke("M1.5 13.5C4 9 6 9 8 11s4 2 6.5-2.5") + accent(stroke("M3 2.5l4 4M7 2.5l-4 4")))
icon("shape-presets", "Shape presets", [], [VISUAL],
     circle(5.5, 5.5, 4) + stroke("M4.25 10.5l2.5 4h-5z") + accent(rect(8.5, 8.5, 6, 6, 1)))
icon("clip-invert", "Invert clip", ["InvertClipIcon1.png"], [VISUAL],
     rect(1.5, 1.5, 13, 13, 1) + circle(8, 8, 3.5)
     + accent(stroke("M1.5 4l2.5-2.5M1.5 6.5l5-5M12 1.5l2.5 2.5M9.5 1.5l5 5M1.5 12l2.5 2.5M1.5 9.5l5 5M14.5 12L12 14.5M14.5 9.5l-5 5")))

icon("shift-position", "Move position points", ["MovePos.png"], [VISUAL],
     stroke("M8 2.5v11M2.5 8h11") + accent(dot(8, 8, 2)))
icon("shift-move-start", "Change \\move starting points", ["MoveMoveStart.png"], [VISUAL],
     accent(dot(3.5, 8, 2)) + stroke("M6.5 8h7M11.5 6l2 2-2 2"))
icon("shift-move-end", "Change \\move ending points", ["Move.png"], [VISUAL],
     circle(3.5, 8, 2) + stroke("M6.5 8h4") + accent(dot(13, 8, 2)))
icon("shift-clips", "Move clips", ["MoveClips.png"], [VISUAL],
     stroke("M3 1.5h7M3 9.5h7M1.5 3v5M11.5 3v5") + accent(stroke("M8 12.5h6.5M12.5 10.5l2 2-2 2")))
icon("shift-drawings", "Move drawings", ["MoveDrawings.png"], [VISUAL],
     stroke("M2 2.5l7 1.5-1 6-5.5-1z") + accent(stroke("M8 12.5h6.5M12.5 10.5l2 2-2 2")))
icon("shift-origins", "Move \\org points", ["MoveOrgs.png"], [VISUAL],
     accent(circle(4.5, 11.5, 2.5), stroke("M4.5 8.5v6M1.5 11.5h6")) + stroke("M6.5 8C7.5 5 10 3.5 13.5 3.5M11.5 1.5l2 2-2 2"))
icon("tag-list", "Tag list", [], [VISUAL],
     stroke("M7.5 4.5h6M7.5 8h6M7.5 11.5h4") + accent(stroke("M2 2.5l3 11")))
icon("tag-change-option", "Tag change options", [], [VISUAL],
     stroke("M1.5 13.5h13l-13-6z") + accent(stroke("M11.5 1.5v5M9 4h5")))
icon("tag-edit", "Edit the tag list", [], [VISUAL],
     stroke("M2.5 13.5l1-3.5 7.5-7.5 2.5 2.5-7.5 7.5z") + stroke("M9.5 4l2.5 2.5") + accent(stroke("M2 2l2 5")))
icon("two-points", "Set angle from 2 points", ["TwoPoints.png"], [VISUAL],
     stroke("M3.5 12.5l9-8") + stroke("M1.5 12.5h13") + stroke("M8.5 12.5a5 5 0 0 0-1.25-3.25")
     + accent(dot(3.5, 12.5, 1.5), dot(12.5, 4.5, 1.5)))
icon("perspective-plane", "Show surrounding plane", [], [VISUAL],
     stroke("M5.5 5.5l5-.75 1 5.75-6.75-.75z")
     + accent(stroke("M2.5 2.5h1.5M6 2l1.5-.25M10 1.25l2.5-.25.5 2.5M13.5 5.5l.5 2.75M14.5 10.5l.5 3-2.5-.25"
                     "M10 13l-2-.25M5.5 12.5l-2-.25-1.5-.25.25-2.5M1.5 7.5l.5-2.5")))
icon("perspective-lock-outer", "Lock outer quad", [], [VISUAL],
     stroke("M2.5 2.5l9-1 1 6M8 13.5l-6.5-.5 1-10.5")
     + accent(rect(9.5, 11.5, 5, 3.5, .5), stroke("M10.5 11.5v-1.25a1.5 1.5 0 0 1 3 0v1.25")))
icon("perspective-grid", "Show grid", [], [VISUAL],
     stroke("M4.5 2.5l7-.5 3 12.5-13 .25z")
     + accent(stroke("M6.75 2.25l-1.5 12.5M9.25 2.25l1.25 12.25M3.25 6.5l9.5-.5M2.25 10.5l11.5-.25")))
icon("frame-to-scale", "Set scale by rectangle", ["FrameToScale.png"], [VISUAL],
     stroke("M2.5 9.5v-6a1 1 0 0 1 1-1h8a1 1 0 0 1 1 1v3M9.5 12.5h-6a1 1 0 0 1-1-1")
     + accent(stroke("M12.5 9.5v5M10 12h5")))
icon("scale-x", "Scale width", ["ScaleX.png"], [VISUAL],
     stroke("M1.5 11.5h13M3.5 9.5l-2 2 2 2M12.5 9.5l2 2-2 2") + accent(stroke("M6 2.5l4 4.5M10 2.5L6 7")))
icon("scale-y", "Scale height", ["ScaleY.png"], [VISUAL],
     stroke("M4.5 1.5v13M2.5 3.5l2-2 2 2M2.5 12.5l2 2 2-2") + accent(stroke("M9 3.5l2.25 3 2.25-3M11.25 6.5v4")))
icon("original-frame", "Set a custom rectangle for the current scale", ["OriginalFrame.png"], [VISUAL],
     rect(1.5, 2.5, 13, 11, 1) + accent(stroke("M5 5.5h6M8 5.5v5")))

icon("eyedropper", "Pick a colour from the screen", ["eyedropper.png"], [PICKER],
     stroke("M10.5 3.5l1.75-1.75a1.75 1.75 0 0 1 2.5 2.5L13 6") + stroke("M9 3l4 4")
     + stroke("M10 4l-6.5 6.5-1 3 3-1L12 6") + accent(stroke("M4.75 11.25l3.25-3.25")))
icon("tab-close", "Close tab", [], [TABS, FILE, "dock-headers"], stroke("M4.5 4.5l7 7M11.5 4.5l-7 7"))
icon("tab-new", "Open new tab", [], [TABS, "explorer"], stroke("M8 3v10M3 8h10"))
icon("document-modified", "Modified", [], [TABS], accent(dot(8, 8, 3)))

FOLDER = stroke("M1.5 12.5v-9a1 1 0 0 1 1-1h3.5l1.5 1.5h6a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z") + stroke(
    "M1.5 6h13")
FOLDER_CUT = stroke("M8.5 13.5h-6a1 1 0 0 1-1-1v-9a1 1 0 0 1 1-1h3.5l1.5 1.5h6a1 1 0 0 1 1 1v4") + stroke("M1.5 6h13")
LISTS, STYLEDLG, SEARCH, SHIFTPANEL, GRIDMENU, TEXTMENU, VIDEOMENU, TABMENU = (
    "style-manager", "style-manager", "search-tool", "shift-times-panel", "grid-menu", "text-field-menu",
    "video-context-menu", "tab-menu")
SCRIPT_CUT = page(True) + stroke("M6.5 6.5L5 8.25 6.5 10")

icon("move-to-top", "Move to beginning", ["arrowListDouble.png"], [STYLEDLG],
     accent(stroke("M2.5 1.5h10")) + stroke("M7.5 14.5v-10M3 9l4.5-4.5L12 9"))
icon("move-up", "Move up", ["arrow_list.png"], [STYLEDLG], stroke("M7.5 13.5v-11M3 7l4.5-4.5L12 7"))
icon("move-down", "Move down", [], [STYLEDLG], stroke("M7.5 2.5v11M3 9l4.5 4.5L12 9"))
icon("move-to-bottom", "Move to end", [], [STYLEDLG],
     accent(stroke("M2.5 14.5h10")) + stroke("M7.5 1.5v10M3 7l4.5 4.5L12 7"))
icon("move-left", "Move left", [], [EDITOR], stroke("M13.5 7.5h-11M7 3L2.5 7.5 7 12"))
icon("move-right", "Move right", [], [EDITOR], stroke("M2.5 7.5h11M9 3l4.5 4.5L9 12"))
icon("copy-to-storage", "Copy style from ASS to storage", [], [STYLEDLG],
     rect(1.5, 1.5, 12, 3, 1) + rect(1.5, 11.5, 12, 3, 1)
     + accent(stroke("M7.5 10v-4M5 8.5l2.5-2.5L10 8.5")))
icon("copy-to-all-ass", "Copy style from storage to every open ASS file", [], [STYLEDLG],
     rect(1.5, 1.5, 12, 3, 1) + rect(1.5, 12.5, 10, 2, 1) + stroke("M3.5 10.5h9a1 1 0 0 1 1 1v1")
     + accent(stroke("M7.5 6v3M5 6.5L7.5 9 10 6.5")))
icon("menu-more", "More", [],
     ["audio-box", "line-editor", "visual-tools", "title-bar", "styles-panel", "original-panel"], stroke("M4 3.5l4 3.5 4-3.5M4 8.5l4 3.5 4-3.5"))
icon("panel-menu", "Panel options", [], ["dock-headers"], dot(3.5, 8, 1.25) + dot(8, 8, 1.25) + dot(12.5, 8, 1.25))

icon("add", "Add", [], [SHIFTPANEL, LISTS, "font-catalog", GRIDMENU], stroke("M7.5 2.5v10M2.5 7.5h10"))
icon("remove", "Remove", [], [SHIFTPANEL, EDITOR, AUTOPANEL], stroke("M2.5 7.5h10"))
icon("edit", "Edit", [], [EDITOR, LISTS, GRIDMENU, VISUAL, AUTOPANEL, "explorer"],
     stroke("M11 2l3 3-8.5 8.5-3.5 1 1-3.5z") + accent(stroke("M9.5 3.5l3 3")))
icon("duplicate", "Copy", [], [LISTS],
     stroke("M5.5 4.5v-2a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1h-2") + rect(2.5, 4.5, 8, 10, 1)
     + accent(stroke("M6.5 7.5v4M4.5 9.5h4")))
icon("delete", "Delete", [], [LISTS, GRIDMENU, TEXTMENU, "explorer"],
     stroke("M2.5 4h11M6 4V2.5h4V4") + stroke("M4 4.5l.75 9a1 1 0 0 0 1 1h4.5a1 1 0 0 0 1-1l.75-9")
     + stroke("M6.75 7v5M9.25 7v5"))
icon("import", "Load", [], [LISTS, "settings-dialog"],
     stroke("M5.5 9.5h-3a1 1 0 0 1-1-1v-6a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-3")
     + accent(stroke("M7.5 4.5v10M4.5 11.5l3 3 3-3")))
icon("clear", "Clear", [], [LISTS, VISUAL, GRIDMENU, AUTOPANEL],
     stroke("M9 2l5 5-6.5 6.5-5-5z") + accent(stroke("M5.5 5.5l5 5")) + stroke("M7.5 13.5h6"))
icon("refresh", "Refresh", [], ["font-catalog", AUTOPANEL, "explorer"],
     stroke("M2.5 8a5.5 5.5 0 0 1 9.25-3.75") + stroke("M11.75 2.25v2h-2")
     + stroke("M13.5 8a5.5 5.5 0 0 1-9.25 3.75") + stroke("M4.25 13.75v-2h2"))
icon("filter", "Filter", [], [GRIDMENU, "font-catalog"], stroke("M1.5 2.5h13L9.5 8.5V13l-3 1.5v-6z"))
icon("edit-copy", "Copy", [], [GRIDMENU, TEXTMENU],
     stroke("M5.5 4.5v-2a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1h-2") + rect(2.5, 4.5, 8, 10, 1))
icon("edit-cut", "Cut", [], [GRIDMENU, TEXTMENU],
     circle(4.5, 12, 2) + circle(11.5, 12, 2) + stroke("M5.75 10.5L11.5 1.5M10.25 10.5L4.5 1.5"))
icon("edit-paste", "Paste", [], [GRIDMENU, TEXTMENU],
     stroke("M5.5 2.5h-2a1 1 0 0 0-1 1v10a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-10a1 1 0 0 0-1-1h-2") + rect(5.5, 1.5, 5, 2, 0.5)
     + accent(stroke("M5.5 7.5h5M5.5 10h5M5.5 12.5h3")), mirror=True)

icon("folder-open", "Choose a folder", [], [SEARCH, "font-collector", "settings-import"],
     stroke("M1.5 13.5v-10a1 1 0 0 1 1-1h3l1.5 1.5h5a1 1 0 0 1 1 1v1.5") + stroke("M1.5 13.5l2.25-7h10.75l-2.25 7z"))
icon("find-in-files", "Find in subtitles", [], [SEARCH], FOLDER_CUT + accent(circle(11.5, 11.5, 2),
                                                                             stroke("M13 13l1.5 1.5")))
icon("show-in-folder", "Open the containing folder", [], [TABMENU, FILE, "settings-dialog", "plugin-manager", "explorer"],
     FOLDER_CUT + accent(stroke("M10 14.5l4.5-4.5M11.5 10h3v3")))
icon("compare", "Subtitle comparison", [], [TABMENU, "dock-headers"],
     rect(1.5, 2.5, 6, 11, 1) + rect(8.5, 2.5, 6, 11, 1) + stroke("M3.5 5.5h2M3.5 8h2M3.5 10.5h2M10.5 5.5h2M10.5 8h2")
     + accent(stroke("M10.5 10.5h2")))
icon("reference", "Show subtitles preview", [], [GRIDMENU],
     page(True) + accent(rect(9.5, 11, 5, 3.5, 0.5), stroke("M10.75 11V9.75a1.25 1.25 0 0 1 2.5 0V11")))
icon("extract-subtitles", "Load subtitles from an MKV file", [], [GRIDMENU],
     film(1.5, 1.5, 9, 7) + stroke("M2.5 11.5h5M2.5 14h3.5") + accent(stroke("M9.5 12.5h5M12.5 10.5l2 2-2 2")))

# Qt's antialiased 1-px lines draw sharp half a unit across, a whole unit down: the x crosses there.
icon("close-video", "Unload video", [], [VIDEO], video_film() + accent(stroke("M10.5 11l4 4M14.5 11l-4 4")))
icon("fullscreen", "Full screen", [], [VIDEOMENU, "settings-dialog"],
     stroke("M1.5 5.5v-3a1 1 0 0 1 1-1h3M10.5 1.5h3a1 1 0 0 1 1 1v3M14.5 10.5v3a1 1 0 0 1-1 1h-3M5.5 14.5h-3a1 1 0 0 1-1-1v-3"))
icon("fullscreen-exit", "Exit full screen", [], [VIDEOMENU, FULLSCREEN],
     stroke("M5.5 1.5v3a1 1 0 0 1-1 1h-3M10.5 1.5v3a1 1 0 0 0 1 1h3M14.5 10.5h-3a1 1 0 0 0-1 1v3M1.5 10.5h3a1 1 0 0 1 1 1v3"))
icon("frame-snapshot", "Save frame as PNG", [], [VIDEOMENU],
     stroke("M1.5 5.5a1 1 0 0 1 1-1h2l1.5-2h4l1.5 2h2a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z")
     + accent(circle(8, 8.5, 2.5)))
icon("zoom-reset", "Reset zoom and pan", [], [VIDEO],
     magnifier(6.5, 6.5, 4.5, 4) + accent(stroke("M5 5l3 3M8 5L5 8")))
icon("zoom-in", "Zoom in", [], ["node-editor"],
     magnifier(6.5, 6.5, 4.5, 4) + accent(stroke("M6.5 4.5v4M4.5 6.5h4")))
icon("zoom-out", "Zoom out", [], ["node-editor"],
     magnifier(6.5, 6.5, 4.5, 4) + accent(stroke("M4.5 6.5h4")))
icon("volume", "Volume", [], [TRANSPORT, FULLSCREEN, AUDIOBOX],
     stroke("M1.5 6h2.5l3.5-3v10L4 10H1.5z") + accent(stroke("M10 5.5a3.5 3.5 0 0 1 0 5M12 3.5a6.25 6.25 0 0 1 0 9")))
icon("volume-muted", "Unmute", [], [FULLSCREEN, TRANSPORT],
     stroke("M1.5 6h2.5l3.5-3v10L4 10H1.5z") + accent(stroke("M10.5 6l4 4M14.5 6l-4 4")))

icon("pick-lines", "Pick selected lines", [], [VISUAL],
     stroke("M1.5 4.5h7M1.5 8h7M1.5 11.5h7") + accent(circle(12.5, 4.5, 2), stroke("M12.5 6.5v7")), mirror=True)
icon("match-previous", "Previous match", [], ["reference-tray"], stroke("M3.5 10L8 5.5l4.5 4.5"))
icon("match-next", "Next match", [], ["reference-tray"], stroke("M3.5 6L8 10.5 12.5 6"))
icon("unload", "Unload", [], [AUTOPANEL], SCRIPT_CUT + cross_badge())
icon("run-script", "Run the last loaded script", [], [AUTO, AUTOPANEL],
     SCRIPT_CUT + accent(solid("M10 9.5v5l4.5-2.5z")))

icon("settings-video", "Video", [], ["settings-dialog"], film(1.5, 3, 13, 10))
icon("settings-audio", "Audio", [], ["settings-dialog"], waveform(2, 3.5, 12.5) + stroke("M14.5 6.5v3"))
icon("appearance", "Appearance", [], ["settings-dialog"],
     circle(8, 8, 6.5) + accent(fill("M8 1.5a6.5 6.5 0 0 1 0 13z")))
icon("hotkeys", "Hotkeys", [], ["settings-dialog", AUTOPANEL],
     rect(1.5, 3.5, 13, 9, 1) + stroke("M4 6.5h1M7.5 6.5h1M11 6.5h1M4 9.5h1M11 9.5h1") + accent(stroke("M6.5 9.5h3")))


icon("audio-output", "Output device", [], [AUDIOBOX],
     rect(3.5, 1.5, 9, 13, 1) + circle(8, 4.75, 1.25) + accent(circle(8, 10.25, 2.75)))
icon("audio-video-sync", "Sync the video and audio cursors", [], [AUDIOBOX],
     rect(1.5, 1.5, 13, 5, 1) + stroke("M2.5 11.25v1.5M4.5 10v4M6.5 10.75v2.5M10.5 10.5v3M12.5 11.25v1.5")
     + accent(stroke("M8.5 1v14")))
icon("audio-line-mode", "Line timing mode", [], [AUDIOBOX],
     stroke("M2.5 3.5v9M13.5 3.5v9") + accent(frect(4, 6.5, 8, 3, 0.5)))
icon("audio-waveform", "Waveform mode", [], [AUDIOBOX],
     stroke("M1.5 7v2M3.5 5v6M5.5 2.5v11M7.5 5.5v5M9.5 3.5v9M11.5 6v4M13.5 4.5v7"))
icon("volume-quiet", "Volume", [], [AUDIOBOX], stroke("M1.5 6h2.5l3.5-3v10L4 10H1.5z"))
icon("volume-low", "Volume", [], [AUDIOBOX],
     stroke("M1.5 6h2.5l3.5-3v10L4 10H1.5z") + accent(stroke("M10 5.5a3.5 3.5 0 0 1 0 5")))
icon("karaoke-tap", "Tap to time", [], [AUDIOBOX],
     rect(2.5, 9.5, 11, 4, 1) + accent(stroke("M8 1.5v5.5M5.5 4.5L8 7l2.5-2.5")))
icon("tap-calibrate", "Calibrate tap latency", [], [AUDIOBOX],
     stroke("M5.5 2.5h5l2.5 11h-10z") + stroke("M4 10.5h8") + accent(stroke("M8 10.5l3.5-6.5")))
icon("playback-speed", "Playback speed", [], [AUDIOBOX],
     stroke("M2.5 12a5.5 5.5 0 1 1 11 0") + accent(stroke("M8 12L5.5 8")) + dot(8, 12, 1.25))
icon("audio-sliders", "Zoom and volume sliders", [], [AUDIOBOX],
     stroke("M4.5 1.5v8M4.5 11.5v3M11.5 1.5v3M11.5 6.5v8") + accent(rect(2.5, 9.5, 4, 2, .5), rect(9.5, 4.5, 4, 2, .5)))

PANELS = "dock-headers"
ROWS3 = stroke("M1.5 3.5h7M1.5 8h7M1.5 12.5h7")
EYE = stroke("M1.5 8C3 5 5.25 3.5 8 3.5s5 1.5 6.5 4.5c-1.5 3-3.75 4.5-6.5 4.5S3 11 1.5 8z")
TRASH_CUT = (stroke("M1.5 3.5h9M4.5 3.5V2h3v1.5") + stroke("M2.5 4.5l.75 9a1 1 0 0 0 1 1H8M9.5 4.5l-.25 3.5")
             + stroke("M5 6.5v5M7 6.5v3"))
SESSION_CUT = (stroke("M5.5 6.5v-4h9v5") + stroke("M8.5 13.5h-6a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1h9a1 1 0 0 1 1 1v1")
               + stroke("M1.5 8.5h11"))
LAYOUT_CUT = (stroke("M8.5 13.5h-6a1 1 0 0 1-1-1v-9a1 1 0 0 1 1-1h11a1 1 0 0 1 1 1v5") + stroke("M1.5 6h13M6 6v7.5"))
BOOK = "M3.5 13V3a1.5 1.5 0 0 1 1.5-1.5h7.5v10H5a1.5 1.5 0 0 0 0 3h7.5"
TREE_ROWS = stroke("M1.5 3.5h8M7 8h7.5M7 12.5h7.5")
TREE_LINKS = stroke("M3.5 5.5v7h2M3.5 8h2")
LINE_BARS = "M7 4.5H2.5a1 1 0 0 0-1 1v5a1 1 0 0 0 1 1H7M8.5 4.5h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-5"
COPY_BACK = stroke("M5.5 4.5v-2a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1h-2")
PASTE_BOARD = (stroke("M5.5 2.5h-2a1 1 0 0 0-1 1v10a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-10a1 1 0 0 0-1-1h-2")
               + rect(5.5, 1.5, 5, 2, 0.5))
FPS_FILM = film(1.5, 1.5, 13, 6, 3)
SWAP = accent(stroke("M10.5 12.5v-9M9.5 4.5l1-1 1 1M13.5 3.5v9M12.5 11.5l1 1 1-1"))

icon("autosave", "Open auto save", [], [FILE], floppy(True) + clock_badge())
icon("remove-temporary", "Remove temporary files", [], [FILE], TRASH_CUT + clock_badge())
icon("log", "Show / Hide log window", [], [FILE],
     rect(1.5, 2.5, 13, 11, 1) + stroke("M7 5.5h5M7 8h4M7 10.5h5") + accent(stroke("M4 5.5h1.5M4 8h1.5M4 10.5h1.5")),
     mirror=True)
icon("session-open", "Load session from file", [], [FILE], SESSION_CUT + plus_badge())
icon("session-save", "Save session to file", [], [FILE],
     floppy(True) + accent(stroke("M11.5 9.5h3v3"), rect(9.5, 11, 3.5, 3.5, 0.5)))

icon("rerun-macro", "Rerun last macro", [], [AUTO],
     SCRIPT_CUT + RELOAD_BADGE)
icon("repeat-run", "Repeat last run", [], [AUTO, AUTOPANEL],
     SCRIPT_CUT + REPEAT_BADGE)
icon("automation-manager", "Show panel", [], [AUTO],
     stroke("M4.5 3.5v-2h6l3 3v8h-2") + stroke("M10.5 14.5h-9v-10h6l3 3z")
     + accent(stroke("M5 9L3.75 10.25 5 11.5M7 9l1.25 1.25L7 11.5")))

icon("template-editor", "Template editor", [], [VIEW, TEMPLATEPANEL],
     stroke("M4.5 1.5h8v10") + rect(2.5, 3.5, 8, 11, 0.5)
     + accent(stroke("M5.5 6.5c-.75 0-.75.5-.75 1.5s-.5 1-1 1c.5 0 1 0 1 1s0 1.5.75 1.5"
                     "M7.5 6.5c.75 0 .75.5.75 1.5s.5 1 1 1c-.5 0-1 0-1 1s0 1.5-.75 1.5")))
icon("loop", "Loop the Line", [], [TEMPLATEPANEL],
     stroke("M2.5 9V7.5a3 3 0 0 1 3-3h7M10.5 2.5l2 2-2 2")
     + accent(stroke("M13.5 7v1.5a3 3 0 0 1-3 3h-7M5.5 13.5l-2-2 2-2")))
icon("problem", "Problem", [], [TEMPLATEPANEL],
     circle(8, 8, 6) + stroke("M8 4.75v4") + dot(8, 11.25, 0.75))

icon("dummy-video", "Open dummy video", [], [VIDEO], video_film() + accent(frect(10, 10, 4.5, 4.5, 0.5)))
icon("video-streams", "Streams", [], [VIDEO, VIDEOMENU],
     stroke("M1.5 3.5h6M1.5 7h6M1.5 10.5h3") + accent(note(5.5, 4, 9.5)))
icon("chapters", "Chapters", [], [VIDEO, VIDEOMENU, "explorer"],
     stroke("M1.5 13.5h13M3.5 13.5v-2M12.5 13.5v-2") + accent(stroke("M6.5 13.5v-10h5l-1.5 2 1.5 2h-5")))
icon("video-details", "Video details", [], ["menu:video"],
     video_film() + accent(circle(12, 12, 3), stroke("M12 11.5v2"), dot(12, 10.25, 0.5)))
icon("copy-position", "Copy video position", [], [VIDEOMENU],
     COPY_BACK + rect(2.5, 4.5, 8, 10, 1)
     + accent(circle(6.5, 9.5, 1.5), stroke("M6.5 6.5v1.5M6.5 11v1.5M3.5 9.5H5M8 9.5h1.5")))
icon("monitor", "Open in full screen on another monitor", [], [VIDEOMENU, FULLSCREEN],
     rect(1.5, 2.5, 13, 9, 1) + stroke("M6.5 11.5v2M9.5 11.5v2M4.5 13.5h7")
     + accent(stroke("M3.5 6v-1.5h2M12.5 6v-1.5h-2M3.5 8v1.5h2M12.5 8v1.5h-2")))
icon("progress-bar", "Progress bar", [], [VIDEOMENU, FULLSCREEN],
     rect(1.5, 2.5, 13, 11, 1) + stroke("M9.5 10.5h3") + accent(stroke("M3.5 10.5h4"), dot(8.5, 10.5, 1.25)))
icon("render-cost", "Render cost", [], [VIDEO, VIDEOMENU, FULLSCREEN],
     circle(8, 9, 5.5) + stroke("M8 3.5V1.5M6.5 1.5h3M12.5 3.5l1 1") + accent(stroke("M8 9l2.5-2.5"), dot(8, 9, 1)))
icon("aspect-ratio", "Change aspect ratio", [], [VIDEOMENU, FULLSCREEN],
     rect(1.5, 3.5, 13, 9, 1) + accent(stroke("M4 8h8M5.5 6.5L4 8l1.5 1.5M10.5 6.5L12 8l-1.5 1.5")))
icon("video-filters", "Filters", [], [VIDEOMENU, FULLSCREEN],
     rect(1.5, 6, 3.5, 4, 1) + rect(6.25, 6, 3.5, 4, 1) + rect(11, 6, 3.5, 4, 1)
     + accent(stroke("M5 8h1.25M9.75 8H11")))

icon("panels", "Panels", [], [VIEW], layout(stroke("M6.5 2.5v11M6.5 8h8")))
icon("show", "Show", [], [VIEW, FULLSCREEN], EYE + accent(dot(8, 8, 2)))
icon("hide", "Hide", [], [VIEW, GRIDMENU, TEXTMENU], EYE + circle(8, 8, 2) + accent(stroke("M2.5 13.5l11-11")))
icon("panel-float", "Float", [], [VIEW, PANELS],
     stroke("M8.5 2.5h-5a1 1 0 0 0-1 1v9a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-5") + accent(stroke("M9.5 6.5l5-5M10.5 1.5h4v4")))
icon("panel-dock", "Dock", [], [VIEW, PANELS],
     stroke("M8.5 2.5h-5a1 1 0 0 0-1 1v9a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-5") + accent(stroke("M14.5 1.5l-5 5M9.5 2.5v4h4")))
icon("panel-move", "Move panel", [], [VIEW, PANELS],
     layout(stroke("M6.5 2.5v11")) + accent(stroke("M3.5 8h8M9.5 6l2 2-2 2")))
icon("side-bar-left", "Toggle left side bar", [], [VIEW, PANELS, "title-bar"],
     layout(stroke("M5.5 2.5v11")) + accent(stroke("M3.5 5.5v5")))
icon("side-bar-right", "Toggle right side bar", [], [VIEW, PANELS, "title-bar"],
     layout(stroke("M10.5 2.5v11")) + accent(stroke("M12.5 5.5v5")))
icon("side-bar-off", "Move out of the side bar", [], [PANELS],
     rect(1.5, 1.5, 4, 13, 1) + stroke("M3.5 4.5v1M3.5 7.5v1") + accent(stroke("M7.5 8h6M11.5 6l2 2-2 2")))
icon("side-bars-swap", "Swap side bars", [], [VIEW],
     layout(stroke("M4.5 2.5v11M11.5 2.5v11")) + accent(stroke("M6.5 6.5h3M8.5 5.5l1 1-1 1M9.5 9.5h-3M7.5 8.5l-1 1 1 1")))
icon("tab-move-left", "Move tab left", [], [PANELS],
     stroke("M1.5 13.5h13M4.5 13.5v-5a1 1 0 0 1 1-1h5a1 1 0 0 1 1 1v5") + accent(stroke("M11.5 3.5h-8M5.5 1.5l-2 2 2 2")))
icon("tab-move-right", "Move tab right", [], [PANELS],
     stroke("M1.5 13.5h13M4.5 13.5v-5a1 1 0 0 1 1-1h5a1 1 0 0 1 1 1v5") + accent(stroke("M4.5 3.5h8M10.5 1.5l2 2-2 2")))
icon("layout-restore", "Restore the previous layout", [], [VIEW],
     LAYOUT_CUT + accent(stroke("M10.5 9.5L9 11l1.5 1.5"), stroke("M9 11h3.5a1.75 1.75 0 0 1 0 3.5H11")), mirror=True)

icon("tab-close-all", "Close all tabs", [], [TABMENU],
     stroke("M4.5 3.5v-1a1 1 0 0 1 1-1h8a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1h-1") + rect(1.5, 4.5, 10, 10, 1)
     + accent(stroke("M4.5 7.5l4 4M8.5 7.5l-4 4")))
icon("tab-switch", "Switch to", [], [TABMENU],
     stroke("M1.5 13.5h13M2.5 13.5v-4a1 1 0 0 1 1-1h3a1 1 0 0 1 1 1v4M8.5 13.5v-4a1 1 0 0 1 1-1h3a1 1 0 0 1 1 1v4")
     + accent(stroke("M3.5 4h9M5 2.5L3.5 4 5 5.5M11 2.5L12.5 4 11 5.5")))
icon("tab-close-others", "Close other tabs", [], [TABMENU],
     stroke("M1.5 13.5h13M6.5 13.5v-5a1 1 0 0 1 1-1h1a1 1 0 0 1 1 1v5")
     + accent(stroke("M1.5 8l3 3M4.5 8l-3 3M11.5 8l3 3M14.5 8l-3 3")))
icon("tab-close-right", "Close tabs to the right", [], [TABMENU],
     stroke("M1.5 13.5h13M2.5 13.5v-7a1 1 0 0 1 1-1h3a1 1 0 0 1 1 1v7")
     + accent(stroke("M9.5 6.5l4 4M13.5 6.5l-4 4")), mirror=True)
icon("fonts-from-subtitles", "Add fonts from subtitles", [], ["font-catalog"], page(True) + accent(letters("F", 11, 10)))

icon("dictionary", "Primary language", [], ["kanji-timer", "settings-dialog"],
     stroke(BOOK) + accent(stroke("M6.5 4.5h3.5M6.5 6.5h2")))
icon("dictionary-add", "Add word to dictionary", [], [TEXTMENU],
     stroke("M3.5 13V3a1.5 1.5 0 0 1 1.5-1.5h7.5v6") + stroke("M8 11.5H5a1.5 1.5 0 0 0 0 3h3")
     + stroke("M6.5 4.5h3.5M6.5 6.5h2") + plus_badge())

icon("make-tree", "Make tree", [], [GRIDMENU], TREE_ROWS + accent(TREE_LINKS), mirror=True)
icon("convert-folds", "Convert Aegisub folds to line groups", [], ["grid-menu"],
     stroke("M3.5 2.5h-2v11h2") + stroke("M5.5 3.5h9M9.5 8.5h5M9.5 12.5h5")
     + accent(stroke("M6.5 5.5v7h2M6.5 8.5h2")), mirror=True)
icon("tree-add-lines", "Add lines", [], [GRIDMENU],
     stroke("M1.5 3.5h8M7 8h7.5M7 12.5h1") + TREE_LINKS + plus_badge(), mirror=True)
icon("tree-select", "Select tree lines", [], [GRIDMENU],
     stroke("M4 3.5h7M8.5 8h6M8.5 12.5h6M5.5 5.5v7h1.5M5.5 8h1.5") + accent(stroke("M1.5 2.5v11")), mirror=True)
icon("insert-before", "Insert before", [], [GRIDMENU],
     stroke("M1.5 8.5h13M1.5 12.5h13") + accent(stroke("M1.5 3.5h7M12.5 1.5v4M10.5 3.5h4")), mirror=True)
icon("insert-after", "Insert after", [], [GRIDMENU],
     stroke("M1.5 3.5h13M1.5 7.5h13") + accent(stroke("M1.5 12.5h7M12.5 10.5v4M10.5 12.5h4")), mirror=True)
icon("swap-lines", "Swap", [], [GRIDMENU], stroke("M1.5 4h6M1.5 12h6") + SWAP, mirror=True)
icon("join-lines", "Join lines", [], [GRIDMENU, AUDIO],
     stroke("M1.5 3.5h3l3.5 4.5M1.5 12.5h3L8 8") + accent(stroke("M8 8h6.5")), mirror=True)
icon("join-keep-first", "Join lines and keep first", [], [GRIDMENU],
     stroke("M1.5 12.5h3L8 8") + accent(stroke("M1.5 3.5h3l3.5 4.5h6.5")), mirror=True)
icon("join-keep-last", "Join lines and keep last", [], [GRIDMENU],
     stroke("M1.5 3.5h3L8 8") + accent(stroke("M1.5 12.5h3L8 8h6.5")), mirror=True)
icon("continuous-previous", "Set times as a continuous (previous line)", [], [GRIDMENU],
     rect(1.5, 4.5, 4, 7, 1) + rect(10.5, 4.5, 4, 7, 1) + accent(stroke("M9.5 8h-3M8 6.5L6.5 8 8 9.5")))
icon("continuous-next", "Set times as a continuous (next line)", [], [GRIDMENU],
     rect(1.5, 4.5, 4, 7, 1) + rect(10.5, 4.5, 4, 7, 1) + accent(stroke("M6.5 8h3M8 6.5L9.5 8 8 9.5")))
icon("split-lines", "Split lines", [], [GRIDMENU], stroke(LINE_BARS) + accent(stroke("M7.75 2v12")))
icon("split-at-video", "Split line at video time", [], [GRIDMENU],
     stroke(LINE_BARS) + accent(stroke("M7.75 4v10"), solid("M6.25 1.5h3L7.75 3z")))
icon("split-frames", "Split lines into frames", [], [GRIDMENU, VIDEO],
     stroke("M1.5 2.5h13M1.5 13.5h13") + rect(1.5, 4.5, 3, 7, 1) + rect(6.5, 4.5, 3, 7, 1) + rect(11.5, 4.5, 3, 7, 1)
     + accent(stroke("M5.5 2.5v11M10.5 2.5v11")))
icon("align-to-video", "Align to video", [], ["menu:video"],
     rect(1.5, 1.5, 13, 9, 1) + stroke("M3.5 13.5h9M3.5 12.5v2M12.5 12.5v2")
     + accent(circle(8, 6, 2), stroke("M8 3v1M8 8v1M5 6h1M10 6h1")))
icon("split-characters", "Split lines into characters", [], [GRIDMENU],
     letters("A", 2, 5) + letters("S", 10, 5) + accent(stroke("M7.5 2.5v11")))
icon("split-words", "Split lines into words", [], [GRIDMENU],
     stroke("M1.5 5.5h4M9.5 5.5h5M1.5 10.5h4M9.5 10.5h3") + accent(stroke("M7.5 2.5v11")), mirror=True)
icon("hard-space", "Insert hard space", [], [EDIT],
     stroke("M2.5 3.5v6M13.5 3.5v6") + accent(stroke("M4.5 9.5v2h7v-2")))
icon("split-wraps", "Split lines by wraps", [], [GRIDMENU],
     stroke("M1.5 3.5h9M1.5 12.5h7") + accent(stroke("M10.5 3.5H12a2.5 2.5 0 0 1 0 5H6.5M8 7L6.5 8.5 8 10")), mirror=True)
icon("select-visible", "Select all lines visible on video", [], [GRIDMENU],
     rect(1.5, 1.5, 13, 8, 1) + triangle(6.5, 3.5, 3, 4) + stroke("M5.5 12h9M5.5 14.5h6")
     + accent(frect(1.5, 11.25, 2.5, 1.5), frect(1.5, 13.75, 2.5, 1.5)), mirror=True)
icon("paste-translation", "Paste translation from a file…", [], [GRIDMENU, "original-panel"],
     stroke("M5.5 2.5h-2a1 1 0 0 0-1 1v10a1 1 0 0 0 1 1h5M10.5 2.5h2a1 1 0 0 1 1 1v5") + rect(5.5, 1.5, 5, 2, 0.5)
     + stroke("M5.5 7.5h5M5.5 10h2.5") + accent(stroke("M10 10.5h4.5M12.25 10.5v4")))
icon("translation-shift", "Translation matching…", [], [GRIDMENU],
     ROWS3 + accent(stroke("M11.5 3v10M10 4.5l1.5-1.5L13 4.5M10 11.5l1.5 1.5 1.5-1.5")), mirror=True)
icon("filter-off", "Turn off filtering", [], [GRIDMENU],
     stroke("M9.5 8.5l5-6h-13l5 6v5l1.5-.75") + cross_badge())
icon("columns", "Hide columns", [], [GRIDMENU],
     rect(1.5, 2.5, 13, 11, 1) + stroke("M1.5 5.5h13M5.5 5.5v8M10.5 5.5v8") + accent(frect(6, 3, 4, 2)))
icon("columns-copy", "Copy columns", [], [GRIDMENU],
     COPY_BACK + rect(2.5, 4.5, 8, 10, 1) + accent(stroke("M5.5 4.5v10M7.5 4.5v10")))
icon("columns-paste", "Paste columns", [], [GRIDMENU], PASTE_BOARD + accent(stroke("M6.5 6v6.5M9.5 6v6.5")))
icon("paste-special", "Paste special", [], [GRIDMENU], PASTE_BOARD + accent(stroke("M8 6v6M5.5 7.5l5 3M10.5 7.5l-5 3")))
icon("fps", "Set new FPS", [], [GRIDMENU, "settings-dialog"], FPS_FILM + accent(letters("FPS", 2, 9)))
icon("fps-from-video", "Set FPS from video", [], [GRIDMENU],
     FPS_FILM + letters("FPS", 2, 9) + accent(stroke("M8 2.5v3.5M6.75 4.75L8 6l1.25-1.25")))

icon("compare-off", "Turn off comparison", [], [TABMENU],
     rect(1.5, 2.5, 6, 11, 1) + stroke("M3.5 5.5h2M3.5 8h2M3.5 10.5h2") + stroke("M8.5 8.5v-5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v5")
     + cross_badge())

icon("language", "Language", [], ["settings-dialog"],
     circle(8, 8, 6.5) + stroke("M8 1.5c-2 1.75-3 4-3 6.5s1 4.75 3 6.5c2-1.75 3-4 3-6.5s-1-4.75-3-6.5z")
     + accent(stroke("M1.5 8h13")))
icon("video-seek", "Video seeking method", [], ["settings-dialog"],
     stroke("M1.5 12.5h13") + stroke("M2.5 7.5h5M5.5 5.5l2 2-2 2") + accent(stroke("M10.5 4.5v8"), solid("M9 2.5h3l-1.5 2z")))
icon("theme", "Theme", [], ["settings-dialog"],
     stroke("M13.5 10A6 6 0 1 1 6 2.5a5 5 0 0 0 7.5 7.5z") + accent(stroke("M11.5 1.5v2M10.5 2.5h2")))
icon("restore-default", "Restore default", [], ["kanji-timer", "settings-dialog"],
     RELOAD_CCW + accent(dot(8, 8, 1.5)), mirror=True)
icon("settings-grid", "Subtitle grid", [], ["settings-dialog"],
     rect(1.5, 2.5, 13, 11, 1) + stroke("M1.5 5.5h13M5.5 2.5v11") + accent(stroke("M7.5 8.25h5M7.5 10.75h3")),
     mirror=True)
icon("notices", "Notices", [], ["settings-dialog"],
     rect(1.5, 5.5, 13, 8, 1) + stroke("M4 8.5h6M4 10.75h4") + accent(stroke("M3.5 3.5h9")), mirror=True)

icon("paste-selection-translation", "Paste the selected", [], ["original-panel"],
     stroke("M5.5 2.5h-2a1 1 0 0 0-1 1v10a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-10a1 1 0 0 0-1-1h-2")
     + rect(5.5, 1.5, 5, 2, 0.5) + stroke("M5.5 7.5h5M5.5 12.5h3") + accent(frect(5, 9, 6, 2.25)))
icon("comment-original", "Comment out original", [], ["original-panel"],
     stroke("M5 2.5c-1 0-1.5.5-1.5 1.5v2.5c0 .75-.5 1.5-1.5 1.5 1 0 1.5.75 1.5 1.5v2.5c0 1 .5 1.5 1.5 1.5"
            "M11 2.5c1 0 1.5.5 1.5 1.5v2.5c0 .75.5 1.5 1.5 1.5-1 0-1.5.75-1.5 1.5v2.5c0 1-.5 1.5-1.5 1.5")
     + accent(stroke("M6 6.5h4M6 9.5h3")), mirror=True)
icon("unconfirmed", "Not confirmed", [], ["original-panel"],
     stroke("M3.5 14.5v-13M3.5 2.5h9l-2 3 2 3h-9")
     + accent(stroke("M6.5 4.25a1.5 1.5 0 1 1 2 1.25c-.5.25-.5.5-.5 1"),
              '<circle cx="8" cy="7.75" r="0.25" fill="currentColor"/>'))
icon("moving-tags", "Moving tags", [], ["original-panel"],
     stroke("M3.5 3.5c-1 0-1.5.5-1.5 1.5v1c0 .75-.5 1-1 1 .5 0 1 .25 1 1v1c0 1 .5 1.5 1.5 1.5"
            "M6.5 3.5c1 0 1.5.5 1.5 1.5v1c0 .75.5 1 1 1-.5 0-1 .25-1 1v1c0 1-.5 1.5-1.5 1.5")
     + accent(stroke("M10.5 7h4M12.5 5l2 2-2 2")), mirror=True)
icon("translation-mode", "Translation mode", [], [SUBS],
     stroke("M1.5 3.5h8M1.5 6h5") + accent(stroke("M1.5 10.5h8M1.5 13h5M12.5 3v9M11 10.5l1.5 1.5 1.5-1.5")),
     mirror=True)

icon("style-apply", "Apply to the selected lines", [], ["styles-panel"],
     rect(1.5, 1.5, 6, 6, 1) + stroke("M1.5 11.5h7M1.5 14h7")
     + accent(stroke("M12 2.5v7M9.5 7.5l2.5 2.5 2.5-2.5M10.5 12.5h4M10.5 14.5h4")), mirror=True)

CAMERA_TALL = stroke("M1.5 5.5a1 1 0 0 1 1-1h2l1.5-2h4l1.5 2h2a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z")
COPY_FRONT = rect(2.5, 4.5, 8, 10, 1)
icon("frame-snapshot-subtitles", "Save frame with subtitles as PNG", [], [VIDEOMENU],
     CAMERA_TALL + circle(8, 7, 1.75) + accent(stroke("M4.5 10.5h7M6 12.5h4")))
icon("frame-copy", "Copy frame to clipboard", [], [VIDEOMENU], COPY_BACK + COPY_FRONT + accent(circle(6.5, 9.5, 2)))
icon("frame-copy-subtitles", "Copy frame with subtitles to clipboard", [], [VIDEOMENU],
     COPY_BACK + COPY_FRONT + circle(6.5, 7.5, 1.5) + accent(stroke("M4.5 10.5h4M5.5 12.5h2")))
icon("subtitles-snapshot", "Save subtitles as PNG", [], ["video-context-menu"],
     stroke("M1.5 5.5v-1a1 1 0 0 1 1-1h1.5M12 3.5h1.5a1 1 0 0 1 1 1v1M14.5 11.5v1a1 1 0 0 1-1 1H12M4 13.5H2.5a1 1 0 0 1-1-1v-1")
     + accent(stroke("M4.5 7.5h7M6 9.5h4")))
icon("subtitles-copy", "Copy subtitles to clipboard", [], ["video-context-menu"],
     stroke("M5.5 4.5v-2a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1h-2")
     + stroke("M2.5 6.5v-1a1 1 0 0 1 1-1h1M8.5 4.5h1a1 1 0 0 1 1 1v1M10.5 12.5v1a1 1 0 0 1-1 1h-1M4.5 14.5h-1a1 1 0 0 1-1-1v-1")
     + accent(stroke("M4.5 9.5h4M5.5 11.5h2")))
icon("reload-video", "Reload video", [], ["menu:video"],
     video_film() + RELOAD_BADGE)
icon("reload-audio", "Reload audio", [], ["menu:audio"], note(.75, 1, 10) + RELOAD_BADGE)
icon("screenshot", "Add the screenshot", [], ["report-issue"],
     rect(1.5, 2.5, 13, 11, 1) + stroke("M1.5 5.5h13")
     + accent(stroke("M4.5 9V7.5H6M11.5 9V7.5H10M4.5 10v1.5H6M11.5 10v1.5H10")))
icon("notice-info", "Information", [], ["dialogs", "notices", "log-panel"],
     stroke("M2.5 2.5h11a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1H7l-3 3v-3H2.5a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1z")
     + accent(stroke("M8 6.5v3"), dot(8, 4.75, 0.75)))
icon("open-link", "Open in the browser", [], ["about", "whats-new", "report-issue"],
     stroke("M7.5 2.5h-4a1 1 0 0 0-1 1v9a1 1 0 0 0 1 1h9a1 1 0 0 0 1-1v-4") + accent(stroke("M9.5 1.5h5v5M14.5 1.5L8 8")))
icon("font-catalogs", "Manage catalogs", [], ["font-catalog", "font-picker"], stroke(BOOK) + accent(letters("A", 7, 4)))
icon("getting-started", "Getting started", [], [HELP],
     stroke("M1.5 14.5h4v-4h4v-4h5") + accent(stroke("M7.5 3.5h6M11.5 1.5l2 2-2 2")), mirror=True)
icon("kanji-timer", "Kanji timer", [], [TIMING, "kanji-timer"],
     rect(1.5, 1.5, 13, 5, 1) + stroke("M6.5 1.5v5") + rect(1.5, 9.5, 13, 5, 1) + stroke("M9.5 9.5v5")
     + accent(stroke("M6.5 6.5l3 3")))
icon("karaoke-check", "Check karaoke", [], [TIMING, "karaoke-check"],
     rect(1.5, 2.5, 13, 6, 1) + stroke("M5.5 2.5v6M10.5 2.5v6") + accent(stroke("M9.5 12.5l1.5 1.5 3-3.5")))
icon("dialog-memory", "Last answers", [], ["settings-dialog", "automation-dialog"],
     stroke("M8.5 13.5h-6a1 1 0 0 1-1-1v-9a1 1 0 0 1 1-1h11a1 1 0 0 1 1 1v5") + stroke("M1.5 5h13M4 8.5h4")
     + clock_badge(), mirror=True)
icon("restart", "Restart now", [], ["updates"],
     RELOAD_CW + accent(solid("M6.5 5.5v5l4-2.5z")))
icon("skip-version", "Skip this version", [], ["updates", "settings-dialog"],
     rect(5.5, 10.5, 5, 4, 1) + accent(stroke("M2.5 10a5.5 5.5 0 0 1 11 0M11.5 8l2 2 2-2")))
icon("start-frame-earlier", "Move start one frame earlier", [], [TIMING],
     rect(7.5, 8.5, 7, 5, 1) + accent(stroke("M5.5 7.5v7M8.5 4.5h-6M4 3L2.5 4.5 4 6")))
icon("start-frame-later", "Move start one frame later", [], [TIMING],
     rect(7.5, 8.5, 7, 5, 1) + accent(stroke("M5.5 7.5v7M2.5 4.5h6M7 3l1.5 1.5L7 6")))
icon("end-frame-earlier", "Move end one frame earlier", [], [TIMING],
     rect(1.5, 8.5, 7, 5, 1) + accent(stroke("M10.5 7.5v7M13.5 4.5h-6M9 3L7.5 4.5 9 6")))
icon("end-frame-later", "Move end one frame later", [], [TIMING],
     rect(1.5, 8.5, 7, 5, 1) + accent(stroke("M10.5 7.5v7M7.5 4.5h6M12 3l1.5 1.5L12 6")))
icon("end-later-shift-following", "Lengthen and shift what follows", [], [TIMING],
     rect(1.5, 8.5, 5, 5, 1) + rect(10.5, 8.5, 4, 5, 1) + accent(stroke("M3.5 4.5h9M11 3l1.5 1.5L11 6")))
icon("end-earlier-shift-following", "Shorten and shift what follows", [], [TIMING],
     rect(1.5, 8.5, 5, 5, 1) + rect(10.5, 8.5, 4, 5, 1) + accent(stroke("M12.5 4.5h-9M5 3L3.5 4.5 5 6")))
icon("resolution-from-video", "Use video resolution", [], ["script-properties", "script-resolution"],
     video_film() + accent(stroke("M14.5 10v4.5H10M14.5 14.5l-4-4")))
icon("select-all", "Select all", [], ["choose-styles", "columns", SEARCH, "settings-import"],
     stroke("M7.5 3.5h7M7.5 8h7M7.5 12.5h7") + accent(stroke("M1.5 3.5l1 1 2-2M1.5 8l1 1 2-2M1.5 12.5l1 1 2-2")),
     mirror=True)

PUZZLE_CUT = stroke("M8.5 13.5h-6v-9h3a1.5 1.5 0 1 1 3 0h3v4")
icon("export", "Export as", [], [FILE], page(True) + accent(stroke("M9.5 12h5M12.5 10l2 2-2 2")))
icon("plugins", "Plugins", [], [AUTO, "plugin-manager"], stroke("M2.5 4.5h3a1.5 1.5 0 1 1 3 0h3v3a1.5 1.5 0 1 1 0 3v3h-9z"))
icon("plugin-install", "Install plugin", [], ["plugin-manager"], PUZZLE_CUT + plus_badge())
icon("plugin-unverified", "Unverified plugin", [], ["plugin-manager"],
     PUZZLE_CUT + accent(stroke("M12 9.5v2.5"), dot(12, 14, 0.75)))
icon("plugin-official", "By HikariSub", [], ["plugin-manager"],
     PUZZLE_CUT + accent(fill("M12 8.5l.75 2.75 2.75.75-2.75.75-.75 2.75-.75-2.75-2.75-.75 2.75-.75z")))
icon("node-editor", "Node effects", [], [VIEW, "node-editor"],
     rect(1.5, 2.5, 4, 3.5, 1) + rect(1.5, 10, 4, 3.5, 1) + rect(10.5, 6, 4, 3.5, 1)
     + accent(stroke("M5.5 4.25C8 4.25 8 7.75 10.5 7.75M5.5 11.75C8 11.75 8 7.75 10.5 7.75")))
icon("ai-assistant", "Assistant", [], ["agent-panel", "settings-dialog"],
     stroke("M7 2c.5 3 1.5 4.5 4.5 5.5-3 1-4 2.5-4.5 5.5-.5-3-1.5-4.5-4.5-5.5 3-1 4-2.5 4.5-5.5z")
     + accent(stroke("M12.5 1.5c.25 1.25.75 1.75 2 2-1.25.25-1.75.75-2 2-.25-1.25-.75-1.75-2-2 1.25-.25 1.75-.75 2-2z")))
icon("ai-send", "Send", [], ["agent-panel"],
     stroke("M1.5 7.5l13-6-4 13-3-5.5z") + accent(stroke("M7.5 9l7-7.5")), mirror=True)
icon("attach", "Attach a file", [], ["agent-panel"],
     stroke("M10.5 5v6a2.5 2.5 0 0 1-5 0V3.5a1.75 1.75 0 0 1 3.5 0V10.5a1 1 0 0 1-2 0V5.5"))
icon("review-keep", "Keep", [], ["agent-panel", "grid", EDITOR],
     stroke("M1.5 4.5h9M1.5 8h6") + accent(stroke("M8.5 12l2 2 4-4.5")), mirror=True)
icon("checkpoint", "Checkpoint", [], ["agent-panel"],
     stroke("M1.5 8h4M10.5 8h4") + accent(circle(8, 8, 2.5)))
icon("review-file", "Changed file", [], ["agent-panel"], page() + accent(stroke("M5.5 8.5h5M5.5 11h3")))
icon("review-new-file", "New file", [], ["agent-panel"], page(True) + plus_badge())

UP_BADGE = accent(stroke("M12 14.5v-5M10 11.5l2-2 2 2"))
TABBED_WINDOW = (stroke("M8.5 13.5h-6a1 1 0 0 1-1-1v-10a1 1 0 0 1 1-1h11a1 1 0 0 1 1 1v6") + stroke("M1.5 4.5h13")
                 + stroke("M3.5 4.5v-1h4v1"))
SHIELD = stroke("M8 1.5l5.5 2v4.5c0 3.5-2.5 5.5-5.5 6.5-3-1-5.5-3-5.5-6.5V3.5z")

icon("copy-path", "Copy path", [], [TABMENU, "home", "explorer"],
     COPY_BACK + COPY_FRONT + accent(stroke("M4.5 12.5l1.5-5M7 12.5l1.5-5")))
icon("timing-postprocessor", "Timing postprocessor", [], [SUBS],
     rect(5.5, 5.5, 5, 5, 1) + accent(stroke("M4 8H1.5M3 6.5L1.5 8 3 9.5M12 8h2.5M13 6.5l1.5 1.5L13 9.5")))
icon("shift-start-to-video", "Start at video", [], [VIDEO],
     rect(3.5, 7.5, 9, 5, 1) + stroke("M13.5 4.5h-7M8 3L6.5 4.5 8 6")
     + accent(solid("M2 1.5h3L3.5 3z"), stroke("M3.5 3v11")))
icon("shift-end-to-video", "End at video", [], [VIDEO],
     rect(3.5, 7.5, 9, 5, 1) + stroke("M2.5 4.5h7M8 3l1.5 1.5L8 6")
     + accent(solid("M11 1.5h3L12.5 3z"), stroke("M12.5 3v11")))
icon("shift-frames-to-video", "Shift by frames to video", [], [VIDEO],
     rect(1.5, 7.5, 9, 6, 1) + stroke("M4.5 7.5v6M7.5 7.5v6")
     + accent(stroke("M2.5 4.5h8M9 3l1.5 1.5L9 6"), stroke("M13.5 1.5v13")))
icon("center-times", "Centre times within frames", [], [VIDEO],
     stroke("M1.5 3.5v9M13.5 3.5v9") + stroke("M3 8h3M4.5 6.5L6 8 4.5 9.5M12 8H9M10.5 6.5L9 8l1.5 1.5")
     + accent(stroke("M7.5 2.5v11")))
icon("plugin-update", "Update plugin", [], ["plugin-manager"], PUZZLE_CUT + UP_BADGE)
icon("plugin-turn-on", "Turn on", [], ["plugin-panel"], PUZZLE_CUT + accent(solid("M10 9.5v5l4.5-2.5z")))
icon("test-connection", "Test connection", [], ["settings-dialog"], stroke("M1.5 8.5h3l1.5-4 3 7 1.5-3h4"))

icon("open-project", "Open folder", [], [FILE, "home"], FOLDER_CUT + plus_badge())
icon("close-project", "Close project", [], [FILE], FOLDER_CUT + cross_badge())
icon("project", "Project", [], ["title-bar", "home", "tier-chips"], FOLDER + accent(stroke("M4 8.5h8M4 10.5h5")))
icon("mine", "Mine", [], ["tier-chips"], circle(8, 5, 3) + stroke("M2.5 14.5a5.5 5.5 0 0 1 11 0"))
icon("copy-to-tier", "Copy to", [], ["tier-chips"],
     COPY_BACK + COPY_FRONT + accent(stroke("M4.5 9.5h4M7 8l1.5 1.5L7 11")))
icon("move-to-tier", "Move to", [], ["tier-chips"],
     rect(8.5, 2.5, 6, 11, 1) + accent(stroke("M1.5 8h5M5 6.5l1.5 1.5L5 9.5")))
icon("trust", "Trust this folder", [], ["notices", "settings-dialog"], SHIELD + accent(stroke("M5.5 8l2 2 3-3.5")))
icon("untrusted", "Needs a trusted folder", [], ["automation", "settings-dialog", "plugin-manager"],
     SHIELD + accent(rect(5.5, 7.5, 5, 4, 0.5), stroke("M6.5 7.5v-1a1.5 1.5 0 0 1 3 0v1")))
icon("explorer", "Explorer", [], [VIEW, "explorer"],
     stroke("M1.5 5.5v-3h3l1 1h3v2z") + stroke("M8.5 8.5h6M8.5 12.5h6") + accent(stroke("M3.5 5.5v7h3M3.5 8.5h3")),
     mirror=True)
icon("new-subtitle-file", "New subtitle file", [], ["explorer"],
     page(True) + accent(circle(12, 12, 3), stroke("M12 10.5v3M10.5 12h3")))
icon("show-all-files", "Show all files", [], ["explorer"],
     page(True) + accent(stroke("M9.5 12c.75-1.25 1.5-2 2.75-2s2 .75 2.75 2c-.75 1.25-1.5 2-2.75 2s-2-.75-2.75-2z"),
                         dot(12.25, 12, 0.75)))
icon("group-by-name", "Group by name", [], ["explorer"],
     rect(1.5, 1.5, 6, 5, 1) + rect(1.5, 9.5, 6, 5, 1)
     + accent(stroke("M9.5 4h1.5a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1H9.5M12 8h2.5")), mirror=True)
icon("file-folder", "Folder", [], ["explorer"], FOLDER)
icon("file-subtitles", "Subtitle file", [], ["explorer"], page() + accent(stroke("M5.5 9.5h5M5.5 11.5h3.5")))
icon("file-video", "Video file", [], ["explorer"],
     rect(1.5, 2.5, 13, 11, 1) + stroke("M4.5 2.5v11M11.5 2.5v11") + accent(stroke("M7 6l2.5 2L7 10z")))
icon("file-audio", "Audio file", [], ["explorer"], note(1.5, 1.5, 13))
icon("file-keyframes", "Keyframes file", [], ["explorer"], diamond(8, 8, 5.5) + accent(dot(8, 8, 1.25)))
icon("file-timecodes", "Timecodes file", [], ["explorer"],
     stroke("M13.5 11.5h-11a1 1 0 0 1-1-1v-6a1 1 0 0 1 1-1h11a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1z")
     + stroke("M3.5 3.5v3.5M8.5 3.5v3.5") + accent(stroke("M5.5 3.5v2M10.5 3.5v2M12.5 3.5v2")))
icon("file-other", "File", [], ["explorer"], page())
icon("tab-to-new-window", "Move tab to new window", [], [TABMENU, TABS], TABBED_WINDOW + plus_badge())
icon("tab-to-window", "Move tab to window", [], [TABMENU, TABS],
     TABBED_WINDOW + accent(stroke("M9.5 12h5M12.5 10l2 2-2 2")))
icon("qc-notes", "QC notes", [], [VIEW, SUBS, "qc-notes"],
     stroke("M3.5 14.5v-13") + accent(solid("M3.5 2.5h9l-2 3 2 3h-9z")))
icon("qc-done-reset", "Mark all as not done", [], ["qc-notes"], stroke("M1.5 7.5l3 3 6-7") + RELOAD_BADGE)
icon("node-library", "From the library", [], ["node-editor"],
     stroke(BOOK) + accent(dot(7, 4.5, 1.25), dot(10, 8, 1.25), stroke("M7.75 5.5l1.5 1.5")))
icon("compact", "Compact thread", [], ["agent-panel", "grid-menu"],
     stroke("M2.5 1.5h11M2.5 13.5h11M4.5 7.5h7")
     + accent(stroke("M8 3v2.5M6.5 4L8 5.5 9.5 4M8 12V9.5M6.5 11L8 9.5 9.5 11")))
icon("review-panel", "Review panel", [], [VIEW, EDIT, "review-panel"],
     rect(1.5, 2.5, 13, 11, 1) + stroke("M8.5 6.5h3.5M8.5 9.5h3.5") + accent(stroke("M3.5 6.5h3M5 5v3M3.5 9.5h3")))
icon("web-search", "Search the web", [], ["agent-panel", "settings-dialog"],
     magnifier(6.5, 6.5, 4.5, 4)
     + accent(stroke("M2 6.5h9"),
              stroke("M6.5 2c-1.25 1.25-1.75 2.75-1.75 4.5s.5 3.25 1.75 4.5c1.25-1.25 1.75-2.75 1.75-4.5S7.75 3.25 6.5 2z")))
icon("update", "Update now", [], ["settings-dialog"],
     stroke("M2.5 4.5L8 1.5l5.5 3V8M2.5 4.5V11L8 14M2.5 4.5L8 7.5l5.5-3M8 7.5V14") + UP_BADGE)
icon("marketplace", "Marketplace", [], ["plugin-manager"],
     stroke("M2.5 8v5.5h11V8") + stroke("M6.5 13.5V10h3v3.5")
     + accent(stroke("M1.5 6.5l1-4h11l1 4c0 1-.75 1.5-1.5 1.5S12 7.5 11.5 6.5c-.25 1-1 1.5-1.75 1.5s-1.5-.5-1.75-1.5"
                     "c-.25 1-1 1.5-1.75 1.5s-1.5-.5-1.75-1.5c-.25 1-1 1.5-1.75 1.5S1.5 7.5 1.5 6.5z")))
icon("plugin-installed", "Installed", [], ["plugin-manager"], PUZZLE_CUT + accent(stroke("M9.5 12l1.5 1.5 3-3.5")))
icon("plugin-full-access", "Full access", [], ["plugin-manager"],
     PUZZLE_CUT + accent(rect(9.5, 11.5, 5, 3.5, 0.5), stroke("M10.5 11.5V10a1.5 1.5 0 0 1 3 0")))
icon("plugin-sandbox", "Sandboxed", [], ["plugin-manager"],
     stroke("M4.5 6h2a1 1 0 1 1 2 0h2v2a1 1 0 1 1 0 2v2.5h-6z") + accent(rect(1.5, 1.5, 13, 13, 1)))

def pixels(rows, x, y):
    """Filled pixel cells from a bitmap of "0"/"1" rows, one unit each, starting at (x, y)."""
    d = []
    for r, row in enumerate(rows):
        for c, bit in enumerate(row):
            if bit == "1":
                d.append("M%s %sh1v1h-1z" % (q(x + c), q(y + r)))
    return fill("".join(d))


def tilted_a(cx, cy, angle, h=4, w=3):
    """A stroked capital A standing on (cx, cy), tilted by angle (radians) from upright."""
    nx, ny = math.sin(angle), -math.cos(angle)
    tx, ty = math.cos(angle), math.sin(angle)
    apex = (cx + nx * h, cy + ny * h)
    left = (cx - tx * w / 2, cy - ty * w / 2)
    right = (cx + tx * w / 2, cy + ty * w / 2)
    bar_l = (left[0] + (apex[0] - left[0]) * .4 + tx * .75, left[1] + (apex[1] - left[1]) * .4 + ty * .75)
    bar_r = (right[0] + (apex[0] - right[0]) * .4 - tx * .75, right[1] + (apex[1] - right[1]) * .4 - ty * .75)
    return stroke("M%s %sL%s %sL%s %sM%s %sL%s %s" % tuple(q(v) for v in (
        left + apex + right + bar_l + bar_r)))


SQUARE_A = "M2.5 1.5h7a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-7a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1z"
SQUARE_B = "M6.5 5.5h7a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-7a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1z"
SQUARES_UNION = ("M2.5 1.5h7a1 1 0 0 1 1 1v3h3a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-7a1 1 0 0 1-1-1v-3h-3"
                 "a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1z")
CLIP_QUAD = "M3 2.5l9.5 1.5 1 8.5-9.5 1.5z"
CLIP_HANDLES = (frect(1.5, 1, 3, 3), frect(11, 2.5, 3, 3), frect(12, 11, 3, 3), frect(3, 12.5, 3, 3))


def grad_handle(x1, y1, x2, y2):
    """The gradient tool's handle: a line from a round start to a square end."""
    return accent(stroke("M%s %sL%s %s" % (q(x1), q(y1), q(x2), q(y2))), dot(x1, y1, 1.25),
                  frect(x2 - 1.25, y2 - 1.25, 2.5, 2.5, .5))


GRAD_FRAME = rect(1.5, 2.5, 13, 11, 1)
DOWNLOAD_BADGE = accent(stroke("M12 9.5v3.5M10.25 11.25L12 13l1.75-1.75M9.5 14.5h5"))
MINUS_BADGE = stroke("M9.5 12.5h5")
BREAK_MARK = "M11.5 5.5v3h-6M7 7l-1.5 1.5L7 10"
LAYERS_TOP = solid("M8 1.5l6.5 3.5L8 8.5 1.5 5z")
KEY_DIAMOND_L, KEY_DIAMOND_R = diamond(4, 8, 2.75), diamond(12, 8, 2.75)
START_EDGE_L, START_EDGE_R = stroke("M4.5 3.5h-2v9h2"), stroke("M13.5 3.5h-2v9h2")
END_EDGE_L, END_EDGE_R = stroke("M2.5 3.5h2v9h-2"), stroke("M11.5 3.5h2v9h-2")
ARROW_TO_LEFT = accent(stroke("M10.5 8h-3M9 6.5L7.5 8 9 9.5"))
ARROW_TO_RIGHT = accent(stroke("M5.5 8h3M7 6.5L8.5 8 7 9.5"))
TRACK = stroke("M3 13L5 8.5l4.5-2") + dot(3, 13, 1.5) + dot(5, 8.5, 1.5) + dot(9.5, 6.5, 1.5)
GLOBE_BADGE = accent(circle(12, 12, 2.75), stroke("M9.25 12h5.5M12 9.25c-1 .75-1.25 1.75-1.25 2.75s.25 2 1.25 2.75"
                                                 "c1-.75 1.25-1.75 1.25-2.75s-.25-2-1.25-2.75"))

icon("remove-tags", "Remove tags", [], [GRIDMENU, EDITOR],
     stroke("M5.5 2.5h-1a1 1 0 0 0-1 1v3L2.5 8l1 1.5v3a1 1 0 0 0 1 1h1") + stroke("M10.5 2.5h1a1 1 0 0 1 1 1V7")
     + stroke("M6.5 5l2 4.5") + cross_badge())

icon("shape-unite", "Unite", [], [VISUAL], accent(fill(SQUARES_UNION)) + stroke(SQUARES_UNION))
icon("shape-subtract", "Subtract", [], [VISUAL],
     accent(fill("M2.5 1.5h7a1 1 0 0 1 1 1v3h-4a1 1 0 0 0-1 1v4h-3a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1z"))
     + stroke(SQUARE_A) + stroke(SQUARE_B))
icon("shape-intersect", "Intersect", [], [VISUAL],
     accent(frect(5.5, 5.5, 5, 5)) + stroke(SQUARE_A) + stroke(SQUARE_B))
EXCLUDE_A = "M2.5 1.5h7a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-7a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1z"
EXCLUDE_B = "M6.5 5.5h7a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-7a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1z"
icon("shape-exclude", "Exclude", [], [VISUAL],
     accent(fill(EXCLUDE_A + EXCLUDE_B, "evenodd")) + stroke(EXCLUDE_A) + stroke(EXCLUDE_B))
icon("shape-offset", "Offset", [], [VISUAL],
     stroke("M6.5 6.5h2.5l1 1.5-1 1.5H6.5L5.5 8z") + accent(stroke("M5 2.5h5a1.5 1.5 0 0 1 1.25.75l2.75 3.75a1.5 1.5 0 0 1 0 1.75"
                                                        "l-2.75 4.25a1.5 1.5 0 0 1-1.25.5H5a1.5 1.5 0 0 1-1.25-.75L2 9"
                                                        "a1.5 1.5 0 0 1 0-1.75l1.75-4a1.5 1.5 0 0 1 1.25-.75z")))
icon("clip-to-shape", "Clip to shape", [], [VISUAL],
     stroke(CLIP_QUAD) + "".join(CLIP_HANDLES) + accent(solid("M5.5 5.25l5.25 1 .5 4-5.25.75z")))
icon("shape-to-clip", "Shape to clip", [], [VISUAL],
     solid("M5.5 5.25l5.25 1 .5 4-5.25.75z") + accent(stroke(CLIP_QUAD), *CLIP_HANDLES))
icon("shape-merge", "Merge drawings", [], [VISUAL],
     stroke("M1.5 2.5h4v4h-4z") + circle(3.5, 12, 2) + stroke("M7 4.5l2.5 3.5M7 11.5L9.5 8")
     + accent(stroke("M10.5 5.5h2v2.5"), circle(12.5, 9.5, 1.75)))

icon("tool-gradient", "Gradient", [], [VISUAL],
     GRAD_FRAME + accent(frect(2, 3, 3.5, 10), dot(7, 5, .75), dot(9, 5, .5), dot(7, 8, .75), dot(9, 8, .5),
                         dot(7, 11, .75), dot(9, 11, .5), dot(8, 6.5, .75), dot(8, 9.5, .75), dot(11, 6.5, .5),
                         dot(11, 9.5, .5)))
icon("gradient-rect", "Rectangle strips", [], [VISUAL],
     GRAD_FRAME + stroke("M5.5 2.5v11M8 2.5v11M10.5 2.5v11") + grad_handle(3.25, 8, 12.5, 8))
icon("gradient-skew", "Skewed strips", [], [VISUAL],
     stroke("M5 2.5h9.5l-3.5 11H1.5z") + stroke("M8.25 2.5L4.75 13.5M11.5 2.5L8 13.5") + grad_handle(3.75, 8, 12.25, 8))
icon("gradient-rotated", "Rotated strips", [], [VISUAL],
     GRAD_FRAME + stroke("M7 2.5L1.5 8M11.5 2.5L2.5 13.5M14.5 4l-8 9.5M14.5 9L10.5 13.5") + grad_handle(3.5, 4.5, 12, 11.5))
icon("gradient-vector", "Wedge strips", [], [VISUAL],
     stroke("M2.5 13.5V2.5a11 11 0 0 1 11 11z") + stroke("M2.5 13.5L8 3.75M2.5 13.5l9.5-5.5")
     + accent(stroke("M2.5 6.5a7 7 0 0 1 7 7"), dot(2.5, 6.5, 1.25), frect(8.25, 12.25, 2.5, 2.5, .5)))
icon("gradient-clip-edge", "Strips along the clip", [], [VISUAL],
     stroke(CLIP_QUAD) + "".join(CLIP_HANDLES) + accent(stroke("M5.5 5.25l5.25 1 .5 4-5.25.75z")))
icon("gradient-by-char", "By character", [], [VISUAL],
     letters("A", 1.5, 2) + letters("A", 6.5, 2) + letters("A", 11.5, 2) + grad_handle(3, 12, 13, 12))
icon("gradient-by-line", "By line", [], [VISUAL],
     stroke("M6.5 3.5h8M6.5 8h8M6.5 12.5h8") + accent(stroke("M2.5 3.5v8"), dot(2.5, 3.5, 1.25),
                                                     frect(1.25, 11.25, 2.5, 2.5, .5)), mirror=True)
icon("gradient-merge", "Merge strips", [], [VISUAL],
     rect(1.5, 4.5, 13, 7, 1) + stroke("M5.5 4.5v7M10.5 4.5v7")
     + accent(stroke("M5.5 2v-.5h5v.5M8 1.5v2M5.5 14v.5h5V14")))

icon("graph-shake", "Shake", [], ["node-library"],
     rect(4.5, 3.5, 7, 9, 1) + accent(stroke("M2.5 5.5v5M1 7v2M13.5 5.5v5M15 7v2")))
icon("graph-wobble", "Wobble", [], ["node-library"],
     stroke("M1.5 4.5c1.5-1.5 2.75-1.5 4.25 0s2.75 1.5 4.25 0 2.75-1.5 4.5 0M1.5 4.5v7M14.5 4.5v7")
     + accent(stroke("M1.5 11.5c1.5-1.5 2.75-1.5 4.25 0s2.75 1.5 4.25 0 2.75-1.5 4.5 0")))
icon("graph-bounce", "Bounce", [], ["node-library"],
     stroke("M1.5 14.5h13") + stroke("M1.5 13c1-6 4-6 5 0 .75-3.5 3-3.5 3.75 0C10.5 10.5 11 8.5 11.75 7.25")
     + accent(circle(12.5, 5, 2)))
icon("graph-typewriter", "Typewriter", [], ["node-library"],
     letters("T", 1.5, 5.5) + letters("A", 5.5, 5.5) + accent(stroke("M10.5 4v8M9.5 4h2M9.5 12h2")) + stroke("M13 12.5h1.5"),
     mirror=True)
icon("graph-fade-by-letter", "Fade by letter", [], ["node-library"],
     letters("A", 1.5, 5.5) + accent(letters("A", 6.5, 5.5), pixels(["010", "000", "101", "000", "101"], 11.5, 5.5)),
     mirror=True)
icon("graph-focus-lines", "Focus lines", [], ["node-library"],
     rect(1.5, 1.5, 13, 13, 1) + accent(stroke("M3.5 3.5l2.5 2.5M8 3.5v1.5M12.5 3.5l-1.75 1.75M12.5 8H10M12.5 12.5"
                                                 "l-2.5-2.5M8 12.5V11M3.5 12.5l1.75-1.75M3.5 8H6")))
icon("graph-grain", "Grain", [], ["node-library"],
     rect(1.5, 1.5, 13, 13, 1) + accent(dot(4, 4.25, .75), dot(7.5, 3.75, .5), dot(11.5, 4.5, .75), dot(5.5, 7, .5),
                                       dot(9.25, 6.75, .75), dot(12.25, 8, .5), dot(3.75, 9.5, .75), dot(7, 10, .75),
                                       dot(10.5, 11, .5), dot(5, 12.25, .5), dot(12, 12, .75), dot(8.25, 12.75, .5)))
icon("graph-chromatic-aberration", "Chromatic aberration", [], ["node-library"],
     stroke("M1.5 13.5L5.5 2.5h1l4 11M3 9.5h6") + accent(stroke("M5 13.5L9 2.5h1l4.5 11M6.5 9.5h6.5")))
icon("graph-randomove", "Random move", [], ["node-library"],
     rect(1.5, 1.5, 8, 8, 1) + dot(3.75, 3.75, 1) + dot(5.5, 5.5, 1) + dot(7.25, 7.25, 1)
     + accent(stroke("M10.5 10.5l4 4M11 14.5h3.5V11")))
icon("graph-karaoke-to-alpha", "Karaoke to alpha", [], ["node-library"],
     rect(1.5, 4.5, 13, 7, 1) + stroke("M5.5 4.5v7M10.5 4.5v7") + frect(2, 5, 3.5, 6)
     + accent(frect(6, 5, 2, 2), frect(8, 7, 2, 2), frect(6, 9, 2, 2)))

icon("select-overlapping", "Overlapping lines", [], ["select-lines"],
     rect(1.5, 2.5, 9, 4, 1) + rect(5.5, 9.5, 9, 4, 1) + accent(frect(6, 3, 4, 3), frect(6, 10, 4, 3)))
icon("split-tag-blocks", "Split at tag blocks", [], [GRIDMENU],
     stroke("M7 8.5H2.5a1 1 0 0 0-1 1v3a1 1 0 0 0 1 1H7M8.5 8.5h5a1 1 0 0 1 1 1v3a1 1 0 0 1-1 1h-5")
     + stroke("M3 2l-1 1.75 1 1.75M5 2l1 1.75-1 1.75M10.5 2l-1 1.75 1 1.75M12.5 2l1 1.75-1 1.75")
     + accent(stroke("M7.75 1.5v13")), mirror=True)
icon("split-every-n", "Split every N frames", [], [GRIDMENU],
     rect(1.5, 2.5, 13, 5, 1) + stroke("M5.5 11v3M10.5 11v3M5.5 12.5h5") + accent(stroke("M5.5 1.5v8M10.5 1.5v8")))

icon("track-colour", "Track colour", [], [VIDEO],
     stroke("M2.5 13.5c2-1 3.5-2.5 5-5") + dot(2.5, 13.5, 1) + dot(5.5, 11.25, 1) + dot(7.5, 8.5, 1)
     + accent(solid("M12 1.5c1.25 1.75 2.5 3 2.5 4.5a2.5 2.5 0 0 1-5 0c0-1.5 1.25-2.75 2.5-4.5z")))
icon("find-fade", "Find fade", [], [VIDEO],
     stroke("M1.5 12.5h3l6-8h4") + accent(stroke("M4.5 14.5v-4M10.5 14.5v-12")))

icon("tool-text-on-path", "Text on path", [], [VISUAL],
     accent(stroke("M1.5 14C4 14 5 8.5 8 8.5s4 5.5 6.5 5.5")) + tilted_a(8, 8.5, 0, 6.5, 5))

icon("reinstall-scripts", "Reinstall scripts", [], ["automation-reset"], SCRIPT_CUT + DOWNLOAD_BADGE)

icon("layers", "Blur and glow layers", [], [GRIDMENU, SUBS, "text-field-menu"],
     LAYERS_TOP + accent(stroke("M1.5 8l6.5 3.5L14.5 8M1.5 11l6.5 3.5 6.5-3.5")))
icon("layers-repeat", "Repeat blur and glow layers", [], [GRIDMENU, SUBS],
     solid("M6 1.5l4.5 2.5L6 6.5 1.5 4z") + stroke("M1.5 6.5l4.5 2.5 2.5-1.25M1.5 9l4.5 2.5 1.5-.75") + REPEAT_BADGE)

icon("snap-to-scene", "Snap to scene", [], [TIMING],
     diamond(3, 8, 2.25) + diamond(13, 8, 2.25) + accent(stroke("M6 5.5h4v5H6z")))
icon("snap-start-to-previous-keyframe", "Snap start to previous keyframe", [], [TIMING],
     KEY_DIAMOND_L + START_EDGE_R + ARROW_TO_LEFT)
icon("snap-start-to-next-keyframe", "Snap start to next keyframe", [], [TIMING],
     START_EDGE_L + KEY_DIAMOND_R + ARROW_TO_RIGHT)
icon("snap-end-to-previous-keyframe", "Snap end to previous keyframe", [], [TIMING],
     KEY_DIAMOND_L + END_EDGE_R + ARROW_TO_LEFT)
icon("snap-end-to-next-keyframe", "Snap end to next keyframe", [], [TIMING],
     END_EDGE_L + KEY_DIAMOND_R + ARROW_TO_RIGHT)
icon("lead-in-remove", "Remove lead-in", [], [TIMING],
     stroke("M13.5 1.5h-2v8h2") + accent(stroke("M2.5 5.5h6.5M7 3.5l2 2-2 2"), MINUS_BADGE))
icon("lead-out-remove", "Remove lead-out", [], [TIMING],
     stroke("M2.5 1.5h2v8h-2") + accent(stroke("M13.5 5.5H7M9 3.5l-2 2 2 2"), MINUS_BADGE))
icon("extend-previous-to-start", "Extend previous line to this start", [], [TIMING],
     stroke("M5.5 4.5h-3a1 1 0 0 0-1 1v5a1 1 0 0 0 1 1h3") + rect(10.5, 4.5, 4, 7, 1) + accent(stroke("M5.5 4.5h4v7h-4")))
icon("extend-next-to-end", "Extend next line to this end", [], [TIMING],
     rect(1.5, 4.5, 4, 7, 1) + stroke("M10.5 4.5h3a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-3") + accent(stroke("M10.5 4.5h-4v7h4")))
icon("timing-assistant", "Assistant", [], ["timing-postprocessor"],
     stroke("M6 9.5C4.75 8.75 4 7.5 4 6a4 4 0 0 1 8 0c0 1.5-.75 2.75-2 3.5V11H6z") + stroke("M6.5 13.5h3")
     + accent(stroke("M2.5 3.5h-1v9h1M13.5 3.5h1v9h-1")))
icon("timing-helpers", "Timing helpers", [], [SUBS],
     circle(6.5, 6.5, 5) + stroke("M6.5 4v2.5l2 1.5") + accent(stroke("M10.5 10.5v4M14.5 10.5v4M10.5 12.5h4")))

icon("line-break-insert", "Insert line break", [], [EDITOR, GRIDMENU],
     stroke("M3.5 2.5h9M3.5 13.5h9") + accent(stroke(BREAK_MARK)), mirror=True)
icon("line-break-left", "Move line break left", [], [EDITOR, GRIDMENU],
     stroke("M1.5 2.5h6M1.5 13.5h13") + accent(stroke(BREAK_MARK)) + stroke("M4.5 8H1.5M3 6.5L1.5 8 3 9.5"), mirror=True)
icon("line-break-right", "Move line break right", [], [EDITOR, GRIDMENU],
     stroke("M1.5 2.5h13M1.5 13.5h6") + accent(stroke("M7.5 5.5v3h-6M3 7l-1.5 1.5L3 10"))
     + stroke("M11.5 8h3M13 6.5l1.5 1.5-1.5 1.5"), mirror=True)
icon("line-break-remove", "Remove line breaks", [], [EDITOR, GRIDMENU],
     stroke("M1.5 2.5h13M1.5 6h9") + stroke("M7.5 9.5v2.5h-5M4 10.75L2.5 12 4 13.25") + cross_badge(),
     mirror=True)

CAP_A = "M1.5 13.5L5 2.5h1l3.5 11M3 9.5h5"
LOW_A = circle(11.5, 11.25, 2.25), stroke("M13.75 8.5v5")
CAP_B = "M10 13.5v-11h2.25a2.5 2.5 0 0 1 0 5H10h2.5a3 3 0 0 1 0 6z"
LOW_B = stroke("M9.5 2.5v11"), circle(11.75, 11.25, 2.25)
icon("change-case", "Change case", [], [EDITOR, GRIDMENU],
     stroke(CAP_A) + accent(*LOW_A, stroke("M10 2.5h3.5M12 1l1.5 1.5L12 4")))
icon("case-upper", "UPPER CASE", [], [EDITOR, GRIDMENU], stroke(CAP_A) + accent(stroke(CAP_B)))
icon("case-lower", "lower case", [], [EDITOR, GRIDMENU],
     circle(4.25, 11.25, 2.25) + stroke("M6.5 8.5v5") + accent(*LOW_B))
icon("case-title", "Title Case", [], [EDITOR, GRIDMENU],
     stroke("M5.5 6.5h9M5.5 13.5h9") + accent(letters("A", 1.5, 2), letters("A", 1.5, 9)), mirror=True)
icon("case-sentence", "Sentence case", [], [EDITOR, GRIDMENU],
     stroke("M5.5 6.5h9M1.5 13.5h13") + accent(letters("A", 1.5, 2)), mirror=True)
icon("fullwidth", "Full-width", [], [EDITOR, GRIDMENU],
     rect(1.5, 1.5, 13, 13, 1) + stroke("M3.5 12.5L7.5 3.5h1l4 9M5 9.5h6"))
icon("halfwidth", "Half-width", [], [EDITOR, GRIDMENU],
     rect(4.5, 1.5, 7, 13, 1) + stroke("M6 12.5l1.75-9h.5l1.75 9M6.5 9.5h3")
     + accent(stroke("M1 8h2M2 7l1 1-1 1M15 8h-2M14 7l-1 1 1 1")))
icon("dialogue-swap", "Swap dialogue", [], [EDITOR, GRIDMENU],
     stroke("M1.5 4h6") + stroke("M2.5 9.5h-1v4h1M6.5 9.5h1v4h-1M3.5 11.5h2") + SWAP, mirror=True)

icon("change-alignment", "Change alignment, keep position", [], [EDITOR, GRIDMENU],
     frect(7, 2, 2, 2) + frect(12, 2, 2, 2) + frect(2, 7, 2, 2) + frect(12, 7, 2, 2) + frect(2, 12, 2, 2)
     + frect(7, 12, 2, 2) + rect(1.5, 1.5, 3, 3, .5) + accent(frect(11.5, 11.5, 3, 3, .5), stroke("M5.5 5.5l4 4M7 9.5h2.5V7")))
icon("align-left", "Align left", [], [VISUAL],
     accent(stroke("M1.5 1v14")) + rect(3.5, 2.5, 10, 4, 1) + rect(3.5, 9.5, 6, 4, 1))
icon("align-center", "Align centre", [], [VISUAL],
     accent(stroke("M8 1v14")) + rect(2.5, 2.5, 11, 4, 1) + rect(4.5, 9.5, 7, 4, 1))
icon("align-right", "Align right", [], [VISUAL],
     accent(stroke("M14.5 1v14")) + rect(2.5, 2.5, 10, 4, 1) + rect(6.5, 9.5, 6, 4, 1))
icon("align-top", "Align top", [], [VISUAL],
     accent(stroke("M1 1.5h14")) + rect(2.5, 3.5, 4, 10, 1) + rect(9.5, 3.5, 4, 6, 1))
icon("align-middle", "Align middle", [], [VISUAL],
     accent(stroke("M1 8h14")) + rect(2.5, 2.5, 4, 11, 1) + rect(9.5, 4.5, 4, 7, 1))
icon("align-bottom", "Align bottom", [], [VISUAL, FULLSCREEN],
     accent(stroke("M1 14.5h14")) + rect(2.5, 2.5, 4, 10, 1) + rect(9.5, 6.5, 4, 6, 1))
icon("distribute-horizontal", "Distribute horizontally", [], [VISUAL],
     accent(stroke("M1.5 1.5v13M14.5 1.5v13")) + frect(3, 4, 2, 8, .5) + frect(7, 3, 2, 10, .5) + frect(11, 5, 2, 6, .5))
icon("distribute-vertical", "Distribute vertically", [], [VISUAL],
     accent(stroke("M1.5 1.5h13M1.5 14.5h13")) + frect(4, 3, 8, 2, .5) + frect(3, 7, 10, 2, .5) + frect(5, 11, 6, 2, .5))
icon("align-distribute", "Align and distribute", [], ["grid-menu"],
     frect(3, 1.5, 10, 2, .5) + frect(3, 5, 6, 2, .5)
     + frect(4, 10, 2, 4, .5) + frect(7, 9.5, 2, 5, .5) + frect(10, 10.5, 2, 3, .5)
     + accent(stroke("M1.5 1v6.5M1.5 9.5v5M14.5 9.5v5")))
icon("pos-to-margins", "Position to margins", [], [EDITOR, GRIDMENU],
     rect(1.5, 1.5, 13, 13, 1) + dot(8, 6, 1.5)
     + accent(stroke("M4.5 10.5h7M6 9l-1.5 1.5L6 12M10 9l1.5 1.5L10 12")))
icon("margins-to-pos", "Margins to position", [], [EDITOR, GRIDMENU],
     rect(1.5, 1.5, 13, 13, 1) + stroke("M4.5 10.5h7M4.5 9v3M11.5 9v3") + accent(dot(8, 6, 1.5)))
icon("phantom", "Phantom", [], [EDITOR, GRIDMENU],
     letters("A", 1.5, 5.5) + accent(stroke("M7.5 6V4.5H9M13 4.5h1.5V6M14.5 10v1.5H13M9 11.5H7.5V10"
                                           "M10.5 4.5h1M10.5 11.5h1M7.5 7.5v1M14.5 7.5v1")), mirror=True)
icon("phantom-keep-start", "Keep the start aligned", [], [EDITOR],
     letters("A", 3, 5.5) + stroke("M8.5 6V4.5H10M13 4.5h1.5V6M14.5 10v1.5H13M10 11.5H8.5V10"
                                   "M11 4.5h1M11 11.5h1M8.5 7.5v1M14.5 7.5v1") + accent(stroke("M1.5 2v12")), mirror=True)
icon("phantom-keep-end", "Keep the end aligned", [], [EDITOR],
     letters("A", 10, 5.5) + stroke("M1.5 6V4.5H3M6 4.5h1.5V6M7.5 10v1.5H6M3 11.5H1.5V10"
                                    "M4 4.5h1M4 11.5h1M1.5 7.5v1M7.5 7.5v1") + accent(stroke("M14.5 2v12")), mirror=True)
icon("cycle-values", "Cycle values", [], [EDITOR, "settings-dialog"],
     ROWS3 + accent(stroke("M10.5 12.5h2a2 2 0 0 0 2-2v-5a2 2 0 0 0-2-2h-2M12 2l-1.5 1.5L12 5")), mirror=True)
icon("shift-by-x", "Shift X", [], [VISUAL], letters("X", 2, 2) + accent(stroke("M1.5 11.5h12M11.5 9.5l2 2-2 2")))
icon("shift-by-y", "Shift Y", [], [VISUAL], letters("Y", 2, 2) + accent(stroke("M11.5 2.5v11M9.5 11.5l2 2 2-2")))

icon("interpolate-lines", "Interpolate across Lines", [], [GRIDMENU],
     stroke("M1.5 1.5h4M1.5 13.5h13") + dot(5.5, 1.5, 1) + dot(14.5, 13.5, 1)
     + accent(stroke("M1.5 5.5h7M1.5 9.5h10")), mirror=True)
icon("import-lyrics", "Import lyrics", [], [FILE],
     page(True) + stroke("M5.5 7.5h4.5M5.5 10h2")
     + accent(note(9, 8.5, 6)))

icon("builtin-script", "Built in", [], ["automation-manager"],
     SCRIPT_CUT + accent(rect(10.5, 10.5, 3, 3, .5), stroke("M11.25 9v1.5M12.75 9v1.5M11.25 13.5V15M12.75 13.5V15"
                                                           "M9 11.25h1.5M9 12.75h1.5M13.5 11.25H15M13.5 12.75H15")))

icon("citations", "Sources", [], ["agent-panel"],
     stroke("M7.5 4h7M7.5 8h7M7.5 12h5") + accent(stroke("M2.5 3.5v2.5L1.75 8M5.25 3.5v2.5L4.5 8")),
     mirror=True)
icon("web-page-read", "Read a page", [], ["agent-panel"], page(True) + GLOBE_BADGE)

icon("motion-apply", "Apply motion data", [], [VIDEO], TRACK + accent(rect(11.5, 1.5, 3, 3, .5)))
icon("tracking", "Tracking", [], [VIDEO],
     TRACK + accent(circle(11.5, 4.5, 2.5), stroke("M11.5 .5v1.5M11.5 7v1.5M7.5 4.5H9M14 4.5h1.5")))
icon("motion-revert", "Revert motion data", [], [VIDEO],
     stroke("M2.5 9L4.5 4.5 8.5 3") + dot(2.5, 9, 1.5) + dot(4.5, 4.5, 1.5) + dot(8.5, 3, 1.5)
     + accent(stroke("M11.5 9.5l-2 2 2 2M9.5 11.5h3a1.5 1.5 0 0 1 0 3H11")))
icon("motion-copy", "Copy motion data", [], [VIDEO],
     COPY_BACK + COPY_FRONT + accent(stroke("M4.75 12.5L6 9.25l2.5-1.5"), dot(4.75, 12.5, 1.25), dot(6, 9.25, 1.25),
                                     dot(8.5, 7.75, 1.25)))
icon("motion-extend", "Extend tracked lines", [], [VIDEO],
     TRACK + accent(stroke("M11.25 5.75l.5-.25"), circle(13.25, 4.75, 1.25)))
icon("move-extend", "Extrapolate \\move", [], [VIDEO],
     circle(3.5, 8, 2) + stroke("M5.5 8h3") + dot(9.5, 8, 1) + accent(stroke("M11.5 8h.5M13.5 8h1M13 6.5l1.5 1.5-1.5 1.5")))

NOT_REPLACED = {
    "application and file-type icons (kept as they are)": [
        "HikariLargeIcon.ico", "HikariSmallIcon.ico", "HikariSmallIcon321.ico", "HikariSub_256x256_ass.png",
        "HikariSub_256x256_exe.ico", "HikariSub_256x256_exe.png", "HikariSub_256x256_srt.png",
        "HikariSub_256x256_sub.png", "HikariSub_256x256_txt.png", "HikariSub_ass.ico", "HikariSub_srt.ico",
        "HikariSub_ssa.ico", "HikariSub_sub.ico", "HikariSub_txt.ico", "HikariSub_hss.ico"],
    "controls Qt draws (check boxes, radio buttons, menu marks, list arrows, sliders, grippers)": [
        "Check.png", "CheckBox.png", "CheckBoxInactive.png", "CheckBoxSelected.png", "CheckBoxSelectedInactive.png",
        "Radio.png", "RadioInactive.png", "RadioSelected.png", "RadioSelectedInactive.png", "arrow.png",
        "arrow_list_pushed.png", "dot.png", "separator.png", "Gripper.png",
        "progressbar.png", "progresshandle.png"],
    "cursors (not UI icons)": ["blank.cur", "eyedropper.cur"],
    "not referenced by legacy (resource.rc has no entry)": ["ChangeAllTags.png"],
    "retired commands (GLOBAL_VIDEO_INDEXING, wave 5 decision 2026-10-05)": ["FFMS2 Indexing.png"],
}


def node(cx, cy):
    return circle(cx, cy, 1.75)


TRAY = stroke("M1.5 9.5v3a2 2 0 0 0 2 2h9a2 2 0 0 0 2-2v-3") + stroke("M1.5 9.5h3.5l1 1.5h4l1-1.5h3.5")
RING = circle(8, 8, 6.5)
MUX_BOX = rect(7.5, 3.5, 7, 9, 1)
MUX_LANES = accent(stroke("M1.5 5.5h3.5l2.5 1.5M1.5 8h6M1.5 10.5h3.5l2.5-1.5"))
SCM, MUXCARD, HSSCARD, NODECARD = "#1562", "#1572", "#859", "#1436"
SCM_PANEL = "source-control-panel"


def scalloped(cx, cy, ro, ri, points):
    pts = []
    for k in range(points * 2):
        a = math.pi * k / points - math.pi / 2
        r = ro if k % 2 == 0 else ri
        pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    return stroke("M" + " ".join("%s %s" % (q(x), q(y)) for x, y in pts) + "z")


icon("source-control", "Source control", [], ["side-bar", "settings-dialog"],
     node(4.5, 3) + node(4.5, 13) + stroke("M4.5 4.75v6.5")
     + accent(node(11.5, 3), stroke("M11.5 4.75v1.25a3.5 3.5 0 0 1-3.5 3.5H6.5a2 2 0 0 0-2 2")))
icon("branch", "Branch", [], ["status-bar", "source-control-panel"],
     stroke("M4.5 1.5v13") + accent(stroke("M4.5 12.5a4 4 0 0 1 4-4h0a3.5 3.5 0 0 0 3.5-3.5V4.75"), node(12, 3)))
icon("git-commit", "Commit", [], ["source-control-panel"], stroke("M1.5 8h4M10.5 8h4") + accent(circle(8, 8, 2.5)))
icon("push", "Push", [], ["source-control-panel"],
     circle(8, 12, 2) + accent(stroke("M8 8.75V2M5.5 4.5L8 2l2.5 2.5")))
icon("pull", "Pull", [], ["source-control-panel"],
     circle(8, 12, 2) + accent(stroke("M8 2v6.75M5.5 6.25L8 8.75l2.5-2.5")))
icon("sync", "Syncing", [], ["status-bar"],
     stroke("M5 13.5V2.5M2.5 5L5 2.5 7.5 5") + accent(stroke("M11 2.5v11M8.5 11l2.5 2.5 2.5-2.5")))
icon("stash", "Stash", [], ["source-control-panel"], TRAY + accent(circle(8, 5, 2.25)))
icon("merge", "Merge", [], ["source-control-panel", "pull-request-tab"],
     node(4.5, 3) + node(8, 13) + stroke("M4.5 4.75v.5a3.5 3.5 0 0 0 3.5 3.5v2.5")
     + accent(node(11.5, 3), stroke("M11.5 4.75v.5A3.5 3.5 0 0 1 8 8.75")))
icon("merge-conflict", "Merge conflict", [], ["source-control-panel", "merge-tab"],
     node(4.5, 3) + node(11.5, 3) + stroke("M4.5 4.75L7.25 8.5M11.5 4.75L8.75 8.5")
     + accent(stroke("M6 10.5l4 4M10 10.5l-4 4")))
icon("pull-request", "Pull request", [], ["side-bar", "pull-request-tab"],
     node(4, 3) + node(4, 13) + stroke("M4 4.75v6.5") + node(12, 13)
     + accent(stroke("M12 11.25V6a2 2 0 0 0-2-2H7.5M9 2.5L7.5 4 9 5.5")))
icon("review-comment", "Review comment", [], ["grid-row-marks", "pull-request-tab"],
     stroke("M3.5 2.5h9a2 2 0 0 1 2 2v5a2 2 0 0 1-2 2H7l-3 3v-3h-.5a2 2 0 0 1-2-2v-5a2 2 0 0 1 2-2z")
     + accent(stroke("M4.5 5.5h7M4.5 8.5h4")))
icon("check-passed", "Check passed", [], ["pull-request-panel", "status-bar"],
     RING + accent(stroke("M5 8.25l2 2 4-4.25")))
icon("check-failed", "Check failed", [], ["pull-request-panel", "status-bar"],
     RING + accent(stroke("M5.75 5.75l4.5 4.5M10.25 5.75l-4.5 4.5")))
icon("verified", "Verified", [], ["source-control-panel", "pull-request-panel"],
     scalloped(8, 8, 6.75, 5.25, 8) + accent(stroke("M5.5 8.25l1.75 1.75L10.75 6.5")))
icon("account", "Account", [], ["settings-dialog"],
     RING + circle(8, 6.5, 2.25) + stroke("M4.25 12.75a4.5 4.5 0 0 1 7.5 0"))
REPO_CUT = stroke("M8.5 13.5h-5a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v5") + stroke("M1.5 5h13M6.5 8h3")
CHANGES = stroke("M5.5 11.5h4") + accent(stroke("M7.5 4.5v4M5.5 6.5h4"))
BUBBLE_CUT = stroke("M8.5 10.5H6l-2.5 2.5v-2.5h-.5a1.5 1.5 0 0 1-1.5-1.5v-5a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v3.5")
PR_LEFT = node(4, 3) + node(4, 13) + stroke("M4 4.75v6.5")
RECIPE_CUT = page(True) + stroke("M5.5 6h4M5.5 8.5h2.5")

icon("fetch", "Fetch", [], ["status-bar", SCM_PANEL],
     stroke("M8.75 10.25a2 2 0 0 1 1 1M9.75 12.75a2 2 0 0 1-1 1M7.25 13.75a2 2 0 0 1-1-1M6.25 11.25a2 2 0 0 1 1-1")
     + accent(stroke("M8 2v5.5M5.5 5l2.5 2.5L10.5 5")))
icon("stage", "Stage", [], [SCM_PANEL, "changes-tab"], rect(1.5, 1.5, 13, 13, 1) + accent(stroke("M8 5v6M5 8h6")))
icon("unstage", "Unstage", [], [SCM_PANEL, "changes-tab"], rect(1.5, 1.5, 13, 13, 1) + accent(stroke("M5 8h6")))
icon("changes", "Open changes", [], [SCM_PANEL], page() + CHANGES)
icon("discard", "Discard changes…", [], [SCM_PANEL, "changes-tab"], page(True) + CHANGES + cross_badge())
icon("change-previous", "Previous change", [], ["changes-tab", "merge-tab", GRIDMENU],
     stroke("M1.5 2.5h6M1.5 13.5h6") + rect(1.5, 6, 6, 4, 0.5) + accent(stroke("M11.5 13.5v-11M9.5 4.5l2-2 2 2")))
icon("change-next", "Next change", [], ["changes-tab", "merge-tab", GRIDMENU],
     stroke("M1.5 2.5h6M1.5 13.5h6") + rect(1.5, 6, 6, 4, 0.5) + accent(stroke("M11.5 2.5v11M9.5 11.5l2 2 2-2")))
icon("line-history", "Line history…", [], [GRIDMENU],
     stroke("M1.5 3.5h13M1.5 7h13M1.5 10.5h6M1.5 14h6") + clock_badge())
icon("merge-abort", "Abort merge", [], [SCM_PANEL],
     node(3.5, 3) + node(9.5, 3) + stroke("M3.5 4.75v.25a3 3 0 0 0 3 3 3 3 0 0 0 3-3v-.25M6.5 8v5.5") + cross_badge())
icon("clone-repository", "Clone repository…", [], [FILE, "home", SCM_PANEL], REPO_CUT + DOWNLOAD_BADGE)
icon("repository-new", "Start a repository", [], [SCM_PANEL], REPO_CUT + plus_badge())
icon("publish", "Publish to…", [], [SCM_PANEL], REPO_CUT + UP_BADGE)
icon("pull-request-new", "Create pull request…", [], ["pull-request-panel"],
     PR_LEFT + accent(stroke("M11 8V6a2 2 0 0 0-2-2H6.5M8 2.5L6.5 4 8 5.5")) + plus_badge())
icon("pull-request-draft", "Draft pull request", [], ["pull-request-panel", "pull-request-tab"],
     PR_LEFT + circle(12, 13, 1.75) + accent(stroke("M12 4v.5M12 6.75v.5M12 9.5v.5")))
icon("pull-request-merged", "Merged pull request", [], ["pull-request-panel", "pull-request-tab"],
     PR_LEFT + accent(stroke("M4 4.75a4.25 4.25 0 0 0 4.25 4.25h2"), node(12, 9)))
icon("pull-request-closed", "Closed pull request", [], ["pull-request-panel", "pull-request-tab"],
     PR_LEFT + node(12, 13) + stroke("M12 11.25V8") + accent(stroke("M10.5 2.5l3 3M13.5 2.5l-3 3")))
icon("review-approved", "Approved", [], ["pull-request-tab", "pull-request-panel"],
     BUBBLE_CUT + accent(stroke("M9.5 12.25l1.75 1.75 3.25-3.5")))
icon("review-changes-requested", "Changes requested", [], ["pull-request-tab", "pull-request-panel"],
     BUBBLE_CUT + accent(stroke("M12 9v3.5M10.25 10.75h3.5M10.25 14.5h3.5")))
icon("commit-push", "Commit and push", [], [SCM_PANEL],
     stroke("M1.5 10h1.5M8 10h.5") + circle(5.5, 10, 2.5) + accent(stroke("M12.5 14.5v-12M10.5 4.5l2-2 2 2")))
icon("commit-amend", "Amend last commit", [], [SCM_PANEL],
     stroke("M1.5 6h1.5M8 6h6.5") + circle(5.5, 6, 2.5) + accent(stroke("M9.5 14.5l.5-2 3.5-3.5 1.5 1.5-3.5 3.5z")))
icon("stash-apply", "Apply stash", [], [SCM_PANEL], TRAY + accent(stroke("M8 8V2.5M6 4.5l2-2 2 2")))
icon("stash-pop", "Pop stash", [], [SCM_PANEL], TRAY + accent(stroke("M8 9V5.5M6 7.5l2-2 2 2"), circle(8, 2.75, 1.25)))
icon("mux-all", "Mux all episodes", [], ["mux-queue-panel"],
     stroke("M9.5 3.5h3a2 2 0 0 1 2 2v6.5") + rect(7.5, 5.5, 5, 9, 1)
     + accent(stroke("M1.5 7.5h2.5l2.5 1.5M1.5 10h5M1.5 12.5h2.5l2.5-1.5")))
icon("mux-changed", "Mux changed episodes", [], ["mux-queue-panel"], MUX_BOX + MUX_LANES + accent(dot(11, 8, 1.5)))
icon("mux-import-mtx", "Import MKVToolNix settings…", [], ["mux-window"], RECIPE_CUT + DOWNLOAD_BADGE)
icon("mux-recipe-export", "Export recipe…", [], ["mux-window"],
     RECIPE_CUT + accent(stroke("M9.5 12h5M12.5 10l2 2-2 2")))
icon("mux-template-save", "Save as template…", [], ["mux-window"], floppy(True) + plus_badge())
icon("append-files", "Append files…", [], ["mux-window"],
     rect(1.5, 3.5, 6, 9, 1) + stroke("M9.5 3.5h1M13 3.5h.5a1 1 0 0 1 1 1v.5M14.5 11v.5a1 1 0 0 1-1 1H13M10.5 12.5h-1")
     + accent(stroke("M12 6v4M10 8h4")))
icon("node-disconnect", "Disconnect", [], ["node-editor"],
     circle(3, 8, 1.5) + circle(13, 8, 1.5) + stroke("M4.5 8h2M9.5 8h2") + accent(stroke("M7.75 5.5l-1 5M9.25 5.5l-1 5")))
icon("mux", "Mux to MKV", [], [FILE], MUX_BOX + MUX_LANES)
icon("mux-queue", "Mux queue", [], ["side-bar"],
     rect(7.5, 1.5, 7, 7, 1) + accent(stroke("M1.5 3.5h3.5l2.5 1.5M1.5 6.5h3.5l2.5-1.5")) + stroke("M1.5 11.5h13M1.5 14.5h13"))
icon("chapter-add", "Add chapter here", [], [VIDEO, "chapters-panel"],
     stroke("M1.5 13.5h7M3.5 13.5v-2") + accent(stroke("M6.5 13.5v-10h5l-1.5 2 1.5 2h-5"), stroke("M12.5 9.5v5M10 12h5")))
icon("bake", "Bake", [], ["grid-menu", "bake-bar"],
     stroke("M2.5 2.5h1M6 2.5h1M9.5 2.5h1M13 2.5h.5M2.5 5.5h1M6 5.5h1M9.5 5.5h1M13 5.5h.5")
     + accent(stroke("M8 7.5v2.5M6.25 8.5L8 10.25 9.75 8.5")) + rect(1.5, 11.5, 13, 3, 1))
icon("convert-to-hss", "Convert to .hss", [], ["convert-bar"],
     page(True) + stroke("M5.5 6h4M5.5 8.5h2") + accent(stroke("M11 9.5H9.5v5H11M13 9.5h1.5v5H13")))
icon("node-frame", "Frame", [], ["node-editor"],
     rect(1.5, 1.5, 13, 13, 1) + stroke("M1.5 4.5h13") + accent(rect(3.5, 7, 4, 3, 0.5), rect(8.5, 9.5, 4, 3, 0.5), stroke("M7.5 8.5h.5a.5 .5 0 0 1 .5 .5v2")))
icon("node-reroute", "Reroute point", [], ["node-editor"],
     stroke("M1.5 12.5h1.5A3 3 0 0 0 6 9.5v-.25M10 6.75V6.5a3 3 0 0 1 3-3h1.5") + accent(circle(8, 8, 2)))
icon("node-group", "Group", [], ["node-editor"],
     rect(2.5, 2.5, 11, 11, 1) + dot(1.75, 8, 1) + dot(14.25, 8, 1)
     + accent(rect(4.5, 5, 3, 3, 0.5), rect(8.5, 8, 3, 3, 0.5), stroke("M7.5 6.5h1v3")))


ICONS_32 = {}


def icon32(role, body):
    ICONS_32[role] = body


def rounded_polygon(points, r):
    d = []
    for i, p in enumerate(points):
        a, b = points[i - 1], points[(i + 1) % len(points)]
        la, lb = math.dist(a, p), math.dist(p, b)
        u1 = ((p[0] - a[0]) / la, (p[1] - a[1]) / la)
        u2 = ((b[0] - p[0]) / lb, (b[1] - p[1]) / lb)
        t = r * math.tan(math.acos(max(-1.0, min(1.0, u1[0] * u2[0] + u1[1] * u2[1]))) / 2)
        sweep = 1 if u1[0] * u2[1] - u1[1] * u2[0] > 0 else 0
        d.append("%s%s %s" % ("L" if d else "M", q(p[0] - u1[0] * t), q(p[1] - u1[1] * t)))
        d.append("A%s %s 0 0 %d %s %s" % (q(r), q(r), sweep, q(p[0] + u2[0] * t), q(p[1] + u2[1] * t)))
    return stroke("".join(d) + "z")


def sparkle(cx, cy, rx, ry):
    tips = [(cx, cy - ry), (cx + rx, cy), (cx, cy + ry), (cx - rx, cy), (cx, cy - ry)]
    d = ["M%s %s" % (q(cx), q(cy - ry))]
    for k, (a, b) in enumerate(zip(tips, tips[1:])):
        dx, dy = b[0] - a[0], b[1] - a[1]
        near, far = ((0.11, 0.55), (0.33, 0.82)) if k % 2 == 0 else ((0.67, 0.18), (0.89, 0.45))
        d.append("C%s %s %s %s %s %s" % (q(a[0] + near[0] * dx), q(a[1] + near[1] * dy), q(a[0] + far[0] * dx),
                                          q(a[1] + far[1] * dy), q(b[0]), q(b[1])))
    return stroke("".join(d) + "z")


def page32(cut=False):
    fold = stroke("M19.25 2.75v6h6")
    if cut:
        return stroke("M15.75 29.25h-5a4 4 0 0 1-4-4V6.75a4 4 0 0 1 4-4h8.5l6 6v7") + fold
    return stroke("M19.25 2.75H10.75a4 4 0 0 0-4 4v18.5a4 4 0 0 0 4 4h10.5a4 4 0 0 0 4-4V8.75z") + fold


def node32(cx, cy):
    return circle(cx, cy, 3.5)


def mux_stripes32(*ys):
    return stroke("".join("M19.25 %sh6" % q(y) for y in ys))


PAGE_LINES_32 = stroke("M10.75 13.75h10.5M10.75 18.75h5M10.75 23.75h5")
PLUS_BADGE_32 = accent(stroke("M24 18.75v10.5M18.75 24h10.5"))
CLOCK_BADGE_32 = accent(circle(24, 24, 5.25), stroke("M24 21v3l2 2"))

icon32("automation", page32() + stroke("M10.75 9.75h5")
       + accent(stroke("M13.25 15.25L9.75 19.5l3.5 4.25M18.75 15.25L22.25 19.5l-3.5 4.25")))
icon32("recent-subtitles", page32(True) + PAGE_LINES_32 + CLOCK_BADGE_32)
icon32("reference", page32(True) + PAGE_LINES_32
       + accent(rect(18.75, 23, 10.5, 6.25), stroke("M21.75 23v-2a2.25 2.25 0 0 1 4.5 0v2"), dot(24, 26.25, 1)))
icon32("whats-new", stroke("M17.75 4.75h-7a4 4 0 0 0-4 4v14.5a4 4 0 0 0 4 4h10.5a4 4 0 0 0 4-4v-9")
       + stroke("M10.75 11.75h4M10.75 16.75h10.5M10.75 21.75h6.5") + accent(stroke("M25.25 2.75v8M21.25 6.75h8")))
icon32("notice-info",
       stroke("M6.75 4.75h18.5a4 4 0 0 1 4 4v10a4 4 0 0 1-4 4h-10.5l-6 6v-6h-2a4 4 0 0 1-4-4v-10a4 4 0 0 1 4-4z")
       + accent(stroke("M16 12.75v5.5"), dot(16, 9, 1.25)))
icon32("notice-warning", rounded_polygon([(16, 3.5), (29.25, 28), (2.75, 28)], 2)
       + accent(stroke("M16 11.75v7.5"), dot(16, 23.5, 1.25)))
icon32("notice-error", rounded_polygon([(10.5, 2.75), (21.5, 2.75), (29.25, 10.5), (29.25, 21.5), (21.5, 29.25),
                                        (10.5, 29.25), (2.75, 21.5), (2.75, 10.5)], 3)
       + accent(stroke("M16 9.25v8.5"), dot(16, 22.25, 1.25)))
icon32("check-updates", stroke("M26.75 16a10.75 10.75 0 1 1-10.75-10.75") + stroke("M13.25 2.5L16 5.25l-2.75 2.75")
       + accent(stroke("M16 12.5v9.75"), stroke("M13.75 20l2.25 2.25 2.25-2.25")))
icon32("source-control", node32(9.25, 6.25) + node32(9.25, 25.75) + stroke("M9.25 9.75v12.5")
       + accent(node32(22.75, 6.25), stroke("M22.75 9.75v1.5a7 7 0 0 1-7 7h-2.5a4 4 0 0 0-4 4")))
icon32("pull-request", node32(8.75, 6.25) + node32(8.75, 25.75) + stroke("M8.75 9.75v12.5") + node32(23.25, 25.75)
       + accent(stroke("M23.25 22.25V10.75a4 4 0 0 0-4-4h-3.5"), stroke("M19.75 2.75l-4 4 4 4")))
icon32("mux", rect(15.25, 6.75, 14, 18.5) + mux_stripes32(12.75, 16, 19.25)
       + accent(stroke("M2.75 10.75h6.5l6 2.25M2.75 16h12.5M2.75 21.25h6.5l6-2.25")))
icon32("mux-queue", rect(15.25, 2.75, 14, 12.5) + mux_stripes32(7.25, 10.75)
       + accent(stroke("M2.75 5.25h6.5l6 2.25M2.75 12.75h6.5l6-2.25")) + stroke("M2.75 21.25h26.5M2.75 27.25h26.5"))
icon32("audio-waveform", stroke("".join("M%s %sv%s" % (q(4 + 3 * i), q(16 - h), q(2 * h))
                                        for i, h in enumerate([2, 6, 9.5, 13.25, 5, 10.5, 4, 7.5, 3]))))
icon32("ai-assistant", sparkle(14, 16, 9.5, 11.75) + sparkle(25.25, 24.5, 2.5, 2.75)
       + accent(sparkle(25, 7, 4, 4.25)))
icon32("explorer",
       stroke("M4.75 10.25a2 2 0 0 1-2-2V4.75a2 2 0 0 1 2-2h3.5l2 2h6a2 2 0 0 1 2 2v1.5a2 2 0 0 1-2 2z")
       + stroke("M15.75 15.75h13.5M15.75 21.5h9.5M15.75 27.25h11.5")
       + accent(stroke("M6.75 10.25v15a2 2 0 0 0 2 2h3.25M6.75 15.75h5.25M6.75 21.5h5.25")))
icon32("font-catalogs", stroke("M6.75 26.25V5.75a3 3 0 0 1 3-3h15.5v20.5H9.75a3 3 0 0 0 0 6h15.5")
       + accent(stroke("M11.25 18.25L16 6.75l4.75 11.5M13 14h6")))
icon32("font-collector", stroke("M2.75 18.75h6.5l2 3.5h9.5l2-3.5h6.5v7.5a3 3 0 0 1-3 3h-20.5a3 3 0 0 1-3-3z")
       + accent(stroke("M10.75 14.75L16 2.75l5.25 12M12.75 10.25h6.5")))
icon32("open-video", stroke("M24.25 15.75v-7a4 4 0 0 0-4-4H6.75a4 4 0 0 0-4 4v8.5a4 4 0 0 0 4 4h9")
       + stroke("M8.25 4.75v16.5M18.75 4.75v11")
       + stroke("M2.75 8.75h5.5M2.75 13h5.5M2.75 17.25h5.5M24.25 8.75h-5.5M24.25 13h-5.5") + PLUS_BADGE_32)
icon32("plugins", stroke("M7.25 8.75h4a3 3 0 1 1 4 0h4a4 4 0 0 1 4 4v4a3 3 0 1 1 0 4v4a4 4 0 0 1-4 4h-12"
                         "a4 4 0 0 1-4-4v-12a4 4 0 0 1 4-4z"))
icon32("qc-notes", stroke("M6.75 29.25V2.75") + accent(solid("M6.75 4.75h18.5l-4 6 4 6H6.75z")))
icon32("styles", stroke("M16 2.75a13.25 13.25 0 1 0 0 26.5c2 0 3-1.5 3-3s-1-2-1-3.5 1.5-2.5 3-2.5H24"
                         "a5.25 5.25 0 0 0 5.25-5.25C29.25 7.75 23 2.75 16 2.75z")
       + accent(dot(9.5, 15, 2), dot(13.5, 9, 2), dot(20, 9, 2), dot(24, 15, 2)))
icon32("node-editor", "".join(rect(x, y, 9, 8) + stroke("M%s %sh9" % (q(x), q(y + 3)))
                              for x, y in ((2.75, 3.75), (2.75, 20.25), (20.25, 12)))
       + accent(stroke("M11.75 9.25C16 9.25 16 17.5 20.25 17.5M11.75 25.75C16 25.75 16 17.5 20.25 17.5")))


PENDING = {}
for card, roles in {
    "AI24 #744": ["update"],
    "PL7 #419": ["plugin-sandbox"],
    "AU6 #845": ["clip-to-shape", "shape-to-clip", "shape-merge"],
    "#1562": ["source-control", "branch", "git-commit", "push", "pull", "sync", "stash", "merge", "merge-conflict",
              "pull-request", "review-comment", "check-passed", "check-failed", "verified",
              "account", "fetch", "stage", "unstage", "changes", "discard", "change-previous", "change-next",
              "line-history", "merge-abort", "clone-repository", "repository-new", "publish", "pull-request-new",
              "pull-request-draft", "pull-request-merged", "pull-request-closed", "review-approved",
              "review-changes-requested", "commit-push", "commit-amend", "stash-apply", "stash-pop"],
    "#1572": ["mux", "mux-queue", "chapter-add", "mux-all", "mux-changed", "mux-import-mtx", "mux-recipe-export",
              "mux-template-save", "append-files"],
    "#859": ["bake", "convert-to-hss"],
    "#1436": ["node-group"],
}.items():
    for role in roles:
        PENDING[role] = card


Grid = namedtuple("Grid", "size weight radii legs corner_leg head head_badge badge_arm short_shaft head_clearance "
                         "badge_head_clearance arms margin")
GRID_16 = Grid(size=16, weight=1, radii=(2, 1.5, 1), legs=(6, 4), corner_leg=5, head=(2.75, 2.5, 1),
               head_badge=(1.75, 1.25, 0.75), badge_arm=1.8, short_shaft=6, head_clearance=1.5,
               badge_head_clearance=1, arms=(0.9, 6.6), margin=0.5)
GRID_32 = Grid(size=32, weight=1.5, radii=(4, 3, 2), legs=(12, 8), corner_leg=10, head=(4.5, 4, 1.5),
               head_badge=(3, 2.25, 1), badge_arm=3.6, short_shaft=12, head_clearance=3,
               badge_head_clearance=2, arms=(1.8, 13.2), margin=1)
SHARP_ROLES = {
    "shape-unite", "shape-subtract", "shape-intersect", "shape-exclude", "shape-offset", "shape-merge", "shape-to-clip",
    "clip-to-shape", "gradient-rotated", "gradient-skew", "gradient-vector", "gradient-clip-edge",
}

_TOKEN = re.compile(r"[MmLlHhVvAaQqCcSsTtZz]|-?(?:\d+\.?\d*|\.\d+)")
_ARITY = {"M": 2, "L": 2, "H": 1, "V": 1, "A": 7, "Q": 4, "C": 6, "S": 4, "T": 2, "Z": 0}


def _segments(d):
    """Absolute subpaths: lists of (command, end point, extra numbers); arcs keep their flags."""
    tokens = _TOKEN.findall(d)
    subpaths, cur, pos, start, cmd, i = [], None, (0.0, 0.0), (0.0, 0.0), None, 0
    while i < len(tokens):
        if tokens[i].isalpha():
            cmd = tokens[i]
            i += 1
            if cmd in "Zz":
                cur.append(("Z", start, ()))
                pos = start
                continue
        up = cmd.upper()
        rel = cmd.islower()
        nums = [float(t) for t in tokens[i:i + _ARITY[up]]]
        i += _ARITY[up]
        ox, oy = pos if rel else (0.0, 0.0)
        if up == "M":
            pos = (nums[0] + ox, nums[1] + oy)
            start = pos
            cur = [("M", pos, ())]
            subpaths.append(cur)
            cmd = "l" if rel else "L"
            continue
        if up == "H":
            pos = (nums[0] + (pos[0] if rel else 0.0), pos[1])
            cur.append(("L", pos, ()))
        elif up == "V":
            pos = (pos[0], nums[0] + (pos[1] if rel else 0.0))
            cur.append(("L", pos, ()))
        elif up == "L" or up == "T":
            pos = (nums[0] + ox, nums[1] + oy)
            cur.append((up, pos, ()))
        elif up == "A":
            pos = (nums[5] + ox, nums[6] + oy)
            cur.append(("A", pos, tuple(nums[:5])))
        else:
            pts = [(nums[k] + ox, nums[k + 1] + oy) for k in range(0, len(nums), 2)]
            pos = pts[-1]
            cur.append((up, pos, tuple(c for p in pts[:-1] for c in p)))
    return subpaths


def _axis(u):
    return abs(u[0]) < 1e-6 or abs(u[1]) < 1e-6


def _unit(a, b):
    dx, dy = b[0] - a[0], b[1] - a[1]
    n = math.hypot(dx, dy) or 1e-9
    return (dx / n, dy / n), n


def _round_subpath(seg, grid):
    """Frames' right-angle corners take the grid's frame radius; an existing radius-1 corner grows to it."""
    closed = seg[-1][0] == "Z"
    pts = [s[1] for s in seg]
    kinds = [s[0] for s in seg]
    if closed:
        kinds[-1] = "L"
    out = list(seg)
    changed = False
    n = len(seg)

    def straight(k):
        return 0 < k < n and kinds[k] == "L"

    def after(k):
        """The straight segment after point k, wrapping to the first one at a closed path's end."""
        if k + 1 < n and kinds[k + 1] == "L" and pts[k + 1] != pts[k]:
            return pts[k + 1], False
        if closed and k + 1 == n - 1 and pts[k + 1] == pts[k] and n > 2 and kinds[1] == "L":
            return pts[1], True
        return None, False

    k = 1
    while k < n:
        corner = None
        nxt, wraps = after(k)
        if (kinds[k] == "A" and abs(seg[k][2][0] - 1) < 1e-9 and straight(k - 1) and nxt is not None
                and pts[k - 1] != pts[k - 2]):
            a0, a1 = pts[k - 1], pts[k]
            (u1, l1) = _unit(pts[k - 2], a0)
            (u2, l2) = _unit(a1, nxt)
            if abs(u1[0] * u2[0] + u1[1] * u2[1]) < 1e-6 and _axis(u1) and _axis(u2):
                vertex = (a0[0] + u1[0], a0[1] + u1[1])
                corner = (k - 1, vertex, u1, u2, l1 + 1, l2 + 1, k)
        elif straight(k) and nxt is not None and not wraps and pts[k] != pts[k - 1]:
            (u1, l1) = _unit(pts[k - 1], pts[k])
            (u2, l2) = _unit(pts[k], nxt)
            if (abs(u1[0] * u2[0] + u1[1] * u2[1]) < 1e-6 and _axis(u1) and _axis(u2)
                    and min(l1, l2) >= grid.corner_leg and closed):
                corner = (k, pts[k], u1, u2, l1, l2, None)
        if corner:
            at, v, u1, u2, l1, l2, arc = corner
            legs = min(l1, l2)
            big, mid, small = grid.radii
            r = big if legs >= grid.legs[0] else mid if legs >= grid.legs[1] else (small if arc else 0)
            if r:
                a = (v[0] - u1[0] * r, v[1] - u1[1] * r)
                b = (v[0] + u2[0] * r, v[1] + u2[1] * r)
                sweep = 1 if u1[0] * u2[1] - u1[1] * u2[0] > 0 else 0
                repl = [("L", a, ()), ("A", b, (r, r, 0, 0, sweep))]
                if arc is None:
                    out[at] = repl
                else:
                    out[at] = repl[0]
                    out[arc] = repl[1]
                    if wraps:
                        out[0] = ("M", b, ())
                        out[n - 1] = ("Z", b, ())
                changed = True
        k += 1
    flat = []
    for item in out:
        flat.extend(item if isinstance(item, list) else [item])
    return flat, changed


def _write(subpaths):
    d = []
    for seg in subpaths:
        for cmd, p, extra in seg:
            if cmd == "Z":
                d.append("z")
            elif cmd == "A":
                d.append("A%s %s %d %d %d %s %s" % (q(extra[0]), q(extra[1]), extra[2], extra[3], extra[4], q(p[0]), q(p[1])))
            elif cmd in ("M", "L", "T"):
                d.append("%s%s %s" % (cmd, q(p[0]), q(p[1])))
            else:
                d.append(cmd + " ".join(q(c) for c in extra) + " %s %s" % (q(p[0]), q(p[1])))
    return "".join(d)


def quiet_corners(body, grid=GRID_16):
    """Stroked frames: right-angle corners rounded to the Quiet radius, as the controls round theirs."""
    def path(m):
        tag = m.group(0)
        if "fill=" in tag:
            return tag
        d = re.search(r' d="([^"]*)"', tag).group(1)
        subs = _segments(d)
        done = [_round_subpath(sp, grid) for sp in subs]
        if not any(c for _, c in done):
            return tag
        return tag.replace(' d="%s"' % d, ' d="%s"' % _write([sp for sp, _ in done]))

    def rect_(m):
        tag = m.group(0)
        if "fill=" in tag:
            return tag
        w, h, rx = (float(re.search(r' %s="([^"]*)"' % k, tag).group(1)) for k in ("width", "height", "rx"))
        if rx != 1:
            return tag
        big, mid, small = grid.radii
        r = big if min(w, h) >= grid.legs[0] else mid if min(w, h) >= grid.legs[1] else small
        return tag.replace(' rx="1"', ' rx="%s"' % q(r))

    body = re.sub(r"<path [^>]*/>", path, body)
    body = re.sub(r"<rect [^>]*rx=\"[^\"]*\"[^>]*/>", rect_, body)
    return _fills_follow_frames(body, grid)


OPEN_HEAD_ROLES = {"layout-restore", "scale-y", "tool-move-all", "aspect-ratio", "side-bars-swap"}


def _chevron(seg, grid):
    """A drawn head: two equal arms at about a right angle. Returns tip, pointing direction and arm length."""
    if len(seg) != 3 or any(c not in "MLHV" for c, _, _ in seg):
        return None
    a, t, b = (p for _, p, _ in seg)
    la, lb = math.dist(a, t), math.dist(b, t)
    if not grid.arms[0] < la < grid.arms[1] or abs(la - lb) > 0.3:
        return None
    va = ((a[0] - t[0]) / la, (a[1] - t[1]) / la)
    vb = ((b[0] - t[0]) / lb, (b[1] - t[1]) / lb)
    if abs(va[0] * vb[0] + va[1] * vb[1]) > 0.5:
        return None
    n = math.hypot(va[0] + vb[0], va[1] + vb[1])
    return t, (-(va[0] + vb[0]) / n, -(va[1] + vb[1]) / n), (la + lb) / 2


def _ends(seg):
    return [(seg[0][1], len(seg) > 1 and seg[1][0] == "A"), (seg[-1][1], seg[-1][0] == "A")]


def _length(seg):
    return sum(math.dist(a[1], b[1]) for a, b in zip(seg, seg[1:]))


def _head_corners(tip, u, size):
    depth, half, notch = size

    def at(back, side):
        return (round((tip[0] - u[0] * back - u[1] * side) * 4) / 4, round((tip[1] - u[1] * back + u[0] * side) * 4) / 4)

    return [at(0, 0), at(depth, half), at(depth - notch, 0), at(depth, -half)]


def _notched_head(corners):
    return '<path d="M%sz" fill="currentColor"/>' % "L".join("%s %s" % (q(x), q(y)) for x, y in corners)


def _arc_points(p0, extra, p1):
    rx, ry, rot, large, sweep = extra
    if rx == 0 or ry == 0 or p0 == p1:
        return [p1]
    c, s = math.cos(math.radians(rot)), math.sin(math.radians(rot))
    dx, dy = (p0[0] - p1[0]) / 2, (p0[1] - p1[1]) / 2
    x1, y1 = c * dx + s * dy, -s * dx + c * dy
    scale = x1 * x1 / (rx * rx) + y1 * y1 / (ry * ry)
    if scale > 1:
        rx, ry = rx * math.sqrt(scale), ry * math.sqrt(scale)
    num = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1
    coef = math.sqrt(max(0.0, num / (rx * rx * y1 * y1 + ry * ry * x1 * x1)))
    coef = -coef if large == sweep else coef
    cxp, cyp = coef * rx * y1 / ry, -coef * ry * x1 / rx
    cx = c * cxp - s * cyp + (p0[0] + p1[0]) / 2
    cy = s * cxp + c * cyp + (p0[1] + p1[1]) / 2
    a0 = math.atan2((y1 - cyp) / ry, (x1 - cxp) / rx)
    a1 = math.atan2((-y1 - cyp) / ry, (-x1 - cxp) / rx)
    span = a1 - a0
    if sweep and span < 0:
        span += 2 * math.pi
    elif not sweep and span > 0:
        span -= 2 * math.pi
    n = max(2, int(abs(span) * max(rx, ry) / 0.25))
    return [(cx + c * rx * math.cos(a0 + span * k / n) - s * ry * math.sin(a0 + span * k / n),
             cy + s * rx * math.cos(a0 + span * k / n) + c * ry * math.sin(a0 + span * k / n)) for k in range(1, n + 1)]


def _outline(seg):
    """Points every quarter unit or so along a subpath."""
    out, pos = [seg[0][1]], seg[0][1]
    for cmd, p, extra in seg[1:]:
        if cmd == "A":
            out += _arc_points(pos, extra, p)
        elif cmd in "CQS" and extra:
            ctrl = [pos] + [extra[k:k + 2] for k in range(0, len(extra), 2)] + [p]
            n = max(2, int(sum(math.dist(a, b) for a, b in zip(ctrl, ctrl[1:])) / 0.25))
            for k in range(1, n + 1):
                pts, t = ctrl, k / n
                while len(pts) > 1:
                    pts = [(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t) for a, b in zip(pts, pts[1:])]
                out.append(pts[0])
        else:
            n = max(1, int(math.dist(pos, p) / 0.25))
            out += [(pos[0] + (p[0] - pos[0]) * k / n, pos[1] + (p[1] - pos[1]) * k / n) for k in range(1, n + 1)]
        pos = p
    return out


def _shape_outline(tag):
    num = lambda k: float(re.search(r' %s="([^"]*)"' % k, tag).group(1))
    if tag.startswith("<circle"):
        cx, cy, r = num("cx"), num("cy"), num("r")
        return [(cx + r * math.cos(k * math.pi / 16), cy + r * math.sin(k * math.pi / 16)) for k in range(32)]
    x, y, w, h = num("x"), num("y"), num("width"), num("height")
    return _outline(_segments("M%s %sh%sv%sh-%sz" % (x, y, w, h, w))[0])


def _on_line(points, tip, u):
    return all(abs((p[0] - tip[0]) * u[1] - (p[1] - tip[1]) * u[0]) < 0.1 for p in points)


def _clearance(point, corners, closed=True):
    inside = False
    for a, b in zip(corners, corners[1:] + corners[:1]) if closed else ():
        if (a[1] > point[1]) != (b[1] > point[1]) and point[0] < a[0] + (point[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]):
            inside = not inside
    if inside:
        return 0.0
    best = float("inf")
    for a, b in zip(corners, corners[1:] + corners[:1]) if closed else zip(corners, corners[1:]):
        dx, dy = b[0] - a[0], b[1] - a[1]
        t = max(0.0, min(1.0, ((point[0] - a[0]) * dx + (point[1] - a[1]) * dy) / (dx * dx + dy * dy or 1e-9)))
        best = min(best, math.dist(point, (a[0] + t * dx, a[1] + t * dy)))
    return best


def arrowheads(body, grid=GRID_16):
    """Every chevron at a line's end becomes the notched solid head, in the largest size that keeps a 1-unit gap."""
    tags = list(re.finditer(r"<(?:path|circle|rect) [^>]*/>", body))
    parts = []
    for t, m in enumerate(tags):
        tag = m.group(0)
        if tag.startswith("<path"):
            subs = _segments(re.search(r' d="([^"]*)"', tag).group(1))
            parts += [((t, i), _outline(sp), sp if "fill=" not in tag else None) for i, sp in enumerate(subs)]
        else:
            parts.append(((t, 0), _shape_outline(tag), None))
    tips = [c[0] for _, _, sp in parts if sp for c in [_chevron(sp, grid)] if c]
    line_ends = []
    for key, _, sp in parts:
        if sp and not _chevron(sp, grid):
            ends = _ends(sp)
            heads = sum(1 for p, _ in ends for t in tips if math.dist(p, t) < 0.3) or 1
            line_ends += [(p, arc, _length(sp) / heads, key) for p, arc in ends]
    replaced, fitted = {}, True
    for key, _, sp in parts:
        c = sp and _chevron(sp, grid)
        touching = [(arc, n, k) for p, arc, n, k in line_ends if c and math.dist(p, c[0]) < 0.3]
        if not touching:
            continue
        tip, u, arm = c
        own = {key} | {k for _, _, k in touching} | {k for k, pts, sub in parts if sub and _on_line(pts, tip, u)}
        ink = [p for k, pts, _ in parts if k not in own for p in pts]
        drawn = [p for _, p, _ in sp]
        drawn_gap = min([grid.head_clearance] + [_clearance(p, drawn, closed=False) for p in ink]) - 0.05
        short = arm <= grid.badge_arm or max(n for _, n, _ in touching) < grid.short_shaft
        for size in ([grid.head_badge] if short else [grid.head, grid.head_badge]):
            at = (tip[0] + u[0] * size[0], tip[1] + u[1] * size[0]) if any(a for a, _, _ in touching) else tip
            corners = _head_corners(at, u, size)
            need = min(drawn_gap, grid.badge_head_clearance) if size is grid.head_badge else drawn_gap
            inside = all(grid.margin <= c <= grid.size - grid.margin for corner in corners for c in corner)
            if inside and all(_clearance(p, corners) >= need for p in ink):
                replaced[key] = corners
                break
        else:
            fitted = False
    if not fitted:
        return body
    out, pos = [], 0
    for t, m in enumerate(tags):
        if not m.group(0).startswith("<path") or "fill=" in m.group(0):
            continue
        subs = _segments(re.search(r' d="([^"]*)"', m.group(0)).group(1))
        heads = [replaced[(t, i)] for i in range(len(subs)) if (t, i) in replaced]
        if not heads:
            continue
        rest = [sp for i, sp in enumerate(subs) if (t, i) not in replaced]
        kept = '<path d="%s"/>' % _write(rest) if rest else ""
        out.append(body[pos:m.start()] + kept + "".join(_notched_head(h) for h in heads))
        pos = m.end()
    out.append(body[pos:])
    return "".join(out)


def _rect_box(tag):
    get = lambda k, d=0.0: float(re.search(r' %s="([^"]*)"' % k, tag).group(1)) if (' %s="' % k) in tag else d
    return get("x"), get("y"), get("width"), get("height"), get("rx")


def _fills_follow_frames(body, grid):
    """A fill inside a rounded frame takes the frame's inner corner where it reaches into it."""
    frames = [_rect_box(t) for t in re.findall(r"<rect [^>]*/>", body) if "fill=" not in t]
    frames = [f for f in frames if f[4] >= grid.radii[1]]

    def fill_(m):
        tag = m.group(0)
        if 'fill="currentColor"' not in tag or " rx=" in tag:
            return tag
        x, y, w, h, _ = _rect_box(tag)
        for fx, fy, fw, fh, fr in frames:
            if not (x >= fx and y >= fy and x + w <= fx + fw and y + h <= fy + fh):
                continue
            ir = fr - grid.weight / 2
            near = lambda a, b: abs(a - b) <= grid.size / 16
            corners = [near(x, fx) and near(y, fy), near(x + w, fx + fw) and near(y, fy),
                       near(x + w, fx + fw) and near(y + h, fy + fh), near(x, fx) and near(y + h, fy + fh)]
            if not any(corners):
                continue
            r = [ir if c else 0 for c in corners]
            d = "M%s %sH%s" % (q(x + r[0]), q(y), q(x + w - r[1]))
            d += "A%s %s 0 0 1 %s %s" % (q(r[1]), q(r[1]), q(x + w), q(y + r[1])) if r[1] else ""
            d += "V%s" % q(y + h - r[2])
            d += "A%s %s 0 0 1 %s %s" % (q(r[2]), q(r[2]), q(x + w - r[2]), q(y + h)) if r[2] else ""
            d += "H%s" % q(x + r[3])
            d += "A%s %s 0 0 1 %s %s" % (q(r[3]), q(r[3]), q(x), q(y + h - r[3])) if r[3] else ""
            d += "V%s" % q(y + r[0])
            d += "A%s %s 0 0 1 %s %s" % (q(r[0]), q(r[0]), q(x + r[0]), q(y)) if r[0] else ""
            return '<path d="%sz" fill="currentColor" stroke="none"/>' % d
        return tag

    return re.sub(r"<rect [^>]*/>", fill_, body)


def svg(body, grid=GRID_16):
    body = body.replace('</g><g id="accent">', "")
    if body.count('<g id="accent">') > 1:
        raise ValueError("an icon has one accent layer: " + body)
    return ('<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="%d" viewBox="0 0 %d %d" '
            'fill="none" stroke="currentColor" stroke-width="%s" stroke-linecap="round" '
            'stroke-linejoin="round">' % (grid.size, grid.size, grid.size, grid.size, q(grid.weight))
            + body + "</svg>\n")


def render(role, body, grid=GRID_16):
    body = body if role in SHARP_ROLES else quiet_corners(body, grid)
    return svg(body if role in OPEN_HEAD_ROLES else arrowheads(body, grid), grid)


def write(path, text):
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)


def listed_files(icons):
    return {icon[key] for icon in icons for key in ("file", "size32") if key in icon}


def previously_drawn(out):
    try:
        with open(os.path.join(out, "manifest.json"), encoding="utf-8") as f:
            return listed_files(json.load(f)["icons"])
    except FileNotFoundError:
        return set()


def remove_stale(out, stale):
    for name in stale:
        if os.path.isfile(os.path.join(out, name)):
            os.remove(os.path.join(out, name))


def main(out):
    before = previously_drawn(out)
    out32 = os.path.join(out, "32")
    os.makedirs(out32, exist_ok=True)
    unknown = set(ICONS_32) - {item["role"] for item in ICONS}
    if unknown:
        sys.exit("32 px drawings for roles not in the set: " + ", ".join(sorted(unknown)))
    roles = set()
    manifest = []
    for item in ICONS:
        if item["role"] in roles:
            sys.exit("duplicate role " + item["role"])
        roles.add(item["role"])
        name = item["role"] + ".svg"
        write(os.path.join(out, name), render(item["role"], item["body"]))
        entry = {"role": item["role"], "file": name}
        has_accent = 'id="accent"' in item["body"]
        if item["role"] in ICONS_32:
            body32 = ICONS_32[item["role"]]
            if ('id="accent"' in body32) != has_accent:
                sys.exit("the 32 px drawing of %s differs from the 16 px one in its accent layer" % item["role"])
            write(os.path.join(out32, name), render(item["role"], body32, GRID_32))
            entry["size32"] = "32/" + name
        entry.update({
            "label": item["label"],
            "accent": has_accent,
            "mirror": item["mirror"],
            "legacy": item["legacy"],
            "surfaces": item["surfaces"],
        })
        manifest.append(entry)
        if item["role"] in PENDING:
            manifest[-1]["pending"] = PENDING.pop(item["role"])
    if PENDING:
        sys.exit("pending roles not in the set: " + ", ".join(PENDING))
    remove_stale(out, before - listed_files(manifest))
    with open(os.path.join(out, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump({"grid": 16, "strokeWidth": 1, "icons": manifest, "notReplaced": NOT_REPLACED}, f, indent=1,
                  ensure_ascii=False)
        f.write("\n")
    print("%d icons" % len(manifest))


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else ICONS_DIR)
