# Attachments

**Subtitles › Attachments…** (`GLOBAL_OPEN_ATTACHMENTS`, 5372, no default key, ASS only) opens and focuses the Attachments panel. View › Panels › Attachments shows, floats and closes it. Its dock id is `Attachments`, and it opens beside Find in the side bar the first time. What an attachment is and how it is written is in [document-model.md](../document-model.md#attachments).

- **The list** follows the active document and its edits. Each row has the type's icon, the name, shortened in the middle, and the size; the tooltip has all three in full. The selection stays on its attachments when others come or go.
- **The buttons** above it are Attach font…, Attach graphic…, Extract… and Remove. A row's context menu (right-click, Menu or Shift+F10) has the same.
- **Selecting:** click, Shift+click and Ctrl+click; Up and Down, with Shift or Ctrl; Ctrl+A for all. Extract and Remove act on every selected row.
- **Dropping** font and image files anywhere on the panel attaches them in one undo step. Other files are named in a warning and left out.
- **Remove** (Delete) takes the selected attachments out at once, in one undo step. A notice says how many, with Undo, and the next row is selected.
- **Questions that stay:** attaching a large file or a font whose licence restricts embedding, and replacing a file on disk while extracting. The panel comes to the front when one of them is asked.
- **Empty,** the panel says so and offers both attach buttons. Subtitles that aren't ASS can't hold attachments, and it says that instead. In a read-only document only Extract works.
