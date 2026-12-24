# The `.hss` Grid and karaoke editing

How the Grid shows the [HikariSub Source File](../formats/hss.md)'s kinds of data, and how karaoke blocks are edited ([#859](https://github.com/altqx/hikari/issues/859), Q900–Q902). The Grid's painting and interaction stay as [subtitle-grid.md](subtitle-grid.md) and [ADR 0003](../adr/0003-painted-subtitle-grid.md) say. This page adds row kinds. The gate board is `evidence/w9-ds-859` (`board-hss-grid.png`), in four themes.

## One Grid for `.hss` and `.ass`

- **`.ass` uses the same Grid** (Q902). Its kinds are inferred from Comment and Effect, as [ASS import](../formats/hss.md#ass-import) infers them. There's no classic mode.
- **Rows are Lines, comment Lines and Karaoke blocks** (Q900). Templates, graphs, effects and motion live in their editors (the Template editor, the Node effects mode, the gradient, layers, frames and motion tools), not as rows. In an `.ass`, the template, code and graph Comment Lines leave the Grid the same way.
- **Kinds are a typed role.** `LineTableModel` exposes a `RowKind` role (Line, comment Line, karaoke, karaoke part, group header, generated Line, included Line), replacing the magic-int roles flagged `MUST KILL` (`src/ui/line_table_model.h`).

## Row kinds

| Kind | Look | Behaviour |
| --- | --- | --- |
| Line | As today | As today |
| Comment Line | The `gridComment` background and `commentInk` text, as today | Shown in its place; not rendered; **Turn into a note** in the context menu |
| Karaoke block | The Text column draws its syllable strip: one box for each syllable, as wide as its share of the block's time, `raised` with a 1-unit `line` edge in High Contrast, furigana in 9-unit text above the syllable, word breaks as a 4-unit gap. The # column has the `karaoke` glyph | Selecting it opens the syllable bar and the Line editor's syllable text. With a kanji pairing or a translation, a fold arrow shows them as karaoke part rows |
| Karaoke part | Indented 12 units, `muted`, with "Kanji" or "Translation" in the Style column's place before the style | Edited in the kanji timer or the Line editor |
| Group header | The group's name in semibold, a 9-unit fold box in the # column, members indented 12 units for each depth, as today | Folding isn't saved. Rename, Ungroup and Move together (for a split group) in the context menu |
| Source line | A Line or karaoke block that something makes Lines from. At the end of its Text cell it has a label: "▸ 52 · template syl", "▸ 6 · gradient", "▸ 79 · motion", and with more than one maker "▸ 8 · template syl + graph Classic fill" (its tooltip has all of it when it is cut) | There is no extra row. A click on the label, or → and ←, unfolds and folds the generated lines under it |
| Generated Line | Unfolded: at 60 % opacity, indented 12 units under its source line, with no row number (the # column shows `↳`). One that the user changed has a dot. Its words come first: each tag block shows as the Grid's tag mark, whatever the Grid's tags setting is, and a line that is only a drawing says "Drawing" | The tooltip of its text shows all of it with its tags, and Copy copies it as an ordinary line. Enter and typing go to the source line first ([below](#typing-in-a-generated-line)) |
| Included Line | `muted`, with the file name ("op.hss") in the # column's tooltip and a 3-unit `line` stripe at the leading edge | Read-only. **Open op.hss** in the context menu opens the file |

- **Marks** on a row's # column: a note is the `qc-notes` glyph (a review note in `accent`, a QC note as today), a bookmark as today, and a source with an effect or motion block has the tool's glyph (`tool-gradient`, `motion-apply`). A click on that glyph opens the tool on its block; `split-frames` has no settings, so a click there only selects the row. Source control's row marks sit beside them ([source-control.md](source-control.md#row-marks)).
- **Columns.** Karaoke rows leave CPS and Wraps empty.

## The label of a source line

- **Its state** is in the label, in plain words: "Making…" only after 0.3 s, or why its lines can't be made. A click on an error goes to what fixes it: the tool with its field, the template, or the question about Lua.
- **Nothing jumps or flickers.** The last good result stays in the picture and in the Grid until the new one is ready, also when a block fails. The Grid keeps its scroll place.
- **What the user looks at comes first.** After an edit, only the lines whose source or block changed are made again: those of the active Line first, then those at the playhead, then the rest. What is finished shows while the rest is being made.
- **The eye** on the label turns one source line's generated lines off in the picture; the source line shows as itself. The label is then dim with a crossed eye, and its tooltip says "Hidden in the preview; exports keep it". Alt+click shows only this one, and again all. It never changes the file, and the tab remembers it.

## Generated or source Lines

A switch for each tab, **Show generated lines**, on at first. It is for everything that makes Lines: templates, graphs, gradient, layers, frames and motion.

- **On:** the picture shows the generated lines, and the Grid has their labels. A source line whose generated lines aren't there (not allowed, or never made yet) shows as itself.
- **Off:** the picture shows the source lines without a generator: karaoke as its plain `\k` Lines, a Line without its gradient or motion. The Grid leaves the generated lines out. The picture says "Source lines" in its corner, so nobody takes an effect for lost. Screenshots and exports don't have that text.
- **The source lines can be edited in both**, and the picture follows the typing. With the switch on, the generated Lines of the source are made from what is typed so far, one run after the other, without waiting for a pause. Bake waits until the edit is committed.
- **Switching is immediate.** The made lines are kept, and nothing is made again. The selection, the active Line, the Grid's scroll place and the video frame stay.
- **Hold to compare:** while its button beside the switch, or the Video panel's **Compare with the source** key (`\`), is held, the picture shows the other view. The Grid stays as it is.
- **It only changes what is shown**, never the file, undo, the unsaved mark, Export, `hikarisub compile`, muxing or the `.ass` beside the file.
- **The tab remembers it** across restarts.
- **Where:** a toggle button in the Grid's header and one in the Video panel's bar, both only while the file makes Lines; Subtitles › Generated lines › Show generated lines, with a tick; and Ctrl+Shift+L. A screen reader hears its name and whether it is on.

## Source lines that are slow to play

When the generated lines of one source line alone make playback miss frames, its label gets a clock: "Slow to play: 2,400 lines". It is a measured time, never a guess from the number of lines.

- **How it is measured:** a second renderer, with the picture's size and fonts, draws the busiest frames of that one source line twice. The faster time of each frame counts, and the source line is slow when two or more frames come too late for the video's frame rate. A result is kept until those generated lines change.
- **When:** only while the video is stopped, a second after the generated lines are ready. An edit or Play stops it. There is no pop-up and nothing moves.
- **Quicker settings:** the row's context menu lists up to three changes to the source line's own settings (wider strips, mask lines further apart, fewer glows or shadow steps, fewer loops or copies), each with the time it saves for a frame. Every change was really made and drawn on a copy first; one that saves less than 1 ms and 10 % isn't offered. After any edit they are tried again, and the menu says "Looking for quicker settings…" until then.
- **Preview first:** a change shows in the picture with a bar that has **Use it** and ×, which goes back. The document stays as it is until **Use it**, which is one undo step. When the change also reaches other source lines, for example through a shared template, the bar says how many.
- **Don't warn about this line** keeps that source line quiet for good, also after a restart. It is stored in the user's settings, not in the file.

## From the picture to the Line

A click on generated text in the picture selects its source line. When its generated lines are unfolded in the Grid, the one under the pointer is marked too.

## Typing in a generated Line

Typing in, pasting into or deleting a generated Line doesn't change it. The shared bar under the tabs shows instead ([hss-app.md](hss-app.md#the-bars-3)):

> This line is made from line 12. **Edit line 12** · **Change only this line** · **Bake into ordinary lines** · ×

- A letter that is a shortcut in the Grid runs the shortcut. The ones shared with the Audio and Video panels ask too while no audio or video is open.
- **Edit line 12** is the primary button. It goes to the source line, for karaoke to the right syllable. Enter on a generated Line does the same.
- **Change only this line** keeps the line generated, and lays the change over it each time it is made (["Changes to generated Lines"](../formats/hss.md#changes-to-generated-lines)). A window opens with the Line's text, start, end, layer and style. It also has **Leave this line out**, and **Undo this change** once there is one. F2 on a generated Line opens the same window, in place of F2's shortcut. After Delete the button reads **Leave only this line out**, and does so at once. Text that is still being typed in the source is committed first. While the lines of an edit are being made, each of these waits for them and then takes the same line, also when it is on another row now.
- A changed generated Line has a dot. A generated Line's context menu starts with **Change only this line…** and **Leave this line out**, and has **Undo this change** before them once there is one. Its source has **Undo changes in its generated lines**, which also brings back the lines left out.
- When an edit takes changes away because their Lines are gone (**Remove effect**, a join), a notice says how many. One undo brings them back.
- **Bake into ordinary lines** bakes that source line's whole output in one undo step (["Bake"](../formats/hss.md#generated-lines)) and then applies the keystroke. When the lines of the last edit are still being made, it waits for them, so nothing old is baked.
- The context menu on a source line or its generated lines has **Bake** too, and the Template editor's ⋯ has **Bake all**.
- **Generated lines update live.** In a `.hss` there's no Apply templates: output follows its source lines, and the Template editor's header shows "Up to date" or the generator's progress.

## Editing karaoke

Q901:

- **The syllable bar** (the audio view's karaoke row, [karaoke-layout.md](karaoke-layout.md#the-syllable-bar)) edits the block directly. Moving a boundary changes the `~` offsets, and split and join add or remove syllables. A second 16-unit row under it holds the readings; double-clicking it edits the syllable's reading. Highlights are drawn as thinner boxes after their syllable, split at their start. Shift+click selects from the current syllable to the clicked one. A block has one tag kind, so the command that switches long syllables between `\k` and `\kf` switches the whole block.
- **The Line editor** shows a karaoke block as syllable text: syllables separated by `|`, a word break as `_`, and a reading in brackets after its syllable, for example `明日[あした]|ま|た_`. Typing changes syllable text and keeps each syllable's time. Typing a `|` splits a syllable, sharing its time by text length as Aegisub's split does, and deleting one joins two. The block's start and end are the editor's time fields as for any Line. Until the edit is applied, times come from the block as it was, so a `|` that is deleted and typed again has its time back. A backslash makes `_`, `[` or `]` text. A `|` (or `｜`) always separates, also after a backslash, because in a `[karaoke]` block it would start the reading; only inside a reading does `\|` stand for one. Override blocks stay as they are. Highlights aren't in the text; they stay at their times. **Split here** works beside a `|` and cuts the Line where the next syllable starts. The kanji line and the translation stay with the first part. The kanji and translation Lines show their own text.
- **The kanji timer** pairs the block's syllables with its kanji text and writes `kanji:`, so the pairing is kept: it opens with the pairing the block has, and suggests one only for syllables without one. A kanji Line of its own moves into the block when the two have the same times, layer, margins, actor and effect; otherwise it becomes a karaoke block in its own style. Skip writes `kanji-skip`.
- **Inline-fx** is set on the selected syllables from the syllable bar's context menu (**Edit reading…**, **Set inline-fx…**, **Clear inline-fx**), which the **Syllable commands** menu has too.
- **A Line that gets `\k` tags** becomes a karaoke block, whether they are typed, pasted or set in the audio panel, unless it has something that a block can't hold, such as a bookmark, an effect or more than one tag kind.

## Done when

These belong to #859's parts 4 and 5 ([hss.md](../formats/hss.md#parts)). RF reviews them against the gate board in four themes.
