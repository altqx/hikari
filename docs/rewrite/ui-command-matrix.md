# UI command matrix: qt-final vs the GPUI app

The checklist for #2340 (beta.8 UI parity): every qt-final menu-bar row, default shortcut, right-click
menu row and ⋯ menu row, with the Rust command id behind it and what that command really does on
`origin/main`. The bar is qt-final behaviour (`git show qt-final:<path>`), with zero dead controls.

Baseline: `origin/main` at `d3b21748b`, debug `hikarisub` from `~/b8/gpui-slot`, swept on Xvfb `:114`.

## Summary

Every row is counted once. The menu-bar and shortcut rows are generated from the code and the
baseline sweep. Right-click and ⋯ rows were reviewed by hand; R10 is counted under M1.

<!-- BEGIN GENERATED summary: ui_command_matrix.py -->
| Area | working | partial | stub | unwired | label-only | missing | rows |
|---|---|---|---|---|---|---|---|
| Menu bar ▸ File | 1 | 1 | 2 | 21 | 3 | 1 | 29 |
| Menu bar ▸ Edit | 2 | 0 | 3 | 21 | 1 | 8 | 35 |
| Menu bar ▸ Subtitles | 0 | 0 | 6 | 31 | 0 | 0 | 37 |
| Menu bar ▸ Video | 1 | 13 | 0 | 37 | 1 | 5 | 57 |
| Menu bar ▸ Audio | 0 | 0 | 0 | 8 | 0 | 1 | 9 |
| Menu bar ▸ Automation | 0 | 0 | 0 | 6 | 2 | 3 | 11 |
| Menu bar ▸ View | 1 | 0 | 0 | 12 | 10 | 71 | 94 |
| Menu bar ▸ Help | 0 | 0 | 0 | 6 | 2 | 0 | 8 |
| **Menu bar** | 5 | 14 | 11 | 142 | 19 | 89 | 280 |
| **Default shortcuts** | 21 | 24 | 4 | 110 | 0 | 0 | 159 |
| **Right-click menus (hand-reviewed, R1-R16)** | 0 | 1 | 0 | 0 | 0 | 244 | 245 |
| **⋯ menus (hand-reviewed, M1-M13)** | 0 | 2 | 0 | 2 | 1 | 124 | 129 |
| **All rows** | **26** | **41** | **15** | **254** | **20** | **457** | **813** |

<!-- END GENERATED summary: ui_command_matrix.py -->

Read these counts with three things in mind:

- **No Rust menu opens on screen.** `tools/rewrite/ui_menu_clickthrough.sh` finds that all 8 qt-final
  menus open on their Alt mnemonic. In Rust, a click on a menu title highlights it but no dropdown
  appears, and Alt mnemonics do nothing (W1 is fixing this). Until that lands, a menu-bar row
  counted as working can only be reached by its shortcut or the perf runner.
- **Video rows are `partial`, not proven.** The b8 debug build can't decode video (`FFMS2 decoding
  requires the hikari-ffms2/vcpkg feature`), and the default layout has no Video panel. The video
  and visual-tool handlers answer ok but nothing changes on screen. Re-run with `--video` on a
  vcpkg build to settle them.
- **`grid.select` doesn't load the line editor; a real click on the row does.** The sweep clicks
  row 2 during warm-up, so it can test the editor commands.

### Top 20 user-visible gaps

1. **Menus don't open.** No menu-bar dropdown renders. A click highlights the title, and Alt
   mnemonics do nothing (see `out/ui-menus/side-by-side-*.png`). The whole menu bar is a dead control.
2. **No right-click menu anywhere.** `ContextMenuHost` is mounted but nothing opens it. That covers the
   grid (95 rows), line editor text (44), video (41), document tabs (19), every text, time and
   number field, styles, automation, home and reference.
3. **The default window is missing most of qt-final's layout.** It has a menu bar, Line editor, Grid
   and an empty status bar. qt-final also shows the document tab bar with the layout switcher, the
   Video panel with its tool rail, the Audio panel, the Find side bar and status text.
4. **Find, Replace, Shift times and Style manager open nothing.** Ctrl-F, Ctrl-H, Ctrl-I and Ctrl-M
   are stubs: their handlers return `{panel: …}` (`src/tools-ui/src/lib.rs:617`).
5. **Settings opens nothing.** File ▸ Settings returns `{panel: settings}`.
6. **Dialogs open nothing.** Select lines, Script properties, Resample, Export as and Collect fonts
   all return `{dialog: …}` or set a flag nothing draws.
7. **Ctrl-W and File ▸ Close tab do nothing.** qt-final's id is `GLOBAL_CLOSE_PAGE`; Rust registers
   its handler under `GLOBAL_CLOSE_TAB`.
8. **Save variants and closing are unwired.** Save as, Save all, Save translation, Close project,
   Close window and Exit. Save works only when the file already has a path, with no prompts.
9. **File and project opening is unwired.** Open video (Ctrl-Shift-O), Open audio, Open folder,
   Quick Open (Ctrl-P), Command palette (Ctrl-Shift-P), Reopen with encoding, and the MKV, lyrics
   and text imports.
10. **Every recent-files submenu is empty.** Subtitles, video, audio, keyframes and timecodes.
11. **Subtitles ▸ Timing helpers is unwired.** All 20 rows: keyframe snapping, lead-in and lead-out,
    frame nudges, shift-following and the timing assistant.
12. **Edit ▸ Sort is unwired.** All 16 sort rows, Undo to last save, History (Ctrl-Shift-H) and
    Insert hard space.
13. **The Audio menu and audio panel are empty.** All 8 Audio menu rows are unwired. The audio panel
    has no toolbar, so its 23-row More menu is missing.
14. **Most of the Video menu is unwired.** 37 rows: keyframes and timecodes, subtitle-boundary and
    keyframe navigation, set start or end from video, shift by frames, tracking, Align to video,
    Track colour, Find fade and Video details.
15. **View ▸ Panels can't show, float or close panels.** Video's three rows are label-only, the
    other 20 panels have empty submenus and Review has no row. Layout presets, Save, Reset and Manage layout, Reset side
    bars, Move panel and Log are label-only. Lock layout and the side-bar toggles are unwired.
16. **Panel ⋯ is gpui-component's generic menu.** It offers only Zoom In/Out and Close. None of
    qt-final's 40 per-panel rows exist, and nothing floats a panel, moves it or puts it in a side bar.
    The side-bar ⋯ sends `MenuRequested`, which nothing handles.
17. **The Automation menu is unwired.** Load script, Refresh autoload, Run last and Repeat last run
    are unwired, Cancel macro and Show panel are label-only, and the macro and plugin lists are
    missing. The automation script dialog can't be reached.
18. **The Help menu is unwired.** Getting started, User guide, Report an issue, Check for updates,
    About and Credits are unwired; What's new and Open user folder are label-only.
19. **AI Review is missing.** The Edit ▸ Review submenu doesn't exist, and its Ctrl-Shift-Enter and
    Ctrl-Shift-Backspace commands are Hidden with no handler.
20. **Subtitles ▸ tools are unwired.** Blur and glow layers, Typesetting graph (Ctrl-Shift-G), Node
    effects (Ctrl-Shift-E), Attachments, Set FPS, Check spelling, Check karaoke, Kanji timer, QC
    notes and Translation mode.

## How to re-run

```sh
# Build through the slot, then sweep every menu and default-shortcut command (about 30-45 min with screenshots):
~/b8/gpui-slot <unit> "$PWD" build -p hikari-app --bin hikarisub
python3 tools/rewrite/ui_command_sweep.py --binary out/cargo/b8/debug/hikarisub --out out/ui-sweep
#   --no-shots              results only (about 2 min)
#   --ids ID ...            just these commands
#   --shots-for ok          screenshot every command that answered ok, not only UI-opening ones
#   --video <file>          clip opened with VIDEO_OPEN first (needs a build with the hikari-ffms2/vcpkg feature)

# Refresh the generated tables below from that sweep (or from the committed baseline when --sweep is left out):
python3 tools/rewrite/ui_command_matrix.py --sweep out/ui-sweep/results.jsonl

# Screenshot every top-level menu in qt-final and Rust, side by side:
tools/rewrite/ui_menu_clickthrough.sh --rust out/cargo/b8/debug/hikarisub --out out/ui-menus
```

The sweep opens a sample `.ass` through the launch file argument, clicks row 2 so the line editor
holds a line, then runs each command through `HIKARISUB_PERF_COMMANDS`. It records `ok`,
`Disabled`, `Hidden`, `NotFound`, `NoHandler`, `InvalidArgs`, `error`, `crashed` or `hung`. A
command that crashes or hangs the app is recorded and the batch re-runs without it. Each `ok` gets
a screenshot compared with a no-command baseline; `ok-no-visible-change` means the handler
answered but nothing on screen changed. Outputs: `out/ui-sweep/results.md`, `results.jsonl` and
`shots/`. Copy `results.jsonl` to `docs/rewrite/ui-command-sweep-baseline.jsonl` to move the
baseline.

Hand-reviewed verdicts live in `docs/rewrite/ui-command-matrix-notes.toml`. They override the
automatic verdict for one command id or one menu row. When a handler changes, update or delete its
entry there.

## Status vocabulary

| Status | Meaning |
|---|---|
| working | The Rust row exists and does what the Qt row does. |
| partial | It does real work but differs from Qt (missing prompt, options or checked state), or it is Disabled in a state where Qt allows it. |
| stub | It dispatches to a handler that does nothing the user can see: it returns JSON such as `{panel: …}`, or sets a flag nothing draws. |
| unwired | The row exists but its command has no `register_handler`. The registry reports a command with no handler and no probe as Disabled, so the row is greyed out or does nothing. |
| label-only | The row is drawn as `MenuItem::label_only` and has no command at all. |
| missing | There is no Rust row or menu. |

The menu-bar and shortcut tables are generated by `tools/rewrite/ui_command_matrix.py`. The
right-click and ⋯ sections were reviewed by hand against the qt-final QML and the Rust source on
2026-12-14.

## Menu bar and default shortcuts (generated)

<!-- BEGIN GENERATED detail: ui_command_matrix.py -->
Sweep source: `docs/rewrite/ui-command-sweep-baseline.jsonl`. Submenu headers are not counted unless the whole submenu is missing.

## Menu bar, row by row

### File

Qt: `Main.qml:3382`. Rust: `src/shell/src/menu_data.rs:6` (`file`)

| Qt row | Shortcut | What Qt does | Rust command | Status | Evidence | Runtime |
|---|---|---|---|---|---|---|
| Open subtitles… | Ctrl-O | Opens a subtitle file ([Main.qml:3386]) | `GLOBAL_OPEN_SUBS` | **working** | no args opens the file picker, then a background open (`src/app/src/background_open.rs:299`); no picker appeared on Xvfb without a portal, so check this on a desktop | ok-no-visible-change |
| Open video… | Ctrl-Shift-O | Opens a video file ([Main.qml:3392]) | `GLOBAL_OPEN_VIDEO` | **unwired** | no `register_handler` | Disabled |
| Open folder… |  | Opens a folder as a project ([Main.qml:3399]) | `GLOBAL_OPEN_FOLDER` | **unwired** | no `register_handler` | Disabled |
| Quick Open… | Ctrl-P | Finds a recent or project file, a command, a line, a time, a style or a panel ([Main.qml:3406]) | `GLOBAL_QUICK_OPEN` | **unwired** | no `register_handler` | Disabled |
| Recently opened subtitles ▸ |  | Lists the subtitle files opened lately ([Main.qml:3413]) | submenu `file-recently-opened-subtitles` | **present** | submenu |  |
| Recently opened subtitles ▸ (one row per recentMenu.rows) |  | Opens %1 ([Main.qml:3423]) |  | **missing** | no Rust row |  |
| Reopen with encoding… |  | Reads the file again in the encoding you choose; it then saves as UTF-8 ([Main.qml:3441]) | `GLOBAL_REOPEN_WITH_ENCODING` | **unwired** | no `register_handler` | Disabled |
| Import subtitles from MKV… |  | Imports a subtitle track from a Matroska file ([Main.qml:3450]) | `GRID_SUBS_FROM_MKV` | **unwired** | no `register_handler` | Disabled |
| Import lyrics… |  | Turns a lyrics file into lines, in the open file or a new one ([Main.qml:3459]) | `GLOBAL_IMPORT_LYRICS` | **unwired** | no `register_handler` | Disabled |
| Import text… |  | Turns a plain text file into lines, in the open file or a new one ([Main.qml:3467]) | `GLOBAL_IMPORT_TEXT` | **unwired** | no `register_handler` | Disabled |
| Save | Ctrl-S | Saves the document ([Main.qml:3476]) | `GLOBAL_SAVE_SUBS` | **partial** | writes to the existing path (`src/app/src/document_commands.rs:115`); no Save-as fallback for untitled, no encoding/format prompts | ok-no-visible-change |
| Save as… | Ctrl-Shift-S | Saves the document under a new name or format ([Main.qml:3483]) | `GLOBAL_SAVE_SUBS_AS` | **unwired** | no `register_handler` | Disabled |
| Save all |  | Saves every open document ([Main.qml:3490]) | `GLOBAL_SAVE_ALL_SUBS` | **unwired** | no `register_handler` | Disabled |
| Save translation… |  | Saves the translation as a new file ([Main.qml:3497]) | `GLOBAL_SAVE_TRANSLATION` | **unwired** | no `register_handler` | Disabled |
| Export as… |  | Writes a copy of the document in another format ([Main.qml:3504]) | `GLOBAL_EXPORT_SUBS_AS` | **stub** | no args returns `{dialog: export}` (`src/tools-ui/src/lib.rs:415`); only scripted `path` exports | ok-no-visible-change |
| Name new files after the video |  | Names new files after the video ([Main.qml:3511]) | `GLOBAL_SAVE_WITH_VIDEO_NAME` | **unwired** | no `register_handler` | Disabled |
| Open autosave… |  | Opens the selected autosave from the list ([Main.qml:3519]) | `GLOBAL_OPEN_AUTO_SAVE` | **unwired** | no `register_handler` | Disabled |
| Delete old autosaves… |  | Deletes autosaves older than a date you choose ([Main.qml:3526]) | `GLOBAL_DELETE_TEMPORARY_FILES` | **unwired** | no `register_handler` | Disabled |
| Last session ▸ |  | Loads or saves the open files as a session ([Main.qml:3533]) | submenu `file-last-session` | **present** | submenu |  |
| Last session ▸ Load last session |  | Loads previously loaded files ([Main.qml:3538]) | `GLOBAL_LOAD_LAST_SESSION` | **unwired** | no `register_handler` | Disabled |
| Last session ▸ Load session from file… |  | Loads session from saved session file ([Main.qml:3545]) | `GLOBAL_LOAD_EXTERNAL_SESSION` | **unwired** | no `register_handler` | Disabled |
| Last session ▸ Save session to file… |  | Saves session to file ([Main.qml:3552]) | `GLOBAL_SAVE_EXTERNAL_SESSION` | **unwired** | no `register_handler` | Disabled |
| Last session ▸ Don’t load the last session |  | Starts with no files open ([Main.qml:3563]) |  | **label-only** | `MenuItem::label_only` |  |
| Last session ▸ Ask |  | Asks whether to load the last session at startup ([Main.qml:3573]) |  | **label-only** | `MenuItem::label_only` |  |
| Last session ▸ Load the last session |  | Loads the last session at startup ([Main.qml:3583]) |  | **label-only** | `MenuItem::label_only` |  |
| Remove subtitles from the editor |  | Empties the editor and starts a new document ([Main.qml:3595]) | `GLOBAL_REMOVE_SUBS` | **unwired** | no `register_handler` | Disabled |
| Close tab | Ctrl-W | Closes the current tab ([Main.qml:3602]) | `GLOBAL_CLOSE_PAGE` | **unwired** | no handler; Rust registers the close under `GLOBAL_CLOSE_TAB` (`src/app/src/document_commands.rs:408`), an id no menu row or default shortcut uses | Disabled |
| Close project |  | Closes this window’s tabs and its project ([Main.qml:3609]) | `GLOBAL_CLOSE_PROJECT` | **unwired** | no `register_handler` | Disabled |
| Settings |  | Opens Settings ([Main.qml:3617]) | `GLOBAL_SETTINGS` | **stub** | returns `{panel: settings}` (`src/settings-ui/src/panel.rs:2033`); no reader opens Settings | ok-no-visible-change |
| Close window | Alt-F4 | Closes this window; closing the last window exits the program ([Main.qml:3625]) | `GLOBAL_CLOSE_WINDOW` | **unwired** | no `register_handler` | Disabled |
| Exit |  | Exits the program ([Main.qml:3635]) | `GLOBAL_QUIT` | **unwired** | no `register_handler` | Disabled |

### Edit

Qt: `Main.qml:3648`. Rust: `src/shell/src/menu_data.rs:82` (`edit`)

| Qt row | Shortcut | What Qt does | Rust command | Status | Evidence | Runtime |
|---|---|---|---|---|---|---|
| Undo | Ctrl-Z | Undoes the last change ([Main.qml:3653]) | `GLOBAL_UNDO` | **working** | `undo_or_redo` on the active session (`src/app/src/document_commands.rs:201`) | ok-no-visible-change |
| Redo | Ctrl-Y | Redoes the last undone change ([Main.qml:3659]) | `GLOBAL_REDO` | **working** | `undo_or_redo` on the active session (`src/app/src/document_commands.rs:201`) | ok-no-visible-change |
| Undo to last save |  | Undoes every change since the last save ([Main.qml:3665]) | `GLOBAL_UNDO_TO_LAST_SAVE` | **unwired** | no `register_handler` | Disabled |
| History | Ctrl-Shift-H | Shows the list of changes ([Main.qml:3672]) | `GLOBAL_HISTORY` | **unwired** | no `register_handler` | Disabled |
| Turn on AI… |  | Shows the Agent panel, where you can turn AI on ([Main.qml:3683]) |  | **label-only** | `MenuItem::label_only` |  |
| Review |  | Keeps or undoes the AI’s changes ([Main.qml:3695]) |  | **missing** | no Rust row |  |
| Review ▸ Keep AI change | Ctrl-Shift-Enter | Keeps the AI’s change to this line ([Main.qml:3700]) | `GLOBAL_KEEP_AI_CHANGE` | **missing** | no Rust row |  |
| Review ▸ Undo AI change | Ctrl-Shift-Backspace | Undoes the AI’s change to this line ([Main.qml:3707]) | `GLOBAL_UNDO_AI_CHANGE` | **missing** | no Rust row |  |
| Review ▸ Next AI change | Ctrl-Alt-Down | Goes to the next line with an AI change ([Main.qml:3714]) | `GLOBAL_NEXT_AI_CHANGE` | **missing** | no Rust row |  |
| Review ▸ Previous AI change | Ctrl-Alt-Up | Goes to the previous line with an AI change ([Main.qml:3721]) | `GLOBAL_PREVIOUS_AI_CHANGE` | **missing** | no Rust row |  |
| Review ▸ Keep all AI changes |  | Keeps every waiting AI change ([Main.qml:3729]) | `GLOBAL_KEEP_ALL_AI_CHANGES` | **missing** | no Rust row |  |
| Review ▸ Undo all AI changes |  | Undoes every waiting AI change ([Main.qml:3736]) | `GLOBAL_UNDO_ALL_AI_CHANGES` | **missing** | no Rust row |  |
| Review ▸ Show in Review panel |  | Shows the Review panel ([Main.qml:3744]) | `GLOBAL_SHOW_AI_REVIEW` | **missing** | no Rust row |  |
| Find… | Ctrl-F | Opens the Find panel ([Main.qml:3756]) | `GLOBAL_SEARCH` | **stub** | handler only returns `{panel: find}` (`src/tools-ui/src/lib.rs:617`); nothing opens | ok-no-visible-change |
| Replace… | Ctrl-H | Opens the Find panel with the replace row shown ([Main.qml:3763]) | `GLOBAL_FIND_REPLACE` | **stub** | no args (menu, shortcut) returns `{panel: find}` (`src/tools-ui/src/lib.rs:289`); only scripted args replace | ok-no-visible-change |
| Find next | F3 | Selects the next match ([Main.qml:3770]) | `GLOBAL_FIND_NEXT` | **unwired** | no `register_handler` | Disabled |
| Find previous | Shift-F3 | Selects the previous match ([Main.qml:3777]) | `GLOBAL_FIND_PREVIOUS` | **unwired** | no `register_handler` | Disabled |
| Select lines… |  | Selects lines by expressions ([Main.qml:3784]) | `GLOBAL_OPEN_SELECT_LINES` | **stub** | returns `{dialog: select_lines}` (`src/tools-ui/src/lib.rs:632`); no dialog | ok-no-visible-change |
| Sort all lines ▸ |  | Sorts every line in the document ([Main.qml:3792]) | submenu `edit-sort-all-lines` | **present** | submenu |  |
| Sort all lines ▸ Start time |  | Sort by start time ([Main.qml:3801]) | `GLOBAL_SORT_ALL_BY_START_TIMES` | **unwired** | no `register_handler` | Disabled |
| Sort all lines ▸ End time |  | Sort by end time ([Main.qml:3801]) | `GLOBAL_SORT_ALL_BY_END_TIMES` | **unwired** | no `register_handler` | Disabled |
| Sort all lines ▸ Style |  | Sort by styles ([Main.qml:3801]) | `GLOBAL_SORT_ALL_BY_STYLE` | **unwired** | no `register_handler` | Disabled |
| Sort all lines ▸ Actor |  | Sort by actor ([Main.qml:3801]) | `GLOBAL_SORT_ALL_BY_ACTOR` | **unwired** | no `register_handler` | Disabled |
| Sort all lines ▸ Effect |  | Sort by effect ([Main.qml:3801]) | `GLOBAL_SORT_ALL_BY_EFFECT` | **unwired** | no `register_handler` | Disabled |
| Sort all lines ▸ Layer |  | Sort by layer ([Main.qml:3801]) | `GLOBAL_SORT_ALL_BY_LAYER` | **unwired** | no `register_handler` | Disabled |
| Sort all lines ▸ Text |  | Sort by text ([Main.qml:3801]) | `GLOBAL_SORT_ALL_BY_TEXT` | **unwired** | no `register_handler` | Disabled |
| Sort all lines ▸ Text without tags |  | Sort by text without tags ([Main.qml:3801]) | `GLOBAL_SORT_ALL_BY_TEXT_WITHOUT_TAGS` | **unwired** | no `register_handler` | Disabled |
| Sort selected lines ▸ |  | Sorts the selected lines ([Main.qml:3813]) | submenu `edit-sort-selected-lines` | **present** | submenu |  |
| Sort selected lines ▸ Start time |  | Sort by start time ([Main.qml:3822]) | `GLOBAL_SORT_SELECTED_BY_START_TIMES` | **unwired** | no `register_handler` | Disabled |
| Sort selected lines ▸ End time |  | Sort by end time ([Main.qml:3822]) | `GLOBAL_SORT_SELECTED_BY_END_TIMES` | **unwired** | no `register_handler` | Disabled |
| Sort selected lines ▸ Style |  | Sort by styles ([Main.qml:3822]) | `GLOBAL_SORT_SELECTED_BY_STYLE` | **unwired** | no `register_handler` | Disabled |
| Sort selected lines ▸ Actor |  | Sort by actor ([Main.qml:3822]) | `GLOBAL_SORT_SELECTED_BY_ACTOR` | **unwired** | no `register_handler` | Disabled |
| Sort selected lines ▸ Effect |  | Sort by effect ([Main.qml:3822]) | `GLOBAL_SORT_SELECTED_BY_EFFECT` | **unwired** | no `register_handler` | Disabled |
| Sort selected lines ▸ Layer |  | Sort by layer ([Main.qml:3822]) | `GLOBAL_SORT_SELECTED_BY_LAYER` | **unwired** | no `register_handler` | Disabled |
| Sort selected lines ▸ Text |  | Sort by text ([Main.qml:3822]) | `GLOBAL_SORT_SELECTED_BY_TEXT` | **unwired** | no `register_handler` | Disabled |
| Sort selected lines ▸ Text without tags |  | Sort by text without tags ([Main.qml:3822]) | `GLOBAL_SORT_SELECTED_BY_TEXT_WITHOUT_TAGS` | **unwired** | no `register_handler` | Disabled |
| Insert hard space | Ctrl-Shift-Space | Inserts a hard space (%1) at the cursor in the line editor ([Main.qml:3835]) | `GLOBAL_INSERT_HARD_SPACE` | **unwired** | no `register_handler` | Disabled |

### Subtitles

Qt: `Main.qml:3844`. Rust: `src/shell/src/menu_data.rs:146` (`subtitles`)

| Qt row | Shortcut | What Qt does | Rust command | Status | Evidence | Runtime |
|---|---|---|---|---|---|---|
| Shift times… | Ctrl-I | Shows the Shift times panel ([Main.qml:3850]) | `GLOBAL_SHOW_SHIFT_TIMES` | **stub** | returns `{panel: shift_times}` (`src/tools-ui/src/lib.rs:617`); nothing opens | ok-no-visible-change |
| Timing postprocessor… |  | Moves line times by the lead-in, lead-out, gap and keyframe rules ([Main.qml:3857]) | `GLOBAL_SHOW_TIMING_POSTPROCESSOR` | **stub** | returns `{panel: shift_times}` (`src/tools-ui/src/lib.rs:617`); nothing opens | ok-no-visible-change |
| Timing helpers ▸ |  |  ([Main.qml:3864]) | submenu `subtitles-timing-helpers` | **present** | submenu |  |
| Timing helpers ▸ Snap to the scene |  | Sets each selected line to the keyframes around it: one line takes the scene at the video frame, several lines each take the scene of their own start ([Main.qml:3868]) | `GLOBAL_SNAP_TO_SCENE` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Snap start to the previous keyframe |  | Moves the start of each selected line to the keyframe before it ([Main.qml:3876]) | `GLOBAL_SNAP_START_TO_PREVIOUS_KEYFRAME` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Snap start to the next keyframe |  | Moves the start of each selected line to the keyframe after it, staying before its end ([Main.qml:3883]) | `GLOBAL_SNAP_START_TO_NEXT_KEYFRAME` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Snap end to the previous keyframe |  | Moves the end of each selected line to the keyframe before it, staying after its start ([Main.qml:3890]) | `GLOBAL_SNAP_END_TO_PREVIOUS_KEYFRAME` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Snap end to the next keyframe |  | Moves the end of each selected line to the keyframe after it ([Main.qml:3897]) | `GLOBAL_SNAP_END_TO_NEXT_KEYFRAME` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Add lead-in |  | Starts each selected line earlier by the lead-in, no earlier than the line before it ends ([Main.qml:3905]) | `GLOBAL_ADD_LEAD_IN` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Remove lead-in |  | Starts each selected line later by the lead-in, keeping at least one frame ([Main.qml:3912]) | `GLOBAL_REMOVE_LEAD_IN` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Add lead-out |  | Ends each selected line later by the lead-out, no later than the next line starts ([Main.qml:3919]) | `GLOBAL_ADD_LEAD_OUT` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Remove lead-out |  | Ends each selected line earlier by the lead-out, keeping at least one frame ([Main.qml:3926]) | `GLOBAL_REMOVE_LEAD_OUT` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Move start one frame earlier |  | Moves the start of each selected line one frame earlier, or 10 ms without video ([Main.qml:3934]) | `GLOBAL_START_FRAME_EARLIER` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Move start one frame later |  | Moves the start of each selected line one frame later, or 10 ms without video ([Main.qml:3941]) | `GLOBAL_START_FRAME_LATER` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Move end one frame earlier |  | Moves the end of each selected line one frame earlier, or 10 ms without video. In karaoke mode, moves the current syllable’s end ([Main.qml:3948]) | `GLOBAL_END_FRAME_EARLIER` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Move end one frame later |  | Moves the end of each selected line one frame later, or 10 ms without video. In karaoke mode, moves the current syllable’s end ([Main.qml:3955]) | `GLOBAL_END_FRAME_LATER` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Lengthen and shift what follows |  | Moves the end of each selected line one step later and every line below by the same amount. In karaoke mode, moves the current syllable’s end and every later one ([Main.qml:3962]) | `GLOBAL_END_LATER_SHIFT_FOLLOWING` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Shorten and shift what follows |  | Moves the end of each selected line one step earlier and every line below by the same amount. In karaoke mode, moves the current syllable’s end and every later one ([Main.qml:3969]) | `GLOBAL_END_EARLIER_SHIFT_FOLLOWING` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Extend the previous line to this start |  | Ends the line before the active line where the active line starts ([Main.qml:3977]) | `GLOBAL_EXTEND_PREVIOUS_TO_START` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Extend the next line to this end |  | Starts the line after the active line where the active line ends ([Main.qml:3984]) | `GLOBAL_EXTEND_NEXT_TO_END` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Timing assistant |  | Steps through the lines one at a time with a suggested start and end ([Main.qml:3992]) | `GLOBAL_TIMING_ASSISTANT` | **unwired** | no `register_handler` | Disabled |
| Timing helpers ▸ Accept the timing assistant’s suggestion |  | Applies the timing assistant’s suggestion to the active line and goes to the next one ([Main.qml:3999]) | `GLOBAL_TIMING_ASSISTANT_ACCEPT` | **unwired** | no `register_handler` | Disabled |
| Blur and glow layers… |  | Builds glow, border and shadow layers under the selected lines ([Main.qml:4008]) | `GLOBAL_BLUR_AND_GLOW_LAYERS` | **unwired** | no `register_handler` | Disabled |
| Build layers with the last values |  | Builds the layers again with the values Blur and glow layers last built with ([Main.qml:4015]) | `GLOBAL_BLUR_AND_GLOW_LAYERS_REPEAT` | **unwired** | no `register_handler` | Disabled |
| Typesetting graph… | Ctrl-Shift-G | Opens node effects with the selected lines as the sources of a typesetting graph ([Main.qml:4024]) | `GLOBAL_TYPESETTING_GRAPH` | **unwired** | no `register_handler` | Disabled |
| Style manager | Ctrl-M | Opens Style manager for the active line’s style ([Main.qml:4033]) | `GLOBAL_OPEN_STYLE_MANAGER` | **stub** | returns `{panel: style_manager}` (`src/tools-ui/src/lib.rs:617`); nothing opens | ok-no-visible-change |
| Script properties |  | Opens Script properties ([Main.qml:4040]) | `GLOBAL_OPEN_ASS_PROPERTIES` | **stub** | returns `{dialog: script_properties}` (`src/tools-ui/src/lib.rs:632`); no dialog | ok-no-visible-change |
| Collect fonts… |  | Collects the fonts the document uses into a folder or archive ([Main.qml:4047]) | `GLOBAL_OPEN_FONT_COLLECTOR` | **stub** | `FontCollector::open` sets `visible = true` (`src/fonts-ui/src/collector.rs:305`); nothing draws the collector | ok-no-visible-change |
| Attachments… |  | Lists the fonts and graphics attached to the subtitles ([Main.qml:4054]) | `GLOBAL_OPEN_ATTACHMENTS` | **unwired** | no `register_handler` | Disabled |
| Resample subtitles… |  | Resamples the document to a new script resolution ([Main.qml:4061]) | `GLOBAL_OPEN_SUBS_RESAMPLE` | **stub** | returns `{dialog: resample}` (`src/tools-ui/src/lib.rs:632`); no dialog | ok-no-visible-change |
| Set FPS ▸ |  | Changes the frame rate of the subtitle times ([Main.qml:4068]) | submenu `subtitles-set-fps` | **present** | submenu |  |
| Set FPS ▸ Set new FPS… |  | `root.openSetNewFps()` ([Main.qml:4074]) | `GRID_SET_NEW_FPS` | **unwired** | no `register_handler` | Disabled |
| Set FPS ▸ Set FPS from video |  | `root.app.setFpsFromVideo()` ([Main.qml:4081]) | `GRID_SET_FPS_FROM_VIDEO` | **unwired** | no `register_handler` | Disabled |
| Convert Aegisub folds to line groups |  | `root.app.convertFoldsToGroups()` ([Main.qml:4090]) | `GLOBAL_CONVERT_FOLDS_TO_GROUPS` | **unwired** | no `register_handler` | Disabled |
| Check spelling |  | Opens the Spellchecker panel ([Main.qml:4100]) | `GLOBAL_OPEN_SPELLCHECKER` | **unwired** | no `register_handler` | Disabled |
| Check karaoke |  | Checks the karaoke syllables of every line ([Main.qml:4107]) | `GLOBAL_CHECK_KARAOKE` | **unwired** | no `register_handler` | Disabled |
| Kanji timer |  | Copies the karaoke timing of romaji lines to their kanji lines ([Main.qml:4114]) | `GLOBAL_KANJI_TIMER` | **unwired** | no `register_handler` | Disabled |
| QC notes |  | Notes from a QC pass, kept in the file, with the lines they mark ([Main.qml:4121]) | `GLOBAL_SHOW_QC_NOTES` | **unwired** | no `register_handler` | Disabled |
| Translation mode |  | Shows and saves the original text and the translation of each line ([Main.qml:4129]) | `GLOBAL_TRANSLATION_MODE` | **unwired** | no `register_handler` | Disabled |

### Video

Qt: `Main.qml:4139`. Rust: `src/shell/src/menu_data.rs:276` (`video`)

| Qt row | Shortcut | What Qt does | Rust command | Status | Evidence | Runtime |
|---|---|---|---|---|---|---|
| Open video… | Ctrl-Shift-O | Opens a video file ([Main.qml:4144]) | `GLOBAL_OPEN_VIDEO` | **unwired** | no `register_handler` | Disabled |
| Recently opened videos ▸ |  |  ([Main.qml:4153]) | submenu `video-recently-opened-videos` | **present** | submenu |  |
| Recently opened videos ▸ (one row per recentMenu.rows) |  | `recentMenu.chosen(modelData.path)` ([RecentFilesMenu.qml:15]) |  | **missing** | no Rust row |  |
| Open dummy video… |  | `root.openDummyVideo()` ([Main.qml:4161]) | `GLOBAL_OPEN_DUMMY_VIDEO` | **unwired** | no `register_handler` | Disabled |
| Reload video |  | `root.video.reloadVideo()` ([Main.qml:4167]) | `GLOBAL_RELOAD_VIDEO` | **unwired** | no `register_handler` | Disabled |
| Unload video |  | `root.video.unloadVideo()` ([Main.qml:4173]) |  | **label-only** | `MenuItem::label_only` |  |
| Previous file | , | `root.videoHotkey("VIDEO_PREVIOUS_FILE")` ([Main.qml:4180]) | `VIDEO_PREVIOUS_FILE` | **unwired** | no `register_handler` | Disabled |
| Next file | . | `root.videoHotkey("VIDEO_NEXT_FILE")` ([Main.qml:4187]) | `VIDEO_NEXT_FILE` | **unwired** | no `register_handler` | Disabled |
| Open keyframes… |  | Opens a keyframes file ([Main.qml:4195]) | `GLOBAL_OPEN_KEYFRAMES` | **unwired** | no `register_handler` | Disabled |
| Recently opened keyframes ▸ |  |  ([Main.qml:4202]) | submenu `video-recently-opened-keyframes` | **present** | submenu |  |
| Recently opened keyframes ▸ (one row per recentMenu.rows) |  | `recentMenu.chosen(modelData.path)` ([RecentFilesMenu.qml:15]) |  | **missing** | no Rust row |  |
| Save keyframes… |  | Saves the video’s keyframes as a keyframes file ([Main.qml:4215]) | `GLOBAL_SAVE_KEYFRAMES` | **unwired** | no `register_handler` | Disabled |
| Close keyframes |  | Closes the open keyframes file and goes back to the video’s own keyframes ([Main.qml:4222]) | `GLOBAL_CLOSE_KEYFRAMES` | **unwired** | no `register_handler` | Disabled |
| Open timecodes… |  | Opens a VFR timecodes v1, v2 or v4 file ([Main.qml:4229]) | `GLOBAL_OPEN_TIMECODES` | **unwired** | no `register_handler` | Disabled |
| Recently opened timecodes ▸ |  |  ([Main.qml:4236]) | submenu `video-recently-opened-timecodes` | **present** | submenu |  |
| Recently opened timecodes ▸ (one row per recentMenu.rows) |  | `recentMenu.chosen(modelData.path)` ([RecentFilesMenu.qml:15]) |  | **missing** | no Rust row |  |
| Save timecodes… |  | Saves the timecodes as a VFR v2 file ([Main.qml:4244]) | `GLOBAL_SAVE_TIMECODES` | **unwired** | no `register_handler` | Disabled |
| Close timecodes |  | Closes the open timecodes file ([Main.qml:4251]) | `GLOBAL_CLOSE_TIMECODES` | **unwired** | no `register_handler` | Disabled |
| Play or pause | Alt-Space | Plays or pauses the video ([Main.qml:4259]) | `GLOBAL_PLAY_PAUSE` | **unwired** | no `register_handler` | Disabled |
| Go to previous frame | Left | Goes one frame back ([Main.qml:4265]) | `GLOBAL_PREVIOUS_FRAME` | **partial** | `src/panel-video/src/commands.rs:106`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Go to next frame | Right | Goes one frame forward ([Main.qml:4271]) | `GLOBAL_NEXT_FRAME` | **partial** | `src/panel-video/src/commands.rs:96`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Go to previous keyframe |  | `root.video.previousKeyframe()` ([Main.qml:4277]) | `GLOBAL_GO_TO_PREVIOUS_KEYFRAME` | **unwired** | no `register_handler` | Disabled |
| Go to next keyframe |  | `root.video.nextKeyframe()` ([Main.qml:4282]) | `GLOBAL_GO_TO_NEXT_KEYFRAME` | **unwired** | no `register_handler` | Disabled |
| Go to start time of line |  | Moves video to start time ([Main.qml:4287]) | `GLOBAL_SET_VIDEO_AT_START_TIME` | **unwired** | no `register_handler` | Disabled |
| Go to end time of line |  | Moves video to end time ([Main.qml:4293]) | `GLOBAL_SET_VIDEO_AT_END_TIME` | **unwired** | no `register_handler` | Disabled |
| Previous subtitle boundary | Ctrl-Shift-Left | Moves the video to the previous start or end of a line ([Main.qml:4299]) | `GLOBAL_PREVIOUS_SUBTITLE_BOUNDARY` | **unwired** | no `register_handler` | Disabled |
| Next subtitle boundary | Ctrl-Shift-Right | Moves the video to the next start or end of a line ([Main.qml:4306]) | `GLOBAL_NEXT_SUBTITLE_BOUNDARY` | **unwired** | no `register_handler` | Disabled |
| Jump to | Ctrl-G | Types a time or a frame to show ([Main.qml:4313]) | `GLOBAL_JUMP_TO` | **partial** | `src/panel-video/src/commands.rs:175`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Set start time from video | Ctrl-Left | Sets the selected lines’ start to the video frame’s time ([Main.qml:4321]) | `GLOBAL_SET_START_TIME` | **unwired** | no `register_handler` | Disabled |
| Set end time from video | Ctrl-Right | Sets the selected lines’ end to the video frame’s time ([Main.qml:4328]) | `GLOBAL_SET_END_TIME` | **unwired** | no `register_handler` | Disabled |
| Shift by frames to video ▸ |  |  ([Main.qml:4335]) | submenu `video-shift-by-frames-to-video` | **present** | submenu |  |
| Shift by frames to video ▸ Selected lines, start at video |  | Shifts the selected lines by whole frames so the active line starts on the video frame ([Main.qml:4340]) | `GLOBAL_SHIFT_FRAMES_TO_VIDEO_START` | **unwired** | no `register_handler` | Disabled |
| Shift by frames to video ▸ Selected lines, end at video |  | Shifts the selected lines by whole frames so the active line ends on the video frame ([Main.qml:4347]) | `GLOBAL_SHIFT_FRAMES_TO_VIDEO_END` | **unwired** | no `register_handler` | Disabled |
| Shift by frames to video ▸ Following lines, start at video |  | Shifts the active line and every line after it by whole frames so the active line starts on the video frame ([Main.qml:4354]) | `GLOBAL_SHIFT_FOLLOWING_FRAMES_TO_VIDEO_START` | **unwired** | no `register_handler` | Disabled |
| Shift by frames to video ▸ Following lines, end at video |  | Shifts the active line and every line after it by whole frames so the active line ends on the video frame ([Main.qml:4361]) | `GLOBAL_SHIFT_FOLLOWING_FRAMES_TO_VIDEO_END` | **unwired** | no `register_handler` | Disabled |
| Centre times within frames |  | Moves the selected lines’ start and end times to the middle of their frames, so a later shift by time keeps them on whole frames ([Main.qml:4369]) | `GLOBAL_CENTER_TIMES_IN_FRAMES` | **unwired** | no `register_handler` | Disabled |
| Align to video… |  | Times the active line to the frames around the video’s frame where a picked point keeps its colour ([Main.qml:4377]) | `GLOBAL_ALIGN_TO_VIDEO` | **unwired** | no `register_handler` | Disabled |
| Track colour… |  | Follows a picked point’s colour across the selected lines’ frames and writes it as colour or alpha tags ([Main.qml:4384]) | `GLOBAL_TRACK_COLOUR` | **unwired** | no `register_handler` | Disabled |
| Find fade… |  | Finds where the active line’s sign fades in and out at a picked point and writes %1 ([Main.qml:4391]) | `GLOBAL_FIND_FADE` | **unwired** | no `register_handler` | Disabled |
| Tracking ▸ |  |  ([Main.qml:4398]) | submenu `video-tracking` | **present** | submenu |  |
| Tracking ▸ Apply motion data… |  | Applies After Effects motion data from Mocha or Blender to the selected lines, one line a frame ([Main.qml:4403]) | `GLOBAL_APPLY_MOTION_DATA` | **unwired** | no `register_handler` | Disabled |
| Tracking ▸ Apply Power-Pin data… |  | Applies Power-Pin tracking data to the selected lines, one line a frame ([Main.qml:4411]) | `GLOBAL_PERSPECTIVE_TRACKING` | **unwired** | no `register_handler` | Disabled |
| Tracking ▸ Copy motion data from lines |  | Copies the selected frame-by-frame lines’ position, scale and rotation as motion data ([Main.qml:4420]) | `GLOBAL_COPY_MOTION_DATA` | **unwired** | no `register_handler` | Disabled |
| Tracking ▸ Copy Power-Pin data from lines |  | Copies the selected lines’ perspective planes as Power-Pin data, one quad a frame ([Main.qml:4428]) | `GLOBAL_COPY_POWER_PIN_TRACK` | **unwired** | no `register_handler` | Disabled |
| Tracking ▸ Extend tracked lines… |  | Fits the selected frame-by-frame lines’ motion and carries it on for more frames ([Main.qml:4437]) | `GLOBAL_EXTEND_TRACKED_LINES` | **unwired** | no `register_handler` | Disabled |
| Tracking ▸ Extrapolate %1 to the line |  | Carries each selected line’s timed %1 on at the same speed from its start to its end ([Main.qml:4445]) | `GLOBAL_EXTRAPOLATE_MOVE` | **unwired** | no `register_handler` | Disabled |
| Tracking ▸ Revert motion data |  | Puts the tracked lines of the selection back as the lines they were made from ([Main.qml:4453]) | `GLOBAL_REVERT_MOTION_DATA` | **unwired** | no `register_handler` | Disabled |
| Full screen |  | `root.videoFullscreen.toggle(0)` ([Main.qml:4462]) | `VIDEO_FULL_SCREEN` | **partial** | `src/panel-video/src/commands.rs:133`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Change aspect ratio… |  | `root.lazy(aspectRatioDialogLoader).openWindow(null)` ([Main.qml:4477]) | `VIDEO_ASPECT_RATIO` | **partial** | `src/panel-video/src/commands.rs:146`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Audio track ▸ |  |  ([Main.qml:4485]) | submenu `video-audio-track` | **present** | submenu |  |
| Audio track ▸ (one row per menu.rows) |  | `menu.video.selectStream(index) menu.rows = menu.video.streams()` ([VideoStreamsMenu.qml:16]) |  | **missing** | no Rust row |  |
| Chapters ▸ |  |  ([Main.qml:4489]) | submenu `video-chapters` | **present** | submenu |  |
| Chapters ▸ (one row per menu.rows) |  | `menu.video.seekChapter(index)` ([VideoChaptersMenu.qml:16]) |  | **missing** | no Rust row |  |
| Zoom video |  | `root.videoView.toggle…` ([Main.qml:4493]) | `GLOBAL_VIDEO_ZOOM` | **unwired** | no `register_handler` | Disabled |
| Reset zoom and pan |  | `root.videoView.resetZoom()` ([Main.qml:4500]) | `GLOBAL_RESET_VIDEO_ZOOM` | **working** | resets zoom and pan; Disabled until the video is zoomed or panned, like Qt (`src/panel-video/src/commands.rs:158`) | Disabled |
| Zoom level ▸ |  |  ([Main.qml:4506]) | submenu `video-zoom-level` | **present** | submenu |  |
| Zoom level ▸ Fit to panel |  | `root.videoView.…` ([Main.qml:4510]) | `GLOBAL_VIDEO_ZOOM_FIT` | **partial** | `src/panel-video/src/commands.rs:241`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Zoom level ▸ Zoom 50 % |  | `if (!root.hotkeyGesture("GL…` ([Main.qml:4516]) | `GLOBAL_VIDEO_ZOOM_50` | **partial** | `src/panel-video/src/commands.rs:241`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Zoom level ▸ Zoom 100 % |  | `if (!root.hotkeyGesture("…` ([Main.qml:4522]) | `GLOBAL_VIDEO_ZOOM_100` | **partial** | `src/panel-video/src/commands.rs:241`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Zoom level ▸ Zoom 200 % |  | `if (!root.hotkeyGesture("…` ([Main.qml:4528]) | `GLOBAL_VIDEO_ZOOM_200` | **partial** | `src/panel-video/src/commands.rs:241`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Zoom level ▸ 1:1 device pixels |  | `root.videoView.zoomToDevicePixels()` ([Main.qml:4534]) | `GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS` | **partial** | `src/panel-video/src/commands.rs:258`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Zoom level ▸ Zoom in | Ctrl-Num + | `root.videoView.zoomStep(1)` ([Main.qml:4541]) | `GLOBAL_VIDEO_ZOOM_IN` | **partial** | `src/panel-video/src/commands.rs:269`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Zoom level ▸ Zoom out | Ctrl-Num - | `root.videoView.zoomStep(-1)` ([Main.qml:4547]) | `GLOBAL_VIDEO_ZOOM_OUT` | **partial** | `src/panel-video/src/commands.rs:279`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Render cost |  | `root.videoV…` ([Main.qml:4554]) | `GLOBAL_VIDEO_RENDER_COST` | **partial** | `src/panel-video/src/commands.rs:185`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video details |  | `root.openVideoDetails()` ([Main.qml:4560]) | `GLOBAL_VIDEO_DETAILS` | **unwired** | no `register_handler` | Disabled |

### Audio

Qt: `Main.qml:4568`. Rust: `src/shell/src/menu_data.rs:447` (`audio`)

| Qt row | Shortcut | What Qt does | Rust command | Status | Evidence | Runtime |
|---|---|---|---|---|---|---|
| Open audio… |  | Opens an audio file ([Main.qml:4574]) | `GLOBAL_OPEN_AUDIO` | **unwired** | no `register_handler` | Disabled |
| Recently opened audio ▸ |  | Lists the audio files opened lately ([Main.qml:4581]) | submenu `audio-recently-opened-audio` | **present** | submenu |  |
| Recently opened audio ▸ (one row per recentMenu.rows) |  | `recentMenu.chosen(modelData.path)` ([RecentFilesMenu.qml:15]) |  | **missing** | no Rust row |  |
| Open audio from video |  | Opens audio from video ([Main.qml:4590]) | `GLOBAL_AUDIO_FROM_VIDEO` | **unwired** | no `register_handler` | Disabled |
| Reload audio |  | `root.audio.reloadAudio()` ([Main.qml:4597]) | `GLOBAL_RELOAD_AUDIO` | **unwired** | no `register_handler` | Disabled |
| Close audio |  | Closes the audio ([Main.qml:4603]) | `GLOBAL_CLOSE_AUDIO` | **unwired** | no `register_handler` | Disabled |
| Save audio of selected lines… |  | Saves the audio from the first selected line’s start to the last one’s end as a WAV file ([Main.qml:4610]) | `GLOBAL_SAVE_SELECTED_AUDIO` | **unwired** | no `register_handler` | Disabled |
| Set audio position to video time |  | `root.app.setAudioFromVideo(false)` ([Main.qml:4618]) | `GLOBAL_SET_AUDIO_FROM_VIDEO` | **unwired** | no `register_handler` | Disabled |
| Set audio mark to video time |  | `root.app.setAudioFromVideo(true)` ([Main.qml:4624]) | `GLOBAL_SET_AUDIO_MARK_FROM_VIDEO` | **unwired** | no `register_handler` | Disabled |
| Apply the audio selection and end the previous line there |  | Gives the active line the audio selection and ends the line before it where the selection starts ([Main.qml:4630]) | `GLOBAL_JOIN_PREVIOUS_AUDIO_SELECTION` | **unwired** | no `register_handler` | Disabled |

### Automation

Qt: `Main.qml:4639`. Rust: `src/shell/src/menu_data.rs:482` (`automation`)

| Qt row | Shortcut | What Qt does | Rust command | Status | Evidence | Runtime |
|---|---|---|---|---|---|---|
| Load script… |  | Loads an Automation script from a file ([Main.qml:4646]) | `GLOBAL_AUTOMATION_LOAD_SCRIPT` | **unwired** | no `register_handler` | Disabled |
| Refresh autoload scripts |  | Loads the autoload folder’s scripts again ([Main.qml:4653]) | `GLOBAL_AUTOMATION_RELOAD_AUTOLOAD` | **unwired** | no `register_handler` | Disabled |
| Run the last loaded script |  | `root.automation.runLastLoadedScript()` ([Main.qml:4661]) | `GLOBAL_AUTOMATION_LOAD_LAST_SCRIPT` | **unwired** | no `register_handler` | Disabled |
| Run the last macro again |  | Runs the last macro again, showing its dialogs ([Main.qml:4667]) | `GLOBAL_AUTOMATION_RERUN_LAST_MACRO` | **unwired** | no `register_handler` | Disabled |
| Repeat last run |  | Runs the last macro again with the same answers, without its dialogs when they are unchanged ([Main.qml:4674]) | `GLOBAL_AUTOMATION_REPEAT_LAST_RUN` | **unwired** | no `register_handler` | Disabled |
| Cancel macro |  | `root.automation.cancelRun()` ([Main.qml:4682]) |  | **label-only** | `MenuItem::label_only` |  |
| Show panel |  | `root.showPanel(automationDock)` ([Main.qml:4694]) |  | **label-only** | `MenuItem::label_only` |  |
| Plugins |  | Installs, turns on and off, and uninstalls plugins ([Main.qml:4702]) | `GLOBAL_PLUGINS` | **unwired** | no `register_handler` | Disabled |
| (PluginMenuEntries entries) |  |  ([Main.qml:4710]) |  | **missing** | no Rust row |  |
| (MacroMenuEntries entries) |  |  ([Main.qml:4725]) |  | **missing** | no Rust row |  |
| (MacroMenuEntries entries) |  |  ([Main.qml:4751]) |  | **missing** | no Rust row |  |

### View

Qt: `Main.qml:4770`. Rust: `src/shell/src/menu_data.rs:512` (`view`)

| Qt row | Shortcut | What Qt does | Rust command | Status | Evidence | Runtime |
|---|---|---|---|---|---|---|
| Command palette… | Ctrl-Shift-P | Finds and runs any command by its name ([Main.qml:4776]) | `GLOBAL_COMMAND_PALETTE` | **unwired** | no `register_handler` | Disabled |
| Layout ▸ |  | Switches, saves and locks the window’s layout ([Main.qml:4784]) | submenu `view-layout` | **present** | submenu |  |
| Layout ▸ (one row per layoutMenu.presets) — HikariSub.Workspace |  | `layoutMenu.presetChosen(model…` ([LayoutMenu.qml:33]) |  | **missing** | no Rust row |  |
| Layout ▸ (one row per layoutMenu.layouts.savedLayouts) |  | `layoutMenu.savedLayoutChosen(modelData.name)` ([LayoutMenu.qml:52]) |  | **missing** | no Rust row |  |
| Layout ▸ Save layout as… |  | `layoutMenu.saveRequested()` ([LayoutMenu.qml:76]) |  | **label-only** | `MenuItem::label_only` |  |
| Layout ▸ Reset this layout |  | `layoutMenu.resetRequested()` ([LayoutMenu.qml:82]) |  | **label-only** | `MenuItem::label_only` |  |
| Layout ▸ Restore the previous layout |  | `layoutMenu.layouts.restoreBackup()` ([LayoutMenu.qml:89]) |  | **label-only** | `MenuItem::label_only` |  |
| Layout ▸ Manage layouts |  | `layoutMenu.manageRequested()` ([LayoutMenu.qml:97]) |  | **label-only** | `MenuItem::label_only` |  |
| Layout ▸ Lock layout |  |  ([LayoutMenu.qml:108]) | `GLOBAL_TOGGLE_LOCK_LAYOUT` | **unwired** | no `register_handler` | Disabled |
| Left side bar | Ctrl-Alt-B | Shows or hides the side bar on the window’s left ([Main.qml:4801]) | `GLOBAL_TOGGLE_LEFT_SIDE_BAR` | **unwired** | no `register_handler` | Disabled |
| Right side bar |  | Shows or hides the side bar on the window’s right ([Main.qml:4808]) | `GLOBAL_TOGGLE_RIGHT_SIDE_BAR` | **unwired** | no `register_handler` | Disabled |
| Swap side bars |  | Swaps the panels of the left and right side bars ([Main.qml:4815]) | `GLOBAL_SWAP_SIDE_BARS` | **unwired** | no `register_handler` | Disabled |
| Reset side bars |  | Puts the side bars back as they started ([Main.qml:4822]) |  | **label-only** | `MenuItem::label_only` |  |
| Panels ▸ |  | Shows, floats or closes each panel ([Main.qml:4832]) | submenu `view-panels` | **present** | submenu |  |
| Panels ▸ Video ▸ |  |  ([Main.qml:4840]) | submenu `view-panels-video` | **present** | submenu |  |
| Panels ▸ Video ▸ Show |  | `root.showPanel(videoDock)` ([Main.qml:5114]) |  | **label-only** | `MenuItem::label_only` |  |
| Panels ▸ Video ▸ Float |  | `root.setPanelFloating(videoDock)` ([Main.qml:5114]) |  | **label-only** | `MenuItem::label_only` |  |
| Panels ▸ Video ▸ Close |  | `root.closePanel(videoDock)` ([Main.qml:5114]) |  | **label-only** | `MenuItem::label_only` |  |
| Panels ▸ Audio ▸ |  |  ([Main.qml:4840]) | submenu `view-panels-audio` | **present** | submenu |  |
| Panels ▸ Audio ▸ Show |  | `root.showPanel(audioDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Audio ▸ Float |  | `root.setPanelFloating(audioDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Audio ▸ Close |  | `root.closePanel(audioDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Grid ▸ |  |  ([Main.qml:4840]) | submenu `view-panels-grid` | **present** | submenu |  |
| Panels ▸ Grid ▸ Show |  | `root.showPanel(gridDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Grid ▸ Float |  | `root.setPanelFloating(gridDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Grid ▸ Close |  | `root.closePanel(gridDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Line editor ▸ |  |  ([Main.qml:4840]) | submenu `view-panels-line-editor` | **present** | submenu |  |
| Panels ▸ Line editor ▸ Show |  | `root.showPanel(editorDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Line editor ▸ Float |  | `root.setPanelFloating(editorDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Line editor ▸ Close |  | `root.closePanel(editorDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Original text ▸ |  |  ([Main.qml:4840]) | submenu `view-panels-original-text` | **present** | submenu |  |
| Panels ▸ Original text ▸ Show |  | `root.showPanel(originalDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Original text ▸ Float |  | `root.setPanelFloating(originalDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Original text ▸ Close |  | `root.closePanel(originalDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Reference ▸ |  |  ([Main.qml:4840]) | submenu `view-panels-reference` | **present** | submenu |  |
| Panels ▸ Reference ▸ Show |  | `root.showPanel(referenceDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Reference ▸ Float |  | `root.setPanelFloating(referenceDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Reference ▸ Close |  | `root.closePanel(referenceDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Shift times ▸ |  |  ([Main.qml:4851]) | submenu `view-panels-shift-times` | **present** | submenu |  |
| Panels ▸ Shift times ▸ Show |  | `root.showPanel(timingDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Shift times ▸ Float |  | `root.setPanelFloating(timingDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Shift times ▸ Close |  | `root.closePanel(timingDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Timing postprocessor ▸ |  |  ([Main.qml:4851]) | submenu `view-panels-timing-postprocessor` | **present** | submenu |  |
| Panels ▸ Timing postprocessor ▸ Show |  | `root.showPanel(postprocessorDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Timing postprocessor ▸ Float |  | `root.setPanelFloating(postprocessorDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Timing postprocessor ▸ Close |  | `root.closePanel(postprocessorDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ History ▸ |  |  ([Main.qml:4851]) | submenu `view-panels-history` | **present** | submenu |  |
| Panels ▸ History ▸ Show |  | `root.showPanel(historyDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ History ▸ Float |  | `root.setPanelFloating(historyDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ History ▸ Close |  | `root.closePanel(historyDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Find ▸ |  |  ([Main.qml:4851]) | submenu `view-panels-find` | **present** | submenu |  |
| Panels ▸ Find ▸ Show |  | `root.showPanel(searchDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Find ▸ Float |  | `root.setPanelFloating(searchDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Find ▸ Close |  | `root.closePanel(searchDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Spellchecker ▸ |  |  ([Main.qml:4851]) | submenu `view-panels-spellchecker` | **present** | submenu |  |
| Panels ▸ Spellchecker ▸ Show |  | `root.showPanel(spellDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Spellchecker ▸ Float |  | `root.setPanelFloating(spellDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Spellchecker ▸ Close |  | `root.closePanel(spellDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Styles ▸ |  |  ([Main.qml:4851]) | submenu `view-panels-styles` | **present** | submenu |  |
| Panels ▸ Styles ▸ Show |  | `root.showPanel(stylesDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Styles ▸ Float |  | `root.setPanelFloating(stylesDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Styles ▸ Close |  | `root.closePanel(stylesDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Problems ▸ |  |  ([Main.qml:4851]) | submenu `view-panels-problems` | **present** | submenu |  |
| Panels ▸ Problems ▸ Show |  | `root.showPanel(qcNotesDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Problems ▸ Float |  | `root.setPanelFloating(qcNotesDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Problems ▸ Close |  | `root.closePanel(qcNotesDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Template editor ▸ |  |  ([Main.qml:4851]) | submenu `view-panels-template-editor` | **present** | submenu |  |
| Panels ▸ Template editor ▸ Show |  | `root.showPanel(templateDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Template editor ▸ Float |  | `root.setPanelFloating(templateDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Template editor ▸ Close |  | `root.closePanel(templateDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Automation ▸ |  |  ([Main.qml:4851]) | submenu `view-panels-automation` | **present** | submenu |  |
| Panels ▸ Automation ▸ Show |  | `root.showPanel(automationDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Automation ▸ Float |  | `root.setPanelFloating(automationDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Automation ▸ Close |  | `root.closePanel(automationDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Explorer ▸ |  |  ([Main.qml:4851]) | submenu `view-panels-explorer` | **present** | submenu |  |
| Panels ▸ Explorer ▸ Show |  | `root.showPanel(explorerDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Explorer ▸ Float |  | `root.setPanelFloating(explorerDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Explorer ▸ Close |  | `root.closePanel(explorerDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Log ▸ |  |  ([Main.qml:4851]) | submenu `view-panels-log` | **present** | submenu |  |
| Panels ▸ Log ▸ Show |  | `root.showPanel(logDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Log ▸ Float |  | `root.setPanelFloating(logDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Log ▸ Close |  | `root.closePanel(logDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Review ▸ |  |  ([Main.qml:4862]) |  | **missing** | no Rust row |  |
| Panels ▸ Review ▸ Show |  | `root.showPanel(reviewDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Review ▸ Float |  | `root.setPanelFloating(reviewDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Review ▸ Close |  | `root.closePanel(reviewDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Agent ▸ |  |  ([Main.qml:4862]) | submenu `view-panels-agent` | **present** | submenu |  |
| Panels ▸ Agent ▸ Show |  | `root.showPanel(agentDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Agent ▸ Float |  | `root.setPanelFloating(agentDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Agent ▸ Close |  | `root.closePanel(agentDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Graph ▸ |  |  ([Main.qml:4873]) | submenu `view-panels-graph` | **present** | submenu |  |
| Panels ▸ Graph ▸ Show |  | `root.showPanel(nodeGraphDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Graph ▸ Float |  | `root.setPanelFloating(nodeGraphDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Graph ▸ Close |  | `root.closePanel(nodeGraphDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Node ▸ |  |  ([Main.qml:4873]) | submenu `view-panels-node` | **present** | submenu |  |
| Panels ▸ Node ▸ Show |  | `root.showPanel(nodeInspectorDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Node ▸ Float |  | `root.setPanelFloating(nodeInspectorDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Node ▸ Close |  | `root.closePanel(nodeInspectorDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Source lines ▸ |  |  ([Main.qml:4873]) | submenu `view-panels-source-lines` | **present** | submenu |  |
| Panels ▸ Source lines ▸ Show |  | `root.showPanel(nodeSourcesDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Source lines ▸ Float |  | `root.setPanelFloating(nodeSourcesDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ Source lines ▸ Close |  | `root.closePanel(nodeSourcesDock)` ([Main.qml:5114]) |  | **missing** | no Rust row |  |
| Panels ▸ (one submenu per root.pluginPanelRows) |  |  ([Main.qml:4884]) |  | **missing** | no Rust row |  |
| Panels ▸ (one submenu per root.pluginPanelRows) ▸ Show |  | `root.showPluginPanel(pluginPanelMenu.modelData.dock)` ([Main.qml:4893]) |  | **missing** | no Rust row |  |
| Panels ▸ (one submenu per root.pluginPanelRows) ▸ Dock |  | `root.setPanelFloating(pluginPanelMenu.dock, !root.panelFloating(pluginPanelMenu.dock))` ([Main.qml:4901]) |  | **missing** | no Rust row |  |
| Panels ▸ (one submenu per root.pluginPanelRows) ▸ Close |  | `root.closePanel(pluginPanelMenu.dock)` ([Main.qml:4910]) |  | **missing** | no Rust row |  |
| Panels ▸ (one submenu per root.pluginPanelRows) ▸ Remove from the layout |  | `root.forgetPluginDock(pluginPanelMenu.dock)` ([Main.qml:4918]) |  | **missing** | no Rust row |  |
| Move panel… |  | Moves the focused panel to another place in the window ([Main.qml:4933]) |  | **label-only** | `MenuItem::label_only` |  |
| Explorer |  | Files in the project folder ([Main.qml:4942]) | `GLOBAL_SHOW_EXPLORER` | **unwired** | no `register_handler` | Disabled |
| Log |  | Shows or hides the Log ([Main.qml:4951]) |  | **label-only** | `MenuItem::label_only` |  |
| Node effects | Ctrl-Shift-E | Edits this file’s node effects on a canvas, with a preview on the video ([Main.qml:4972]) | `GLOBAL_NODE_EFFECTS` | **unwired** | no `register_handler` | Disabled |
| Full screen typesetting |  | Opens the video full screen with the visual tools, the active line and its tools beside it ([Main.qml:4980]) | `GLOBAL_FULL_SCREEN_TYPESETTING` | **unwired** | no `register_handler` | Disabled |
| Tags in the Grid ▸ |  | Shows, replaces or hides tags in the Grid ([Main.qml:4990]) | submenu `view-tags-in-the-grid` | **present** | submenu |  |
| Tags in the Grid ▸ Show |  | Shows tags in the Grid as they are ([Main.qml:5004]) | `GLOBAL_GRID_TAGS_SHOW` | **unwired** | no `register_handler` | Disabled |
| Tags in the Grid ▸ Replace with symbol |  | Shows each tag block in the Grid as the symbol set in Settings › Grid ([Main.qml:5011]) | `GLOBAL_GRID_TAGS_REPLACE` | **unwired** | no `register_handler` | Disabled |
| Tags in the Grid ▸ Hide |  | Hides tags in the Grid ([Main.qml:5018]) | `GLOBAL_GRID_TAGS_HIDE` | **unwired** | no `register_handler` | Disabled |
| Mark lines on the current frame |  | Tints the lines in the Grid that show on the current video frame ([Main.qml:5026]) | `GLOBAL_GRID_MARK_CURRENT_FRAME` | **unwired** | no `register_handler` | Disabled |
| Hide tags in the line editor |  | Shows or hides tags in the line editor ([Main.qml:5033]) | `GLOBAL_EDITOR_HIDE_TAGS` | **working** | `src/editor/src/commands.rs:39` | ok, 0.10% changed |

Rust-only rows (no qt-final counterpart at that place):

- Editing — label-only (`menu_data.rs:522`)
- Timing — label-only (`menu_data.rs:523`)
- Translation — label-only (`menu_data.rs:524`)
- Typesetting — label-only (`menu_data.rs:525`)
- Karaoke — label-only (`menu_data.rs:526`)

### Help

Qt: `Main.qml:5042`. Rust: `src/shell/src/menu_data.rs:662` (`help`)

| Qt row | Shortcut | What Qt does | Rust command | Status | Evidence | Runtime |
|---|---|---|---|---|---|---|
| Getting started |  | Walks through the settings most people change first ([Main.qml:5046]) | `GLOBAL_GETTING_STARTED` | **unwired** | no `register_handler` | Disabled |
| User guide | F1 | Opens the user guide in the default browser ([Main.qml:5053]) | `GLOBAL_HELP` | **unwired** | no `register_handler` | Disabled |
| What’s new |  | Shows the release notes of the versions since the one you used before ([Main.qml:5060]) |  | **label-only** | `MenuItem::label_only` |  |
| Report an issue… |  | Opens a form for a bug, feature request or question on GitHub ([Main.qml:5067]) | `GLOBAL_ANSI` | **unwired** | no `register_handler` | Disabled |
| Open user folder |  | Opens the folder that holds your settings, scripts, dictionaries and presets ([Main.qml:5074]) |  | **label-only** | `MenuItem::label_only` |  |
| Check for updates |  | Checks whether a newer version is available ([Main.qml:5083]) | `GLOBAL_CHECK_FOR_UPDATES` | **unwired** | no `register_handler` | Disabled |
| About |  | Shows program info ([Main.qml:5091]) | `GLOBAL_ABOUT` | **unwired** | no `register_handler` | Disabled |
| Credits |  | Shows credits ([Main.qml:5098]) | `GLOBAL_HELPERS` | **unwired** | no `register_handler` | Disabled |

## Default shortcuts

Totals: working 21, partial 24, stub 4, unwired 110, label-only 0, missing 0 (of 159).

Every row of qt-final `kMainDefaults` and `kAudioDefaults` (`src/application/hotkeys.cpp`) against Rust `MAIN_DEFAULTS`/`AUDIO_DEFAULTS` (`src/hotkeys/src/data.rs`). A shortcut only works when its command has a handler; the keymap resolves keys per panel scope and dispatches through `CommandRegistry`.

| Scope | Shortcut | Qt action | Command | Rust default | In menu | Status | Evidence | Runtime |
|---|---|---|---|---|---|---|---|---|
| Global | `Alt-F4` | Close window | `GLOBAL_CLOSE_WINDOW` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `Ctrl-T` | Open new tab | `GLOBAL_ADD_PAGE` | same |  | **unwired** | no `register_handler` | Disabled |
| Global | `Ctrl-W` | Close tab | `GLOBAL_CLOSE_PAGE` | same | yes | **unwired** | no handler; Rust registers the close under `GLOBAL_CLOSE_TAB` (`src/app/src/document_commands.rs:408`), an id no menu row or default shortcut uses | Disabled |
| Global | `Ctrl-I` | Shift times… | `GLOBAL_SHOW_SHIFT_TIMES` | same | yes | **stub** | returns `{panel: shift_times}` (`src/tools-ui/src/lib.rs:617`); nothing opens | ok-no-visible-change |
| Global | `Ctrl-M` | Style manager | `GLOBAL_OPEN_STYLE_MANAGER` | same | yes | **stub** | returns `{panel: style_manager}` (`src/tools-ui/src/lib.rs:617`); nothing opens | ok-no-visible-change |
| Global | `Ctrl-Shift-O` | Open video… | `GLOBAL_OPEN_VIDEO` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `Ctrl-P` | Quick Open… | `GLOBAL_QUICK_OPEN` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `Ctrl-Shift-P` | Command palette… | `GLOBAL_COMMAND_PALETTE` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `Alt-Enter` | Quick fix | `GLOBAL_QUICK_FIX` | same |  | **unwired** | no `register_handler` | Disabled |
| Global | `Ctrl-F` | Find… | `GLOBAL_SEARCH` | same | yes | **stub** | handler only returns `{panel: find}` (`src/tools-ui/src/lib.rs:617`); nothing opens | ok-no-visible-change |
| Global | `Ctrl-H` | Replace… | `GLOBAL_FIND_REPLACE` | same | yes | **stub** | no args (menu, shortcut) returns `{panel: find}` (`src/tools-ui/src/lib.rs:289`); only scripted args replace | ok-no-visible-change |
| Global | `Ctrl-Z` | Undo | `GLOBAL_UNDO` | same | yes | **working** | `undo_or_redo` on the active session (`src/app/src/document_commands.rs:201`) | ok-no-visible-change |
| Global | `Ctrl-Y` | Redo | `GLOBAL_REDO` | same | yes | **working** | `undo_or_redo` on the active session (`src/app/src/document_commands.rs:201`) | ok-no-visible-change |
| Global | `Ctrl-Shift-H` | History | `GLOBAL_HISTORY` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `Ctrl-O` | Open subtitles… | `GLOBAL_OPEN_SUBS` | same | yes | **working** | no args opens the file picker, then a background open (`src/app/src/background_open.rs:299`); no picker appeared on Xvfb without a portal, so check this on a desktop | ok-no-visible-change |
| Global | `Ctrl-S` | Save | `GLOBAL_SAVE_SUBS` | same | yes | **partial** | writes to the existing path (`src/app/src/document_commands.rs:115`); no Save-as fallback for untitled, no encoding/format prompts | ok-no-visible-change |
| Global | `Ctrl-Shift-S` | Save as… | `GLOBAL_SAVE_SUBS_AS` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `Alt-Delete` | Delete text | `GLOBAL_REMOVE_TEXT` | same |  | **unwired** | no `register_handler` | Disabled |
| Global | `Shift-Delete` | Delete line | `GLOBAL_REMOVE_LINES` | same |  | **unwired** | no `register_handler` | Disabled |
| Global | `Ctrl-Left` | Set start time from video | `GLOBAL_SET_START_TIME` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `Ctrl-Right` | Set end time from video | `GLOBAL_SET_END_TIME` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `Ctrl-G` | Jump to | `GLOBAL_JUMP_TO` | same | yes | **partial** | `src/panel-video/src/commands.rs:175`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Global | `Ctrl-Num +` | Zoom in | `GLOBAL_VIDEO_ZOOM_IN` | same | yes | **partial** | `src/panel-video/src/commands.rs:269`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Global | `Ctrl-Num -` | Zoom out | `GLOBAL_VIDEO_ZOOM_OUT` | same | yes | **partial** | `src/panel-video/src/commands.rs:279`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Global | `Ctrl-Shift-Right` | Next subtitle boundary | `GLOBAL_NEXT_SUBTITLE_BOUNDARY` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `Ctrl-Shift-Left` | Previous subtitle boundary | `GLOBAL_PREVIOUS_SUBTITLE_BOUNDARY` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `Alt-Space` | Play or pause | `GLOBAL_PLAY_PAUSE` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `Left` | Go to previous frame | `GLOBAL_PREVIOUS_FRAME` | same | yes | **partial** | `src/panel-video/src/commands.rs:106`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Global | `Right` | Go to next frame | `GLOBAL_NEXT_FRAME` | same | yes | **partial** | `src/panel-video/src/commands.rs:96`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Global | `Ctrl-Up` | Previous line | `GLOBAL_PREVIOUS_LINE` | same |  | **unwired** | no `register_handler` | Disabled |
| Global | `Ctrl-Down` | Next line | `GLOBAL_NEXT_LINE` | same |  | **unwired** | no `register_handler` | Disabled |
| Global | `F3` | Find next | `GLOBAL_FIND_NEXT` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `Shift-F3` | Find previous | `GLOBAL_FIND_PREVIOUS` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `F4` | Merge with previous line | `GLOBAL_JOIN_WITH_PREVIOUS` | same |  | **unwired** | no `register_handler` | Disabled |
| Global | `F5` | Merge with next line | `GLOBAL_JOIN_WITH_NEXT` | same |  | **unwired** | no `register_handler` | Disabled |
| Global | `Shift-Left` | Change start time to nearest keyframe | `GLOBAL_SNAP_WITH_START` | same |  | **unwired** | no `register_handler` | Disabled |
| Global | `Shift-Right` | Change end time to nearest keyframe | `GLOBAL_SNAP_WITH_END` | same |  | **unwired** | no `register_handler` | Disabled |
| Global | `Ctrl-PgDn` | Next tab | `GLOBAL_NEXT_TAB` | same |  | **working** | `switch_tab(1)` (`src/app/src/document_commands.rs:404`) | ok-no-visible-change |
| Global | `Ctrl-PgUp` | Previous tab | `GLOBAL_PREVIOUS_TAB` | same |  | **working** | `switch_tab(-1)` (`src/app/src/document_commands.rs:405`) | ok-no-visible-change |
| Global | `F2` | Select line at current video position | `GLOBAL_SELECT_FROM_VIDEO` | same |  | **unwired** | no `register_handler` | Disabled |
| Global | `Ctrl-Shift-Space` | Insert hard space | `GLOBAL_INSERT_HARD_SPACE` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `Ctrl-Shift-Enter` | Keep AI change | `GLOBAL_KEEP_AI_CHANGE` | same |  | **unwired** | Hidden (AI off) and no `register_handler` | Hidden |
| Global | `Ctrl-Shift-Backspace` | Undo AI change | `GLOBAL_UNDO_AI_CHANGE` | same |  | **unwired** | Hidden (AI off) and no `register_handler` | Hidden |
| Global | `Ctrl-Alt-Down` | Next AI change | `GLOBAL_NEXT_AI_CHANGE` | same |  | **unwired** | Hidden (AI off) and no `register_handler` | Hidden |
| Global | `Ctrl-Alt-Up` | Previous AI change | `GLOBAL_PREVIOUS_AI_CHANGE` | same |  | **unwired** | Hidden (AI off) and no `register_handler` | Hidden |
| Global | `Ctrl-Alt-B` | Toggle left side bar | `GLOBAL_TOGGLE_LEFT_SIDE_BAR` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `F1` | User guide | `GLOBAL_HELP` | same | yes | **unwired** | no `register_handler` | Disabled |
| Grid | `Ctrl-D` | Duplicate lines | `GRID_DUPLICATE_LINES` | same |  | **working** | `duplicate_lines` (`src/app/src/document_commands.rs:413`) | ok, 1.97% changed |
| Grid | `Ctrl-Shift-C` | Copy columns | `GRID_COPY_COLUMNS` | same |  | **unwired** | no `register_handler` | Disabled |
| Grid | `Ctrl-Shift-V` | Paste columns | `GRID_PASTE_COLUMNS` | same |  | **unwired** | no `register_handler` | Disabled |
| Grid | `Ctrl-Q` | Show subtitles preview | `GRID_SHOW_PREVIEW` | same |  | **unwired** | no `register_handler` | Disabled |
| Grid | `Alt-Up` | Move lines up | `GRID_MOVE_UP` | same |  | **unwired** | no `register_handler` | Disabled |
| Grid | `Alt-Down` | Move lines down | `GRID_MOVE_DOWN` | same |  | **unwired** | no `register_handler` | Disabled |
| Video | `Space` | Play or pause | `VIDEO_PLAY_PAUSE` | same |  | **partial** | `src/panel-video/src/commands.rs:79`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `L` | 5 seconds forward | `VIDEO_5_SECONDS_FORWARD` | same |  | **partial** | `src/panel-video/src/commands.rs:116`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `;` | 5 seconds backward | `VIDEO_5_SECONDS_BACKWARD` | same |  | **partial** | `src/panel-video/src/commands.rs:116`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `Up` | 1 minute forward | `VIDEO_MINUTE_FORWARD` | same |  | **partial** | `src/panel-video/src/commands.rs:116`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `Down` | 1 minute backward | `VIDEO_MINUTE_BACKWARD` | same |  | **partial** | `src/panel-video/src/commands.rs:116`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `.` | Next file | `VIDEO_NEXT_FILE` | same | yes | **unwired** | no `register_handler` | Disabled |
| Video | `,` | Previous file | `VIDEO_PREVIOUS_FILE` | same | yes | **unwired** | no `register_handler` | Disabled |
| Video | `Num .` | Volume up | `VIDEO_VOLUME_PLUS` | same |  | **unwired** | no `register_handler` | Disabled |
| Video | `Num 0` | Volume down | `VIDEO_VOLUME_MINUS` | same |  | **unwired** | no `register_handler` | Disabled |
| Video | `M` | Next chapter | `VIDEO_NEXT_CHAPTER` | same |  | **unwired** | no `register_handler` | Disabled |
| Video | `Tab` | Full screen bar: when the pointer moves / always / never | `VIDEO_FULLSCREEN_BAR` | same |  | **unwired** | no `register_handler` | Disabled |
| Video | `N` | Previous chapter | `VIDEO_PREVIOUS_CHAPTER` | same |  | **unwired** | no `register_handler` | Disabled |
| Video | `X` | Position pointer | `VIDEO_TOOL_CROSSHAIR` | same |  | **partial** | `src/visual-overlay/src/commands.rs:24`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `P` | Text positioning | `VIDEO_TOOL_POSITION` | same |  | **partial** | `src/visual-overlay/src/commands.rs:24`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `G` | Text moving | `VIDEO_TOOL_MOVE` | same |  | **partial** | `src/visual-overlay/src/commands.rs:24`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `S` | Text scaling | `VIDEO_TOOL_SCALE` | same |  | **partial** | `src/visual-overlay/src/commands.rs:24`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `R` | Text Z rotation | `VIDEO_TOOL_ROTATION_Z` | same |  | **partial** | `src/visual-overlay/src/commands.rs:24`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `T` | Text X / Y rotation | `VIDEO_TOOL_ROTATION_XY` | same |  | **partial** | `src/visual-overlay/src/commands.rs:24`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `C` | Rectangle clipping | `VIDEO_TOOL_RECTANGLE_CLIP` | same |  | **partial** | `src/visual-overlay/src/commands.rs:24`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `V` | Vector clipping | `VIDEO_TOOL_VECTOR_CLIP` | same |  | **partial** | `src/visual-overlay/src/commands.rs:24`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `D` | Vector drawing | `VIDEO_TOOL_DRAWING` | same |  | **partial** | `src/visual-overlay/src/commands.rs:24`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `A` | Position shifter | `VIDEO_TOOL_POSITION_SHIFTER` | same |  | **partial** | `src/visual-overlay/src/commands.rs:24`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `H` | Hydra | `VIDEO_TOOL_HYDRA` | same |  | **partial** | `src/visual-overlay/src/commands.rs:24`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `Q` | Perspective | `VIDEO_TOOL_PERSPECTIVE` | same |  | **partial** | `src/visual-overlay/src/commands.rs:24`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `W` | Gradient | `VIDEO_TOOL_GRADIENT` | same |  | **partial** | `src/visual-overlay/src/commands.rs:24`; drives the video panel, which the default layout lacks, and this build can't decode video, so nothing changes on screen | ok-no-visible-change |
| Video | `\\` | Compare with the source | `VIDEO_COMPARE_SOURCE` | same |  | **unwired** | no `register_handler` | Disabled |
| Editor | `Ctrl-B` | Add bold | `EDITBOX_INSERT_BOLD` | same |  | **working** | `src/editor/src/commands.rs:56` | ok, 0.19% changed |
| Editor | `Ctrl-I` | Add italic | `EDITBOX_INSERT_ITALIC` | same |  | **working** | `src/editor/src/commands.rs:59`; answers ok, no visible effect in the sweep's state | ok-no-visible-change |
| Editor | `Shift-Enter` | Add line wrap | `EDITBOX_SPLIT_LINE` | same |  | **unwired** | no `register_handler` | Disabled |
| Editor | `Ctrl-,` | Insert difference from the start | `EDITBOX_START_DIFFERENCE` | same |  | **unwired** | no `register_handler` | Disabled |
| Editor | `Ctrl-.` | Insert difference to the end | `EDITBOX_END_DIFFERENCE` | same |  | **unwired** | no `register_handler` | Disabled |
| Editor | `Ctrl-Alt-Enter` | Split at the cursor, estimating times | `EDITBOX_SPLIT_AT_CURSOR_ESTIMATE` | same |  | **unwired** | no `register_handler` | Disabled |
| Editor | `Ctrl-Space` | Trigger completion | `EDITBOX_TRIGGER_COMPLETION` | same |  | **working** | `src/editor/src/commands.rs:108`; answers ok, no visible effect in the sweep's state | ok-no-visible-change |
| Editor | `Ctrl-D` | Next unconfirmed line | `EDITBOX_FIND_NEXT_DOUBTFUL` | same |  | **unwired** | no `register_handler` | Disabled |
| Editor | `Ctrl-R` | Next untranslated line | `EDITBOX_FIND_NEXT_UNTRANSLATED` | same |  | **unwired** | no `register_handler` | Disabled |
| Editor | `Alt-Down` | Mark as unconfirmed and go to the next line | `EDITBOX_SET_DOUBTFUL` | same |  | **working** | `src/editor/src/commands.rs:89`; answers ok, no visible effect in the sweep's state | ok-no-visible-change |
| Editor | `Alt-1` | Place run 1 | `EDITBOX_PLACE_RUN_1` | same |  | **working** | `src/editor/src/commands.rs:156`; answers ok, no visible effect in the sweep's state | ok-no-visible-change |
| Editor | `Alt-2` | Place run 2 | `EDITBOX_PLACE_RUN_2` | same |  | **working** | `src/editor/src/commands.rs:156`; answers ok, no visible effect in the sweep's state | ok-no-visible-change |
| Editor | `Alt-3` | Place run 3 | `EDITBOX_PLACE_RUN_3` | same |  | **working** | `src/editor/src/commands.rs:156`; answers ok, no visible effect in the sweep's state | ok-no-visible-change |
| Editor | `Alt-4` | Place run 4 | `EDITBOX_PLACE_RUN_4` | same |  | **working** | `src/editor/src/commands.rs:156`; answers ok, no visible effect in the sweep's state | ok-no-visible-change |
| Editor | `Alt-5` | Place run 5 | `EDITBOX_PLACE_RUN_5` | same |  | **working** | `src/editor/src/commands.rs:156`; answers ok, no visible effect in the sweep's state | ok-no-visible-change |
| Editor | `Alt-6` | Place run 6 | `EDITBOX_PLACE_RUN_6` | same |  | **working** | `src/editor/src/commands.rs:156`; answers ok, no visible effect in the sweep's state | ok-no-visible-change |
| Editor | `Alt-7` | Place run 7 | `EDITBOX_PLACE_RUN_7` | same |  | **working** | `src/editor/src/commands.rs:156`; answers ok, no visible effect in the sweep's state | ok-no-visible-change |
| Editor | `Alt-8` | Place run 8 | `EDITBOX_PLACE_RUN_8` | same |  | **working** | `src/editor/src/commands.rs:156`; answers ok, no visible effect in the sweep's state | ok-no-visible-change |
| Editor | `Alt-9` | Place run 9 | `EDITBOX_PLACE_RUN_9` | same |  | **working** | `src/editor/src/commands.rs:156`; answers ok, no visible effect in the sweep's state | ok-no-visible-change |
| Editor | `Ctrl-Enter` | Apply changes | `EDITBOX_COMMIT` | same |  | **working** | `src/editor/src/commands.rs:80`; answers ok, no visible effect in the sweep's state | ok-no-visible-change |
| Editor | `Enter` | Apply the changes and go to the next line | `EDITBOX_COMMIT_GO_NEXT_LINE` | same |  | **working** | `src/editor/src/commands.rs:83` | ok, 3.57% changed |
| Global | `Ctrl-Shift-E` | Node effects | `GLOBAL_NODE_EFFECTS` | same | yes | **unwired** | no `register_handler` | Disabled |
| Global | `Ctrl-Shift-G` | Typesetting graph… | `GLOBAL_TYPESETTING_GRAPH` | same | yes | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Shift-A` | Add node… | `NODE_GRAPH_ADD_NODE` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Ctrl-C` | Copy | `NODE_GRAPH_COPY` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Ctrl-X` | Cut | `NODE_GRAPH_CUT` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Ctrl-V` | Paste | `NODE_GRAPH_PASTE` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Ctrl-D` | Duplicate | `NODE_GRAPH_DUPLICATE` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Ctrl-A` | Select all | `NODE_GRAPH_SELECT_ALL` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `F2` | Rename… | `NODE_GRAPH_RENAME` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Delete` | Delete | `NODE_GRAPH_DELETE` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `B` | Bypass | `NODE_GRAPH_BYPASS` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `H` | Collapse | `NODE_GRAPH_COLLAPSE` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Ctrl-G` | Group | `NODE_GRAPH_GROUP` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Ctrl-J` | Put in a frame | `NODE_GRAPH_FRAME` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Enter` | Go into the group | `NODE_GRAPH_ENTER_GROUP` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Backspace` | Go out of the group | `NODE_GRAPH_LEAVE_GROUP` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Home` | Fit the graph | `NODE_GRAPH_FIT` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `F` | Frame the selection | `NODE_GRAPH_FRAME_SELECTION` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Ctrl-0` | Zoom to 100 % | `NODE_GRAPH_ZOOM_100` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Ctrl-=` | Zoom in | `NODE_GRAPH_ZOOM_IN` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Ctrl--` | Zoom out | `NODE_GRAPH_ZOOM_OUT` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Left` | Select the nearest node left | `NODE_GRAPH_SELECT_LEFT` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Right` | Select the nearest node right | `NODE_GRAPH_SELECT_RIGHT` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Up` | Select the nearest node up | `NODE_GRAPH_SELECT_UP` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Down` | Select the nearest node down | `NODE_GRAPH_SELECT_DOWN` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Ctrl-Left` | Move the selection left | `NODE_GRAPH_MOVE_LEFT` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Ctrl-Right` | Move the selection right | `NODE_GRAPH_MOVE_RIGHT` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Ctrl-Up` | Move the selection up | `NODE_GRAPH_MOVE_UP` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `Ctrl-Down` | Move the selection down | `NODE_GRAPH_MOVE_DOWN` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `F1` | About this node | `NODE_GRAPH_ABOUT` | same |  | **unwired** | no `register_handler` | Disabled |
| NodeGraph | `\\` | Compare with the source | `NODE_GRAPH_COMPARE_SOURCE` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `Enter` | Apply changes | `AUDIO_COMMIT` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `G` | Apply changes alt | `AUDIO_COMMIT_ALT` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `Left` | Previous line | `AUDIO_PREVIOUS` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `Z` | Previous line alt | `AUDIO_PREVIOUS_ALT` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `Right` | Next line | `AUDIO_NEXT` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `X` | Next line alt | `AUDIO_NEXT_ALT` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `Down` | Play | `AUDIO_PLAY` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `S` | Play alt | `AUDIO_PLAY_ALT` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `Up` | Play line | `AUDIO_PLAY_LINE` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `R` | Play line alt | `AUDIO_PLAY_LINE_ALT` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `H` | Stop | `AUDIO_STOP` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `B` | Go to selection | `AUDIO_GOTO` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `A` | Scroll left | `AUDIO_SCROLL_RIGHT` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `F` | Scroll right | `AUDIO_SCROLL_LEFT` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `Num 0` | Play before the mark | `AUDIO_PLAY_BEFORE_MARK` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `Num .` | Play after the mark | `AUDIO_PLAY_AFTER_MARK` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `E` | Play the first 500 ms | `AUDIO_PLAY_500MS_FIRST` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `D` | Play the last 500 ms | `AUDIO_PLAY_500MS_LAST` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `Q` | Play 500 ms before the start | `AUDIO_PLAY_500MS_BEFORE` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `W` | Play 500 ms after the end | `AUDIO_PLAY_500MS_AFTER` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `T` | Play to the end | `AUDIO_PLAY_TO_END` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `C` | Add lead-in | `AUDIO_LEAD_IN` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `V` | Add lead-out | `AUDIO_LEAD_OUT` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `K` | Split syllable at the cursor | `AUDIO_KARAOKE_SPLIT` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `Shift-K` | Switch long syllables between \\k and \\kf | `AUDIO_KARAOKE_KF` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `Y` | Tap to time | `AUDIO_TAP` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `[` | Slower | `AUDIO_SPEED_DOWN` | same |  | **unwired** | no `register_handler` | Disabled |
| Audio | `]` | Faster | `AUDIO_SPEED_UP` | same |  | **unwired** | no `register_handler` | Disabled |

<!-- END GENERATED detail: ui_command_matrix.py -->

## Right-click menus (hand-reviewed)

Rows come from qt-final (bbf36dd2f) QML, not only `docs/ux/context-menus.md`. That doc was written at 3c9f13341 and is stale for R1, R2, R3, R5, R8, R11, R13, R14 and R15; where they differ, qt-final wins. Shortcuts are the kMainDefaults/kAudioDefaults bindings for the row's `command:`, or the `standardKey`/`keyText` the row hard-codes.

How the Rust side looks overall: `ContextMenuHost` (src/shell/src/overlays.rs:1411) is created and mounted at src/app/src/main.rs:1071 and :1223, but no code ever builds a `ContextMenuSpec` or calls `open`/`open_anchored`. No crate uses a gpui-component `PopupMenu`, `NativeMenu` or `.context_menu()` either. Several crates build headless menu *models* (video, line editor, document tabs, reference occurrences) that no render path reads. The only context-style menu a user can open is gpui-component's built-in dock-tab ⋯ menu.

### R1. Subtitle grid: rows, empty space and header
no Rust menu. `GridPanelView` binds only `MouseButton::Left` (src/panel-grid/src/view.rs:1659-1661) and has no `dropdown_menu`. Of the command ids below, only GRID_DUPLICATE_LINES has a handler.

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| {dyn} plugin `grid.context` rows | plugin keys | Runs a plugin menu command | — | missing | |
| Keep AI change | Ctrl+Shift+Enter | Keeps the reviewed AI edit | GLOBAL_KEEP_AI_CHANGE: no handler | missing | Shown only during AI review |
| Undo AI change | Ctrl+Shift+Backspace | Reverts the reviewed AI edit | GLOBAL_UNDO_AI_CHANGE: no handler | missing | |
| Next AI change | Ctrl+Alt+Down | Jumps to next AI change | GLOBAL_NEXT_AI_CHANGE: no handler | missing | |
| Show in Review panel | – | Opens AI review panel | GLOBAL_SHOW_AI_REVIEW: no handler | missing | |
| Insert ▸ Before | – | Inserts empty line before | GRID_INSERT_BEFORE: no handler | missing | |
| Insert ▸ After | – | Inserts empty line after | GRID_INSERT_AFTER: no handler | missing | |
| Insert ▸ Before, at video time | – | Inserts line at video time, before | GRID_INSERT_BEFORE_VIDEO: no handler | missing | |
| Insert ▸ After, at video time | – | Inserts line at video time, after | GRID_INSERT_AFTER_VIDEO: no handler | missing | |
| Insert ▸ Before, at video frame time | – | Inserts frame-long line before | GRID_INSERT_BEFORE_WITH_VIDEO_FRAME: no handler | missing | |
| Insert ▸ After, at video frame time | – | Inserts frame-long line after | GRID_INSERT_AFTER_WITH_VIDEO_FRAME: no handler | missing | |
| Duplicate %n line(s) | Ctrl+D | Duplicates selected lines | GRID_DUPLICATE_LINES → src/app/src/document_commands.rs:413 | missing | The handler works by key only |
| Cut | Ctrl+X | Cuts selected lines | GRID_CUT: no handler | missing | |
| Copy | Ctrl+C | Copies selected lines | GRID_COPY: no handler | missing | |
| Paste | Ctrl+V | Pastes lines | GRID_PASTE: no handler | missing | |
| Paste special ▸ Copy columns | Ctrl+Shift+C | Copies chosen columns | GRID_COPY_COLUMNS: no handler | missing | |
| Paste special ▸ Paste columns | Ctrl+Shift+V | Pastes into chosen columns | GRID_PASTE_COLUMNS: no handler | missing | |
| Paste special ▸ Paste translation from a file… | – | Loads translation text from file | GRID_PASTE_TRANSLATION: no handler | missing | |
| Join ▸ Join | – | Joins selected lines | GRID_JOIN_LINES: no handler | missing | |
| Join ▸ Keep first | – | Joins, keeps first text | GRID_JOIN_TO_FIRST_LINE: no handler | missing | |
| Join ▸ Keep last | – | Joins, keeps last text | GRID_JOIN_TO_LAST_LINE: no handler | missing | |
| Join ▸ As karaoke | – | Joins into \k syllables | GLOBAL_JOIN_AS_KARAOKE: no handler | missing | |
| Split ▸ At video time | – | Splits line at video time | GRID_SPLIT_BY_VIDEO_TIME: no handler | missing | |
| Split ▸ Into frames | – | One line per frame | GRID_SPLIT_BY_FRAME: no handler | missing | |
| Split ▸ [x] Bake animations | – | Option for frame split | — | missing | |
| Split ▸ Into characters | – | One line per character | GRID_SPLIT_BY_CHARS: no handler | missing | |
| Split ▸ Into words | – | One line per word | GRID_SPLIT_BY_WORDS: no handler | missing | |
| Split ▸ By wraps | – | One line per wrap | GRID_SPLIT_BY_WRAPS: no handler | missing | |
| Split ▸ At tag blocks | – | Splits at override blocks | GRID_SPLIT_AT_TAG_BLOCKS: no handler | missing | |
| Split ▸ By karaoke syllables | – | One line per \k syllable | GLOBAL_SPLIT_BY_KARAOKE: no handler | missing | |
| Split ▸ [ ] Keep layout | – | Option for karaoke split | — | missing | |
| Split ▸ Every N frames or seconds… | – | Opens split-every dialog | GRID_SPLIT_EVERY_N: no handler | missing | |
| Swap lines | – | Swaps two lines | GRID_SWAP_LINES: no handler | missing | |
| Move lines up | Alt+Up | Moves selection up | GRID_MOVE_UP: no handler | missing | |
| Move lines down | Alt+Down | Moves selection down | GRID_MOVE_DOWN: no handler | missing | |
| Make times continuous ▸ With the previous line | – | Start = previous end | GRID_MAKE_CONTINOUS_PREVIOUS_LINE: no handler | missing | |
| Make times continuous ▸ With the next line | – | End = next start | GRID_MAKE_CONTINOUS_NEXT_LINE: no handler | missing | |
| Snap to the scene | – | Snaps times to keyframes | GLOBAL_SNAP_TO_SCENE: no handler | missing | |
| Save audio of selected lines… | – | Exports line audio to file | GLOBAL_SAVE_SELECTED_AUDIO: no handler | missing | |
| Make line group | – | Groups selected lines | GRID_TREE_MAKE: no handler | missing | |
| Convert Aegisub folds to line groups | – | Converts folds to groups | GLOBAL_CONVERT_FOLDS_TO_GROUPS: no handler | missing | Shown only when folds exist |
| Line breaks ▸ Insert balanced break | – | Inserts balanced \N | GLOBAL_TEXT_INSERT_BALANCED_BREAK: no handler | missing | |
| Line breaks ▸ Move break left | – | Moves \N one word left | GLOBAL_TEXT_MOVE_BREAK_LEFT: no handler | missing | |
| Line breaks ▸ Move break right | – | Moves \N one word right | GLOBAL_TEXT_MOVE_BREAK_RIGHT: no handler | missing | |
| Line breaks ▸ Remove breaks | – | Removes \N | GLOBAL_TEXT_REMOVE_BREAKS: no handler | missing | |
| Line breaks ▸ [x] Wrap only at \N | – | Toggles wrap style | GLOBAL_TEXT_WRAP_AT_BREAKS_ONLY: no handler | missing | |
| Change case ▸ lowercase | – | Lowercases text | GLOBAL_TEXT_LOWERCASE: no handler | missing | |
| Change case ▸ UPPERCASE | – | Uppercases text | GLOBAL_TEXT_UPPERCASE: no handler | missing | |
| Change case ▸ Title Case | – | Title-cases text | GLOBAL_TEXT_TITLE_CASE: no handler | missing | |
| Change case ▸ Sentence case | – | Sentence-cases text | GLOBAL_TEXT_SENTENCE_CASE: no handler | missing | |
| Change case ▸ Full-width | – | Converts to full-width | GLOBAL_TEXT_FULL_WIDTH: no handler | missing | |
| Change case ▸ Half-width | – | Converts to half-width | GLOBAL_TEXT_HALF_WIDTH: no handler | missing | |
| Swap dialogue alternatives | – | Swaps "A / B" alternatives | GLOBAL_SWAP_DIALOGUE_ALTERNATIVES: no handler | missing | |
| Remove tags… | – | Opens Remove tags dialog | GLOBAL_REMOVE_TAGS: no handler | missing | |
| Typesetting ▸ Blur and glow layers… | – | Opens layer builder | GLOBAL_BLUR_AND_GLOW_LAYERS: no handler | missing | |
| Typesetting ▸ Build layers with the last values | – | Repeats layer build | GLOBAL_BLUR_AND_GLOW_LAYERS_REPEAT: no handler | missing | |
| Typesetting ▸ Typesetting graph… | Ctrl+Shift+G | Opens node graph | GLOBAL_TYPESETTING_GRAPH: no handler | missing | |
| Typesetting ▸ Interpolate across lines… | – | Opens interpolate window | GLOBAL_INTERPOLATE_LINES: no handler | missing | Needs 3 or more lines |
| Typesetting ▸ Position to margins | – | Converts \pos to margins | GLOBAL_POSITION_TO_MARGINS: no handler | missing | |
| Typesetting ▸ Margins to position | – | Converts margins to \pos | GLOBAL_MARGINS_TO_POSITION: no handler | missing | |
| Change alignment, keep position ▸ {9 \an rows} | – | Sets \anN, keeps placement | GLOBAL_ALIGNMENT_KEEP_POSITION_AN1–9: no handler | missing | |
| Align and distribute ▸ (•) Active line | – | Aligns relative to active line | — | missing | Setting `grid.alignToVideoFrame` |
| Align and distribute ▸ (•) Video frame | – | Aligns relative to video frame | — | missing | |
| Align and distribute ▸ Left edges | – | Aligns left edges | GLOBAL_ALIGN_LEFT_EDGES: no handler | missing | |
| Align and distribute ▸ Centres | – | Aligns centres | GLOBAL_ALIGN_CENTRES: no handler | missing | |
| Align and distribute ▸ Right edges | – | Aligns right edges | GLOBAL_ALIGN_RIGHT_EDGES: no handler | missing | |
| Align and distribute ▸ Top edges | – | Aligns top edges | GLOBAL_ALIGN_TOP_EDGES: no handler | missing | |
| Align and distribute ▸ Middles | – | Aligns middles | GLOBAL_ALIGN_MIDDLES: no handler | missing | |
| Align and distribute ▸ Bottom edges | – | Aligns bottom edges | GLOBAL_ALIGN_BOTTOM_EDGES: no handler | missing | |
| Align and distribute ▸ Horizontally | – | Distributes horizontally | GLOBAL_DISTRIBUTE_HORIZONTALLY: no handler | missing | |
| Align and distribute ▸ Vertically | – | Distributes vertically | GLOBAL_DISTRIBUTE_VERTICALLY: no handler | missing | |
| AI actions ▸ Rewrite… | – | Asks AI to rewrite lines | — | missing | Shown when inline AI is on |
| AI actions ▸ Shorten to N CPS | – | AI shortens fast lines | — | missing | |
| AI actions ▸ Fix spelling and grammar | – | AI proofreads lines | — | missing | |
| AI actions ▸ Translate to X | – | AI translates to set language | — | missing | |
| AI actions ▸ Translate to… | – | AI translates, asks language | — | missing | |
| AI actions ▸ {dyn} custom actions | – | Runs user AI action | — | missing | |
| AI actions ▸ Repeat last AI action | – | Repeats last ask | GLOBAL_REPEAT_AI_ACTION: no handler | missing | |
| AI actions ▸ Edit actions | – | Opens Settings › AI | — | missing | |
| Select lines visible on video | – | Selects lines shown at video time | GRID_SELECT_VISIBLE_LINES: no handler | missing | |
| Show subtitles preview | Ctrl+Q | Opens other-tab preview | GRID_SHOW_PREVIEW: no handler | missing | Headless model `open_grid_preview_menu` src/panel-tabs/src/reference_comparison.rs:1302 is never called |
| Translation matching… | – | Opens translation shift window | GRID_TRANSLATION_DIALOG: no handler | missing | |
| Add QC note… | – | Adds QC note at line | GLOBAL_ADD_QC_NOTE: no handler | missing | |
| Delete text | Alt+Delete | Clears line text | GLOBAL_REMOVE_TEXT: no handler | missing | |
| Delete text, keep tags | – | Clears text, keeps tags | GLOBAL_REMOVE_TEXT_KEEP_TAGS: no handler | missing | |
| Delete %n line(s) | Shift+Delete | Deletes selected lines | GLOBAL_REMOVE_LINES: no handler | missing | |
| Header ▸ {dyn} [x] 11 column checks | – | Shows/hides grid column | GRID_HIDE_LAYER…GRID_HIDE_WRAPS: no handler | missing | Header right-click opens `gridHeaderMenu` (Main.qml:9100) |
| Header ▸ [x] Hide empty columns | – | Auto-hides empty columns | — | missing | |
| Header ▸ Reset column widths | – | Clears custom widths | — | missing | |

### R2. Subtitle grid: group description row
no Rust menu. The grid has no right-click handling (src/panel-grid/src/view.rs:1659).

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| Select the group’s lines | – | Selects all group members | — | missing | |
| Add %n selected line(s) | – | Adds selection to group | — | missing | |
| Copy line group | – | Copies group lines | — | missing | |
| Change description… | – | Opens rename popover | — | missing | |
| Convert Aegisub folds to line groups | – | Converts folds to groups | GLOBAL_CONVERT_FOLDS_TO_GROUPS: no handler | missing | Shown only when folds exist |
| Ungroup | – | Dissolves group, keeps lines | — | missing | qt-final renamed this from "Delete" |

### R3. Line editor and Original text: text fields
no Rust menu. A right-click or the Menu key on `AssTextInput` (src/editor/src/ass_input.rs:393, :1053) reaches `EditorPanel::open_context_menu_for` (src/editor/src/panel.rs:717). That fills `EditorContextMenuState` (src/editor/src/text_menu.rs:33), but `EditorPanel::render` (panel.rs:3385) never reads it, and `trigger_text_menu_action` (panel.rs:849) has no caller. The model holds only Undo…Select All, the suggestions and the spelling toggle.

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| {dyn} plugin `editor.context` rows | plugin keys | Runs a plugin menu command | — | missing | |
| {dyn} spelling/grammar suggestions (bold) | – | Replaces flagged word/span | headless `trigger_spelling_suggestion` panel.rs:785 | missing | Rows are in the model but never drawn. A grammar message header row also isn't drawn |
| Ignore this rule | – | Turns off grammar group | — | missing | |
| Add “word” to project/my dictionary | – | Adds word to chosen tier | — | missing | |
| Add “word” to other-tier dictionary | – | Adds word to other tier | — | missing | Only in a project |
| Undo | Ctrl+Z | Undoes text edit | headless row `textUndo` text_menu.rs:80 | missing | |
| Redo | Ctrl+Y | Redoes text edit | headless row `textRedo` | missing | |
| Cut | Ctrl+X | Cuts selection | headless row `textCut` | missing | |
| Copy | Ctrl+C | Copies selection | headless row `textCopy` | missing | |
| Paste | Ctrl+V | Pastes clipboard | headless row `textPaste` | missing | |
| Delete | Del | Deletes selection | headless row `textDelete` | missing | |
| Select All | Ctrl+A | Selects all text | headless row `textSelectAll` | missing | |
| Line breaks ▸ Insert balanced break | – | Inserts balanced \N | GLOBAL_TEXT_INSERT_BALANCED_BREAK: no handler | missing | |
| Line breaks ▸ Move break left | – | Moves \N left | GLOBAL_TEXT_MOVE_BREAK_LEFT: no handler | missing | |
| Line breaks ▸ Move break right | – | Moves \N right | GLOBAL_TEXT_MOVE_BREAK_RIGHT: no handler | missing | |
| Line breaks ▸ Remove breaks | – | Removes \N | GLOBAL_TEXT_REMOVE_BREAKS: no handler | missing | |
| Line breaks ▸ [x] Wrap only at \N | – | Toggles wrap style | GLOBAL_TEXT_WRAP_AT_BREAKS_ONLY: no handler | missing | |
| Split here ▸ Estimate times | Ctrl+Alt+Enter | Splits at cursor, estimates times | EDITBOX_SPLIT_AT_CURSOR_ESTIMATE: no handler | missing | Text field (role 0) only |
| Split here ▸ Keep times | – | Splits at cursor, same times | EDITBOX_SPLIT_AT_CURSOR_KEEP: no handler | missing | |
| Split here ▸ At the video frame | – | Splits at cursor at video time | EDITBOX_SPLIT_AT_CURSOR_VIDEO: no handler | missing | |
| Revert the line | – | Restores line as activated | EDITBOX_REVERT_LINE → src/editor/src/commands.rs:86 | missing | The handler works by key only |
| Insert the line as it was | – | Inserts original text | EDITBOX_INSERT_AS_IT_WAS: no handler | missing | |
| [x] Show the line as it was | – | Toggles original-text view | EDITBOX_SHOW_AS_IT_WAS → src/editor/src/commands.rs:92 | missing | The handler works by key only |
| Change case ▸ lowercase | – | Lowercases selection/line | GLOBAL_TEXT_LOWERCASE: no handler | missing | |
| Change case ▸ UPPERCASE | – | Uppercases | GLOBAL_TEXT_UPPERCASE: no handler | missing | |
| Change case ▸ Title Case | – | Title-cases | GLOBAL_TEXT_TITLE_CASE: no handler | missing | |
| Change case ▸ Sentence case | – | Sentence-cases | GLOBAL_TEXT_SENTENCE_CASE: no handler | missing | |
| Change case ▸ Full-width | – | To full-width | GLOBAL_TEXT_FULL_WIDTH: no handler | missing | |
| Change case ▸ Half-width | – | To half-width | GLOBAL_TEXT_HALF_WIDTH: no handler | missing | |
| Swap dialogue alternatives | – | Swaps "A / B" alternatives | GLOBAL_SWAP_DIALOGUE_ALTERNATIVES: no handler | missing | |
| Remove tags… | – | Opens Remove tags dialog | GLOBAL_REMOVE_TAGS: no handler | missing | |
| Blur and glow layers… | – | Opens layer builder | GLOBAL_BLUR_AND_GLOW_LAYERS: no handler | missing | |
| Phantom ▸ Keep the start aligned | – | Adds phantom text, start aligned | GLOBAL_PHANTOM_KEEP_START: no handler | missing | Icon-role consts only (text_menu.rs:8) |
| Phantom ▸ Keep the end aligned | – | Adds phantom text, end aligned | GLOBAL_PHANTOM_KEEP_END: no handler | missing | |
| AI actions ▸ Rewrite… | – | AI rewrites line | — | missing | Text field and inline AI on |
| AI actions ▸ Shorten to N CPS | – | AI shortens line | — | missing | |
| AI actions ▸ Fix spelling and grammar | – | AI proofreads | — | missing | |
| AI actions ▸ Suggest synonyms ▸ {dyn} | – | Replaces word with synonym | — | missing | Editor only |
| AI actions ▸ Translate to X | – | AI translates | — | missing | |
| AI actions ▸ Translate to… | – | AI translates, asks language | — | missing | |
| AI actions ▸ {dyn} custom actions | – | Runs user AI action | — | missing | |
| AI actions ▸ Repeat last AI action | – | Repeats last ask | GLOBAL_REPEAT_AI_ACTION: no handler | missing | |
| AI actions ▸ Edit actions | – | Opens Settings › AI | — | missing | |
| [x] Check spelling as you type | – | Toggles live spellcheck | headless `spelling_toggle_*` text_menu.rs:38 | missing | Spell-checked field only |

### R4. Every other text field
no Rust menu. Apart from `AssTextInput`, the Rust app's text fields are custom key-driven views with no right-click handling, and no crate uses gpui-component `Input`, whose built-in menu would offer Cut/Copy/Paste/Select All. In qt-final this menu is the shared `TextMenu.qml` (through `style/text_menus.cpp`), not Qt's Fusion menu.

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| Undo | Ctrl+Z | Undoes field edit | — | missing | |
| Redo | Ctrl+Y | Redoes field edit | — | missing | |
| Cut | Ctrl+X | Cuts selection | — | missing | |
| Copy | Ctrl+C | Copies selection | — | missing | |
| Paste | Ctrl+V | Pastes | — | missing | |
| Delete | Del | Deletes selection | — | missing | |
| Select All | Ctrl+A | Selects all | — | missing | |

### R5. Time and number fields
no Rust menu. qt-final (TimeField.qml:44-77, NumberField.qml:64) opens the shared text menu (R4) on a right click without a drag, and steps the value on a right-drag. Rust has the matching logic: `right_press`, `right_move` and `right_release` in src/editor/src/fields.rs:256-282, `right_release_time_field` at panel.rs:2027, and `open_field_context_menu` at panel.rs:2137. Nothing calls `right_press_*` or `right_release_*`, so the menu and right-drag stepping are both dead, and the model would never be rendered anyway.

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| Undo | Ctrl+Z | Undoes field edit | headless row only | missing | |
| Redo | Ctrl+Y | Redoes field edit | headless row only | missing | |
| Cut | Ctrl+X | Cuts selection | headless row only | missing | |
| Copy | Ctrl+C | Copies time text | headless row only | missing | |
| Paste | Ctrl+V | Pastes time text | headless row only | missing | |
| Delete | Del | Deletes selection | headless row only | missing | |
| Select All | Ctrl+A | Selects all | headless row only | missing | |

### R6. Line editor: tag button
no Rust menu. Tag buttons bind only `MouseButton::Left` (src/editor/src/panel.rs:3739-3744).

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| Edit… | – | Opens tag button editor | — | missing | |
| Move left | – | Moves button left | — | missing | |
| Move right | – | Moves button right | — | missing | |
| Remove | – | Deletes tag button | — | missing | |

### R7. Line editor: tag list popup row
no Rust menu. `TagListPopup` rows bind only `MouseButton::Left` (src/editor/src/tag_popup.rs:142). `TagListPopupEvent::ToggleOption` is handled at panel.rs:390 → `toggle_tag_list_option` panel.rs:493, but nothing emits it.

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| [x] Show description | – | Shows tag descriptions | unreachable `toggle_tag_list_option` panel.rs:493 | missing | |
| [x] Show all tags | – | Lists visual-only tags too | same | missing | |
| [x] Show VSFilterMod tags | – | Lists VSFilterMod tags | same | missing | |

### R8. Video panel and full-screen video
no Rust menu (model only). A right press sets `context_menu_open` (src/panel-video/src/view.rs:1850-1851). `build_video_context_menu` (src/panel-video/src/context_menu.rs:377), reached through `context_menu_model` (view.rs:993), is never called from a render path, so nothing appears. Even the model lacks Previous/Next file, Jump to, Audio track, Chapters, Zoom level and Unload. Rust also has no full-screen menu (src/visual-overlay/src/fullscreen.rs only tracks a `menu_open` flag).

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| Copy video position | – | Copies script coords under pointer | VIDEO_COPY_COORDS → src/visual-overlay/src/commands.rs:87 | missing | Windowed only; in the model |
| Play / Pause | Space | Toggles playback | VIDEO_PLAY_PAUSE → src/panel-video/src/commands.rs:79 | missing | In the model |
| Stop | – | Stops playback | VIDEO_STOP → commands.rs:89 | missing | In the model |
| Previous file | , | Opens previous video in folder | VIDEO_PREVIOUS_FILE: no handler | missing | |
| Next file | . | Opens next video in folder | VIDEO_NEXT_FILE: no handler | missing | |
| Jump to | Ctrl+G | Opens jump-to time box | GLOBAL_JUMP_TO → commands.rs:175 | missing | |
| [x] Full screen | F (Esc in full screen) | Toggles full screen | VIDEO_FULL_SCREEN → commands.rs:133 | missing | In the model |
| Full screen on ▸ {dyn} Monitor N | – | Full screen on chosen monitor | — | missing | Model has only a `show_fullscreen_on` flag |
| Open editor | – | Leaves full screen for editor | — | missing | Full screen only |
| Open video… | Ctrl+Shift+O | Opens video file dialog | GLOBAL_OPEN_VIDEO: no handler | missing | Full screen only |
| Open subtitles… | Ctrl+O | Opens subtitle file dialog | GLOBAL_OPEN_SUBS → src/app/src/main.rs:1759 | missing | Full screen only |
| Recently opened ▸ {dyn} subtitles / videos | – | Opens recent file | — | missing | Model collects the lists; nothing shows them |
| Export frame ▸ Save as PNG… | – | Saves raw frame PNG | VIDEO_SAVE_FRAME_TO_PNG → commands.rs:227 | missing | Handler needs a `path` arg; with none it returns InvalidArgs and opens no dialog |
| Export frame ▸ Copy | – | Copies raw frame | VIDEO_COPY_FRAME_TO_CLIPBOARD → commands.rs:206 | missing | |
| Export frame ▸ Save with subtitles as PNG… | – | Saves subbed frame PNG | VIDEO_SAVE_SUBBED_FRAME_TO_PNG → commands.rs:227 | missing | Needs `path` |
| Export frame ▸ Copy with subtitles | – | Copies subbed frame | VIDEO_COPY_SUBBED_FRAME_TO_CLIPBOARD → commands.rs:206 | missing | |
| Export frame ▸ Save subtitles only as PNG… | – | Saves subtitle layer PNG | VIDEO_SAVE_SUBTITLES_TO_PNG → commands.rs:227 | missing | Needs `path` |
| Export frame ▸ Copy subtitles only | – | Copies subtitle layer | VIDEO_COPY_SUBTITLES_TO_CLIPBOARD → commands.rs:206 | missing | |
| Audio track ▸ {dyn} streams | – | Switches audio stream | — | missing | |
| Chapters ▸ {dyn} chapters | – | Seeks to chapter | — | missing | |
| [x] Progress bar | – | Toggles full-screen progress bar | VIDEO_HIDE_PROGRESS_BAR: no handler | missing | Model hard-codes `checked: true` |
| [x] Render cost | – | Toggles render-cost overlay | GLOBAL_VIDEO_RENDER_COST → commands.rs:185 | missing | |
| Change aspect ratio… | – | Opens aspect ratio dialog | VIDEO_ASPECT_RATIO → commands.rs:146 | missing | The Rust handler cycles the ratio instead of opening a dialog |
| Reset zoom and pan | – | Resets video zoom/pan | GLOBAL_RESET_VIDEO_ZOOM → commands.rs:158 | missing | |
| Zoom level ▸ Fit to panel | – | Fits video to panel | GLOBAL_VIDEO_ZOOM_FIT → commands.rs:247 | missing | |
| Zoom level ▸ Zoom 50 % | – | Zooms to 50% | GLOBAL_VIDEO_ZOOM_50 → commands.rs:247 | missing | |
| Zoom level ▸ Zoom 100 % | – | Zooms to 100% | GLOBAL_VIDEO_ZOOM_100 → commands.rs:247 | missing | |
| Zoom level ▸ Zoom 200 % | – | Zooms to 200% | GLOBAL_VIDEO_ZOOM_200 → commands.rs:247 | missing | |
| Zoom level ▸ 1:1 device pixels | – | Zooms to device pixels | GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS → commands.rs:258 | missing | |
| Zoom level ▸ Zoom in | Ctrl+Num + | Zooms in | GLOBAL_VIDEO_ZOOM_IN → commands.rs:269 | missing | |
| Zoom level ▸ Zoom out | Ctrl+Num - | Zooms out | GLOBAL_VIDEO_ZOOM_OUT → commands.rs:279 | missing | |
| Filters ▸ {dyn} player filters | – | Opens filter property page | — | missing | Model has a `filters` list only |
| Unload video | – | Closes the video | VIDEO_DELETE_FILE: no handler | missing | |

#### R8a. Full screen bar ▸ (also the full-screen strip's right-click menu)
no Rust menu. qt-final FullscreenBarMenu.qml; Qt shows Tab on the parent row in full screen.

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| Bar position ▸ (•) Below the picture (letterbox) | – | Bar below picture | — | missing | |
| Bar position ▸ (•) Over the picture | – | Bar overlays picture | — | missing | |
| Show bar ▸ (•) Auto-hide | – | Bar hides when idle | — | missing | |
| Show bar ▸ (•) Always | – | Bar always shown | — | missing | |
| Show bar ▸ (•) Never | – | Bar never shown | — | missing | |
| Full-screen settings… | – | Opens full-screen settings | — | missing | |

### R9. Full-screen speaker: audio output
no Rust menu. The Rust full-screen view has no speaker or output-device control (nothing in panel-video, visual-overlay or audio-panel).

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| {dyn} (•) output devices | – | Switches audio output device | — | missing | |
| Audio settings | – | Opens audio settings | — | missing | |

### R10. Panel ⋯ menu and panel tab right-click

Same menu as M1 below (panel tab right-click opens `panelOptionsMenu`); audited and counted there only.

### R11. Document tabs
no Rust menu (model only). `TabWorkspaceController::open_tab_menu` (src/panel-tabs/src/tab_bar.rs:1589) and `trigger_tab_menu` (:1735) are never called outside tests. `TabBarView` (tab_bar.rs:2522) draws plain labels with no mouse handlers and isn't mounted by any crate. Even in the model, Show in folder only pushes to `revealed_paths` and Copy path only sets `clipboard_text`, Subtitle comparison is a flat row, and Move tab to window is always disabled.

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| New tab | Ctrl+T | Opens new empty tab | headless `tabMenuNewTab` | missing | Empty bar only |
| Save | Ctrl+S | Saves clicked tab | headless `tabMenuSave` | missing | |
| Save all | – | Saves all tabs | headless `tabMenuSaveAll` | missing | |
| Show in folder (or ▸ {dyn} file kinds) | – | Reveals file in OS | headless; in-memory only | missing | |
| Copy path (or ▸ {dyn} file kinds) | – | Copies file path | headless; in-memory only | missing | |
| Subtitle comparison ▸ Compare | – | Compares with clicked tab | — | missing | |
| Subtitle comparison ▸ Turn off comparison | – | Ends comparison | — | missing | |
| Subtitle comparison ▸ [x] Compare by times | – | Comparison option | — | missing | |
| Subtitle comparison ▸ [x] Compare by visible lines | – | Comparison option | — | missing | |
| Subtitle comparison ▸ [x] Compare by selections | – | Comparison option | — | missing | |
| Subtitle comparison ▸ [x] Compare by styles | – | Comparison option | — | missing | |
| Subtitle comparison ▸ Compare by selected styles ▸ {dyn} | – | Picks styles to compare | — | missing | |
| Switch to ▸ {dyn} (•) tabs | – | Activates tab | headless `tabMenuTab{n}` | missing | |
| Move tab to new window | – | Opens tab in new window | GLOBAL_MOVE_TAB_TO_NEW_WINDOW: no handler | missing | |
| Move tab to window ▸ {dyn} | – | Moves tab to other window | headless, always disabled | missing | |
| Close | Ctrl+W | Closes clicked tab | headless `tabMenuClose` | missing | |
| Close other tabs | – | Closes all but clicked | headless `tabMenuCloseOthers` | missing | |
| Close tabs to the right | – | Closes tabs after clicked | headless `tabMenuCloseRight` | missing | |
| Close all tabs | – | Closes every tab | headless `tabMenuCloseAll` | missing | |

### R12. Title bar
Rust main window uses GPUI's default native title bar (src/app/src/main.rs:1399). The custom-frame path `WindowFrameController::show_window_menu` (src/shell/src/window_frame.rs:531) emits `WindowMenuRequested`, which nothing handles.

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| OS window menu (no app rows) | Alt+Space (OS) | Shows platform window menu | native title bar | partial | Comes from the OS frame, not Qt's custom title bar, and the app-icon route is gone. On Wayland without server-side decorations there may be no title bar to right-click (not checked) |

### R13. Styles panel: style row
no Rust menu. No Rust view uses the `styles-apply-to-the-selected-lines-7ee10d8f`, `styles-select-lines-with-this-style` or `styles-copy-to-the-catalogue` strings, and tools-ui has no right-click handler.

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| Apply to the selected lines | Enter | Sets style on selection | — | missing | |
| Select lines with this style | – | Selects lines using style | — | missing | |
| New style… | – | Creates document style | — | missing | |
| Edit style… | – | Opens style editor | — | missing | |
| Duplicate | – | Duplicates style | — | missing | |
| Copy to the catalogue… | – | Copies style to catalogue | — | missing | |
| Style manager | – | Opens Style manager at row | — | missing | |
| Delete | Del | Deletes style | — | missing | |

### R14. Automation panel: macro row, script header, recommended entry
no Rust menu. `AutomationPanelView` binds only `MouseButton::Left` (src/automation-ui/src/panel.rs:943). qt-final adds right-click menus on script headers and recommended entries (AutomationManager.qml:993, :1390).

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| Macro ▸ Run | – | Runs macro | `automation.run_macro` → src/automation-ui/src/commands.rs:145 | missing | The handler exists; no row |
| Macro ▸ Set shortcut… | – | Records macro hotkey | — | missing | |
| Macro ▸ Clear shortcut | – | Clears macro hotkey | — | missing | |
| Script header ▸ Reload | – | Reloads script | — | missing | |
| Script header ▸ Edit script | – | Opens script in editor | — | missing | |
| Script header ▸ Unload | – | Unloads script | — | missing | |
| Recommended ▸ Show in Scripts | – | Jumps to installed script | — | missing | |
| Recommended ▸ Open project page | – | Opens package web page | — | missing | |
| Recommended ▸ Uninstall… | – | Uninstalls package | — | missing | |

### R15. Home page: recent file row
no Rust menu. The Rust `HomePage` (src/panel-home/src/home_page.rs) is a controller with no `Render` impl, and `home-remove-from-list` / `home-remove-missing-files` are never used. qt-final defines this menu in RecentList.qml:331-373.

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| Open | Enter | Opens recent file/project | — | missing | |
| Show in folder | – | Reveals file in OS | — | missing | |
| Copy path | – | Copies path | — | missing | |
| Remove from list | Del | Drops row from recents | — | missing | |
| Remove missing files / folders | – | Drops missing rows | — | missing | |

### R16. Reference tray
no Rust menu (model only). `open_reference_occurrence_menu` (src/panel-tabs/src/reference_comparison.rs:1686) and `copy_reference_selected_lines` (:676) have no UI caller. `ReferencePanelView` (:1878) has no right-click handling and isn't used outside panel-tabs.

| Qt row | Shortcut | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- | --- |
| Copy | Ctrl+C | Copies selected reference lines | headless `copy_reference_selected_lines` :676 | missing | |
| Also in ▸ {dyn} (•) occurrences | – | Jumps to matching occurrence | headless `reference_occurrences` :1636 | missing | Qt shows a disabled "No other occurrences" when the list is empty |

### Context menu totals
| Menu | working | partial | stub | unwired | label-only | missing |
| --- | --- | --- | --- | --- | --- | --- |
| R1 Grid rows/header | 0 | 0 | 0 | 0 | 0 | 89 |
| R2 Grid group row | 0 | 0 | 0 | 0 | 0 | 6 |
| R3 Line editor text fields | 0 | 0 | 0 | 0 | 0 | 44 |
| R4 Other text fields | 0 | 0 | 0 | 0 | 0 | 7 |
| R5 Time/number fields | 0 | 0 | 0 | 0 | 0 | 7 |
| R6 Tag button | 0 | 0 | 0 | 0 | 0 | 4 |
| R7 Tag list row | 0 | 0 | 0 | 0 | 0 | 3 |
| R8 Video panel / full screen | 0 | 0 | 0 | 0 | 0 | 33 |
| R8a Full screen bar | 0 | 0 | 0 | 0 | 0 | 6 |
| R9 Full-screen speaker | 0 | 0 | 0 | 0 | 0 | 2 |
| R10 Panel ⋯ / tab right-click | see M1 | | | | | |
| R11 Document tabs | 0 | 0 | 0 | 0 | 0 | 19 |
| R12 Title bar | 0 | 1 | 0 | 0 | 0 | 0 |
| R13 Styles row | 0 | 0 | 0 | 0 | 0 | 8 |
| R14 Automation rows | 0 | 0 | 0 | 0 | 0 | 9 |
| R15 Home recent row | 0 | 0 | 0 | 0 | 0 | 5 |
| R16 Reference tray | 0 | 0 | 0 | 0 | 0 | 2 |
| **Total (R10 counted under M1)** | **0** | **1** | **0** | **0** | **0** | **244** |

### Worst context-menu gaps
- **The Rust app has no right-click menus at all.** `ContextMenuHost` is mounted (src/app/src/main.rs:1071, :1223), but no code builds a `ContextMenuSpec` or calls `open`. Every R-menu except the gpui-component dock ⋯ is absent.
- **Subtitle grid (R1, R2), 95 rows.** A right-click does nothing (src/panel-grid/src/view.rs:1659, left button only). Almost every command behind those rows (GRID_INSERT_*, GRID_JOIN_*, GRID_SPLIT_*, GRID_CUT/COPY/PASTE, GLOBAL_REMOVE_LINES/TEXT, the filters, the column toggles) also has no handler. Rendering a menu alone won't make these rows work.
- **Line editor text fields (R3).** Right-click and the Menu key build `EditorContextMenuState` (src/editor/src/panel.rs:717), but nothing renders it. So there are no spelling suggestions, no Add to dictionary and no Ignore rule, and no clipboard, Split here, Revert, Change case or AI rows in the main editing surface.
- **Video panel (R8, R8a, R9).** A right press only sets `context_menu_open` (src/panel-video/src/view.rs:1851); the model in context_menu.rs:377 is never drawn. Wiring it as-is would still lack Previous/Next file, Jump to, Audio track, Chapters, Zoom level and Unload. The VIDEO_SAVE_*_TO_PNG handlers fail without a `path` argument. GLOBAL_OPEN_VIDEO, VIDEO_DELETE_FILE, VIDEO_HIDE_PROGRESS_BAR and VIDEO_PREVIOUS/NEXT_FILE have no handler.
- **Panel ⋯ and tab right-click (R10).** Tab right-click opens nothing. The ⋯ menu is gpui-component's generic Zoom/Close with none of Qt's 52 other rows (own panel options, Move, Float, side-bar moves, Lock layout). The side-bar ⋯ button emits `MenuRequested` to no subscriber (src/dock/src/workspace.rs:570), so it is a visible dead control.
- **Document tabs (R11).** All 19 rows exist only in the headless `open_tab_menu` (src/panel-tabs/src/tab_bar.rs:1589). Nothing calls it, `TabBarView` isn't mounted, and its Show in folder / Copy path don't reach the OS.
- **Every other text field, time field and number field (R4, R5).** There is no Undo/Cut/Copy/Paste/Select All menu anywhere. The time-field right-drag stepping and right-click menu logic in src/editor/src/fields.rs:256-282 has no caller.
- **Styles, Automation, Home and Reference rows (R13–R16).** There is no right-click on any of them. Home has no GPUI view at all. `automation.run_macro` and `copy_reference_selected_lines` exist but no menu reaches them.
- **Tag strip (R6, R7).** Right-click on tag buttons and tag-list rows does nothing. `TagListPopupEvent::ToggleOption` is handled (panel.rs:390) but never emitted, so the three list options can't be reached.
- **Handlers without rows.** GRID_DUPLICATE_LINES, GRID_FILTER_IGNORE_IN_ACTIONS, EDITBOX_REVERT_LINE, EDITBOX_SHOW_AS_IT_WAS, GLOBAL_JUMP_TO, the zoom presets and the frame copy/save commands already work by hotkey. They are the cheapest rows to restore once a menu renders.

## ⋯ menus (hand-reviewed)

### M1. Panel ⋯ (panel options)

Rust: there is no Hikari panel menu. The ⋯ in a dock header comes from gpui-component's `DockSkin` (`gpui-component@38686fc crates/component/src/dock/tab_panel.rs:163` `panel_menu`, button at `:401`), wrapped by `src/dock/src/chrome.rs:383`. That menu holds `Panel::dropdown_menu` rows, then **Zoom In/Zoom Out** (a Rust-only row Qt doesn't have), then **Close**. No Hikari panel implements `dropdown_menu`, `toolbar_buttons` or `zoom_control` (grep over `src/`), so every panel gets just Zoom + Close. The Hikari menu path `src/dock/src/workspace.rs:558` `request_panel_menu` emits `DockWorkspaceEvent::MenuRequested`, and nothing outside `src/dock` subscribes to it.

Qt source verified: `qt-final:src/ui/Main.qml:1582-1990` (`panelOwnItems`, `panelOwnTail`, `panelOwnMenus`, `panelOptionsMenu`) and `GridColumnsMenu` / `gridFilteringMenu` (`Main.qml:1992-2155`). docs/ux/context-menus.md R10 is stale. It cites `Main.qml:665-788` and leaves out Grid Filtering ▸/Columns ▸/Ignore filtering, Template editor, QC notes, Explorer, Node graph, the side-bar rows and Lock layout.

**Entry points**

| Qt row | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- |
| ⋯ button in panel header | Opens panelOptionsMenu for the active tab | gpui-component `tab_panel.rs:401` | partial | Opens the generic Zoom In/Out + Close menu, not Qt's rows |
| Right-click on a panel tab | Opens the same menu at the tab | none | missing | gpui-component dock has no right-click handler |
| Shift+F10 / Menu key on focused tab | Opens the same menu | none | missing | |
| Right-click on a side-bar icon | Opens the menu for that panel | `src/dock/src/sidebars.rs:640` → `workspace.rs:1371` | unwired | Emits `MenuRequested`, which has no subscriber. Side bars start empty (`main.rs` `with_defaults(&[], &[])`) |
| Side-bar header ⋯ | Opens the menu for the shown panel | `src/dock/src/sidebars.rs:707-722` | unwired | Same dead `MenuRequested` path |

**Shared rows (every panel)**

| Qt row | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- |
| {dyn} folded header-toolbar buttons | Header toolbar buttons that no longer fit become rows | none | missing | No panel supplies `toolbar_buttons`, so nothing folds |
| Move panel… | Opens the placement window | none | missing | The menu bar's row is also `label_only` (`src/shell/src/menu_data.rs:630`) |
| Move to the left side bar | Moves the panel into the left side bar | none | missing | `workspace.rs:445` `move_panel_to_sidebar` has no caller |
| Move to the right side bar | Moves the panel into the right side bar | none | missing | Same |
| Move out of the side bar | Docks a side-bar panel back | none | missing | `workspace.rs:466` `move_panel_to_dock` has no caller |
| Move left in the side bar | Steps the icon left in the side bar | none | missing | |
| Move right in the side bar | Steps the icon right in the side bar | none | missing | |
| Move tab left | Reorders the tab within its group | none | missing | Drag only |
| Move tab right | Reorders the tab within its group | none | missing | Drag only |
| Float / Dock | Toggles a floating window | none | missing | `workspace.rs:599` `toggle_floating` and `tear_out_panel` have no callers outside `src/dock` |
| Lock layout (GLOBAL_TOGGLE_LOCK_LAYOUT) | Toggles the layout lock | no `register_handler` anywhere | missing | The menu-bar row (`menu_data.rs:533`) is Disabled too |
| About <plugin> | Opens the plugin's page in the plugin manager | none | missing | |
| Close | Closes the panel (Reference: closes the reference) | gpui-component `tab_panel.rs:823` `ClosePanel` → `group.close` | partial | Really closes. The label comes from gpui-component `locales/ui.yml` (not Fluent), it has no tab-close icon, it doesn't special-case Reference, and a Zoom row sits above it |
| Remove from the layout (missing plugin) | Forgets a missing plugin's dock | none | missing | |

**Panel-owned rows**

| Qt row | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- |
| Line editor ▸ (•) Show times | Time fields show times | none | missing | Rows are built in `src/editor/src/fields.rs:923`, but `EditorPanel::panel_options` (`src/editor/src/panel.rs:2559`) is never called |
| Line editor ▸ (•) Show frames | Time fields show frames | none | missing | Same |
| Reference ▸ Compare with reference | Runs the reference comparison | none | missing | No Reference dock panel. `src/panel-tabs/src/reference_comparison.rs:1543` is called only from a test |
| Automation ▸ Load script… | Opens the script file picker | none | missing | No Automation dock panel registered (`AutomationPanelView` isn't mounted) |
| Automation ▸ Refresh autoload scripts | Reloads the autoload folder | none | missing | |
| Automation ▸ Shortcuts in Settings… | Opens Settings › Hotkeys › Automation | none | missing | |
| Automation ▸ Clear runs (tail) | Clears the run history | none | missing | |
| Spellchecker ▸ [x] Ignore comments | Skips comment lines while checking | none | missing | `SpellCheckerPanel` has no `dropdown_menu` |
| Spellchecker ▸ [x] Ignore words in capitals | Skips all-caps words | none | missing | |
| Spellchecker ▸ Words added to dictionary… | Opens the added-words list | none | missing | Logic exists at `src/spelling-ui/src/panel.rs:165`, but no row reaches it |
| Grid ▸ Filtering ▸ Filter (GRID_FILTER) | Filters lines by the current criteria | no handler | missing | |
| Grid ▸ Filtering ▸ Turn off filtering | Clears the filter | no handler | missing | `grid-core/src/filtering.rs:244` has the logic, no command |
| Grid ▸ Filtering ▸ [x] Filter hides selected lines | Toggles filter-by-selection | no handler | missing | |
| Grid ▸ Filtering ▸ [x] Hide comments | Toggles hiding comments | no handler | missing | |
| Grid ▸ Filtering ▸ Hide lines with styles ▸ {dyn} | Per-style hide checks | none | missing | |
| Grid ▸ Filtering ▸ [x] Show unconfirmed | Filter keeps unconfirmed lines | no handler | missing | |
| Grid ▸ Filtering ▸ [x] Show untranslated | Filter keeps untranslated lines | no handler | missing | |
| Grid ▸ Filtering ▸ [x] Reverse filtering | Inverts the filter | no handler | missing | |
| Grid ▸ Filtering ▸ [x] Filter after loading subtitles | Re-applies the filter on load | no handler | missing | |
| Grid ▸ Filtering ▸ [x] Do not reset previous filtering | Adds to the existing filter | no handler | missing | |
| Grid ▸ Columns ▸ {11 column checks} | Shows/hides grid columns (GRID_HIDE_*) | no GRID_HIDE_* handler | missing | `src/panel-grid/src/view.rs:596` `toggle_column` exists without a menu |
| Grid ▸ Columns ▸ [x] Hide empty columns | Auto-hides empty columns | none | missing | |
| Grid ▸ Columns ▸ Reset column widths | Clears custom column widths | none | missing | |
| Grid ▸ [x] Ignore filtering in some actions | Toggles GRID_FILTER_IGNORE_IN_ACTIONS | `src/panel-grid/src/view.rs:2759` | missing | The handler is real, but no ⋯ row reaches it |
| Grid ▸ [x] Fold generated lines | Folds generated karaoke lines | none | missing | `view.rs:1063` `set_fold_generated` has no menu |
| Template editor ▸ Apply to the selected lines | Applies the template to the selection | none | missing | Template editor isn't a registered dock panel |
| Template editor ▸ Template language ▸ (•) karaOK / Aegisub 3.2.2 | Switches the template dialect | none | missing | |
| QC notes ▸ Import notes file… | Imports a notes file | none | missing | No QC notes panel in Rust |
| QC notes ▸ Import notes from the clipboard… | Imports notes from the clipboard | none | missing | |
| QC notes ▸ Export notes… | Exports the notes | none | missing | |
| QC notes ▸ Mark all as not done | Resets every note to open | none | missing | |
| QC notes ▸ Delete all notes… (tail) | Deletes every note | none | missing | |
| Explorer ▸ New subtitle file | Starts a new file in the folder | none | missing | `src/panel-explorer/src/explorer.rs:749` builds rows, but the crate isn't linked into the app |
| Explorer ▸ Refresh | Re-reads the project folder | none | missing | |
| Explorer ▸ [x] Group by name | Groups files by base name | none | missing | |
| Explorer ▸ [x] Show all files | Shows non-subtitle files | none | missing | |
| Node graph ▸ [x] Minimap | Toggles the graph minimap | none | missing | `NodePanelRegistration` is never registered. The flag lives at `src/node-panel/src/canvas.rs:265` |
| Video ▸ Seek on ▸ (6 radio choices) | Sets when video follows the selected line | none | missing | The policy is only read from settings (`src/panel-video/src/view.rs:505`) |
| Video ▸ Then play ▸ (4 radio choices) | Sets what plays after following | none | missing | Same |
| Plugin panel ▸ {dyn} plugin menu rows | Sends a `menu` event to the plugin | none | missing | `PluginWidgetPanelView` has no `dropdown_menu` |

### M2. Floating panel window ⋯

Rust: no ⋯ menu. `src/dock/src/floating.rs:222` draws a plain labelled **Dock** button in the floating header. `floating.rs:894` `floating_window_menu_items` and `workspace.rs:1237` `invoke_floating_window_menu` are never called. Nothing in the app can float a panel (see M1 Float/Dock), so a floating window only appears if a saved layout restores one.

| Qt row | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- |
| Dock | Docks the floating window back | `src/dock/src/floating.rs:222` (header button, not a ⋯ row) | missing | The action is real but sits on a visible button. It could count as partial if a button is acceptable |
| Close | Closes the floating panels | none | missing | The floating header has no Close |

### M3. Audio "More options" (audio toolbar ⋯)

Rust: no Rust menu. The audio panel's toolbar is a single summary text line (`src/audio-panel/src/view.rs:1571-1582`), with no buttons and no ⋯. Some actions can be reached only by hotkey through `view.rs:878-960`. Qt verified at `qt-final:src/ui/Main.qml:7775-8020`.

| Qt row | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- |
| {folded} 7 play rows (before/after mark, 500 ms ×4, to end) | Plays the region (AUDIO_PLAY_*) | hotkey only `view.rs:886-925` | missing | |
| [x] Apply changes automatically | Toggles auto-commit | none | missing | |
| [x] Go to the next line after applying | Toggles next-line-on-commit | none | missing | |
| Go to selection (AUDIO_GOTO) | Scrolls to the selection | hotkey only `view.rs:951` | missing | |
| (•) Line timing | Leaves karaoke mode | none | missing | |
| (•) Karaoke | Enters karaoke mode | none | missing | |
| [x] Auto split | Toggles karaoke auto-split | none | missing | |
| Split syllable at the cursor (AUDIO_KARAOKE_SPLIT) | Splits the syllable at the cursor | no handler | missing | |
| Switch long syllables between \k and \kf (AUDIO_KARAOKE_KF) | Converts long \k to \kf | hotkey only `view.rs:932` | missing | |
| [x] Tap to time (AUDIO_TAP) | Toggles tap timing | no handler | missing | |
| Tap options ▸ (•) Hold the key / (•) Press the key | Sets the tap gap mode | none | missing | |
| Tap options ▸ [x] Snap to vocal onsets | Toggles onset snapping | none | missing | |
| Tap options ▸ Speed ▸ (25–100 %) | Sets the playback speed | none | missing | |
| Tap options ▸ Calibrate latency… | Opens the tap calibration window | none | missing | |
| (•) Waveform | Shows the waveform | `audio.set_spectrum` (`src/app/src/audio_wiring.rs:434`) is automation-only | missing | |
| (•) Spectrum | Shows the spectrum | same | missing | |
| Frequency curve ▸ (•) Linear | Sets the spectrum curve | none | missing | |
| Frequency curve ▸ (•) Speech | Sets the spectrum curve | none | missing | |
| Frequency curve ▸ (•) Logarithmic | Sets the spectrum curve | none | missing | |
| Go to selection start (AUDIO_GOTO_START) | Scrolls to the selection start | hotkey only `view.rs:957` | missing | |
| Go to selection end (AUDIO_GOTO_END) | Scrolls to the selection end | hotkey only `view.rs:878-960` | missing | |
| [x] Auto-scroll | Toggles audio auto-scroll | none | missing | |
| [x] Sync with video | Toggles audio/video sync | none | missing | |

### M4. Line editor tag strip "More"

Rust: no Rust menu. `src/editor/src/panel.rs` (render from `:3385`) draws every tag button inline and never folds. `tag_strip_fold` / `open_folded_tag_menu` / `trigger_folded_tag_button` (`panel.rs:2410-2442`) are never rendered or called. Qt verified at `qt-final:src/ui/LineEditorStrip.qml:372-537`.

| Qt row | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- |
| Choose font… (EDITBOX_CHANGE_FONT) | Opens the font picker for the field | no handler | missing | |
| Colour rows ×4 (primary/secondary/outline/shadow) | Opens the colour picker for \1c–\4c | none | missing | |
| Paste all | Pastes the original into the translation | `src/editor/src/commands.rs:105` | missing | Only reachable by hotkey/command |
| Paste the selected text | Pastes the original selection into the translation | no EDITBOX_PASTE_SELECTION_TO_TRANSLATION handler | missing | |
| Comment out original | Comments out the original text | `src/editor/src/commands.rs:97` | missing | Only reachable by hotkey/command |
| [x] Unconfirmed | Toggles the line's unconfirmed flag | none | missing | |
| [x] Tags from original | Toggles moving tags from the original | none | missing | |
| Alignment ▸ (9 numpad positions) | Sets \an | none | missing | The inline `editor-alignment-button` exists, but there is no folded submenu |
| {dyn} custom tag buttons | Runs a folded tag button | none | missing | All buttons are inline (`panel.rs` "tagButton"), with no fold |
| Add a tag button… | Opens the tag-button editor | none | missing | The inline "+" (`addTagButton`) does it instead |

### M5. Original text "More"

Rust: no Rust menu. There's no Original text panel. `src/panel-layouts/src/translation.rs:517` `original_toolbar_layout` computes a fold but has no caller. Qt verified at `qt-final:src/ui/OriginalTextTools.qml:113-165`.

| Qt row | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- |
| Paste all | Pastes the original into the translation | `src/editor/src/commands.rs:105` | missing | |
| Paste the selected text | Pastes the selection into the translation | no handler | missing | |
| Comment out original | Comments out the original | `src/editor/src/commands.rs:97` | missing | |
| [x] Unconfirmed | Toggles the unconfirmed flag | none | missing | |
| [x] Tags from original | Toggles moving tags | none | missing | |

### M6. Styles panel "More"

Rust: no Rust menu. There's no Styles panel (only the Style manager). Qt verified at `qt-final:src/ui/StylesPanel.qml:337-384`.

| Qt row | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- |
| Apply to the selected lines | Applies the chosen style to the selection | none | missing | |
| New style… | Opens the Style manager on a new style | none | missing | |
| Edit style… | Opens the chosen style in the Style manager | none | missing | |
| Duplicate | Duplicates the chosen style | none | missing | |
| Style manager | Opens the Style manager at the row | STYLE_MANAGER command is a stub (`src/tools-ui/src/lib.rs:617-629`) | missing | The command stub only returns `{"panel": …}` |
| Delete | Deletes the chosen style | none | missing | |

### M7. Visual tool rail "More tools"

Rust: no Rust menu. `src/visual-overlay/src/views.rs:714` `VisualToolRail` renders all 14 tools without folding and is mounted only in tests (`src/visual-overlay/tests/visual_workflows.rs`). `VisualToolRailLayout` (`views.rs:284`) is unused.

| Qt row | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- |
| {dyn} folded tools (checked = active) | Selects a folded visual tool family | none | missing | The rail itself isn't in the app |

### M8. Title bar "More menus"

Rust: no Rust menu. `src/shell/src/menu_bar.rs:471` renders every top menu and never folds. `src/shell/src/title_bar.rs` has no menu.

| Qt row | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- |
| {dyn} folded menu titles | Opens that menu-bar menu in place | none | missing | |

### M9. Automation panel: script ⋯

Rust: no Rust menu. `src/automation-ui/src/panel.rs:853` `AutomationPanelView` has an inline reload button and no ⋯, and it isn't mounted in the app. `script_menu_row_ids` (`panel.rs:134`) is data only. Qt verified at `qt-final:src/ui/AutomationManager.qml:1605-1640`.

| Qt row | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- |
| Reload | Reloads the script | none | missing | `panel.rs:654` `begin_reload` logic exists |
| Edit script | Opens the script in the editor | none | missing | |
| Unload | Unloads the script | none | missing | `panel.rs:681` `unload` logic exists |

### M10. Style manager: list "More" (catalogue and document lists)

Rust: no Rust menu. `src/tools-ui/src/style_manager_panel.rs:1291` renders only a heading line and an empty state, with no lists. `ass_more_menu_items` / `store_more_menu_items` (`:1119-1131`) are data only. Qt verified at `qt-final:src/ui/StyleManager.qml:1270-1311`.

| Qt row | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- |
| Move to top | Moves the selected styles to the top | none | missing | `move_styles` logic exists (`:1040-1054`) |
| Move to bottom | Moves the selected styles to the bottom | none | missing | |
| Sort by name | Sorts the list by name | none | missing | |
| Delete unused styles (document list) | Deletes styles no line uses | none | missing | `:1056` `delete_unused_styles` has no caller |

### M11. Automation script dialog ⋯

Rust: `src/automation-ui/src/script_dialog.rs:3135` draws an `automationDialogMore` button with no click handler, and no menu exists. The dialog itself is never opened: `open_script_dialog_window` (`:3207`) has no caller. Row ids at `:1982`/`:2029` are data only. Qt verified at `qt-final:src/ui/AutomationDialog.qml:135-233`.

| Qt row | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- |
| (⋯ More options button) | Opens the menu | `script_dialog.rs:3135` | label-only | Rendered, but nothing happens on click. The dialog is also unreachable |
| Last used | Fills in the last-used values | none | missing | `fill_last_used` `:1794` |
| Presets ▸ {dyn presets} | Fills in a saved preset | none | missing | `fill_preset` `:1802` |
| Presets ▸ Save as preset… | Opens the save-preset popover | none | missing | |
| Presets ▸ Copy/Move to project/yours ▸ (4 tier submenus) | Copies or moves a preset between tiers | none | missing | `copy_preset`/`move_preset` `:1853-1858` |
| Presets ▸ Delete preset ▸ {dyn} | Asks, then deletes a preset | none | missing | |
| Reset to the script's values | Restores the script defaults | none | missing | `reset_all_to_script` `:1717` |

### M12. Shapes dialog ⋯

Rust: no Rust menu and no dialog UI. `src/visual-overlay/src/dialogs.rs:255` `ShapesEditorState` is state only, with no `Render`. Qt verified at `qt-final:src/ui/ShapesEditionPane.qml:525-557`, which also has tier rows the doc's M12 leaves out.

| Qt row | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- |
| Copy to project / Copy to yours | Copies the shape to the other tier | none | missing | Shown only when tiered |
| Move to project / Move to yours | Moves the shape to the other tier | none | missing | Shown only when tiered |
| Restore default shapes… | Asks, then restores the default shapes | none | missing | `visual-tools/src/shape_presets.rs:463` logic |
| Undo all changes | Reverts every edit in the dialog | none | missing | `shape_presets.rs:494` logic |

### M13. All tags dialog ⋯

Rust: no Rust menu and no dialog UI. `src/visual-overlay/src/dialogs.rs:318` `AllTagsEditorState` is state only. Qt verified at `qt-final:src/ui/AllTagsEditionPane.qml:735-768`.

| Qt row | What Qt does | Rust command / handler | Status | Notes |
| --- | --- | --- | --- | --- |
| Copy to project / Copy to yours | Copies the tag set to the other tier | none | missing | Shown only when tiered |
| Move to project / Move to yours | Moves the tag set to the other tier | none | missing | Shown only when tiered |
| Restore default tags… | Asks, then restores the default tags | none | missing | `visual-tools/src/all_tags_data.rs:959` logic |
| Undo all changes | Reverts every edit in the dialog | none | missing | `all_tags_data.rs:990` logic |

### ⋯ menu totals

| Menu | working | partial | stub | unwired | label-only | missing |
| --- | --- | --- | --- | --- | --- | --- |
| M1 Panel ⋯ (5 entry + 14 shared + 40 own = 59) | 0 | 2 | 0 | 2 | 0 | 55 |
| M2 Floating window ⋯ | 0 | 0 | 0 | 0 | 0 | 2 |
| M3 Audio More | 0 | 0 | 0 | 0 | 0 | 23 |
| M4 Line editor strip More | 0 | 0 | 0 | 0 | 0 | 10 |
| M5 Original text More | 0 | 0 | 0 | 0 | 0 | 5 |
| M6 Styles panel More | 0 | 0 | 0 | 0 | 0 | 6 |
| M7 Visual tool rail More | 0 | 0 | 0 | 0 | 0 | 1 |
| M8 Title bar More menus | 0 | 0 | 0 | 0 | 0 | 1 |
| M9 Automation script ⋯ | 0 | 0 | 0 | 0 | 0 | 3 |
| M10 Style manager list More | 0 | 0 | 0 | 0 | 0 | 4 |
| M11 Automation script dialog ⋯ | 0 | 0 | 0 | 0 | 1 | 6 |
| M12 Shapes dialog ⋯ | 0 | 0 | 0 | 0 | 0 | 4 |
| M13 All tags dialog ⋯ | 0 | 0 | 0 | 0 | 0 | 4 |
| **Total (129 rows)** | **0** | **2** | **0** | **2** | **1** | **124** |

Worst ⋯-menu gaps

- **Every panel's ⋯ is the wrong menu.** It's gpui-component's generic Zoom In/Out (not in Qt) + Close. No Hikari panel implements `Panel::dropdown_menu`, so all 40 panel-owned rows are gone, along with every layout row: Move panel…, the side-bar moves, Move tab left/right, Float/Dock and Lock layout.
- **No panel tab menu at all.** Right-click, Shift+F10 and the Menu key on a panel tab open nothing.
- **Panels can't be floated, moved or put in a side bar from any menu.** `toggle_floating`, `move_panel_to_sidebar` and `move_panel_to_dock` have no callers. The side-bar ⋯ and icon right-click emit `MenuRequested`, which nobody handles, so they'd be dead controls if a side bar ever had a panel. GLOBAL_TOGGLE_LOCK_LAYOUT has no handler anywhere.
- **The audio panel has no toolbar.** All 23 rows of the audio More menu are missing: plays, commit options, karaoke and tap options, waveform/spectrum/frequency curve, go to selection start/end, auto-scroll, sync. Only some of these can be reached by hotkey.
- **Grid ⋯ has no Filtering ▸ or Columns ▸.** GRID_FILTER*, GRID_HIDE_* and the filter checks have no handlers. Fold generated lines and Ignore filtering exist in code but have no ⋯ row.
- **Line editor tag strip never folds and has no More menu.** The fold code at `src/editor/src/panel.rs:2410-2442` is dead. Show times/Show frames rows are built (`fields.rs:923`) but never shown. There's no Original text panel, so M5 is gone too.
- **Whole panels behind ⋯ menus don't exist as Rust dock panels.** That covers Styles, Automation, Reference, Explorer, QC notes, Template editor and Node graph. Their ⋯ rows and the M6/M9 menus are all missing.
- **The Style manager renders only a heading.** Its list ⋯ (Move to top/bottom, Sort by name, Delete unused styles) isn't drawn, although the logic exists. The STYLE_MANAGER command is a `{"panel": …}` stub.
- **Automation script dialog.** Its ⋯ button is drawn with no click handler (label-only), and the dialog is never opened by the app (`open_script_dialog_window` has no caller). So presets, Last used and Reset can't be reached.
- **No overflow menus or dialog UI elsewhere.** The floating window has a bare Dock button, not a ⋯, and no Close. The visual tool rail and the menu bar never fold, so there's no More tools / More menus. The Shapes and All tags dialogs have no UI, so M12/M13 rows are missing.
