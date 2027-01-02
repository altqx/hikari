# Export as and Collect fonts in Quiet

How Export as and the font collector look in Quiet ([#1205](https://github.com/altqx/hikari/issues/1205)). What they write is [export.md](../export.md)'s and [fonts.md](../fonts.md)'s; this document says how they look, where the report goes and what a run looks like while it is out of sight. While an export, Collect fonts or a muxing run is going, Discord shows Exporting ([Discord presence settings](discord-presence.md#modes)).

The owner chose this design from the mode gate board on 2026-11-17 ("Batch 4 lgtm", Q751–Q755) and its Before export steps from their own board on 2026-11-18 (Q767–Q772); see [Decisions](#decisions). The app doesn't change until the code card lands.

## Export as

A panel, beside Find in its side bar the first time it opens ([ADR 0042](../adr/0042-the-document-stays-in-reach.md)). **File › Export as…** and every other way to it open and focus the panel. View › Panels › Export as shows, floats and closes it. It fits a side bar 300 wide without sideways scrolling; only a Lua filter's own settings grid may scroll sideways, inside its step.

**It follows the active Document.** Format, encoding, Lines, path, options and steps are kept for each Document while it is open, and a reload of the file keeps them too. Switching tabs shows the other Document's export, and the Document's name stands above **Export**. A path that is still the suggested one follows Save as.

**The form** has its labels above the fields, in `muted`: Format, Encoding, Lines (All, Selected, Shown as a segmented group with counts), Save to (the path in monospace, with **Browse…**, quiet, beside the label), Options (the format's check boxes) and Before export. srv3's styles are a list: each style has its name and Reset, its four shadow toggles, then Karaoke with the three current-word swatches.

**Exporting.** **Export**, or Ctrl+Enter anywhere in the panel, writes the Document as it is at that moment, also when it first asks. Questions stand above the button, in place of a message box: a file this Document's export didn't write, or that changed since it did, asks **Replace** or **Cancel**; characters the encoding can't hold ask **Write anyway** or **Cancel**. Cancel has the keyboard, and Esc cancels. Esc without a question goes back to the Grid. Exporting again over the same file doesn't ask.

**The report** (Q751). After Export, the form stays ready for the next export and the report opens under it, with **Hide**:

- a panel with a 1-unit `line` boundary, radius 6, with a header on `raised`: the `notice-warning` glyph and "Saved. 9 lines lost features SRT doesn't support." in semibold, and **Copy list** (quiet);
- one group per [kind](../export.md#the-report) that occurred, headed "Position · 2" in semibold, then one row per Line: its Grid row in `muted` monospace and what was lost;
- choosing a row, by mouse or with ↑ and ↓, selects the Line in the Grid, in the exported Document's tab; the chosen row has the `select` fill;
- when nothing was lost, one sentence on [`success` at 14 %](visual-language.md#semantic-appearance-tokens) instead;
- the notes about skipped Lines, steps and other files, then **Show in folder** (quiet).

When the panel shows another Document or is hidden, a notice says how it went, with **Show in folder**, and **Show report** when Lines lost something. A notice over the panel would only repeat the report and cover **Export**. A problem or a question that comes up out of sight posts a notice with **Open**.

A write that fails shows, above the button, the `notice-warning` glyph in `danger`, the reason ("Couldn't write sprite-fright.en.srt: the folder is read-only."), **Choose another folder…** and **Details**, which opens the full path and reason in place; Export stays.

## Before export

Q767–Q772 ([#1216](https://github.com/altqx/hikari/issues/1216) PM-4). Export as can run steps on a copy of the Document before it writes, as Aegisub's export filters do. The Document never changes.

**The row** (Q767). Under Options, **Before export** has **Add steps** (no recipe) or **Show steps** / **Hide steps** (quiet) beside its label, and under it the recipe's button, its **Project** or **Yours** chip, and "changed" in `muted` when the steps differ from the saved recipe. The default is **No steps**.

**The steps** open under the row in a panel with a 1-unit `line` boundary, radius 6. Its header on `raised` says "Run in this order on a copy; the Document doesn't change." in `muted`, with **Save recipe…** as a quiet split button. The steps are:

| Step | Command it runs | Settings |
| --- | --- | --- |
| Apply karaoke template | The built-in karaoke templater (`karaoke.apply_template`) | None beyond the file's templates |
| Remove tags | **Remove tags…** with Clean Tags rules, whole file ([AU4](../compatibility-decisions.md#au4-remove-tags)) | Remove tags' choices |
| Transform frame rate | Aegisub's Transform Framerate | Input frame rate with **From video**; Output Variable (the loaded timecodes) or Constant; Reverse the transformation |
| Set unknown styles to Default | Aegisub's Fix Styles | None |
| A Lua export filter | The script's `register_filter` function | The script's config dialog |

**Rows** (Q768). One row per step: a grip, an on box, the name (semibold when on, `muted` when off) and a one-line summary of its settings in `muted`, which starts with **Built-in** or **Lua · script.lua**, a settings button and ⋯ (Move up, Move down, Move to top, Reset settings). The settings open inline under the step, one step at a time; the open row has the `select` fill. HikariSub draws a Lua filter's config dialog inline, headed "Settings from sign-fx.lua" in `muted`.

**Order** (Q769). A new list follows Aegisub's priorities: Apply karaoke template and Lua filters by their priority (2000 for templaters), then Transform frame rate (1000), Remove tags (0) and Set unknown styles to Default (−5000). Dragging, Alt+↑/↓ or ⋯ reorders, and the recipe keeps the order.

**Recipes** (Q770). A recipe holds the steps, their order and their settings, not the format. Recipes are presets with [ADR 0030](../adr/0030-open-a-folder-as-a-project.md)'s tiers:

- the menu lists **No steps**, then "This project", then "Yours", then **From this file (Aegisub)**, **Save recipe…** and **Manage recipes…**;
- a project recipe hides your recipe of the same name, which shows struck through in `muted`;
- **Save recipe…** asks for a name and **This project | Yours**, This project by default in a Project; a name clash says so and the button reads **Replace**;
- a file's Aegisub `Export Filters` line shows as **From this file (Aegisub)**, and the last steps used are written back to it on the next save.

**A missing script** (Q772). A step whose Lua script isn't loaded, or whose Project script isn't trusted, stays in the list with its on box off and "sign-fx.lua isn't loaded · Export skips it" in `warning`. A line under the steps says "1 step won't run because its script isn't loaded." Export stays on.

**Running.** The progress line names the step: "Before export · Transform frame rate · step 3 of 3", then the write (Q752). After a clean export, one `muted` line under Q751's success line names the steps that ran: "Ran before export: Apply karaoke template (42 lines made), Sign blur pass, Transform frame rate."

**A failing step** (Q771). The export stops and nothing is written. Under the form, a panel with a header on `raised`: the `notice-error` glyph in `danger` and "Not saved. “Sign blur pass” failed on line 58." in semibold, with **Turn it off and export** and **Details** (the traceback), both quiet. Each step is a row: done with `karaoke-check` in `success` and what it did, failed with `notice-warning` in `danger` and the error in `danger` monospace, or "didn't run" in `muted`; the write is the last row. The footer says "Nothing was written, and the document is unchanged." with **Close** and **Export**.

**Lua steps** are the loaded scripts' `register_filter` filters ([C06-register-filter](../compatibility-decisions.md#c06-register-filter)).

## Collect fonts

Q754. The window and its command are named **Collect fonts** (today "Font collector"), as [text-style.md](text-style.md) names a window after the command that opens it. Action is **Check fonts | Copy to a folder | Link to a folder | Zip archive | Attach to subtitles** (PS-3, #1215: Link joins Q754's three, next to Copy because both fill a folder; PF-5, #1214: Attach comes last because it writes no file) and Save to with **Browse…**. The footer holds **Close** and **Start ▾** (primary), whose menu has **Start on all tabs**.

**Link to a folder** works as Copy to a folder (Save to, Browse…, the Replace / Keep existing / Cancel question, the incomplete label), but links each font file into the folder. Its hint is "Links each font file the subtitles use into the folder. The links break if the fonts move or are deleted."; with the MKV option on, a second line says "Fonts from the MKV file are copied: there's no file to link to." Start is **Link fonts**, the incomplete choice **Link it, labelled incomplete**, and the ready line "Ready to link into %1". A font with no file on this computer (an MKV attachment, a font handed over as bytes) is copied, and the summary says so. On Linux and macOS a link is a symlink to the absolute path. On Windows HikariSub tries a symlink (Developer Mode or an administrator), then a hard link (same drive only); if neither works the font isn't written and the folder gets the incomplete label.

**Attach to subtitles** puts each font file into the active tab's `[Fonts]` section, under Aegisub's `_0` name, as one undo step "Attach fonts". Its hint is "Adds each font file the subtitles use to their [Fonts] section, as one step you can undo." Save to, Browse… and "Write beside the subtitles" are disabled. The MKV option is disabled too, with the line "Not with Attach to subtitles: fonts in the MKV file already travel with the video." under it. Start on all tabs is disabled, and subtitles that aren't ASS are refused with "Attachments need ASS subtitles." The ready line is "Ready to attach to %1" with the subtitles' file name. Over the ready bar, each warning of the Attachments panel gets a `notice-warning` row in `warning`: a file over 10 MB, attachments that would total over 50 MB, and a font whose licence restricts embedding. Attach still goes on with every file. A font already attached under the same name asks "%n font(s) already attached to “%1”." with Replace / Keep existing / Cancel; Replace stays inside the one undo step. Start is **Attach fonts** and the incomplete choice **Attach it, incomplete**; nothing is labelled. The log says "Attached font “%1”." for each font and ends with "Undo removes them from “%1” in one step." There is no Show folder.

**The list** (Q753) replaces the log. A panel with a 1-unit `line` boundary, radius 6, with a header row on `raised` (Font and style, File, Lines) and one row per font and style:

| Status | Glyph | File column |
| --- | --- | --- |
| Found | `karaoke-check` in `success` | The file name in `muted` monospace |
| Missing | `notice-warning` in `danger` | "Not on this computer" in `danger` |
| Not linked (Windows) | `notice-warning` in `danger` | "Couldn't link: turn on Developer Mode, or use a folder on the font's drive" in `danger` |
| Made by the renderer | `notice-warning` in `warning` | The file and face, then "simulated bold" or "simulated italic", in `warning` |

The family is in semibold, its style after it in `muted`; Lines is how many Lines use it. Under the rows, in `muted`, a summary: "4 fonts · 1 missing · 1 made bold by the renderer. Copy to a folder copies 3 files." With Link: "4 fonts · 1 missing. Link to a folder links 3 files and copies 2 that have no file to link to." Before Start the list says "Start lists the fonts the subtitles use, and whether this computer has each one."

## Running

Q752. While an export or a collection runs, its panel or window shows a 2-unit `accent` progress line and what it's doing ("Writing sprite-fright.en.srt · 214 of 412 lines", "Checking · 2 of 4 fonts"; rows arrive as they're found), with **Stop** (quiet); Export and Start are disabled.

Closing the window, hiding the panel or switching to another tab leaves a run card at the bottom right of the main window: `panel`, radius 6, 340 wide, with the popup shadow; the mode's glyph and "Exporting" (or "Collecting fonts") in semibold and a hide button; what it's doing in `muted`; the progress line; **Stop** and **Open** (quiet), which reopens the window, or the Document's tab with the panel. The card goes when the run ends; the result is there when it's opened.

## Muxing

Q755. HikariSub has no muxing run today, so nothing is drawn for it. When one exists (a plugin or a later card), it uses the same run card and Discord shows Exporting.

## Discord

Presence shows **Exporting** (`exporting`). Its art is the `export` glyph on #C5CAE9 ([Art](discord-presence.md#art)).

## Decisions

The owner said "Batch 4 lgtm" to the mode gate board on 2026-11-17 ([#1209](https://github.com/altqx/hikari/issues/1209#issuecomment-6943248299)):

| Q | Decision |
| --- | --- |
| Q751 | Export as keeps its form and shows the report under it, grouped by kind; nothing lost is one success line |
| Q752 | Runs show progress in their window; closing it leaves a run card with Stop and Open |
| Q753 | Collect fonts lists one row per font with its status, file and Lines, and a summary |
| Q754 | The window is named Collect fonts after its command; Close and Start ▾ with Start on all tabs inside |
| Q755 | No muxing is drawn until a muxing run exists; then it uses the run card |

DS decided Link to a folder on 2026-11-24 as part of [#1215](https://github.com/altqx/hikari/issues/1215)'s approved parity row, with no owner question:

| Card | Decision |
| --- | --- |
| PS-3 | Link to a folder is the third Action, next to Copy; a font with no file is copied and the summary says so; on Windows a symlink, then a hard link, else the font isn't written |

The coordinator approved Attach to subtitles on 2026-11-25 as the last row of [#1214](https://github.com/altqx/hikari/issues/1214), with the Attachments panel's decisions:

| Card | Decision |
| --- | --- |
| PF-5 | Attach to subtitles is the last Action; it attaches to the active tab only, as one undo step; same-name fonts ask Replace / Keep existing; the MKV option is disabled with a line saying why; the Attachments panel's size and licence warnings show in the review, and Attach still goes on |

The owner said "yes to all lgtm" to the Before export board on 2026-11-18 ([#1209](https://github.com/altqx/hikari/issues/1209#issuecomment-6957457130)); the step names Remove tags and Set unknown styles to Default were approved with it:

| Q | Decision |
| --- | --- |
| Q767 | A Before export row in Export as; the steps open under it; No steps is the default |
| Q768 | One row per step with grip, on box, summary, source chip, settings and ⋯; settings inline, Lua dialogs drawn by HikariSub |
| Q769 | New lists follow Aegisub's priorities; drag, Alt+↑/↓ or ⋯ reorders; the recipe keeps the order |
| Q770 | Recipes hold steps, order and settings with ADR 0030's Project and Yours tiers; the file's Export Filters line reads as a recipe and is written back on save |
| Q771 | A failing step stops the export; the report lists each step's outcome with Turn it off and export and Details |
| Q772 | A step whose script isn't loaded or trusted stays, marked; Export skips it and says so |
