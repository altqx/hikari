#!/usr/bin/env python3
"""HTML contact sheet of the icon set: contact_sheet.py [output.html].

HIKARI_ICON_SHEET_ROLES limits it to those roles (comma-separated). HIKARI_ICON_SHEET_SECTIONS names a JSON
file of [{"title": ..., "roles": [...]}] that groups the sheet. HIKARI_ICON_SHEET_BEFORE names a folder of
earlier SVGs: a role whose earlier SVG differs gets a "before" row above its own. HIKARI_ICON_SHEET_SIZES
(comma-separated pixels, default 16,32) sets the sizes each cell shows before the disabled 16 px one.
HIKARI_ICON_SHEET_APPEARANCES (comma-separated theme ids) limits the columns to those themes.
HIKARI_ICON_SHEET_32=1 limits the sheet to the roles with a 32 px drawing and shows it after the 16 px sizes.
HIKARI_ICON_SHEET_EMPTY_STATE=1 writes the empty-state mock instead: each role with a 32 px drawing above its
label, as the shared empty state draws them, beside the 16 px drawing scaled to 32 px.
"""

import html
import json
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
ICONS = os.path.join(ROOT, "assets", "icons")
THEMES = os.path.join(ROOT, "assets", "themes")

APPEARANCES = [
    ("light", "Light"),
    ("dark", "Dark"),
    ("highContrastWhite", "High contrast white"),
    ("highContrastBlack", "High contrast black"),
]
_ONLY = [a for a in os.environ.get("HIKARI_ICON_SHEET_APPEARANCES", "").split(",") if a]
if _ONLY:
    APPEARANCES = [a for a in APPEARANCES if a[0] in _ONLY]
SHOW_32 = os.environ.get("HIKARI_ICON_SHEET_32") == "1"
EMPTY_STATE = os.environ.get("HIKARI_ICON_SHEET_EMPTY_STATE") == "1"
SLOTS = ["normal", "accent", "disabled"]
SIZES = [int(s) for s in os.environ.get("HIKARI_ICON_SHEET_SIZES", "16,32").split(",") if s]


def theme_colours():
    """Each built-in theme's background, text and icon colours, from its theme file."""
    out = {}
    for aid, _ in APPEARANCES:
        with open(os.path.join(THEMES, aid + ".json"), encoding="utf-8") as f:
            roles = json.load(f)["roles"]
        out[aid] = {
            "background": roles["background"], "text": roles["text"], "muted": roles["muted"], "panel": roles["panel"],
            "normal": roles["text"], "accent": roles["accent"], "disabled": roles["disabled"],
        }
    return out


def inline(svg, size):
    svg = re.sub(r'width="\d+" height="\d+"', 'width="%d" height="%d"' % (size, size), svg, count=1)
    return svg.replace('<g id="accent">', '<g class="accent">').strip()


def row(role, meta, svg, surfaces, cls="", svg32=None):
    own = '<span class=d32>%s</span>' % inline(svg32, 32) if svg32 else ""
    off = inline(svg32, 32) if svg32 else inline(svg, 16)
    cells = "".join(
        '<td class="sw %s">%s%s<span class="off">%s</span></td>'
        % (aid, "".join("<span>%s</span>" % inline(svg, size) for size in SIZES), own, off)
        for aid, _ in APPEARANCES)
    return "<tr%s><td><code>%s</code><div class=meta>%s</div></td>%s<td class=meta>%s</td></tr>" % (
        cls, html.escape(role), meta, cells, html.escape(surfaces))


def rows_for(icon, before_dir):
    svg = open(os.path.join(ICONS, icon["file"]), encoding="utf-8").read()
    out = []
    old = os.path.join(before_dir, icon["file"]) if before_dir else None
    if old and os.path.exists(old):
        before = open(old, encoding="utf-8").read()
        if before != svg:
            out.append(row(icon["role"], "before", before, "", " class=before"))
    meta = html.escape(icon["label"]) + (" &middot; mirrors in RTL" if icon["mirror"] else "")
    if icon.get("pending"):
        meta += " &middot; pending " + html.escape(icon["pending"])
    svg32 = open(os.path.join(ICONS, icon["size32"]), encoding="utf-8").read() if SHOW_32 else None
    out.append(row(icon["role"], meta, svg, ", ".join(icon["surfaces"]), svg32=svg32))
    return out


def empty_state_page(icons, colours):
    css, blocks = [], []
    for aid, name in APPEARANCES:
        c = colours[aid]
        css.append(".%(a)s{background:%(bg)s;color:%(fg)s}.%(a)s .es{background:%(panel)s}"
                   ".%(a)s .es svg{color:%(muted)s}.%(a)s .es .t{color:%(fg)s}"
                   % {"a": aid, "bg": c["background"], "fg": c["text"], "panel": c["panel"], "muted": c["muted"]})
        cells = []
        for icon in icons:
            mocks = "".join(
                '<div class=es>%s<div class=t>%s</div></div>' % (
                    re.sub(r' id="accent"', "", inline(open(os.path.join(ICONS, f), encoding="utf-8").read(), 32)),
                    html.escape(icon["label"]))
                for f in (icon["file"], icon["size32"]))
            cells.append('<div class=pair><code>%s</code><div class=mocks>%s</div></div>' % (
                html.escape(icon["role"]), mocks))
        blocks.append('<section class=%s><h2>%s</h2><div class=grid>%s</div></section>' % (aid, name, "".join(cells)))
    return """<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>HikariSub 32 px icons in the empty state</title>
<style>
body{margin:0;font:13px/1.4 'Noto Sans',system-ui,sans-serif}
section{padding:12px 16px 16px}h2{font-size:14px;margin:0 0 8px}
.grid{display:grid;grid-template-columns:repeat(4,max-content);gap:10px 16px}
.pair code{font-size:11px;opacity:.7}.mocks{display:flex;gap:4px;margin-top:2px}
.es{width:136px;height:96px;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:8px}
.es svg{display:block}
%s
</style></head><body>
<p style="padding:8px 16px;margin:0">Each pair: left, the 16 px drawing scaled to 32 px (today); right, the 32 px
drawing. Icon in the theme's muted colour, one tone, 8 px above a 13 px title, as EmptyStateView draws them.</p>
%s
</body></html>
""" % ("".join(css), "".join(blocks))


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.join(ROOT, "out", "k1", "index.html")
    manifest = json.load(open(os.path.join(ICONS, "manifest.json"), encoding="utf-8"))
    roles = [r for r in os.environ.get("HIKARI_ICON_SHEET_ROLES", "").split(",") if r]
    if roles:
        manifest["icons"] = [i for i in manifest["icons"] if i["role"] in roles]
    if SHOW_32 or EMPTY_STATE:
        manifest["icons"] = [i for i in manifest["icons"] if "size32" in i]
    by_role = {i["role"]: i for i in manifest["icons"]}
    sections_file = os.environ.get("HIKARI_ICON_SHEET_SECTIONS")
    if sections_file:
        sections = json.load(open(sections_file, encoding="utf-8"))
        missing = [r for s in sections for r in s["roles"] if r not in by_role]
        if missing:
            sys.exit("not in the set: " + ", ".join(missing))
    else:
        sections = [{"title": None, "roles": [i["role"] for i in manifest["icons"]]}]
    before_dir = os.environ.get("HIKARI_ICON_SHEET_BEFORE")
    colours = theme_colours()
    if EMPTY_STATE:
        write(out, empty_state_page([by_role[r] for s in sections for r in s["roles"]], colours))
        return
    css = []
    for aid, _ in APPEARANCES:
        c = colours[aid]
        bg, fg = c["background"], c["text"]
        css.append(
            ".%(a)s{background:%(bg)s;color:%(n)s}.%(a)s .accent{color:%(ac)s}"
            ".%(a)s .off,.%(a)s .off .accent{color:%(dis)s}"
            ".%(a)s .lbl{color:%(fg)s}"
            % {"a": aid, "bg": bg, "fg": fg, "n": c["normal"], "ac": c["accent"],
               "dis": c["disabled"]})
    rows = []
    count = 0
    for section in sections:
        if section["title"]:
            rows.append('<tr class=section><th colspan=%d>%s</th></tr>' % (
                len(APPEARANCES) + 2, html.escape(section["title"])))
        for role in section["roles"]:
            rows.extend(rows_for(by_role[role], before_dir))
            count += 1
    sheets = []
    for aid, name in APPEARANCES:
        for pct in (100, 150, 200):
            png = "k1-%s-%d.png" % (aid, pct)
            sheets.append('<a href="%s">%s %d%%</a>' % (png, name, pct))
    swatches = []
    for aid, name in APPEARANCES:
        items = "".join('<span class=chip><i style="background:%s"></i>%s %s</span>' % (
            colours[aid][s], s, colours[aid][s]) for s in SLOTS)
        swatches.append("<div><b>%s</b> on %s: %s</div>" % (name, colours[aid]["background"], items))
    page = """<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>HikariSub icon set</title>
<style>
:root{--bg:#f6f7f8;--fg:#1d242c;--muted:#5b6672;--line:#d5dbe0}
@media (prefers-color-scheme: dark){:root{--bg:#14181c;--fg:#e4e9ee;--muted:#9aa6b2;--line:#323b45}}
body{margin:0;padding:24px 16px;background:var(--bg);color:var(--fg);font:14px/1.45 system-ui,sans-serif}
h1{font-size:22px;margin:0 0 4px}p{max-width:72ch;color:var(--muted)}
table{border-collapse:collapse;width:100%%;margin-top:16px}
th,td{border-bottom:1px solid var(--line);padding:6px 8px;text-align:left;vertical-align:middle}
th{position:sticky;top:0;background:var(--bg);font-weight:600}
tr.section th{position:static;font-size:16px;padding-top:18px}
tr.before td{opacity:.8;border-bottom:none}
td.sw span{display:inline-flex;align-items:center;margin-right:10px}
td.sw svg{display:block}
td.sw span.d32{padding-left:10px;border-left:1px solid currentColor}
.meta{color:var(--muted);font-size:12px}
.chip{display:inline-flex;align-items:center;margin-right:12px;font-family:ui-monospace,monospace;font-size:12px}
.chip i{display:inline-block;width:12px;height:12px;margin-right:4px;border:1px solid var(--line)}
.sheets a{margin-right:12px}
.wrap{overflow-x:auto}
%s
</style></head><body>
<h1>HikariSub icon set (K1)</h1>
<p>%d icons drawn in house on a 16-unit grid (docs/ux/icons.md). Each appearance column shows the icon
at %s px, then %s, in the theme layer's colours (Light and Dark
with the default accent); the accent layer is the second colour. PNG sheets rendered by the
application's Icon item: <span class=sheets>%s</span></p>
%s
<div class=wrap><table>
<thead><tr><th>Role</th>%s<th>Surfaces</th></tr></thead>
<tbody>
%s
</tbody></table></div>
</body></html>
""" % ("".join(css), count, ", ".join(map(str, SIZES)),
       "the 32 px drawing after the line, then it disabled" if SHOW_32 else "disabled at 16 px",
       " ".join(sheets), "".join(swatches),
       "".join("<th>%s</th>" % name for _, name in APPEARANCES), "\n".join(rows))
    write(out, page)


def write(out, page):
    os.makedirs(os.path.dirname(os.path.abspath(out)), exist_ok=True)
    with open(out, "w", encoding="utf-8") as f:
        f.write(page)
    print(out)


if __name__ == "__main__":
    main()
