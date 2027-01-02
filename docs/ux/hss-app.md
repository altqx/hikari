# `.hss` in the app

Where the app shows what a [HikariSub Source File](../formats/hss.md) holds: files, bars, Line details, file data, notes, generated Lines, export and errors ([#2036](https://github.com/altqx/hikari/issues/2036)). The Grid's row kinds and karaoke editing are in [hss-grid.md](hss-grid.md). The owner approved the design on 2026-12-22 ([Decisions](#decisions)). The numbers in brackets name the pictures on the `evidence/2036-hss-app` branch, which are drawn over screenshots of today's app.

Three rules hold for every screen:

- **Nothing changes in an `.ass`.** Every row, column, menu item and option below shows only while a `.hss` is the editing target, apart from **Convert to .hss…**, the offer bar and the settings.
- **Today's controls.** The shared bar, dialogs, menus, side-bar panels, toasts and theme colours. There is no new kind of control.
- **Nothing is dropped silently.** A save that can't write something is refused with a message that names it; the file on disk and the unsaved mark stay as they were.

## New, Open, Save and Save as (1)

- **File types.** "HikariSub Source (*.hss)" is in Open subtitles, and `*.hss` is in its "All subtitles" type.
- **A new document** saves as `.hss`. Save as offers `.hss` and ASS, and **New documents save as** decides which comes first.
- **An opened `.ass`** keeps saving as `.ass`. Choosing `.hss` in Save as opens [Convert to .hss](#convert-to-hss-2).
- **A `.hss`** saves as `.hss` only. Another format comes from **Export as…**.
- **The tab** has no icon, as today. The name shows `.hss`.
- **Settings › General › Saving** gets three rows, which a Project can set for itself:

| Row | Hint | Values |
| --- | --- | --- |
| New documents save as | An opened file always keeps its own format. | **HikariSub Source (*.hss)**, ASS Subtitles (*.ass) |
| When you save a HikariSub Source file | For players and other programs. The .ass is written beside the .hss. | ☐ Also write an .ass file |
| Generated lines | What to do when a finished .ass with the same lines is already there. | **Use the finished lines again**, Always make them again |

- **The first time** a new document is saved as `.hss`, a toast says "Saved ep04.hss" and "Players can't open .hss files.", with **Export as…** and **Always write an .ass too**, which turns on the second row (1b). It shows once for each user.
- If the `.hss` was saved and its `.ass` couldn't be made, a toast says "Saved ep04.hss, but not ep04.ass", with the reason and **Show problems**. The older `.ass` stays.

## Convert to .hss (2)

- **File › Convert to .hss…**, after Export as…. In a `.hss` it is greyed, with "This file is a .hss already" under it, as other greyed items give their reason.
- **The offer** is the last [bar](#the-bars-3), on an `.ass`, and waits while another bar shows: "A HikariSub Source file (.hss) keeps karaoke, effects, notes and groups as they are, and works well with Git." **Convert to .hss…** · **Not now** · ×. It shows once for each user: after any of the three it never comes back, and the command stays in the File menu.
- **The dialog** says "This makes **ep04.hss** beside ep04.ass and opens it. The subtitles look the same." When karaoke Lines without a template have readings, it ends with "except for the readings below" and the list says how many Lines that concerns. Then:
  - **What changes:** one row for each kind the file has, with its count (QC notes, groups; later karaoke and templates). Until karaoke and templates can be edited as `.hss` data, their Lines stay ordinary Lines, here and in the first save of a new document, and the dialog has no row for them. The picture shows the later state.
  - **What isn't carried over:** remarks at the top of the file, an earlier style with the name of a later one (players use the later one), fonts that can't be read, full paths and paths that no relative path reaches from the folder of the `.hss`, and any other row the reader couldn't place, each with its text. With nothing to list, one row: "Everything is carried over."
  - **Scripts that can load when you open the .hss again**, only when there are any: scripts the `.ass` named without saying where they are, so HikariSub didn't find them. Each with its path, and the note "HikariSub asks before it runs one, unless you already allowed it."
  - ☐ **Delete ep04.ass afterwards**, off at first.
  - In a trusted Repository with no merge or rebase open, under it and only with it ticked: ☑ **Commit both changes together: "Convert ep04.ass to ep04.hss"**. "Only these two files are committed. Everything else stays as it is."
  - **Convert** · **Cancel**.
- **An `ep04.hss` that exists already** is never overwritten without asking: "ep04.hss exists already. Replace it?" **Replace** · **Choose another name…** · **Cancel**.
- **The tab stays.** It becomes the `.hss`, with its undo history, its selection and its video. If the file can't be written, it stays the `.ass` it was.
- **Delete** moves the `.ass` to the trash. If it isn't the file HikariSub last read, or the disk didn't confirm the `.hss`, it stays, and a notice says so. Then nothing is committed either. If only the commit fails, both files keep their changes, and a notice gives the reason.
- **Unsaved changes** in the `.ass` go into the `.hss`. The `.ass` on disk isn't touched, unless it is deleted.
- Afterwards a toast says "Converted to ep04.hss", and, when it wasn't deleted, "ep04.ass is still in the folder."

## The bars (3)

All are today's shared bar under the tabs. The `.hss` takes one place in the strip, after the bars about a file changed on disk, and shows one bar at a time: the first in this list that applies. The next one comes when it is settled or closed. Whatever is still open is also in the [Problems list](#problems-in-the-file-9).

| | When | Text | Buttons |
| --- | --- | --- | --- |
| 1 | Newer version | ep04.hss was made by a newer HikariSub, so it is open read-only. | Check for updates · Save a copy… |
| 2 | Unknown feature | ep04.hss uses "vertical karaoke", which this HikariSub doesn't know. It is open read-only and can't be exported. | Check for updates · Save a copy… |
| 3 | Errors in the file | ep04.hss has 3 errors, so it is open read-only. | Show problems · Save a copy… |
| 4 | Missing include | op.hss can't be found, so its lines and styles are missing here. | Find file… · Remove from this file · × |
| 5 | Finished `.ass` edited by hand | ep04.ass was changed in another program. Making its lines again would lose those changes. | Bake the edits · Make them again… · × |
| 6 | Templates not run | This file has 3 templates that haven't run on this computer, so their lines are missing. While their lines are there from an earlier run: This file has 3 templates that need your permission to run. With graphs that hold Lua as well: This file has templates and graphs with Lua code that need your permission to run. | Run templates, Run graphs or Run templates and graphs · Trust folder… · × |
| 7 | Another video | This video has 34,567 frames. The subtitles were timed to one with 34,519. | Use this video · Open another video… · × |
| 8 | Path outside the project | ep04.mkv is outside the project folder. HikariSub remembers it on this computer only, not in the file. | Choose another video… · × |
| 9 | The offer, on an `.ass` | [Above](#convert-to-hss-2) | Convert to .hss… · Not now · × |

- **Why this order.** 1 to 3 explain why typing does nothing, and a newer version or an unknown feature often causes the errors. 4 comes before 5 to 7 because Lines that are missing change what those say. 5 comes before 6 because running the templates would replace the edits.
- **1 to 3 have no ×.** They stay as long as the file is read-only, and until then no edit is taken. **Save a copy…**, and Save as, write the file as it was read under another name, and the tab stays as it is.
- **4: Find file…** makes the file name the one that is chosen, **Remove from this file** takes the entry out, each in one undo step. The other included files stay in the Grid. While one is missing, Export and the `.ass` beside the file are refused with its name, so no Line is left out unnoticed.
- **5: Make them again…** asks first: "Make the lines again? The changes in ep04.ass are lost." **Make them again** · **Cancel**.
- **7** names what differs: the frames, the frame rate or the length. **Use this video** is one undo step.
- **8** shows once for each path and file.
- **The bar for a generated Line** answers a key press, so it goes in front of the others: "This line is made from line 12." **Edit line 12** (primary) · **Change only this line** (after Delete **Leave only this line out**) · **Bake into ordinary lines** · ×. Bake then applies the key press. Escape closes it. [hss-grid.md](hss-grid.md#typing-in-a-generated-line) has the details.

## Line details (4)

- **The Line editor** has one more row under Comment and Layer, always there in a `.hss`: **Speaker** (a combo box with the file's speakers, which takes a new name; while empty it shows the Actor in `muted`, so it is filled in only when it differs), **Status** (None, Draft, Translated, Edited, Checked, Final), ☐ **Forced**, ☐ **Sound description**. The text field gives up the row's height, so the panel doesn't grow.
- **Where the text came from** is in `muted` beside the panel's title: "AI translated", "AI transcribed" or "Imported". Editing the text removes it.
- **The source text** is Translation mode's Original text field. There is no second place for it.
- **The Grid** has two more columns, **Speaker** (after Actor) and **Status** (before CPS). A Line without a speaker shows its Actor there in `muted`; that isn't written to the file and doesn't make the column count as used. Like today's columns they are ticked in the column menu and hidden while empty, so a file that doesn't use them looks as it does today.
- **Several Lines:** the Grid's context menu has **Line details ›** Speaker…, Status ›, Forced, Sound description. It sets all selected Lines in one undo step. Mixed values show no tick. Speaker… is a quick pick of the file's speakers, with the Lines' own one selected, then **New speaker…**, which asks for a name, and **None**, which uses the Actor.
- **Filter:** the Grid's ⋯ › **Show only ›** Status and Speaker, several at once. An active one shows as a chip beside the Filter field ("Status: Draft ×").

## The file's own data (5)

- **Script properties** gets three parts:
  - **Episode and languages:** Episode, Language, Source language.
  - **Included files:** a list with each file's name, what it holds and **Start later by** (a time, which can be negative); **Add file…**, **Remove**, ↑, ↓, and **Open op.hss**. Only files inside the project folder can be added; for another one the dialog says "Included files must be in the project folder." and offers **Copy it here**.
  - **Generated lines:** "Made with the rules of HikariSub 0.1. A newer version keeps using them, so nothing changes by itself." **Update rules** does it at once, as one undo step. Its toast says "Rules updated" and "Generated lines may look slightly different.", with **Undo**.
- **The Style editor** gets **Text direction**: Automatic, Left to right or Right to left, and ☐ **Vertical text**.
- **Included styles** are in the Style editor's list with their file's name in `muted`. Changing one asks: "Change it for every file that uses series-styles.hss, or only here?" **Only in this file** (primary) · **In series-styles.hss** · **Cancel**.

## Notes (6)

- **One panel for all three kinds:** today's QC notes panel (dock id `QcNotes`), named **Notes and problems** for a `.hss`, with a switch between its two pages, **Notes** and **Problems**.
- **Notes** has chips for All, Notes, QC and Review, and a row for each note under its Line: a check box, the text, then kind, section, time and author in `muted`. "Whole file" holds the notes without a Line.
- **Add note** (also in the Grid's context menu, for the selected Line) opens today's editor at the top, with **Kind** (Note or QC) and **For** (the Line, a time, or the whole file). QC keeps its Section and time buttons. Review notes come from pinning an AI review's remark.
- **Turn into a note** in a comment Line's context menu makes a note on the Line after it and removes the comment Line, in one undo step.
- **In the Grid** a Line with an open note has the flag in the # column. Hovering lists its notes.
- Import, export and Hide done work as today, on QC notes.

## Generated Lines (7)

- **A source line** has its tool's icon in the # column and a label at the end of its Text cell, such as "▸ 6 · gradient". There is no extra row; the label unfolds its generated lines ([hss-grid.md](hss-grid.md#the-label-of-a-source-line)).
- **Its context menu**, on the source line or its generated lines: **Edit gradient…** (or layers, motion, template), **Reroll** (only when it uses chance), **Bake**, **Hide in the preview** (ticked while its lines are left out of the picture, as with the eye), **Remove gradient**. Removing leaves the source Line, so it is also what Revert did.
- **Copy effect and Paste effect**, in the Grid's context menu, in Subtitles › Generated lines and as commands. Copy takes the active Line's effect or motion, or karaoke's style with its templates and graphs. Paste gives it to every selected Line of this or another `.hss` in one undo step, with ids and seeds of their own.
  - It takes the place of a Line's own effect or motion. The toast says "Pasted the effect on 3 lines", how many had another, and **Undo**. Changes to single generated Lines of the replaced effect go with it.
  - Motion goes only on Lines whose every frame the track covers. Effects go on ordinary Lines, templates on karaoke. A Line that a graph names keeps that graph. The toast counts the Lines left out and why.
  - Karaoke takes the copied style. A file without it gets the style, its templates and its graphs. A file whose own style of that name has other templates gets the copy as "OP 2", so its other karaoke stays as it is.
- **Subtitles › Generated lines ›** Show generated lines (a tick, Ctrl+Shift+L), Bake all, Reroll all, Update rules, Run templates. The switch only changes the view; each of the others is one undo step, so none of them asks. Its toast says "Baked 97 lines" with **Undo**.
- **Progress:** they are made in the background. The fold says "Making 79 lines…"; after a second a task toast shows with **Cancel**. The earlier result stays in the picture until the new one is ready.
- **An error** shows on the fold, "Couldn't make lines · gradient needs two points", and in Problems. Enter or a click on it opens Problems.

### Template gallery

**Karaoke templates…** in the Grid's context menu on a karaoke block, and in the Template editor, opens a window of cards. Each card is a set of templates that together give karaoke one look.

- **Where they come from:** the file's own templates, one card for each style that has some, with **In use** on the ones the line has now; the user's saved ones; HikariSub's; and those of plugins.
- **Every card shows the user's own line**, drawn by the picture's renderer on the video's current frame, with the whole song in the run so that turn-taking effects look as they will. The one under the pointer, else the chosen one, moves and also shows on the video in its place. A picture that isn't ready leaves the video as it is.
- **Nothing in the file changes until Apply.** Apply, Enter or a double click makes the set the templates of the line's style, in one undo step. Templates for that style alone go, ones for more styles leave it, and ones for every style or from an included file stay. A graph goes only when the style's karaoke is all it makes lines from: one with chosen lines, for every style, or for other sung lines stays. The window counts templates and graphs apart, names the graphs that go, and says how many karaoke lines change. The random numbers are the ones the card showed.
- **Keys:** the arrows, Home and End move between cards, Enter applies, Escape closes the window and the video goes back. **Loop the line** plays the line over and over.
- **Lua:** HikariSub's own templates run at once. A card with Lua from a plugin, or from a saved file that the user didn't make here, shows no picture and has **Run and show…**, which asks first. The same goes for the file's own cards while its Lua waits for a yes; HikariSub's cards then run without the file's other templates.
- **Save to your templates…** keeps the chosen card for other files, as a small `.hss` in `karaoke-templates` in the settings folder. **Delete…** takes one out again.

## Export (8)

- **Versions:** ☑ Everything, ☐ Forced lines only (`ep04.forced.ass`), ☐ Without sound descriptions (`ep04.no-sdh.ass`), each with its number of Lines. Generated Lines count, and not the source Line whose place they take. Export needs at least one.
- **Options** for ASS: ☑ Embed the fonts and graphics, as an `.ass` keeps its own, ☐ Include the karaoke, for Aegisub. Templates and graphs that no Line uses go along.
- **All or nothing:** if a generated Line can't be made, nothing is written, and the toast says "Not exported" with the reason and **Show problems**.

## Problems in the file (9)

- **The Problems page** lists errors in the file first, then the file's other problems, then those of each Line.
- An error has a plain sentence, then "Row 214, column 11 · before line 7". "Row" is the text file's row, so it can't be mistaken for a Line.
- **Choosing one** selects the nearest Line in the Grid and shows the rows around the error in the panel, with the spot marked. **Open in text editor** opens the file in the system's editor. When it is saved there, the app reads it again, and the bar goes away once no error is left.
- Problems the app can fix have a button: **Find file…**, **Move together**, **Edit gradient…**.

## Keyboard and screen reader

| Screen | Keyboard | A screen reader says |
| --- | --- | --- |
| Bars | F6 and Shift+F6 reach the bar like a panel; Tab goes through its buttons; Escape closes one that has × | The text when it appears; an error at once, the others when speech is free |
| Convert | Focus starts on **Convert**; Tab goes through the lists and boxes; Escape cancels | The title and first sentence, then each list with its number of rows |
| Line details | Tab goes on from Margins to Speaker, Status, Forced, Sound description | "Status, Edited, combo box"; "Speaker, empty, Actor is Phil" |
| Grid | The Menu key or Shift+F10 opens the context menu; → unfolds and ← folds generated Lines | Status and Speaker as cells; "12 generated lines, gradient, folded", and after it "hidden in the preview" or the error; "read-only" on a generated or included Line |
| Included files | ↑ ↓ choose, Alt+↑ Alt+↓ move, Delete removes, Enter goes to the time | "op.hss, 2 of 3, 48 lines, starts later by 1 minute 10.2 seconds" |
| Notes and problems | Ctrl+Tab switches the page; ↑ ↓, Enter, Space, F2, Delete and Escape as today | "Note, line 4, Check the joke…, not done"; "Error, row 214, column 11, “1:99.2” isn't a time" |
| Export | As today | "Forced lines only, ep04.forced.ass, 7 lines, not checked" |

Every state has a word or an icon as well as a colour. High contrast draws every new edge as a full line (11).

## What the first board gets wrong today

`board-hss-grid.png` was drawn before the Rust app. These parts no longer fit; [hss-grid.md](hss-grid.md)'s behaviour stands.

- **Tabs** have no icon.
- **Times** are `0:01:10.20`, not `1:10.20`.
- **CPS and Wraps** columns are missing on it. Karaoke rows leave both empty.
- **The # column** has its own background. The marks go inside it, to the right of the number.
- **Comment Lines** are blue across the row, not grey, and rows alternate in shade.
- **The Grid** has a minimap at the right, and its Filter field is at the right of the header.
- **The panels** sit the other way round: Video, Audio and the Line editor above the Grid.
- **The Bake bar** floated over the Grid. It is now a shared bar, and going to the source line comes first in it.
- **Generated runs** had a row of their own. A label on the source line replaces it.
- **A karaoke row's readings** above the syllables need a taller row, and every row has one height, which comes from the font. The syllable strip, the marks and the folds are sized from that height, never from a fixed number. The reading shows in the Line editor and the syllable bar, and the Grid's strip leaves it out.

## Decisions

The owner's answers, 2026-12-22:

1. **New documents save as `.hss`** from 0.1.0-beta.8 on, which confirms Q859. The setting can choose `.ass`, and an opened `.ass` keeps its format.
2. **The offer to convert** shows once.
3. **Notes and problems** share one panel with two pages.
4. **The Line details row** always shows in a `.hss`.

**The default changes last.** The setting ships first and stands on ASS. It moves to `.hss` in a change of its own, once everything a new document can do today works the same in a `.hss`: saving, autosave, recovery and reload, export, the Grid, macros, the typesetting tools, styles, templates, QC notes, projects, Git changes and opening from the file manager. Until a tool can write its own `.hss` data, it writes ordinary Lines there, as in an `.ass`.
