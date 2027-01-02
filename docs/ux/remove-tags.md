# Remove tags

**Remove tags…** (`GLOBAL_REMOVE_TAGS`, 5266, no default key; Grid and Line editor menus) opens and focuses the Remove tags panel. View › Panels › Remove tags shows, floats and closes it. The first time it opens beside Find, in the same side bar. What each choice does to a line is in [AU4](../compatibility-decisions.md#au4-remove-tags).

- **Choices.** Lines (selected, or the whole file without comments), Blocks (all, start, inline), the 22 tag families, and the clean-up actions. They are kept in `tags.removeOptions` as soon as they change. The boxes take as many columns as fit.
- **Preview.** It follows every choice, the selection, the Grid's filter and the document, and lists the first 200 lines that change, before and after. It sits on the right when the panel is at least 640 wide, else below the choices.
- **The button** says how many lines change, "Change 12 lines", and is disabled when none does. Ctrl+Enter presses it from anywhere in the panel; Esc goes back to the Grid.
- **Applying** is one undo step, "Remove tags". A notice says how many lines changed and were deleted, with Undo. The panel stays open. A refused edit says why.
