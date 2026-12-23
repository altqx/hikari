# The `.hss` Grid and karaoke editing

How the Grid shows the [HikariSub Source File](../formats/hss.md)'s kinds of data, and how karaoke blocks are edited ([#859](https://github.com/altqx/hikari/issues/859), Q900–Q902). The Grid's painting and interaction stay as [subtitle-grid.md](subtitle-grid.md) and [ADR 0003](../adr/0003-painted-subtitle-grid.md) say. This page adds row kinds. The gate board is `evidence/w9-ds-859` (`board-hss-grid.png`), in four themes.

## One Grid for `.hss` and `.ass`

- **`.ass` uses the same Grid** (Q902). Its kinds are inferred from Comment and Effect, as [ASS import](../formats/hss.md#ass-import) infers them. There's no classic mode.
- **Rows are Lines, comment Lines and Karaoke blocks** (Q900). Templates, graphs, effects and motion live in their editors (the Template editor, the Node effects mode, the gradient, layers, frames and motion tools), not as rows. In an `.ass`, the template, code and graph Comment Lines leave the Grid the same way.
- **Kinds are a typed role.** `LineTableModel` exposes a `RowKind` role (Line, comment Line, karaoke, karaoke part, group header, generated run, generated Line, included Line), replacing the magic-int roles flagged `MUST KILL` (`src/ui/line_table_model.h`).

## Row kinds

| Kind | Look | Behaviour |
| --- | --- | --- |
| Line | As today | As today |
| Comment Line | The `gridComment` background and `commentInk` text, as today | Shown in its place; not rendered; **Turn into a note** in the context menu |
| Karaoke block | The Text column draws its syllable strip: one box for each syllable, as wide as its share of the block's time, `raised` with a 1-unit `line` edge in High Contrast, furigana in 9-unit text above the syllable, word breaks as a 4-unit gap. The # column has the `karaoke` glyph | Selecting it opens the syllable bar and the Line editor's syllable text. With a kanji pairing or a translation, a fold arrow shows them as karaoke part rows |
| Karaoke part | Indented 12 units, `muted`, with "Kanji" or "Translation" in the Style column's place before the style | Edited in the kanji timer or the Line editor |
| Group header | The group's name in semibold, a 9-unit fold box in the # column, members indented 12 units for each depth, as today | Folding isn't saved. Rename, Ungroup and Move together (for a split group) in the context menu |
| Generated run | Folded under its source: "▸ 52 generated lines" in semibold, with what made them in `muted` ("template syl · Romaji", "gradient", "motion · 79 frames"), between dashed `line` rules | It sits right after its source. A click on the arrow unfolds it |
| Generated Line | Unfolded: at 60 % opacity, indented 12 units under the run, with no row number (the # column shows `↳`) | Read-only. Typing into one shows the Bake bar (below) |
| Included Line | `muted`, with the file name ("op.hss") in the # column's tooltip and a 3-unit `line` stripe at the leading edge | Read-only. **Open include** opens the file |

- **Marks** on a row's # column: a note is the `qc-notes` glyph (a review note in `accent`, a QC note as today), a bookmark as today, and a source with an effect or motion block has the tool's glyph (`tool-gradient`, `motion-apply`). A click on that glyph opens the tool on its block. Source control's row marks sit beside them ([source-control.md](source-control.md#row-marks)).
- **Columns.** Karaoke rows leave CPS and Wraps empty. Generated runs show their earliest Start and latest End.

## Generated or source Lines

A switch for each tab, **Show generated lines**, on at first. It is for everything that makes Lines: templates, graphs, gradient, layers, frames and motion.

- **On:** the picture shows the generated Lines, and the Grid has their folded runs under each source. A source whose Lines aren't there (not allowed, failed, being made for the first time) shows as itself.
- **Off:** the picture shows the sources as they are without a generator: karaoke as its plain `\k` Lines, a Line without its gradient or motion. The Grid leaves the runs out.
- **The sources can be edited in both**, and the picture follows the typing.
- **Switching is immediate.** The made Lines are kept, and nothing is made again. The selection, the active Line, the Grid's scroll place and the video frame stay.
- **It only changes what is shown**, never the file, undo, the unsaved mark, Export, `hikarisub compile`, muxing or the `.ass` beside the file.
- **The tab remembers it** across restarts.
- **Where:** a toggle button in the Grid's header and one in the Video panel's bar, both only while the file makes Lines; Subtitles › Generated lines › Show generated lines, with a tick; and Ctrl+Shift+L. A screen reader hears its name and whether it is on.

## The Bake bar

Typing in, pasting into or deleting a Generated Line doesn't change it. The shared bar under the tabs shows instead ([hss-app.md](hss-app.md#the-bars-3)):

> Generated lines can't be edited. Bake them to turn them into ordinary lines. **Bake** · ×

- **Bake** bakes that source's whole output in one undo step (["Bake"](../formats/hss.md#generated-lines)) and then applies the keystroke.
- The context menu on a generated run or its source has **Bake** too, and the Template editor's ⋯ has **Bake all**.
- **Generated Lines update live.** In a `.hss` there's no Apply templates: output follows its sources, and the Template editor's header shows "Up to date" or the generator's progress.

## Editing karaoke

Q901:

- **The syllable bar** (the audio view's karaoke row, [karaoke-layout.md](karaoke-layout.md#the-syllable-bar)) edits the block directly. Moving a boundary changes the `~` offsets, and split and join add or remove syllables. A second 16-unit row under it holds the readings; double-clicking it edits the syllable's reading. Highlights are drawn as thinner boxes after their syllable, split at their start.
- **The Line editor** shows a karaoke block as syllable text: syllables separated by `|`, a word break as `_`, and a reading in brackets after its syllable, for example `明日[あした]|ま|た_`. Typing changes syllable text and keeps each syllable's time. Typing a `|` splits a syllable, sharing its time by text length as Aegisub's split does, and deleting one joins two. The block's start and end are the editor's time fields as for any Line.
- **The kanji timer** pairs the block's syllables with its kanji text and writes `kanji:`, so the pairing is kept. Skip writes `kanji-skip`.
- **Inline-fx** is set on the selected syllables from the syllable bar's context menu (**Set inline-fx…**, **Clear inline-fx**).

## Done when

These belong to #859's parts 4 and 5 ([hss.md](../formats/hss.md#parts)). RF reviews them against the gate board in four themes.
