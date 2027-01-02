# Kanji timer

**Kanji timer** (`GLOBAL_KANJI_TIMER`, 5174, no default key; Subtitles menu) opens and focuses the Kanji timer panel, which copies the syllable times of romaji lines onto their kanji lines. View › Panels › Kanji timer shows, floats and closes it. What it writes to a `.hss` is in [the HSS Grid](hss-grid.md).

- **Place.** The first time it opens to the right of the Grid, up to 560 units wide, so the lines and their matching are side by side. When half the Grid is narrower than 420 units it opens below the panels instead. It isn't put in a side bar: a line of syllables needs width, and at 300 units only a few groups show at once. It can be moved to one, where the pairs go below the matching. From 720 units the pairs stand beside it.
- **It follows the file.** The styles and pairs are the document's own, read again after every edit, undo and tab switch. Selecting a romaji or kanji line in the Grid goes to its pair. Choosing a pair in the panel leaves the Grid's selection alone.
- **Nothing matched is lost.** An edit elsewhere leaves the groups alone. When a line's own text or timing changes, the groups and typed readings before the change stay. Another style or tab, and closing the panel, keep the groups too.
- **Keys.** Up and Down change the syllables of the group, Right and Left its kanji, Enter links it, Backspace unlinks. PgUp and PgDn go to the pair before and after. Ctrl+Enter accepts the line, and Esc goes back to the Grid. Every button is reached with Tab. **Previous** and **Accept line** stay at the bottom when the rest scrolls.
- **Accepting writes at once.** There is no Apply, and nothing waits to be applied when the file is saved or closed. An accepted line is one undo step, and so are all suggestions accepted together. A notice says how many lines were timed, with Undo. Skipping a line and pairing it again are undo steps too.
- **Undo.** Ctrl+Z in the panel first takes back the matching since the last accepted line, then the document's steps. Undoing an accepted line brings back its groups as they were before it was accepted, and goes to that pair.
- **A refused edit** says why, and the matching stays as it was.
