---
status: accepted
amends: 0033
---

# The document stays in reach

On 2027-01-02 altqx asked for a UX/UI audit of the whole app, with fewer dialog boxes and tools that integrate more tightly with the editor. They chose to keep the Quiet look ([ADR 0033](0033-quiet-visual-language.md)) and change behaviour, and to put experienced fansubbers first when their needs conflict with newcomers'.

## Decision

- **A tool that reads or changes lines doesn't block them.** It is a panel, a popover or a window that leaves the document usable. Modal windows are for file-wide conversions, imports, and questions.
- **Undo before asking.** An action that one undo step takes back runs at once, and a notice offers Undo. A question is for work that can be lost for good, a file outside the document, or security.
- **Undo from a notice is exact.** It undoes only the step the notice is about, and does nothing once a newer step exists.
- **Names and choices need no window.** A name is typed in place or in the input box; a choice from a list is a quick pick.
- **Nothing fails silently.** A refused edit says why and keeps the form open.

## Consequences

- The five kinds of popup in [visual-language.md](../ux/visual-language.md) stay. A tool opened from a menu or hotkey may now be a panel or a popover beside what it changes, instead of a compact window.
- With "Show notices as toasts" off, a notice's button never shows. Document steps still have Ctrl+Z; deletions that Ctrl+Z can't restore keep their question in that case.
- Command ids, hotkeys and the public API don't change. A command that used to open a dialog leads to the tool's new place.
