# Export as…

**File › Export as…** (`GLOBAL_EXPORT_SUBS_AS`, 5212) writes a copy of the editing target in another format, or an ASS copy. The open Document stays as it is: still ASS, with the same revision and the same file on disk. The one exception is changed srv3 style options, which are saved in it (below). The writer is `core::exportDocument` (`src/core/export.cpp`). It reads the editor's draft, so text typed but not yet committed is exported too.

## Which Lines go out
- Dialogue Lines only. Comments and unparsed lines are skipped and counted. An ASS export keeps them (below).
- **All**, **Selected** (the grid selection) or **Shown** (the rows the grid's filter and folds show).
- A Line with nothing visible left after conversion (a drawing, empty text) or with no duration is skipped and counted. Plain text keeps zero-length Lines, because it has no times.
- Timed formats are sorted by start time; plain text keeps document order.

## Before export
The steps, the order they run in and their settings, as Aegisub's export filters ([#1216](https://github.com/altqx/hikari/issues/1216), owner Q767–Q772; the panel is in [Exporting mode](ux/exporting-mode.md)). The engine is `application::runExportSteps` (`src/application/export_steps.cpp`).

| Step | Aegisub filter | Priority |
|---|---|---|
| Apply karaoke template | Karaoke template | 2000 |
| Transform frame rate | Transform Framerate | 1000 |
| Remove tags | Clean Tags | 0 |
| Set unknown styles to Default | Fix Styles | −5000 |

- A loaded script's `aegisub.register_filter` filters are steps too ([C06-register-filter](compatibility-decisions.md#c06-register-filter)). The list comes by priority, highest first; among equal priorities, the four above come first and the rest keep the order they registered in. A filter named after one of the four is that step: Apply karaoke template runs the templater's filter.
- The steps run on a copy of the Document, after the editor's draft and the srv3 style options. Only HikariSub's own formats run them; a plugin's format exports the open Document.
- A step that fails stops the run, nothing is written, and the steps after it don't run. A Lua step whose script isn't loaded is skipped and the export goes on (an untrusted Project script isn't loaded). A Lua step can't start while a macro runs.
- **Selected** and **Shown** keep the Lines the steps made, such as the templater's.
- Transform frame rate maps every time from the input frame rate's frames to the output's: a constant frame rate, or the video's or timecodes' frames (Variable). Reverse swaps them.
- **From this file (Aegisub)** reads the file's `Export Filters` line in `[Aegisub Project Garbage]`. After an export that ran steps, the next save writes the steps that were on back to it, by their Aegisub names, so Aegisub reads the same list. An export without steps leaves the line alone.
- Recipes are named step lists with their settings, without the format: `export.recipes`, with a Project's in `.hikari/presets.toml` ([Project tiers](project-tiers.md)).
- In the panel, the row's menu offers No steps, the recipes by tier, From this file (Aegisub), Save recipe… and Manage recipes…; **Add steps** starts a new list with every step off. Each step's settings open inline under it. A Lua filter's config dialog is drawn there by `ScriptDialogControls.qml`, the grid the automation dialog uses, asked of the script with the open Document read-only. Plugin formats hide the row.

## ASS
**Advanced SubStation Alpha (ASS)** writes a copy of the open Document as Save would write it now: script info, styles, comment Lines, attached fonts and graphics, and extradata. qt-final has no ASS export. The writer is `export_document` with `ExportFormat::Ass` (`src/export/src/ass.rs`), for the panel and for `GLOBAL_EXPORT_SUBS_AS` with a `path`.

- **Lines:** **All** keeps every Line, comments too. **Selected** and **Shown** keep only those Lines; the rest of the file stays.
- **Before export** steps run on the copy, as for the other formats.
- **The open file is safe:** exporting over the Document's own file is refused, also through a link, and the message points to File › Save. The suggested name is `episode.export.ass` for `episode.ass`.
- **Only for an ASS Document:** the panel doesn't list ASS for a Document in another format; use [Save as ASS](#save-as-ass).
- **What it leaves out:** the Active Line, the layout and the generator comment, which Save writes for the open Document.
- **Mux into the video** opens [Mux to MKV](ux/mkv-mux.md) with the written file once the export is done. The choice is remembered with the other options.

## Shared conversion
| ASS | Export |
|---|---|
| `\N` | a new row (`\|` in MicroDVD, MPL2 and TMPlayer; a space in plain text) |
| `\n` | a space, or a new row when `WrapStyle: 2` |
| `\h` | U+00A0 |
| `{…}` without tags | removed |
| an unclosed `{` | kept as text |
| `\i` `\b` `\u` `\s` `\c` `\1c`, `\r`, `\rStyle` | the format's own markup where it has one (below) |
| `\pos`, `\move` (its start), `\an`, `\a`, margins | WebVTT cue settings; SRT `{\anN}` |
| `\k` `\K` `\kf` `\ko` `\kt` | flattened; WebVTT timestamp tags when asked |
| `\p1` and up | the drawing is removed |

Spaces at the start and end of each row are trimmed, and empty rows are dropped, because a blank line ends a cue in SRT, WebVTT and SBV.

## Formats
| Format | Extension | Times | Carries | Options |
|---|---|---|---|---|
| Advanced SubStation Alpha (ASS) | `.ass` | as in the file | everything ([above](#ass)) | Mux into the video |
| SubRip (SRT) | `.srt` | `00:00:01,000`, CRLF | `<b>` `<i>` `<u>` (nested properly); `<font color>`; `{\anN}` | alignment tags (on), font colours (off), merge overlaps (off) |
| WebVTT | `.vtt` | `00:00:01.000`, LF | `<b>` `<i>` `<u>`; one `::cue(.Style)` rule per Style used (colour, alpha, font, bold, italic, decoration, outline as `text-shadow`, opaque box as `background-color`); colour tags as `::cue(.cRRGGBB)` classes; `line`/`position`/`align` from alignment, `\pos` and margins over PlayRes | positions (on), styles and colours (on), karaoke timestamps (off) |
| YouTube SBV | `.sbv` | `0:00:01.000,0:00:02.000`, CRLF | text only | merge overlaps |
| Plain text | `.txt` | none, LF | text only, one Line per row | times (tab separated), actor names |
| MicroDVD | `.sub` | frames at the chosen rate: the last one used for that file (for a file never exported, the last export's), else the video's, else 23.976 | `{y:i}` `{y:b}` `{y:u}` `{y:s}` and `{c:$BBGGRR}` for a whole row | frame rate, merge overlaps |
| MPL2 | `.txt` | deciseconds | `/` for an italic row | merge overlaps |
| TMPlayer | `.txt` | whole seconds, start only | text only | overlaps are always merged; an empty `hh:mm:ss:` clears the screen when no Line follows at once |
| TTML (IMSC1) | `.ttml` | `00:00:01.000`, or frames (`24f`) with `ttp:frameRate`; LF | IMSC1 text profile (`ttp:profile`); one `<style>` per Style used; `<span>` for tag changes (`tts:fontStyle`, `tts:fontWeight`, `tts:textDecoration`, `tts:color`); up to three regions (below) | Netflix timed-text style (off), times in frames (off), frame rate, language |
| DFXP | `.dfxp` | as TTML | as TTML, without the IMSC1 profile designator | as TTML |
| YouTube timed text (srv3) | `.ytt` | milliseconds, YTSubConverter's own conversion (below) | what YTSubConverter 1.6.5 carries | per-style options |

Plugins add formats of their own ([Formats](plugins.md#formats)). Each shows after the built-in ones as `<title> (<plugin>)`, with the Lines choice and the frame rate, and the plugin writes the file. Its report says only whether the file was written.

**Merge overlaps** cuts time at every Line start and end that falls inside a run of overlapping Lines. Each piece becomes one cue holding the Lines on screen during it: top-aligned Lines first, then middle, then bottom, then document order.

## TTML and DFXP
Both are TTML1 documents in UTF-8. The TTML one declares the IMSC1 text profile. `xml:lang` is the Language field (empty when left empty).

- **Styles:** each Style used becomes a `<style>`: `tts:fontFamily` (the font, then `proportionalSansSerif`), `tts:fontSize` as a percentage of the default font size (a 15th of PlayResY), `tts:color` with alpha, bold, italic, underline and strikeout. An outline becomes `tts:textOutline` in `em`, at most `0.1em` as IMSC1 requires. An opaque box (border style 3 or 4) becomes a `tts:backgroundColor` style on a `<span>` around the text. TTML1 has no shadow.
- **Regions:** IMSC1 forbids regions that overlap while shown, so the screen is split into a top, a middle and a bottom third of the area inside the margins most Lines use. Each Line goes into the third its alignment names (with `\pos`, the third its y falls in), with `tts:textAlign` left, centre or right. The report lists a Line as **Position** when it was placed this way approximately: it has `\pos`, or margins other than those most Lines use.
- **Times:** milliseconds by default. With **Times in frames**, times are frame counts (`24f`) at the chosen frame rate. `ttp:frameRate` is the whole rate, and NTSC rates (23.976, 29.97, 59.94) add `ttp:frameRateMultiplier="1000 1001"`.
- **Netflix timed-text style:** a stricter profile in the style of Netflix’s timed-text requirements. Times are in frames. Text stays white, in the default font and size, and centred, in a top region (`10% 10%`, `80% 40%`) or a bottom one (`10% 50%`, `80% 40%`). Only italics are kept; the report lists colour tags (**Colour**), bold, underline and strikeout (**Formatting**), and Lines moved to the top or bottom (**Position**).
- **Schema:** CI checks the TTML and DFXP goldens against the W3C TTML1 and IMSC1 schemas with xmllint (`linux-checks` in `rust.yml`; the schemas are in `tests/fixtures/export/ttml-schemas`). The `hikari-export` tests also check what the schemas can't: percentages, and regions inside the root and never overlapping.

## YouTube timed text (srv3)
srv3 is a port of [YTSubConverter](https://github.com/arcusmaximus/YTSubConverter) 1.6.5's ASS → srv3 conversion (MIT, credited in About and `licenses/ytsubconverter`). Its output is byte for byte what YTSubConverter writes, BOM included. The core is `core::srv3FromAss` (`src/core/srv3_*.cpp`). `core::exportDocument` feeds it the Lines as the video renderer sees them (`encodeAss` in renderer mode), leaving out `[Fonts]` and `[Graphics]`, because YTSubConverter refuses their encoded lines. The shared conversion above doesn't apply. When YTSubConverter refuses a script, nothing is written, and the panel shows its reason.

- **The port:** the strings are UTF-16 and the times are 100 ns ticks. C# `float` maths stays `float`, built with `-ffp-contract=off` on GCC. `Math.Round` is banker's rounding. Dictionary order follows .NET, and regexes run on PCRE2-16. YTSubConverter reads tags as `\\(\d?[a-z]+)` and ignores any name it has no handler for.
- **Goldens:** `tests/fixtures/export/srv3/golden` holds YTSubConverter's output for its samples, its own test files and Hikari's three export fixtures, each plain and with `StyleOptions.xml`. `tools/srv3-goldens/regenerate.sh` rewrites them with the pinned release on a pinned .NET 8 runtime; both are checked by hash. It needs network access and `xvfb-run`, and runs by hand.

### Style options
When srv3 is the format, Options shows one row per style that the chosen Lines use. **Show all styles** lists the rest.
- **Shadow** (Glow, Soft, Hard, Bevel, more than one allowed): how YouTube draws the style's shadow. The toggles are disabled when the style's Shadow is 0. A non-box outline is always drawn as a glow.
- **Karaoke**, with **current-word** text, outline and shadow colours. The swatches open the colour popover without Alpha and with **No colour**.
- **Defaults:** a style named like one of YTSubConverter's 15 built-ins (`YTGlow`, `YTSoftShadowBox`, `__ytbevel`, …) starts from its built-in options and is labelled "YTSubConverter". Every other style starts from a soft shadow with no karaoke, which is what YTSubConverter does without options. A dot and a Reset button mark a row that differs from its default.
- **Storage:** only rows that differ from their default are written, as `[Script Info]` keys numbered in style order and rewritten as one block (`core::setSrv3StyleOptions`):
  ```
  Hikari srv3 1: Karaoke-Romaji,glow+hard,karaoke,#FFE45C,#7A2BD8,
  ```
  - **Fields:** the style, the shadow types (`glow`, `soft`, `hard` and `bevel` joined with `+`, or `none`), `karaoke` or `-`, then the three colours (`#RRGGBB`, empty for No colour).
  - **Why numbered keys:** YTSubConverter reads Script Info as `^([\w ]+):`, so a key with a style name in it would make it refuse the file. It ignores these keys, and so do libass and Aegisub, which keeps them on save.
  - **Keys for missing styles:** keys naming a style the file doesn't have are kept.
- **When they're saved:** Export saves changed options as one undo step ("Set srv3 style options") and marks the file as changed. The report says how many styles changed.
- **Following the styles:** renaming a style in the Style manager or the Styles panel renames its key in the same undo step. Deleting a style removes its key (Clean up too), and duplicating a style copies it.

### Opening srv3 files
Open subtitles accepts `.ytt` and `.srv3` files (filter **YouTube timed text**). They're converted to ASS the way YTSubConverter converts them back, byte for byte (`core::assFromSrv3`, `src/core/srv3_import.cpp`). The file opens as an untitled ASS document with unsaved work, like imported lyrics; saving asks where to put the `.ass`.
- **What comes back:** YTSubConverter's ten `YT*` styles at 1280×720, with pens as `\fn` `\fs` `\b` `\i` `\u` colours and alphas, window positions as `\an` and `\pos`, text direction as `\ytdir` and `\ytvert`, ruby as `\ytruby`, offsets as `\ytsub` and `\ytsup`, packed text as `\ytpack`, and section times as `\k`.
- **The reader:** XML as .NET's `XmlDocument` reads it with whitespace kept (`src/core/srv3_xml.cpp`): whitespace-only text, CDATA and comments directly inside a `<p>` aren't sections; a `<timedtext>` in a namespace has no Lines. The encoding comes from the byte order mark, else UTF-8 with bad bytes replaced. Document type declarations are refused, where YTSubConverter would read them.
- **Refusals:** when YTSubConverter would refuse the file (broken XML, an unknown edge or offset type, a bad colour, a broken ruby sequence), nothing opens and the log says "Could not import … as YouTube timed text", with its reason.
- **Round trip:** exporting the fixtures and opening the result keeps every Line's text, its times to within a frame, and its italic, bold, underline and colours. Times move to frame boundaries and overlapping Lines come back split, as YTSubConverter writes them.
- **Goldens:** `tests/fixtures/import/srv3/golden` holds YTSubConverter's ASS for every export golden and for the files in `inputs/`; `regenerate.sh` writes them too.

## The report
Export as is a panel that follows the active Document ([Exporting](ux/exporting-mode.md#export-as)). An export writes the Lines as they were when it started, whatever changes meanwhile. When it stops to ask, the answer starts it again with the Lines as they are then. The report then lists every Line that lost or had something approximated, with its grid row; choosing a row selects that Line in the exported document. The report offers **Show in folder**; so does a notice, when the panel is out of sight. The kinds (`core::ExportLoss`):

| Kind | When |
|---|---|
| Drawing | `\p1` and up |
| Clip | `\clip`, `\iclip` |
| Transform | `\t` |
| Movement | `\move` (WebVTT keeps the start position) |
| Fade | `\fad`, `\fade` |
| Rotation | `\org`, or a non-zero `\fr` `\frx` `\fry` `\frz` `\fax` `\fay` |
| Font | `\fn` `\fs` `\fscx` `\fscy` `\fsp` |
| Outline | borders, shadows, `\be`, `\blur`, alphas, `\2c` `\3c` `\4c` |
| Colour | `\c` or `\1c` where the format or options can't carry it |
| Formatting | `\i` `\b` `\u` `\s` where the format can't carry them (SRT and WebVTT: `\s` only) |
| Position | `\pos`, or alignment other than bottom centre, where it isn't carried; in TTML and DFXP, placed in the nearest region |
| Karaoke | karaoke tags, except WebVTT with karaoke timestamps |
| Effect | `Banner;`, `Scroll up;`, `Scroll down;` |
| Merged | shown in a cue with an overlapping Line |

srv3 reports what YTSubConverter ignores. **Drawing** is `\p1` and up, **Clip** is `\clip` and `\iclip`, and **Rotation** is the `\fr…` tags, `\fax`, `\fay` and `\org`. **Font** covers `\fscx`, `\fscy` and `\fsp`. **Outline** is the border, shadow and blur tags. **Formatting** is `\s1`, **Position** is `\a`, **Karaoke** is `\kf`, `\ko` and `\K`, and **Effect** is Banner and Scroll.

## Text encoding
SRT, SBV, plain text, MicroDVD, MPL2 and TMPlayer exports have an **Encoding** row ([#1214](https://github.com/altqx/hikari/issues/1214)) with the encodings Reopen with encoding offers; UTF-8 is the default. WebVTT, TTML, DFXP and srv3 are always UTF-8, and ASS saves and exports stay UTF-8. A UTF-16 export starts with a byte order mark; any other drops the exporter's. When the encoding can't hold some characters, nothing is written yet: a question lists them (the first 40), and **Write anyway** writes each as the encoding's substitute character. The encoding is remembered with the other options; an export in an always-UTF-8 format keeps the one remembered.

## Save as ASS
Export as leaves the Document alone. To turn an SRT, WebVTT, SBV, MicroDVD, MPL2 or TMPlayer Document into ASS, use **File › Save as…**. For a Document in another format, it lists that format plus **ASS subtitles (\*.ass)**. A name ending in `.ass` also picks ASS. Choosing ASS first asks **Convert “…” to ASS before saving it?** and lists what changes. The list comes from a dry run of `core::convertDocument` with the **Settings › Conversion** options (frame rate or From video, style and catalog, new end times, time per character, tags at the start of each line, resolution): Lines given the conversion style, tags converted, times changed, sorting, and duplicates, empty Lines and markers removed. **Cancel** leaves the Document unconverted and saves nothing. **Convert to ASS** converts as one undoable step, "Subtitles conversion", writes the same list to the Log under "Save as ASS", then saves. If the frame rate is invalid, an error says so and nothing is converted or written. The save dialog on close asks the same way.

Subtitles › Conversion and its five commands (5020–5024, `GLOBAL_CONVERT_TO_*`) were removed in [#611](https://github.com/altqx/hikari/issues/611). Shortcut files and imported settings that bind them still load. The bindings are dropped with a Log notice that points to Save as (ASS) or Export as (other formats).

## Memory
The last format and options, the encoding included, are kept per document file in `export.choices` (at most 100 rows, last used first). Format ids are the ones `formats.list` gives (`plugin:<plugin id>/<format>` for a plugin's). The ids 0.1.0-beta.4 wrote, `txt`, `mdvd` and `tmp`, read as `text`, `microdvd` and `tmplayer`, in `export.choices` and in a Project's `[export]`; the next export or Project save writes the new id. Any other id that names no format today falls back to SubRip. A document without a remembered choice, or without a file, gets its Project's `[export]` default over the last export's ([Project tiers](project-tiers.md)).

## Tests
- `ExportSteps.*` (`hikari_application_export_steps_tests`): the order, the Export Filters line both ways, each built-in, Lua steps, a failing, refused or skipped step. `hikari_ui_project_windows_tests`: an export with steps changes only the copy, a failing step writes nothing, and the next save writes the Export Filters line. `PresetTiersTests::exportRecipesKeepTheirStepsInBothTiers` and `AutomationManagerUiTests::anExportFilterRunsWhileNoMacroDoes`. `hikari_ui_export_dialog_tests`: the row, a run, a failure turned off, a saved recipe and a step whose script isn't loaded.
- `hikari_core_export_tests`: goldens for every format on `tests/fixtures/export/{plain,karaoke,typesetting}.ass`, TTML in three variants (`.ttml`, `.dfxp` in frames, `.netflix.ttml`); read-back through the SRT and line-format loaders; every option; the report; and the TTML layout rules.
- `linux-checks` in `rust.yml`: the TTML and DFXP goldens against the W3C schemas, with xmllint.
- `hikari_core_srv3_tests`: byte-identical output on 21 inputs, plain and with 38 style options, the Hikari fixtures, refusals, and the style-option keys (read, write, defaults). The srv3 cases in `hikari_core_export_tests` cover the Lines choice, attachments, the report and the saved options. `Srv3Import.*` in the same binary: byte-identical ASS for 35 files, refusals, and the round trip on the fixtures.
- `ExportDialogTest::aTextExportTakesAnEncodingAndAsksAboutWhatItCannotHold`: the row shows only for formats that take an encoding, the question lists é and ☃ for Shift-JIS, Cancel writes nothing, and the choice is remembered. `TextEncoding.*` (`hikari_backends_text_encoding_tests`): the substitutes, the list of lost characters and the UTF-16 BOM.
- `hikari_application_document_files_tests` and `hikari_ui_open_reload_tests`: a `.ytt` opens as an untitled import, and a refused one names YTSubConverter's reason and changes nothing.
- `hikari_application_style_manager_tests`: srv3 options follow renames, deletions and copies.
- `src/tools-ui/tests/export_panel_ui.rs`: the panel at 300 wide, one form per Document, the unchanged Document, replacing a file, the report's links, the Lines choice, the memory, the TTML options (language, frames, Netflix style), and srv3: the conversion and its report, the style table, saving as one undo step, Reset, and Cancel.
- `hikari_ui_shell_tests`: `saveAsOffersAssForADocumentOfAnotherFormat`, `anAssFileNameConvertsWithTheDocumentsOwnFilter` and `storedConversionShortcutsAreDroppedWithANotice`; `hikari_application_hotkeys_tests` and `hikari_application_settings_import_tests` cover the retired commands.
