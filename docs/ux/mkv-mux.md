# Muxing to MKV

HikariSub muxes a video and its subtitles into a finished MKV, with the fonts collected and the chapters chosen, in 0.1.0-beta.8 ([#1572](https://github.com/altqx/hikari/issues/1572)). The owner decided it in five grilling rounds on 2026-12-01 (Q919–Q955; see [Decisions](#decisions)). The prior art is the [MKV muxing research](../research/mkv-muxing.md), and the engine is [ADR 0037](../adr/0037-the-mux-runs-mkvmerge-as-a-separate-program.md). The `.hss` blocks it reads and writes are in [hss.md](../formats/hss.md#chapter-id-start). The gate board is `evidence/w9-ds-1572` (`board-mkv-mux.png`), drawn in Quiet.

**A `.hss` is never muxed.** Only its compiled ASS goes into the MKV, as a subtitle track (owner, 2026-12-01).

**A mux is a recipe run on inputs** (Q926). The same recipe and the same inputs always give the same MKV, byte for byte (Q945). A `.hss` keeps its recipe in `[mux]` blocks, which a series can share through an included `series.hss`. A plain `.ass` keeps its recipe in the Project file. The window, the queue and the CLI all run recipes.

## Where it starts

Q919:

- **File › Mux to MKV…** (Global 5394) opens the [Mux window](#the-mux-window) for the active Document. Its recipe is loaded when it has one; otherwise the Project's preset fills it in.
- **Export as**, when the format is ASS, has a last step, **Mux into the video**, after its [Before export](exporting-mode.md#before-export) steps. With it on, Export writes the ASS and then opens the Mux window with that ASS as the subtitle track.
- **`hikarisub mux`** runs a recipe without a window ([The CLI](#the-cli)).
- **The Mux queue** side bar panel (panel 22) has **Mux all episodes** and **Mux changed episodes** in its header ([The queue](#the-queue)).

## The Mux window

One window with two views, **Simple** and **Advanced**, as a `seg` in its header (Q921). Switching keeps every choice (Q948). The window's footer has **Export recipe…**, **Save as template…** in the Simple view, the view's summary in `muted`, then **Add to queue** and **Mux** (primary).

### Simple view

Four steps in one column, each a card with a header and a one-line summary in `muted` when it's folded (Q948). The current step is open; a click on another opens it.

Every track row in the Video and Subtitles steps edits its **name** (a text field) and its **language** (the [BCP 47 picker](#languages)) in place. Flags and every other property stay in the Advanced view (owner, 2026-12-01).

| Step | Holds | Summary, folded |
| --- | --- | --- |
| 1. Video | The source video, with **Browse…**. Its tracks as rows picked by the preset's rules: a tick, the type glyph and codec, the name and the language. A source with no video track is refused | "ep04.mkv · 1 video, 2 audio (ja, en) kept" |
| 2. Subtitles | The subtitle tracks: this Document (compiled on the way if it's a `.hss`), any added `.hss` or `.ass` (**Add subtitles…**), and the source's own subtitle tracks ([Existing tracks](#existing-tracks)). Each row has a tick, its name and its language, and a note in `muted` saying where it comes from. Under the rows, the [font check](#fonts) | "2 subtitle tracks · 14 fonts, all found" |
| 3. Chapters | The [chapter picker](#chapters): `.hss` chapters, the video's chapters, or None | "12 chapters from ep04.hss" |
| 4. Output | The output path from the [name pattern](#output-names), the title, and Replace when the file exists | "mux/ep04.mkv · new file" |

A step with a problem shows it in its header: the `notice-warning` glyph and "1 font missing" in `warning`, or "No video" in `danger`. **Mux** and **Add to queue** stay on while warnings remain and turn off on an error.

### Advanced view

MKVToolNix's Multiplexer model, with every option (Q921, Q947):

- **The track tree**, on the left, 320 wide:
  - one root per input: the source video, each added file, and each subtitle track the window compiles;
  - under each root, its tracks, its chapters, its tags and its attachments;
  - each row has a tick (keep), the type glyph, the name and the language;
  - rows drag to reorder, and the order is the output's track order;
  - the header has **Add files…**, **Append files…** and ⋯. An appended file goes on where the source video ends, and shows under its tracks. Each kept track goes on with the one of the same number in the appended file, and mkvmerge says when the two don't fit. A track's delay goes for the appended files too. mkvmerge can't stretch a track of a video with appended files, so HikariSub refuses that. The appended file's chapters follow when the video's are used; its attachments aren't taken, and the font check covers its subtitles.
- **The property panel**, on the right, edits the selected row in groups:
  - General: name, language ([BCP 47](#languages)), the eight flags (Default, Enabled, Forced, Hearing impaired, Visual impaired, Text descriptions, Original, Commentary), tags, compression;
  - Timing: delay and stretch, default duration or FPS, timestamp file;
  - Video: display size, aspect, cropping, colour, mastering, projection, field order, stereo mode;
  - Audio: AAC SBR, reduce to core, remove dialogue normalisation gain;
  - Subtitles: character set;
  - Miscellaneous: cues and **Additional options** for this track.
- **Tabs** under the tree and panel: **Output**, **Attachments** and **Chapters**.
  - **Output:** destination, title, global tags file, segment info and segment UID, splitting (size, duration, timestamps, parts, frames, chapters), linking (previous and next UID), WebM mode, stop after the video ends, and **Additional mkvmerge options**, which the recipe keeps (Q947). mkvmerge numbers the parts of a split output (`ep04-001.mkv`), the checks before and after the mux look at every part, and a template doesn't keep the split. An empty choice (`split:`, `append:`) turns off what the series file sets. mkvmerge puts a subtitle line that crosses a cut only in the part where it starts; with `parts:`, a line that starts in a gap is in none.
  - **Attachments:** "From the inputs" and "Added", each row with a tick, name, MIME type, description and size. **Add attachment…** takes any file but a `.hss`, which it refuses: "A .hss can't go in the MKV. Add it as subtitles to mux its compiled ASS." Fonts the [font check](#fonts) adds show the `tag-font` glyph and "for subtitles".
  - **Chapters:** the [chapter picker](#chapters) and **Edit chapters…** to show the [Chapters panel](#the-chapters-panel).
- **Edit this file in place…** is in the Output tab ([Edit in place](#edit-in-place)).

### Existing tracks

Q922, Q940:

- **Video and audio** from the source are kept.
- **The source's subtitle tracks** stay listed, kept and not Default. Each can be unticked, reordered, renamed or flagged.
  - A track from an earlier HikariSub mux starts unticked, so the new one replaces it. It is found by the `HikariSub Source:` stamp in its header, or by being compiled from the same `.hss`. The row says "From an earlier mux · replaced".
  - Image subtitles (PGS, VobSub) pass through.
- **Attachments** are kept. Identical fonts are attached once, by content hash.
- **Everything** can be removed, reordered or edited.
- **Reading the source** (Q942): `mkvmerge -J` gives the tracks, flags, both languages, attachments and title. `mkvextract` gives the full chapter XML and the subtitle tracks' contents for the font check. Playback keeps using the media helper.

## Fonts

Q920, Q934, Q935, Q940:

- **Collected across every kept subtitle track**, with [Collect fonts](exporting-mode.md#collect-fonts)'s rules: the faces libass actually used, deduplicated by SHA-256, glyphs checked, then a render from the collected set alone. Each font is attached once.
- **The check** sits under step 2's rows, and on the Attachments tab: "14 fonts · all found" with the `karaoke-check` glyph in `success`, or the missing and substituted faces in `warning` with **Show** (it opens Collect fonts' list for this mux).
- **Fonts no kept track uses** start unticked and show "unused" in `muted` (Q940). That covers the source's old fonts too.
- **Restricted fonts** (`fsType` Restricted License) follow Collect fonts' Attach rule: listed in `warning`, attached only after the user ticks them.
- **Subsetting** is off by default (Q934). It is an Advanced option on the Attachments tab, **Subset fonts**:
  - a font with `fsType` bit 8 (No subsetting) is attached whole, with "can't be subset" in `muted`;
  - a subset font is renamed (name IDs 1, 4 and 6 get a hash prefix, kept to 31 characters), and only the muxed ASS is rewritten to the new names. The `.hss`, the user's `.ass` and the font files never change;
  - it keeps the glyphs of every character in the muxed script, with their vertical, ligature and other shaping forms;
  - a font goes in whole when its name is also used by a track or a font from the video, when it is a symbol font or shapes its text with tables that a subset loses, and when the tracks would look different with subsets. The end of the mux names the fonts that went in whole;
  - fonts that are already in the video stay as they are.
- **MIME types** (Q935): the current RFC 9559 types (`font/ttf`, `font/otf`, `font/collection`…) by default. The preset's **Legacy font types** switch writes `application/x-truetype-font` and `application/vnd.ms-opentype` for older players.
- **HikariSub's own reader** (`matroskaFonts`) is fixed to also accept `font/collection` and `font/sfnt` (Q935).

## Chapters

Q924, Q931–Q933:

- **The picker** (step 3, and the Chapters tab's header) has three choices for each output (Q931):
  - **`.hss` chapters**, off with "This file has no chapters" when the `.hss` has none;
  - **The video's chapters**, off with "The video has no chapters" when it has none;
  - **None**, which strips the chapters, even ones in the video.

  It starts on `.hss` chapters when there are some, then the video's, then None. A plain `.ass` Document has no `.hss` chapters, so that choice is off with "Convert to .hss to keep chapters with the subtitles".
- **`.hss` chapters** are `[chapter]` and `[edition]` blocks ([hss.md](../formats/hss.md#chapter-id-start)), with the full Matroska model (Q932): editions (default, hidden, ordered), nesting, names per language, and the hidden and enabled flags. Linked segments are a Future card.
- **Making chapters** in a `.hss` (Q931). The Chapters panel's ⋯ has:
  - **Import chapter file…** (Matroska XML or OGM text);
  - **From the video**, which copies the video's chapters in, with their editions;
  - **From Lines marked as chapters**, which reads Lines whose Effect is `chapter` or `chptr`, named by the text after the marker or the Line's text; the notice has **Delete lines** for those Lines;
  - **Every N minutes…**, a generator with a name pattern ("Chapter {n}").

  Chapters in an included `.hss` are dropped, with a note in Problems.
- **Chapters already there.** An import joins them as one undo step, and leaves out a chapter that starts where one is already. The notice says how many were added, kept and left out, with **Replace** (the new ones in place of the default edition's, or of all editions when the import has several) and **Undo**. Both do nothing once the file has a newer step. With toasts off, delete the old chapters in the Chapters panel to replace them.
- **Times** (Q933). With a video loaded, a chapter snaps to the start of its frame and is stored as the millisecond-rounded time mkvmerge writes for that frame. Variable frame rate goes through the timecodes. There is no 1 ms early shift.
- **On the seek bar**, each chapter of the default edition is a 1-unit tick in `muted`, with its name as the tooltip, as in [video-controls.md](video-controls.md).

### The Chapters panel

Panel 23 is where chapters are edited ([ADR 0042](../adr/0042-the-document-stays-in-reach.md)). Every change goes to the document at once, as one undo step; there is nothing to apply. It opens beside Find the first time. **Edit chapters…** in the Mux window and the `chapters.edit` command show the panel with a chapter selected: the one selected before, the one the video is in, or the first. In a file that isn't a `.hss`, the panel says so and has **Convert to .hss…**.

- **The list** is a tree with the start, the end when any chapter has one, the name, a warning glyph with a fault's reason read out, and the hidden glyph. Editions are rows when the file has more than one.
- **Editing in place.** A double-click on a name or time edits it. F2 edits the name; Tab and Shift+Tab go on to the start and the end. Enter or leaving the field keeps it, and Esc takes it back. A value that can't be used stays in its field with the reason below, and isn't applied. Undo and Save keep what is being typed first.
- **The buttons** are **Add chapter** (at the video's frame in the selected chapter's edition or parent, or a second after the selected chapter without a video), **Set start to video time**, **Go to chapter** and **Delete chapter**. **Add chapter here** (Video 2047) adds to the default edition.
- **The details** below the list take up to half the panel. For the selected chapter: **Hidden**, **Enabled** and a name per language ([BCP 47](#languages)) with **Add language**. For its edition: **Default**, **Hidden**, **Ordered** and its names. An edition made ordered gives each chapter without an end the next one's start, and the last one the video's end.
- **Moving.** Drag a chapter onto another chapter or an edition, or use the row's menu: **Nest**, **Move out**, **Move to edition ▸**, and **Move up** and **Move down** in an ordered edition. Other editions stay in time order.
- **Deleting** is at once, with the chapters inside; a toast names what went and has **Undo**.
- **⋯** has the imports above, then **Renumber names…** and **Shift times…** (both ask in the input box), **Snap to frames** and **Add edition**.

| Key | In the list |
|---|---|
| Up, Down, Home, End | Select |
| Enter | Go to the chapter |
| F2 | Edit the name |
| Insert | Add a chapter |
| Delete | Delete |
| Alt+Right, Alt+Left | Nest, move out (the other way round in a right-to-left layout) |
| Alt+Up, Alt+Down | Move in an ordered edition |
| Shift+F10, Menu | The row's menu |

## Languages

Q936:

- **BCP 47 everywhere.** Track, chapter and tag languages use a searchable picker. It matches codes, English names and names in the UI language, shows the canonical tag, and lists the Project's recent languages first.
- **Both elements are written.** mkvmerge writes `LanguageBCP47` and the legacy ISO 639-2 element. Reading prefers BCP 47.
- **A compiled `.hss` track's language** is its header `language:` field. A plain `.ass` track's language comes from the preset's rule, else `und`.

## Presets

Q923, Q937, with the owner's change that there is no separate mux file:

- **A preset holds rules, not tracks**, in HandBrake's model. The rules are applied to each new source.
- **The Project's presets** are in `.hikari/project.toml`: the `[mux]` table is the Project's default, and each `[mux.preset."<name>"]` table is a named one with the same keys. Personal presets are files in the User folder's `mux-presets/`, with the same keys. The Preset menu lists **This project**, then the named ones, then **Yours**.
- **What a rule holds:**

  ```toml
  version = 1                 # project.toml only: the file's first line

  [mux]
  output = "mux/{video}.mkv"
  title = "{title} – {episode}"
  chapters = "hss"            # hss, video or none: the picker's first choice when it's available
  legacy-font-types = false
  subset-fonts = false
  options = ""                # additional mkvmerge options

  [[mux.rule]]
  type = "audio"              # video, audio, subtitles or attachments
  language = "ja"             # optional; a BCP 47 prefix
  keep = true
  name = "Japanese"
  default = true

  [[mux.rule]]
  type = "subtitles"
  from = "source"             # the source's own subtitle tracks; "this" is the Document's
  keep = true
  default = false
  ```

  The first rule that matches a track sets it. Tracks no rule matches are kept with their own properties. `language` only selects tracks; `set-language` gives the track another language, such as `set-language = "pl"` for the Document's own subtitles.
- **In a Project that isn't trusted**, its presets can't add mkvmerge options, and their output stays inside the Project folder. The window says what was left out.
- **A `.hss` Document's `[mux]` blocks** hold the concrete picks: which tracks are kept and their properties ([hss.md](../formats/hss.md#mux-track-key)). A plain `.ass` Document's picks are in `project.toml`, under `[mux.files."<path from the Project root>"]`, with the same names and `track = [{ key = "this" }, …]`, one table with a `key` for each track, and `attachment = [{ name = "cover.jpg", file = "art/cover.jpg", sha256 = "…" }, …]`. **Mux** writes them while the Output step's **Remember these choices** is ticked, and only when they differ from the preset the window starts with. For a `.hss` that is one undo step. Writing them never removes a comment or a key HikariSub doesn't know, or a block except the one of an attachment you remove: when `project.toml` can't take the change without that, it stays as it is and the window says so. Tracks written by hand as `[[mux.files."<path>".track]]` tables are read, but only changed by hand. `legacy-font-types` and `subset-fonts` have no "off", so choosing a preset without them isn't remembered.
- **When the file isn't in a trusted Project**, its choices add no mkvmerge options and use no video, output or other file outside its folder, or outside the Project when it is in one. Nothing outside is looked at before you choose it. The window says what was left out.
- **Save as template…** (the Simple view's footer, and ⋯ in both views) turns the window's choices into a preset of rules (owner, 2026-12-01):
  - one rule for each track, matching source tracks by type and language (and `from = "source"` for the source's own), holding its tick, name and language, with the flags the window has;
  - the output pattern, title, chapter source, font settings and additional options as the preset's keys;
  - a dialog with **Replace "<current preset>"** or **New template** with a name, and **This project | Yours** for where it goes.

  The Preset menu then offers it for other episodes. A `.hss` episode's own `[mux]` blocks still override it.

## The queue

Q925, Q928, Q938:

- **The Mux queue** is a side bar panel (panel 22), in the tools side bar after Source control. Its strip tab has a badge with the number of pending and running jobs.
- **Rows:** the output name, the source in `muted`, a progress bar while running, and the state with its glyph: Pending, Running, Done, Done with warnings (`warning`), Failed (`danger`), Cancelled (`muted`), Being edited.
- **Per row:** **Cancel** while pending or running; **Retry** after Failed or Cancelled; **Edit**, which opens the job in the Mux window. The job stays in its place and waits, with any later one that writes the same file, until **Add to queue** replaces it or the window closes, which leaves it as it was; **Show in folder**; **Show log** (mkvmerge's output and the check's report).
- **One job at a time** by default. **Settings › Conversion › Muxing › Jobs at once** takes 1–4.
- **Saved across restarts** in the User folder. A job that was running starts again as Pending.
- **Header:** **Mux all** and **Mux changed**, the Mux all episodes and Mux changed episodes commands (Q928), then ⋯ with **Clear finished**, which removes every job that ended, but not one that is being edited. A line under it says what the last run queued: "Mux changed episodes: 3 queued · 9 up to date, skipped".
  - **Mux all episodes** queues every `.hss` in the Project that has a recipe, its own or included. It skips outputs that are up to date.
  - **Mux changed episodes** queues only the ones whose inputs changed since their output was made. An episode without an output isn't queued.
  - Both read the saved files. A file in the output's place, or in the place of any part of a split one, that HikariSub didn't mux is never replaced. An episode without a video, whose picked tracks or series file are gone, whose effects don't run here, or that makes the same file as another episode, isn't queued; the Log says why. It also names the open episodes with unsaved edits, which weren't muxed. When the Project's file or its preset can't be read, nothing is queued.
  - A queue that another running HikariSub holds is only shown. This one takes it over when that one quits.
  - **Up to date** means the output exists and holds the same input hash. That hash is the SHA-256 of the resolved recipe and the content of every input: video, subtitles, fonts, chapter files. HikariSub writes it into the output's global tags as `HIKARISUB_MUX_INPUT`. Video hashes are cached in the user cache folder by path, size and modified time.

## Running a mux

- **The plan.** The window, the queue and the CLI build the same plan from the recipe and inputs, then write it as an mkvmerge options file and run `mkvmerge --gui-mode @options.json` ([ADR 0037](../adr/0037-the-mux-runs-mkvmerge-as-a-separate-program.md)). Progress comes from `#GUI#progress` lines, and warnings from `#GUI#warning`.
- **Compiling.** Each `.hss` subtitle track is [compiled](../formats/hss.md#compiling) to ASS in a temporary folder first, with the generated-Line cache. Its templates, graphs and effects run as they do for the open file, with the size of the video that is muxed. A saved file's text is measured with its own fonts, then those attached to the video of its tab, else to the `video:` in its header, else to the video it is muxed with, then those of the font folders and the installed ones. A font that isn't in any of them is a warning, and so is a `video:` that can't be read then. The frame times and the sound come from the open video, for the open file and for a saved one that is open in a tab (Mux all, an added subtitle track). A file that isn't open gets the frame times of the `video:` in its header, or else of the video it is muxed with. A video is only read for blocks that need them. When there are none, the file isn't muxed. The message names the line, what is wrong there and what to do. Lua in a saved file runs when the file is in a Trusted folder or you allowed it before; the command line needs the folder or `--trust`. For the open file, the lines are made in the background, with **Cancel** in a message, and the window opens when they are there. mkvmerge only ever gets that ASS: no `.hss`, as a track or an attachment, reaches the plan.
- **Byte-identical output** (Q945). Every mux runs with `--deterministic <seed>`. The seed is the first 8 bytes, as an unsigned number, of the SHA-256 of the `.hss` header's `seed:` and `episode:`, joined by a NUL byte. A plain `.ass` uses its path from the Project root in place of the seed. The same inputs, recipe, HikariSub and MKVToolNix give the same bytes.

### Output safety

Q939:

- **The source is never overwritten.** A plan whose output is one of its inputs is refused: "The output would replace an input."
- **A temporary file first.** mkvmerge writes `<name>.partial.mkv` in the output folder. It is renamed to the output only after the check passes.
- **An existing output** asks first: "ep04.mkv already exists." with **Replace** and **Cancel**. The CLI refuses without `--force`.
- **A split output** asks before the mux about every file in the folder that has the name of a part (`ep04-001.mkv`, `ep04-002.mkv`, …), and names them all. Numbers from 1000 on, such as `ep04-1080.mkv`, count only when the mux makes them.
  - Only those very files are replaced. One that comes, or changes, while the mux runs is asked about again. In the queue, the question names what the other job makes.
  - The new parts are put in place together. After a stop, or when one can't be put in place, the old files are all there again and the unfinished parts are gone. A failed mkvmerge or check keeps the unfinished parts and names them.
  - After a crash in the middle, the next mux puts the old files back, or names the ones whose place is taken.
  - A link in a part's place is refused, whether the folder is trusted or not.
  - Older parts that this mux didn't replace stay, and the end names them: "Not from this mux: ep04-003.mkv".
  - An episode is up to date when all its parts are, from 001 to the highest one of its last mux. Missing last parts can't be told from the folder.

### The check after the mux

Q944:

- **Read back.** `mkvmerge -J` on the temporary file is compared to the plan: track count, order, types and codecs, names, languages, all flags, attachments (names, types, sizes) and the title.
- **Chapters** are read back with `mkvextract chapters` and compared, edition by edition.
- **Fonts.** Every subtitle track is rendered again with only the attachments read back from the file, as Collect fonts verifies.
- **Results.**
  - mkvmerge's exit code 1 makes the job **Done with warnings**. The warnings are in its log.
  - Exit code 2, or any mismatch, makes it **Failed**. The temporary file is kept, and the log names each mismatch: "Track 3: language expected `en`, found `und`."
  - Otherwise the job is **Done**, and `{crc32}` in the name is filled in by a rename now ([Output names](#output-names)).

## Edit in place

Q943. **Edit this file in place…** (the Advanced view's Output tab) changes the chosen MKV itself with `mkvpropedit`, without a remux and whatever the output's name is:

- **Only for header changes:** the title, track names, languages and flags, chapters, and adding, replacing or removing attachments. It is off with "Needs a full mux" when a track is added, removed or reordered, or something else is set that needs mkvmerge. Tags need it too, because mkvpropedit replaces the video's own.
- **Only what the user changed in this window** is written. What a template, the file's choices, a series file, an import or the font check set stays out, unless the user clicks it.
- **A question first:** "Change ep04.mkv itself?" with the file's full path and every change by name, and **Edit in place** and **Cancel**. A video that a job in the queue uses isn't edited.
- **A copy is changed, never the video.** HikariSub copies the video beside it, changes and checks the copy, and writes it to the disk. Only then the copy takes the video's place. The question says how much free space that needs, and the edit is refused without it. Until the copy is in place, **Cancel** leaves the video as it was.
- A video that is a link stays a link: the file behind it is changed. When the file has a second name (a hard link), the question says that the other name keeps the old version.
- **Quitting HikariSub** cancels an edit, or waits when the copy is already taking the video's place.
- **On Windows** a file that a program or HikariSub's player has open can't be replaced. This is checked before the copy is made: "Close the video first."
- **Back** after a failed check keeps what was typed.
- The check runs as after a mux. Everything that wasn't changed has to be as before.
- An output of HikariSub's that is edited in place still counts as up to date, so **Mux changed** leaves it alone.

## Recipes

### Export recipe

Q929, Q946. **Export recipe…** (the window's footer) writes, side by side, with each one ticked by default:

- **`<name>.mux.hss`**, a `.hss` holding only the `[mux]` blocks, which a series can include as its `series.hss`. It doesn't name the video, so each episode keeps its own;
- **`<name>.options.json`**, mkvmerge's `@options.json`, a JSON array of strings;
- **`<name>.command.txt`**, the same as one command line, quoted for a POSIX shell, or for PowerShell on Windows.

**Copy command** puts the command line on the clipboard once its files are written.

The recipe has every choice that differs from a mux without a preset, so it needs no preset either, and names files from its own folder. Its output and title keep their name parts (`{episode}`), so the next episode can include it. The JSON and the command line use the paths of this run, and the compiled ASS and the fonts in a folder beside them (`<name>.mux-files/`), so they run without HikariSub and make the same file.

A file that is there already is never replaced, except when the user agrees to it, or gives `--force`. The file dialog asks only about the file chosen there, so the window asks about the others.

### Import MKVToolNix settings

Owner addition after Q949. **Import MKVToolNix settings…** (Global 5399, and a button at the top of the Mux window) reads a MKVToolNix GUI `.mtxcfg` file into the window. What it sets goes over the file's own choices, and is remembered or exported like the user's. Both views name each imported file from outside the folder of the `.hss` or `.ass`, and the imported additional options, since a settings file from someone else can attach any file.

**The format**, read from MKVToolNix 104.0 (`release-104.0`, commit [`2836ac01a`](https://codeberg.org/mbunkus/mkvtoolnix/src/commit/2836ac01aa18cabf13fb37b9d2fc1afc5fb5408a/)):

- **Two encodings.** A file whose first byte is `{` is JSON, and one whose first byte is `[` is the older INI form. Saving always writes JSON (`src/mkvtoolnix-gui/util/config_file.cpp#L42-L74`).
- **Version.** A base group holds `version` (3 in 104.0) and `type` (`MuxConfig`). The GUI refuses a higher version and upgrades 1 and 2 (`util/config_file.h#L25`; `merge/mux_config.cpp#L293-L389`). HikariSub does the same, and reads both encodings.
- **`input`:** `files` and `attachments` as numbered groups with `numberOfEntries`, `trackOrder` as a list of object ids, and `firstInputFileName` (`merge/mux_config.cpp#L431-L475`, `#L519-L531`).
- **Each file:** `fileName`, `type`, `appended`, `additionalPart`, `appendedTo`, its `tracks`, `attachedFiles`, `additionalParts` and `appendedFiles`, the playlist fields, `probeRangePercentage`, and a `properties` group (`merge/source_file.cpp#L166-L192`).
- **Each track:** `id` (mkvmerge's track id), `type`, `muxThis`, `name`, `codec`, `language` (BCP 47), the flags and their `…WasSet` partners, `delay`, `stretchBy`, `defaultDuration`, `timestamps`, the video, colour, mastering and projection fields, `characterSet`, `cues`, the audio fields, `compression`, `tags`, `additionalOptions` and `attachmentDescription` (`merge/track.cpp#L369-L447`).
- **Each added attachment:** `fileName`, `name`, `description`, `MIMEType`, and `style` (all files or the first) (`merge/attachment.cpp#L26-L33`).
- **`global`:** `title`, `destination`, `destinationAuto`, `destinationUniquenessSuffix`, `globalTags`, `segmentInfo`, `splitMode`, `splitOptions`, `splitMaxFiles`, `linkFiles`, `segmentUIDs`, `previousSegmentUID`, `nextSegmentUID`, `chapters`, `chapterTitleNumber`, `chapterLanguage`, `chapterCharacterSet`, `chapterDelay`, `chapterStretchBy`, `chapterCueNameFormat`, `chapterGenerationMode`, `chapterGenerationNameTemplate`, `chapterGenerationInterval`, `webmMode`, `stopAfterVideoEnds` and `additionalOptions` (`merge/mux_config.cpp#L477-L563`).

**What maps:**

| `.mtxcfg` | Recipe |
| --- | --- |
| The first file with a video track | The source video |
| Other files | Added inputs, with their tracks |
| Track `muxThis`, `name`, `language`, the eight flags (only where they differ from `…WasSet`, the source's own), `delay`, `stretchBy`, `defaultDuration`, `timestamps`, `characterSet`, `cues`, `compression`, `tags`, the video, colour, mastering, projection and audio fields, `additionalOptions` | The same track properties |
| `trackOrder` | Track order |
| `attachments` and `attachedFiles` (`muxThis`) | Added and kept attachments |
| `title`, `globalTags`, `segmentInfo`, `segmentUIDs`, `previousSegmentUID`, `nextSegmentUID`, `linkFiles`, split fields, `webmMode`, `stopAfterVideoEnds` | Output |
| `additionalOptions` (global) | Additional mkvmerge options |
| `destination` | The output name, made relative to the `.hss` or `.ass` |

**What doesn't map**, listed under the window's header, and kept as Additional options where mkvmerge has an option for it:

| `.mtxcfg` | Kept as |
| --- | --- |
| `chapters` (a file), `chapterLanguage`, `chapterCharacterSet`, `chapterDelay`, `chapterStretchBy`, `chapterCueNameFormat` | `--chapters …` and its options, and the chapter picker set to **None**. The Chapters panel imports the file as `[chapter]` blocks |
| `chapterGenerationMode`, `chapterGenerationNameTemplate`, `chapterGenerationInterval` | `--generate-chapters …` and `--generate-chapters-name-template …` |
| `chapterTitleNumber`, `audioEmphasis` | Not kept |
| `appendedFiles` | The video's are `append:` files. Those of another file aren't kept |
| `additionalParts` | Not kept |
| `isPlaylist`, `playlistFiles` (Blu-ray playlists) | Not kept: the import says "Playlists aren't supported" |
| `destinationAuto`, `destinationUniquenessSuffix`, `firstInputFileName`, `probeRangePercentage`, `setAspectRatio`, `…WasPresent`, `aacSbrWasDetected`, `size` | GUI state, not kept |
| A file that is missing, that no relative path leads to, or on a network share where neither the settings file nor the `.hss` or `.ass` is | Not kept |

## Output names

Q927, Q949:

- **The pattern** is the preset's `output`, or the recipe's `output:`. The default is `{video}.mkv` in a `mux/` folder beside the `.hss` (or the `.ass`).
- **Tokens:**
  - `{video}`: the source video's name without its extension;
  - `{hss}`: the `.hss` (or `.ass`) name without its extension;
  - `{episode}`: the `.hss` header's `episode:`;
  - `{title}`: the `.hss` `title:`;
  - `{lang}`: the first subtitle track's language;
  - `{height}`: the video's height, as in `1080`;
  - `{crc32}`: the output's CRC-32 in 8 uppercase hex digits, filled in by a rename after the check.
- **Typing one** in the output or the title works too, in both views. The summary shows the name it gives, and the file, a recipe and a template keep the token. Braces in the name of a file or a folder that was there already stay text.
- An unknown token is an error in the Output step: "Unknown name part {resolution}".

## MKVToolNix

Q941:

- **Windows.** The installer and the portable zip ship the latest MKVToolNix release's `mkvmerge`, `mkvextract` and `mkvpropedit` (104.0 today), pinned with SHA-256 checksums and moved to each new release. A system MKVToolNix 54.0 or newer is used first when it is found.
- **macOS and Linux** use the system install. When it is missing or older than 54.0, the Mux window shows an install card: "MKVToolNix 54.0 or newer is needed to mux." with the platform's install line and **Locate…**.
- **Settings › Conversion › Muxing › MKVToolNix folder** takes a custom path. The row shows the version found.
- **The licence.** MKVToolNix is GPL-2.0, and HikariSub runs it as a separate program ([ADR 0037](../adr/0037-the-mux-runs-mkvmerge-as-a-separate-program.md)). Each Windows release ships `licenses/mkvtoolnix/COPYING` and a notice naming the version and where its source is. Each GitHub release has the matching MKVToolNix source tarball as an asset.
- **Versions.** HikariSub reads `mkvmerge -J` output from 54.0 on, and refuses older versions with the install card. **Legacy font types** needs 67.0 or newer; with an older one the switch is off, with the version it needs. Turning a track's Enabled flag off needs 65.0, and **stop after the video ends** needs 76.0. Edition names are left out of the MKV before 71.0, which refuses a chapter file with them.

## The CLI

```
hikarisub mux <file.hss|file.ass> [-o <out.mkv>] [--video <file>] [--preset <name>] [--force] [--dry-run] [--trust]
hikarisub mux --all [<folder>] [--preset <name>] [--jobs <1-4>] [--force] [--dry-run] [--trust]
hikarisub mux --changed [<folder>] [--preset <name>] [--jobs <1-4>] [--force] [--dry-run] [--trust]
hikarisub mux --export-recipe <file.hss|file.ass> [-o <name>] [--video <file>] [--preset <name>] [--force] [--trust]
hikarisub mux --import-mtxcfg <file.mtxcfg> -o <recipe.mux.hss> [--force]
```

- It runs without a window or a display, and uses the same plan, check and queue rules (Q925, Q938). It reads the saved files, and the settings of the app: the MKVToolNix folder, the font folder, the trusted folders and the language of its messages.
- The video is `--video`, or the one that the file's choices name, or the `video:` of a `.hss` header. When `--all` or `--changed` finds nothing to mux, it says why. `--preset` takes a Project preset by its name, or else a personal one.
- `--all` and `--changed` run the [queue](#the-queue)'s list in the folder (the current one by default), one job at a time unless `--jobs <1–4>` is given.
- An output that exists is refused without `--force`. A subtitle file, and a file the mux is made from, is never replaced. With `--all` and `--changed`, an earlier mux of HikariSub's is replaced, and `--force` also replaces files it didn't make. An up-to-date output is always skipped.
- `--dry-run` prints the output, the tracks and the mkvmerge command line, and says when the output exists already. It muxes nothing.
- **Exit codes:** 0 done, 1 done with warnings, 2 failed. With several episodes it is the worst one. Something left out of a file's choices, effects that don't run here, or a font that isn't right, is a warning. With `--all` and `--changed` an episode with one of the first two fails, and so does one that makes the same file as any other episode of the Project. A folder that isn't there, and a Project file or preset that can't be read, end the run before it starts. Messages are `path: message`, one per line.
- `--trust` treats the folder as trusted for this run: its presets may add mkvmerge options and write outside it.
- Ctrl+C stops the run and removes its unfinished file. Ending the command does the same on Linux and macOS, and so does closing its terminal on Linux; `nohup` keeps it running. Closing the terminal on Windows or macOS can leave the unfinished file, which the next mux of that output removes.
- It never changes the app's settings. When a settings file can't be read, it says so and ends.

## Keys

| Id | Command | Context | Default key |
| --- | --- | --- | --- |
| 5394 | Mux to MKV… | Global | none |
| 5395 | Mux queue (show the panel) | Global | none |
| 5396 | Mux all episodes | Global | none |
| 5397 | Mux changed episodes | Global | none |
| 5398 | Chapters (show the panel) | Global | none |
| 5399 | Import MKVToolNix settings… | Global | none |
| 2047 | Add chapter here | Video | none |

The next free ids are Global 5401 and Video 2048. The part that adds each key checks at its main merge and recounts the rows `hotkeys_tests` and `settings_import` expect.

## Icons

New roles on the 16-unit grid ([icons.md](icons.md)), checked with the gate's icon role check when they land: `mux` and `mux-queue`. `chapters`, `tag-font`, `karaoke-check` and the `notice-*` roles exist already.

## Implementing

Eight PR-sized parts, all in 0.1.0-beta.8. Parts 1 and 2 start at once. New strings follow [the translations rule](../localisation.md), and RF reviews each part with a UI against this document and the gate board.

| Part | What | Needs | Done when |
| --- | --- | --- | --- |
| 1. MKVToolNix | Finding MKVToolNix (system first, 54.0 or newer; Settings › Conversion › Muxing; the install card); the Windows bundle with checksums, the GPL-2 notice and the source tarball asset; `mkvmerge -J` and `mkvextract chapters` readers into a `MuxSource` model; the options file writer; running `mkvmerge --gui-mode` with progress, warnings, exit codes and cancel | none | Tests read fixture `-J` JSON from MKVToolNix 54.0 and 104.0, and chapter XML, into the model, write options files for fixture plans and compare them to goldens, and run a fake mkvmerge for progress, warnings, exit codes 0, 1 and 2, and cancel. On the Winix VM, the installer and the portable zip hold the three programs with matching checksums, and a system 104.0 is preferred |
| 2. Chapters in `.hss` | The `[edition]` and `[chapter]` blocks (reader, writer, round trip); chapters on the seek bar; the Chapters panel (23) and Add chapter here (2047); the chapter editor; import from XML, OGM, the video, Lines marked as chapters, and Every N minutes; frame snapping; chapters in includes dropped | #859 part 1 | Tests round-trip fixture chapter blocks; import fixture XML and OGM files to the expected blocks; snap to frames at CFR and through a VFR timecodes file to mkvmerge's rounded times; read chapter Lines; generate by interval. RF has shots of the panel and the editor in four themes |
| 3. Recipes and presets | The `[mux]`, `[mux-track]` and `[mux-attachment]` blocks with series overrides by key; `episode:`; `project.toml [mux]` presets with rules and `mux-presets/`; `[mux.files]` for `.ass`; the plan builder; output name tokens; the `--deterministic` seed | 1, #859 part 1 | Tests build plans from fixture recipes and presets: rules matching, an episode overriding a series track by key, a dropped track, the tokens, a plain `.ass` recipe from `project.toml`, and the seed. Two runs of a fixture mux give the same bytes |
| 4. The Mux window | Simple view's four steps with summaries; Advanced view's tree, property panel and tabs; existing tracks (Q940); fonts with the check, unused fonts, restricted fonts, subsetting and MIME types; the chapter picker; languages; File › Mux to MKV… (5394); Export's Mux into the video step; the `matroskaFonts` fix | 1, 3; 2 for the picker | `hikari_ui` tests drive both views over fixture MKVs (Sprite Fright or fixtures only): switching keeps choices, an earlier HikariSub track starts unticked, unused fonts start unticked, a restricted font waits for its tick, a No-subsetting font is attached whole, the picker's greyed choices, name and language edits in the Simple view, and Save as template replacing the current preset and making a new named one that the Preset menu lists. RF has shots in four themes against the gate board |
| 5. Running and checking | Output safety (temp file, refusal, Replace); the check after the mux (`-J`, chapters, fonts re-rendered); Done with warnings and Failed with the kept temp file; the `{crc32}` rename | 1, 3 | Tests over fixture muxes: an output equal to an input is refused, an existing output asks, a forced mismatch fails and keeps the temp file, exit code 1 gives Done with warnings, the font render from read-back attachments, and the CRC rename |
| 6. The queue | Panel 22 with its badge, states and row actions; Jobs at once; saved across restarts; Mux all and Mux changed with `HIKARISUB_MUX_INPUT` and cached video hashes; keys 5395–5397 | 5 | Tests: a restart keeps pending jobs and restarts a running one; Edit takes a job back; two jobs at once; Mux changed skips an up-to-date output and reruns one whose subtitle changed |
| 7. Recipes in and out | Export recipe (`.mux.hss`, `@options.json`, the command line, the files folder); Import MKVToolNix settings (5399) for JSON and INI `.mtxcfg`, versions 1–3, the Not imported box; Edit in place with mkvpropedit | 3, 4 | Tests: an exported options file runs in mkvmerge to the same bytes as the app's mux; fixture `.mtxcfg` files (JSON and INI, versions 1, 2 and 3, made with MKVToolNix GUI 104.0 and older) import to the expected recipe and Not imported list; an in-place edit of title, names, flags and chapters passes the check |
| 8. The CLI | `hikarisub mux` with every form above, `--jobs`, `--dry-run`, exit codes | 6, 7 | Tests run each form against fixtures with no display, check exit codes, and compare `--dry-run` output to goldens |

## Decisions

The owner decided [#1572](https://github.com/altqx/hikari/issues/1572) in five rounds on 2026-12-01, then Q950–Q955 and the Simple view change after the gate:

| Q | Decision |
| --- | --- |
| Q919 | Starts from File › Mux to MKV…, a last step in Export, or `hikarisub mux` with a preset |
| Q920 | Several subtitle tracks in one mux (`.hss` compiled on the way, or `.ass`); fonts collected across all of them, each attached once |
| Q921 | One window with a Simple and an Advanced view; switching keeps the settings |
| Q922 | Source video and audio kept; its subtitles kept, not default; attachments kept, identical fonts deduplicated; everything removable, reorderable and editable |
| Q923 | Presets shared in the Project, personal ones in the User folder (moved into `project.toml [mux]` by the owner's change) |
| Q924 | `.hss` chapters as `[chapter id] start` blocks with names per language; on the seek bar and in a panel; import from MKV, XML or OGM; written by the mux |
| Q925 | A background Mux queue panel with progress, cancel and retry; the CLI does the same |
| Q926 | A `.hss` holds the recipe in `[mux]`; a series recipe in an included `series.hss`, overridden per episode by track key; plain `.ass` recipes in the Project file; repeatable |
| Q927 | An `episode:` header field filled from the file name; paths and names use tokens |
| Q928 | Mux all episodes and Mux changed episodes, skipping up-to-date outputs by hashing the inputs; `--all` and `--changed` |
| Q929 | Export recipe saves the `[mux]` blocks as a standalone `.hss` |
| Q930 | mkvmerge as a separate program; never linked in |
| Q931 | A chapter source picker per output: `.hss` chapters, the video's, or None; other sources become `[chapter]` blocks; chapters in includes dropped |
| Q932 | The full Matroska chapter model in `.hss`; the Simple view shows the default edition flat; linked segments a Future card |
| Q933 | Chapters snap to frame starts at mkvmerge's ms-rounded times, VFR through timecodes; no early shift |
| Q934 | Subsetting off by default, an Advanced option; `fsType` bit 8 fonts whole; subset fonts renamed in the muxed ASS only; restricted fonts as Collect fonts' Attach rule |
| Q935 | Current RFC 9559 font types by default, a preset switch for legacy ones; the app's reader accepts `font/collection` and `font/sfnt` |
| Q936 | BCP 47 everywhere with a searchable picker; both elements written; the `.hss` `language:` is the track language |
| Q937 | Presets hold rules in `project.toml [mux]`; a `.hss` `[mux]` holds concrete picks |
| Q938 | One job at a time by default (1–4), saved across restarts, six states, Edit takes a job back; the CLI runs the same list |
| Q939 | Never overwrites the source; temp file and rename; refuses an input as output; asks before replacing, `--force` in the CLI |
| Q940 | Existing subtitle tracks listed and kept, not default; an earlier HikariSub track starts unticked; fonts rebuilt from kept tracks, unused ones unticked; other attachments kept; image subtitles pass through |
| Q941 | Windows ships the latest MKVToolNix, pinned and moved each release; a system 54.0 or newer is used; install card on macOS and Linux; a custom path; GPL-2 notice and source tarball |
| Q942 | `mkvmerge -J` and `mkvextract` read the source; playback stays in the media helper |
| Q943 | Edit this file in place through mkvpropedit, header changes only, with a warning; Default flags set explicitly |
| Q944 | Read the output back and compare it to the plan, chapters and fonts too; exit code 1 is done with warnings; a mismatch fails and keeps the temp file |
| Q945 | Every mux with `--deterministic`, seeded from `seed:` and the episode |
| Q946 | Export recipe also writes `@options.json` and a command line |
| Q947 | The Advanced view has every option of MKVToolNix's Multiplexer, with Additional mkvmerge options kept in the recipe |
| Q948 | The Simple view's four steps with one-line summaries, ending in Mux or Add to queue |
| Q949 | Output name tokens, `{crc32}` filled by a rename after the check; default `{video}.mkv` in `mux/` |
| Owner addition | Import MKVToolNix GUI `.mtxcfg` files; what doesn't map is listed and kept as Additional options where possible |
| Q950 | Up to date is read from the input hash the mux writes into the output's global tags as `HIKARISUB_MUX_INPUT` |
| Q951 | The `--deterministic` seed is the first 8 bytes of SHA-256 of `seed:`, a NUL byte and `episode:`; a plain `.ass` uses its path from the Project root in place of `seed:` |
| Q952 | mkvmerge writes `<name>.partial.mkv` in the output folder, renamed after the check |
| Q953 | `{height}` is an output name token, as Q927 named it |
| Q954 | Every chapter in an ordered edition needs an `end:` |
| Q955 | **Legacy font types** needs MKVToolNix 67.0 or newer, and is off on older ones |
| Owner (12-01) | Simple edits track name/language; Save as template |
| Owner (12-01) | A `.hss` is never muxed into the MKV, only its compiled ASS |
