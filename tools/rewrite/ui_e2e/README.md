# UI end-to-end acceptance harness (#2340)

Runs scripted user workflows through real X input (xdotool) against the Qt reference app and a
Rust/GPUI `hikarisub` binary, side by side, and writes an HTML report with paired screenshots per
step plus a pass/fail check on the saved document. It is not a cargo test and never runs in CI.

```
python3 -B tools/rewrite/ui_e2e/run.py --rust <hikarisub> --out <dir> [--scenario X ...]
python3 -B tools/rewrite/ui_e2e/run.py --list
```

- `--rust` any branch's binary, e.g. `out/cargo/b8/debug/hikarisub` built with `~/b8/gpui-slot`.
  Build it with `--features vcpkg` (warm target `~/Work/hikari/out/cargo/b8-vcpkg`) for the video,
  audio and find scenarios; default features link stand-ins for libass, FFMS2 and PCRE2, so those
  screens are not real. The committed baseline used a default-feature build.
- `--qt-results <dir>` reuses the Qt side of an earlier run (the reference does not change), which
  halves the run time. `--only qt|rust` runs one side.
- `--baseline <dir>` also writes a thumbnails-only copy of the report (the origin/main baseline
  lives on the `evidence/w22-e2e-baseline` branch, not here).
- Qt runs on `:122`, Rust on `:123` (`--qt-display`, `--rust-display`), started through
  `~/b8/ui-xvfb`, each with an openbox window manager. App profiles go to `<dir>/_profiles`
  rather than `/tmp` (every worker shares one user quota there). A full run takes about 30 minutes
  on a loaded machine.

Open `<dir>/index.html`; `<dir>/summary.md` is the same table in Markdown.

## Requirements

Xvfb, xdotool, xwininfo, ImageMagick 7 (`magick`), ffmpeg, openbox, and `xdg-desktop-portal` +
`xdg-desktop-portal-gtk` (the GPUI app's file dialogs go through the portal; without one, every
Rust file dialog fails for an environment reason). The Qt reference is
`~/Applications/HikariSub.AppImage` (`--qt` to override), launched with `QT_AUDIO_BACKEND=alsa`
because Qt Multimedia segfaults in PipeWire device enumeration on hosts without PipeWire.

## Outcomes

Each step runs on both apps and gets `ok`, `fail` (ran, wrong result), `missing` (the control,
window or dialog does not exist), `error` (harness exception, trace saved next to the screenshot) or
`skipped` (an earlier critical step failed). The pair is then classified:

| Outcome | Meaning |
|---|---|
| same | both ok and the observed results (document rows, values) are equal |
| different | both ok but the observed results differ |
| broken in Rust | Qt ok, Rust ran the step and got it wrong (or crashed) |
| missing in Rust | Qt ok, Rust lacks the control, window or dialog |
| blocked in Rust | Rust never reached the step because an earlier critical step failed |
| Qt reference failed | the reference itself did not pass; the step needs a look, not a Rust fix |

`DSSIM` is the perceptual distance between the two screenshots (0 is identical).

When "Open the fixture" fails through File > Open, the harness relaunches the app with the file as
an argument and marks that step `fail`, so later steps still exercise the editor.

## How controls are found

Keyboard first: menus through their Alt mnemonics (`app.menu("f", "a")` is File > Save as), default
hotkeys, and `Ctrl+L` + typed path in file dialogs (works in both Qt Quick's dialog and the GTK
portal). Where a pointer is unavoidable, `anchors/qt.json` names the target, measured on Qt but
layout-relative:

- panel controls are offsets from their panel header (`hdr_grid`, `hdr_editor`, `hdr_video`,
  `hdr_audio`), located by template, so a moved or resized panel still works;
- sidebar controls count from the window's right or bottom edge (negative offsets);
- dialog controls are relative to the dialog window named by a title regex;
- one-off targets (context-menu and macro entries, Skip setup) are templates.

Templates are found with `magick compare -subimage-search` (a downscaled pass, then a
full-resolution confirm). The Rust app uses the Qt anchors too: a Qt template that does not match
in the Rust window is itself a parity signal, and the report lists, per step, every Rust click that
fell back to a Qt-measured coordinate ("anchor fallback"). Add `anchors/rust.json` entries only for
deliberate differences. Accessible names would be sturdier still, but the GPUI app exports no
AT-SPI tree on Linux yet.

## Known reference-side quirks (beta.6 AppImage)

- Launched with a file argument on a fresh profile, Qt blanks line 1 and marks the document
  modified. Scenarios therefore open files through File > Open.
- Every Qt cold start raises a "HikariSub stopped responding" window and freeze toasts (startup is
  slow under Xvfb). The harness closes such windows and lists them under each scenario's events.
- Help > Check for updates reaches the network and offers a newer release; the harness only records
  the window and never presses Download.
- The reference is the last Qt release (v0.1.0-beta.6), not a build of the `qt-final` tag; 49
  later commits changed the Qt UI (list in `~/b8/README.md`). Where they differ, `qt-final` source
  is the truth. Pass `--qt <launcher>` to run against a `qt-final` build once one exists, and
  re-measure what those commits moved: the Settings sidebar (#1750, `st_nav_shortcuts`), removed
  Settings rows (#1762), and Export's initial format (#1721; the export step relies on beta.6
  opening in SRT). The beta.6 freeze on cold start is #1758 (no sound server), fixed in qt-final.
