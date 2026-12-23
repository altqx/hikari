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

## The Bake bar

Typing in, pasting into or deleting a Generated Line doesn't change it. The shared bar under the tabs shows instead ([hss-app.md](hss-app.md#the-bars-3)):

> Generated lines can't be edited. Bake them to turn them into ordinary lines. **Bake** · ×

- **Bake** bakes that source's whole output in one undo step (["Bake"](../formats/hss.md#generated-lines)) and then applies the keystroke.
- The context menu on a generated run or its source has **Bake** too, and the Template editor's ⋯ has **Bake all**.
- **Generated Lines update live.** In a `.hss` there's no Apply templates: output follows its sources, and the Template editor's header shows "Up to date" or the generator's progress.

## Editing karaoke

Q901:

- **The syllable bar** (the audio view's karaoke row, [karaoke-layout.md](karaoke-layout.md#the-syllable-bar)) edits the block directly. Moving a boundary changes the `~` offsets, and split and join add or remove syllables. A second 16-unit row under it holds the readings; double-clicking it edits the syllable's reading. Highlights are drawn as thinner boxes after their syllable, split at their start. Shift+click selects from the current syllable to the clicked one. A block has one tag kind, so the command that switches long syllables between `\k` and `\kf` switches the whole block.
- **The Line editor** shows a karaoke block as syllable text: syllables separated by `|`, a word break as `_`, and a reading in brackets after its syllable, for example `明日[あした]|ま|た_`. Typing changes syllable text and keeps each syllable's time. Typing a `|` splits a syllable, sharing its time by text length as Aegisub's split does, and deleting one joins two. The block's start and end are the editor's time fields as for any Line.
- **The kanji timer** pairs the block's syllables with its kanji text and writes `kanji:`, so the pairing is kept. A kanji Line of its own moves into the block when the two have the same times, layer, margins, actor and effect; otherwise it becomes a karaoke block in its own style. Skip writes `kanji-skip`.
- **Inline-fx** is set on the selected syllables from the syllable bar's context menu (**Edit reading…**, **Set inline-fx…**, **Clear inline-fx**), which the **Syllable commands** menu has too.
- **A Line that gets `\k` tags** becomes a karaoke block, whether they are typed, pasted or set in the audio panel, unless it has something that a block can't hold, such as a bookmark.

## Done when

These belong to #859's parts 4 and 5 ([hss.md](../formats/hss.md#parts)). RF reviews them against the gate board in four themes.
