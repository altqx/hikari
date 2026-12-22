# UI end-to-end acceptance harness (#2340)

Runs scripted user workflows through real X input (xdotool) against the Qt reference app and a
Rust/GPUI `hikarisub` binary, side by side, and writes an HTML report with paired screenshots per
step plus a pass/fail check on the saved document. It is not a cargo test and never runs in CI.

```
python3 -B tools/rewrite/ui_e2e/run.py --rust <hikarisub> --out <dir> [--scenario X ...]
python3 -B tools/rewrite/ui_e2e/run.py --list
```

- `--rust` any branch's binary.
  Build it with `--features vcpkg` for the video, audio and find scenarios; default features link
  stand-ins for libass, FFMS2 and PCRE2, so those screens are not real. Run it from a staged folder
  with `Automation/`, `Dictionary/` and the helper programs beside it, as a package has them.
- `--qt-results <dir>` reuses the Qt side of an earlier run (the reference does not change), which
  halves the run time. `--only qt|rust` runs one side.
- `--jobs 3` runs three scenarios at a time, each further job on the next two displays.
- `--scenario X` into an existing `--out` replaces that scenario and rebuilds the whole report.
- `--baseline <dir>` also writes a thumbnails-only copy of the report (the origin/main baseline
  lives on the `evidence/w22-e2e-baseline` branch, not here).
- Qt runs on `:122`, Rust on `:123` (`--qt-display`, `--rust-display`), each an Xvfb with its own
  D-Bus session and an openbox window manager. App profiles, with their cache, go to
  `<dir>/_profiles` rather than `/tmp` (every worker shares one user quota there). On a loaded
  machine all scenarios take about 7 minutes with `--qt-results` and `--jobs 3`.

Open `<dir>/index.html`; `<dir>/summary.md` is the same table in Markdown. The exit code is 0 only
when every step the reference passes is `same`.

## Requirements

Xvfb, xdotool, xwininfo, ImageMagick 7 (`magick`), ffmpeg, openbox, and `xdg-desktop-portal` +
`xdg-desktop-portal-gtk` (the GPUI app's file dialogs go through the portal; without one, every
Rust file dialog fails for an environment reason). The Qt reference is the qt-final build,
`~/Applications/HikariSub-qt-final.AppImage` (`--qt` to override),
launched with `QT_AUDIO_BACKEND=alsa` because Qt Multimedia segfaults in PipeWire device
enumeration on hosts without PipeWire.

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
fell back to a Qt-measured coordinate ("anchor fallback"). `anchors/rust.json` and `GRID_PITCH` hold
the places where the GPUI layout is a few pixels off, so that one shifted row does not fail every later
step; drop an entry when the layouts match again.

## Known reference-side quirks

- On qt-final every step passes except audio playback: the host has no audio device, so Qt reports
  "Failed creating audio playback device" and no playback cursor moves.
- Help > Check for updates shows a short "You already have the latest version" toast only soon
  after start (later presses show nothing), so the scenario checks it first. The harness never
  presses Download in any update window.
- Export relies on the dialog opening in SubRip; qt-final (#1721) opens in the format chosen in
  Settings, which is SubRip on a fresh profile.
- The beta.6 AppImage (`--qt ~/Applications/HikariSub.AppImage`) blanks line 1 when launched with a
  file, and raises "stopped responding" windows on cold start (#1758). Scenarios open files through
  File > Open, and the harness closes such windows and lists them under each scenario's events.
