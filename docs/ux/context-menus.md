# Context menus and ⋯ menus

The approved design of every right-click menu and every ⋯ ("More") menu, and the menus it left as they were. R and M numbers, such as "inventory R1", name entries of the first inventory of the Qt app's menus, for [#557](https://github.com/altqx/hikari/issues/557). The entries of redesigned menus are in this file's git history, up to commit aea2ba6.

How to read the entries kept here:

- `|` marks a separator. `▸` marks a submenu. `[x]` marks a check item, `(•)` a radio-style check item.
- `{dyn}` marks a list built from data (recent files, streams, suggestions and so on). It counts as one item.
- Icon roles are in parentheses.

---

## Right-click menus

### R12. Title bar

A right press on the custom title bar's empty area (`TitleBarMoveArea.qml:20-25`) or on the app icon (`MainTitleBar.qml:288-292`) calls `MainWindowFrame::showWindowMenu` (`src/ui/window_frame.cpp:546-555`). That shows the OS window menu: Win32 `trackSystemMenu` (`window_frame_win.cpp:50-57`), the Wayland shell surface's `showWindowMenu` (`window_frame.cpp:224-237`), or the X11 equivalent. It holds no app items, and is counted as a menu with 0 app items.

- Not app-defined, so it is fine as it is. The layout switcher and the ⋯ "More menus" are separate (M8 and "Other menus found").

---

## ⋯ menus

### M4. Line editor strip "More"

The ⋯ at the end of the line editor's tag strip when groups fold (`LineEditorStrip.qml:337-348`). Defined at `src/ui/LineEditorStrip.qml:358-505`, with Alignment at `506-525`. Bound keys go in `shortcutText`.

Font selection (tag-font), 4 colours (colour-*) | Paste all, Paste the selected text, Comment out original, [x] Not confirmed, [x] Tags from original | Alignment ▸ (9 (•) positions in numpad order) | {dyn} custom tag buttons, Add a tag button (add).

Items: up to 13 at top level, 22 in all.

- The colour buttons on the strip act on a right-click (picker in dropper mode, `LineEditorStrip.qml:131-135`, `Main.qml:6685-6693`). Their rows here only do the left-click action.

### M5. Original text "More"

`OriginalTextTools.qml:103-160`.

Paste all, Paste the selected text, Comment out original | [x] Not confirmed, [x] Tags from original. Items: 5.

- It has the same items as M4's translation group, under the same names. Consistent.

### M7. Visual tool rail "More"

`VisualToolRail.qml:76-112`. {dyn} the tools that folded out, with tool icons. Items: 1.

### M8. Title bar "More menus"

`MainTitleBar.qml:305-348`. {dyn} the titles of the menu-bar menus that no longer fit. Picking one opens that menu at the same place. Items: 1.

- The entries are menu titles with no icon. They are arguably "menus themselves", which IC1 exempts.

### M12. Shapes dialog ⋯ and M13. All tags dialog ⋯

`ShapesEditionDialog.qml:424-445` and `AllTagsEditionDialog.qml:652-673`.

Restore default shapes… / Restore default tags… (restore-default) | Undo all changes (undo). Items: 2 each.

---

## Other menus found (dropdowns, not audited item by item)

These are menus behind toolbar or field buttons, not right-click or ⋯ menus:

- Audio toolbar split buttons:
  - Play around (`Main.qml:3736-3768`);
  - Commit (`3832-3866`);
  - Karaoke split (`3951-3967`);
  - Tap (`3980-4056`, with Speed ▸ at `4025`);
  - Zoom (`4346-4395`);
  - Volume and output (`AudioOutputMenu`, `4438`);
  - Customise the audio panel (`4456-4520`).
- Full-screen bar: Tools (`VideoFullscreen.qml:514-535`) and bar mode (R8a).
- Layout switcher in the title bar (`LayoutSwitcher.qml:69`, `LayoutMenu.qml`). It is the same as View › Layout.
- Template editor New (`TemplateEditor.qml:875-930`) and Apply (`854-873`).
- Font picker catalog menus (`FontPicker.qml:457`, `494`) and the font catalog bar's Add (`FontCatalogBar.qml:128`).
- Settings "More resets" (`SettingsDialog.qml:244`).
- Visual tool option choices (`VisualToolOption.qml:160`).
- Menu-bar submenus reused elsewhere: `RecentFilesMenu.qml`, `VideoStreamsMenu.qml`, `VideoChaptersMenu.qml`, `MacroMenuEntries.qml`.

---

## Comparison

### Aegisub (arch1t3cht fork, `feature` at 2cdf00436, and upstream TypesettingTools `master`)

Sources:

- https://github.com/arch1t3cht/Aegisub/blob/feature/src/libresrc/default_menu.json
- https://github.com/arch1t3cht/Aegisub/blob/feature/src/base_grid.cpp
- https://github.com/arch1t3cht/Aegisub/blob/feature/src/subs_edit_ctrl.cpp
- https://github.com/arch1t3cht/Aegisub/blob/feature/src/video_display.cpp
- https://github.com/arch1t3cht/Aegisub/blob/feature/src/audio_display.cpp
- upstream https://github.com/TypesettingTools/Aegisub/blob/master/src/libresrc/default_menu.json

Menus by area:

- **Grid rows** (`grid_context`, opened at `base_grid.cpp:576-581`): Insert (before), Insert (after), Insert at video time (before), (after) | Duplicate, split before, split after (`edit/line/split/before`, `/after`) | Swap, Join (concatenate), Join (keep first), Join (as Karaoke) | Make times continuous (change start), (change end), Recombine | Create audio clip | *fork only:* fold create, toggle, clear | Cut, Copy, Paste, Paste over | Delete. That is 26 items in 7 groups upstream and 29 in 8 groups in the fork. Delete is alone at the end.
- **Grid header** (`base_grid.cpp:582-589`): a check list of hideable columns. Upstream has the same logic (`base_grid.cpp:552`).
- **Edit box** (`subs_edit_ctrl.cpp:386-428`, `445-473`), in this order:
  1. spelling suggestions, or "No correction suggestions";
  2. Add "word" to dictionary, or Remove "word" from dictionary, plus Spell checker language ▸ |
  3. thesaurus ▸ and Thesaurus language ▸ |
  4. Cut, Copy, Paste | Select All |
  5. Split at cursor (preserve times), Split at cursor (estimate times), split at video frame.
- **Video** (`video_context`, opened at `video_display.cpp:418-421`): the frame save and copy commands in three pairs (`video/frame/save`/`copy`, `…/raw`, `…/subs`) | Copy coordinates, reset pan (`video/pan_reset` in the fork, `video/reset_pan` upstream). That is 8 items in 4 groups.
- **Audio**: no menu. A right-click goes to the timing controller (`audio_display.cpp:1105-1110`).

Takeaways for Hikari: Aegisub's grid menu is as long as ours but grouped: every pair or family gets its own group, clipboard items come together, and Delete is last and alone. Its header has its own menu. Its edit box keeps Select All and the split commands, and puts spelling first, like R3.

### MuseScore 4 (`main` at e8eabe149; `muse_framework` at 7a2787499)

Sources:

- https://github.com/musescore/MuseScore/blob/main/src/notationscene/qml/MuseScore/NotationScene/notationcontextmenumodel.cpp
- https://github.com/musescore/muse_framework/blob/main/framework/dockwindow/qml/Muse/Dock/dockpanelview.cpp
- https://github.com/musescore/MuseScore/blob/main/src/palette/qml/MuseScore/Palette/internal/palettespanelcontextmenumodel.cpp
- https://github.com/musescore/MuseScore/blob/main/src/playback/qml/MuseScore/Playback/mixerpanelcontextmenumodel.cpp

Menus by area:

- **Score element** (`makeElementItems`, lines 284-309): Cut, Copy, Paste, Swap with clipboard, Delete (`makeDefaultCopyPasteItems`, 116-127), then Select ▸ (Similar, Similar in staff, More…), then | Edit element, then | Style…. While text is being edited, the menu stops after the clipboard group (`isTextEditingStarted`, 288-290).
- **Measure** (129-163): Cut, Copy, Paste, Swap | Clear, Delete | staff properties | Insert measures ▸, Move measures ▸, Make into system | Measure properties.
- **Panel tab menu** (`dockpanelview.cpp:58-71`): the panel's own items | Close, Undock or Dock.
- **Palettes panel** (lines 47-56): three toggles | Expand all, Collapse all.
- **Mixer ⋯** (lines 152-157): Playback setup, View ▸ (section checks).

Takeaways for Hikari:

- The clipboard group always comes first, and destructive items get their own group.
- "Select ▸" is a submenu, not loose items.
- Properties and style come last.
- The panel menu matches R10's shape: own items, separator, then window items. MuseScore's window part is only Close and Undock/Dock, and it says "Close", where our View menu says "Hide".

---

## CX2 approved design

### What CX3 built

[#579](https://github.com/altqx/hikari/issues/579) built the pieces every redesigned menu uses:

- **Menu key and Shift+F10.** An application event filter (`src/ui/menu_key.cpp`) turns either key, and Windows' keyboard context-menu event, into a request to the focused item. The nearest `MenuKey.onRequested` at or above the focused item opens its menu at a point in the focused item: below the text cursor in a text field, below the active row in the Grid and the reference tray, below the current row in Home, Styles and the Automation panel, at the video cursor in the video panel and in full screen. Without a `MenuKey` owner the request goes to Qt Quick's own `ContextMenu` at that point, which is how text fields and the Line editor get it. Document tabs and the title bar never take the keyboard focus, so they have no keyboard request; CX4 gave tag buttons and the tag list one, CX5 the full-screen speaker.
- **Key column.** A row with a `command` shows the key bound to it now, and follows Settings › Shortcuts; `standardKey` shows the platform's key, `shortcutText` a fixed one. `detailText` is a value that is not a key (the grammar group, a chapter's time, the tap speed), drawn dimmed and in italics. No label holds a tab or a key.
- **Text menu.** `src/ui/TextMenu.qml` and `TextMenuItem.qml`, made once per field by the style's `TextMenus` singleton, replace Qt's menu in every TextField and TextArea. Each row sends its own key to the field, so a row does what its key does there: Undo in the Line editor is the document's, Paste in a time field goes through the time mask. Editable combo boxes get it too: the style's ComboBox calls `TextMenus.adopt` on its inner field, which clears the menu Fusion gives that field.

### What CX4 built

[#580](https://github.com/altqx/hikari/issues/580) built menus 1–4, 8, 9 and the Set FPS and MKV rows of 28:

- **Grid rows.** The row menu follows menu 1. Duplicate and Delete name the selection's count (`ShellController.selectedCount`); Insert, Paste special, Join, Split and Make times continuous are submenus whose rows drop the parent's word. Hide selected lines (GRID_HIDE_SELECTED) is now only a hotkey and a command search row.
- **Grid header.** A right-click in the header row emits `LineGrid::headerMenuRequested` and opens the column list (`gridHeaderMenu`), ticked when shown. Grid ⋯ › Columns ▸ is a second instance of the same `GridColumnsMenu` component.
- **Grid ⋯.** `panelOptionsMenu` hosts Filtering ▸ and Columns ▸ at its top while it is open for the Grid and takes them out for any other panel. Ignore filtering joins Fold generated lines as one of the Grid's own items; an own item with a `command` takes Shift+click hotkey mapping like any other row.
- **Line groups.** "Add N selected lines" names the Grid's selection; Ungroup sits alone after a separator.
- **Tag buttons and the tag list.** Tag buttons take Tab focus, so the Menu key opens their menu. The tag list has a ⋯ button beside its first row, with the scroll bar under it ("Tag list options"); while the list is open, the Menu key in the Line editor opens those options instead of the text menu.
- **Menu bar.** Subtitles › Set FPS ▸ and File › Import subtitles from MKV…; the docs export (paths "Grid header menu > …" and "Grid options > …") follows.
- **Names.** GRID_PASTE_TRANSLATION is "Paste translation from a file…" and GRID_TRANSLATION_DIALOG "Translation matching…" in the hotkey list and the command search (1.3). In the Grid's menu it is the submenu Translation matching ▸: Add line, Join lines and Delete line, under **Original** and again under **Translation**. The hotkey and the command search list the same six in a quick pick.

### What CX5 built

[#581](https://github.com/altqx/hikari/issues/581) built menus 10–15:

- **One video menu.** `VideoContextMenu.qml` serves the panel and full screen. Rows that only make sense in full screen (Open editor, the file rows, Recently opened ▸, Progress bar, Full screen bar ▸) are hidden in the panel, not greyed out. A `ShellMenu` with `shown: false` hides its row in the parent menu.
- **Submenus.** Full screen on ▸ (only with a second monitor), Export frame ▸, Audio track ▸ and Chapters ▸. The two Recently opened submenus are one, with a heading per kind. Audio tracks, chapters and the bar modes are radio rows (`MenuRadioItem.qml`); headings are `MenuHeading.qml`.
- **Check items.** Full screen, Progress bar, Render cost (also in the menu bar) and Tap to time are check items wherever they appear.
- **Zoom.** The video menu gains GLOBAL_RESET_VIDEO_ZOOM, “Reset zoom and pan”, the name the menu bar took in 10.2.
- **Full screen bar.** The modes are “Show when the pointer moves”, “Always show” and “Never show”, in the menu, on the bar's mode button and in the hotkey row.
- **Speaker.** Shift+Tab in full screen focuses the bar's speaker, and the bar stays up while it has focus; the Menu key opens its output menu, which now always shows the “Output device” heading.
- **Audio overflow.** » (menu-more) icon; the folded play buttons have their own group; Tap options ▸ is a real submenu (without its own Tap to time row, which sits just above it); Frequency curve ▸ (Linear, Speech, Logarithmic) sits with Waveform and Spectrum and is always shown; the toolbar Speech toggle switches Linear ↔ Speech.
- **Names.** Auto-commit, Go to the next line after commit, Karaoke and Speech read the same in the menus, the dropdowns, Customise and the tooltips.

### What CX6 built

[#582](https://github.com/altqx/hikari/issues/582) built menus 16–28:

- **Panels.** The panel ⋯ ends with Float or Dock and then Close, alone after a separator; “Close reference” is now “Close”. Automation's Clear runs has its own group. Show times and Show frames moved from the Video ⋯ to the Line editor ⋯. View › Panels › name is Show, one Float/Dock row, then Close.
- **Video follow.** The submenus read “Move video to the selected line ▸” and “After moving, play ▸”, and Settings uses the same names. The choices keep their wording.
- **Floating window (18.1).** The title bar ⋯ stays a window menu: Dock, a separator, then Close. With `Flag_HideTitleBarWhenTabsVisible` only a window of 2+ groups shows its own title bar, so a panel menu there would be ambiguous and would lose Dock and Close for the whole window. A single-panel window shows only its tab header, whose ⋯ is the full panel menu.
- **Document tabs.** A tab's menu has Save, Save all, Show in folder and Copy path (submenus with one row per file when the tab has video, audio or keyframes), Subtitle comparison ▸ (Compare and Turn off comparison first), Switch to ▸, then Close, Close other tabs, Close tabs to the right, Close all tabs and Reopen closed tab. The empty tab bar offers New tab, Save all, Switch to ▸, Close all tabs and Reopen closed tab. The close rows act on the tabs of the window the menu is in and ask only about unsaved work. Reopen closed tab opens the file the window's last closed tab showed, as it is on disk, at the same place and active line. Each further use goes one tab back. Files that are open again are passed over, untitled tabs aren't remembered, and the row is greyed when nothing is left. A file that is gone gets a notice. The list is only in memory, 20 tabs per window. The current tab takes Tab focus; Left and Right move between tabs, and the Menu key or Shift+F10 opens the focused tab's menu.
- **Styles.** The style row menu and the panel's » menu use one name per command (Edit style…, Style manager, New style…), and Delete comes last. The Style manager list ⋯ puts Delete unused styles after a separator.
- **Automation.** A macro's Run shows its own shortcut and the run-script icon, with the shortcut rows in their own group. A right-click on a script row opens the script's ⋯ menu, and the Menu key opens it from the ⋯ button. In a script dialog, Presets ▸ takes dialog-memory, Delete preset ▸ sits behind a separator, and Reset takes restore-default.
- **Reference tray.** The menu starts with Copy. Its “Also in” list comes from the right-clicked reference row, reads “title, line N”, and shows a disabled “No other occurrences” when there are none. Choosing a line in the edited document selects it there.
- **Icons.** » (menu-more) marks only overflow; the layout switcher's dropdown uses a chevron. The visual tool rail's overflow rows are check items, as in the full-screen Tools menu.

### What CX7 built: Grid and Line editor

[#810](https://github.com/altqx/hikari/issues/810) (gate Q542, option A) regrouped the menus wave 8 had grown:

- **Grid row menu.** 25 rows in 7 groups, at most two levels deep: clipboard (Insert ▸ … Paste special ▸) | structure (Join ▸, Split ▸, Swap lines, Make times continuous ▸, Make line group) | text (Line breaks ▸, Change case ▸, Swap dialogue alternatives, Remove tags…) | Typesetting ▸ (layers, Blur and glow layers…, Build layers with the last values, Typesetting graph… | Interpolate across lines… | Position to margins, Margins to position), Change alignment, keep position ▸, Align and distribute ▸ | AI actions ▸ | view (Select lines visible on video, Show subtitles preview, Translation matching ▸, Add QC note…) | Delete text, Delete N lines. The Review rows are four static rows shown while Review is on.
- **Aegisub folds.** Convert Aegisub folds to line groups is hidden, not greyed, in the row and line group menus unless the file has folds; Subtitles › Convert Aegisub folds to line groups is its permanent home.
- **Reasons.** Interpolate across lines…, Paste translation from a file…, Typesetting graph…, Copy columns, Paste columns (no lines selected, or no text on the clipboard) and Every N frames or seconds… show why they are disabled in their `reason` line, as Lock layout does.
- **Line editor text menu.** The shared rows take the Grid's order (text rows with Remove tags… | Blur and glow layers…, Phantom ▸ | AI actions ▸), a read-only field keeps the separator after Select all, the check item reads “Check spelling as you type”, and with a Project open the two dictionary rows read “Add “word” to project dictionary” and “Add “word” to my dictionary” (dictionary-add, the default tier first).
- **Strip » and Original text ».** Both take Tab focus and the tooltip “More options”, as does the tag list's ⋯. Text position ▸ is nine radio rows named as in the Grid (“Top left (\an7)” … “Middle centre (\an5)”), and so are the strip's picker and its tooltip. Original text » shows the bound keys. “Add a tag button…” takes the ellipsis, on the strip and in the » menu.
- **Align and distribute ▸ and Phantom ▸.** Headings “Align” and “Distribute” carry the verb, so the rows read “Left edges” … “Vertically”; Settings › Shortcuts keeps the full names. The submenu takes align-distribute and the Phantom rows phantom-keep-start and phantom-keep-end.
- **AI actions ▸.** One name for the submenu, the strip button and the command (no “…”: it opens a menu). Custom actions follow the built-in ones after a separator, and one that asks each time ends in “…”. “Edit actions” and “Add a model in Settings › AI” lose the ellipsis (rule 19.2). The command list says “Add QC note…”, as the menu does.

### What CX7 built: video, audio and node effects

[#810](https://github.com/altqx/hikari/issues/810) (gate 1, 2026-11-16) changed the area-B menus:

- **Video.** Full screen on ▸ lists every monitor, Monitor 1 included, as radio rows; in full screen the current monitor is checked. Recently opened ▸ hides a heading whose list is empty and the separator between them, and the submenu itself when both lists are empty. Change aspect ratio… takes the ellipsis, and Settings › Shortcuts names it, Open video… and Open subtitles… the same way. Chapter times in the video menus have no brackets. Filters ▸ takes the menu's own `itemPrefix`.
- **Audio.** Each play command has one name, the menu's, in the menus, the toolbar tooltips and Settings › Shortcuts. The bar's tooltips are the names of the rows they fold into (Waveform, Spectrum, Auto-scroll, Sync with video, Auto split), and the » tooltip is “More options”. Customise rows show or hide a button, so they show no key; Zoom and volume sliders takes audio-sliders and its heading is a `MenuHeading`. In Tap options, Snap to vocal onsets, Speed ▸ and Calibrate latency… are one group. The full-screen speaker's last row is “Audio settings” (no “…”: it opens Settings at a page, rule 19.2).
- **Node effects.** The graph menu button shows ⋯ (panel-menu) with the tooltip “More options”. “From the library” opens a submenu, so it has no “…”, on the empty canvas button too. From a preset ▸ heads its first group “For karaoke lines”. The Export as template lines ▸ rows are plain actions with the export icon.
- **Full screen bar.** The exit button's tooltip shows the bound key (Esc when none) through `bitmapTip`, and Shift+click sets its shortcut.

### What CX7 built: panels, tabs, Explorer and fonts

[#810](https://github.com/altqx/hikari/issues/810) (the beta.4 audit, gate 1 approved 2026-11-16) built mockup sections 4–7 and 15 and the panel rows of rules 17–20:

- **Explorer.** The row menu reads Open in a new tab, Open in this tab | Show in folder, Copy path | New subtitle file here, Rename | Move to the trash…, the destructive row alone at the end. The Explorer ⋯ holds the tool strip's New subtitle file, Refresh, Group by name and Show all files, so they stay reachable when a narrow header hides the strip.
- **Empty tab bar.** Move tab to new window and Move tab to window ▸ show only on a tab; the empty bar is New tab, Save all, Switch to ▸ | Close all tabs again.
- **QC notes ⋯.** Import notes from the clipboard… (it can ask Add or Replace) and Delete all notes…, alone after a separator; its question's button is “Delete all”. The empty panel's button is “Import from the clipboard”.
- **Panel ⋯.** Show times / Show frames and both Video follow submenus are radio rows. The side bar rows read “Move left in the side bar” and “Move right in the side bar”, and Move out of the side bar takes side-bar-off. A missing plugin's last row is “Remove from the layout” (remove), as in View › Panels; “About %1” has no ellipsis. Shift+F10 opens a side bar icon's menu, like the Menu key.
- **Floating window.** The title bar ⋯'s Close closes each panel of the window through `closePanel`, so a Reference panel unloads its reference and a missing plugin's panel leaves the layout.
- **Fonts and layouts.** The Style editor's + takes the font picker's order (catalogues | New catalogue…, Add fonts from subtitles…), with New catalogue… always shown. The catalogue chooser, the layout presets and the saved layouts are radio rows. “Manage font catalogues” names its window; “Manage layouts” has no ellipsis, in the switcher and in View › Layout ▸. The Menu key and Shift+F10 open the tier menu of a saved layout or a font catalogue, and Manage layouts' ⋯ takes Tab focus.
- **Tooltips.** Every panel-area ⋯ says “More options” (the panel's or row's name goes to `Accessible.description`), and the Styles » too. Keys are no longer written into labels: Manage layouts' Rename and Delete and the Style manager's Move up and Move down show their key in the tooltip only.

### What CX7 built: Automation, Hikari AI and presets

- **Preset ⋯ (Shift times, Timing postprocessor).** Save as preset…, Rename preset… | Copy to …, Move to … (with a Project) | Use in the Timing layout (postprocessor) | Delete preset…: the destructive row is last, alone.
- **Script dialog ⋯ › Presets ▸.** {presets} | Save as preset… | Copy to project ▸, Copy to yours ▸, Move to project ▸, Move to yours ▸ (with a Project) | Delete preset ▸.
- **Agent panel.** The thread button shows ⋯ (panel-menu). Its menu is Rename thread…, Export as Markdown… | Compact thread, New thread from summary | Delete thread (a notice offers Undo; it asks when Undo isn't possible). A thread row opens the same menu on right-click and the Menu key, for that thread. An answer gets Copy | Select all. Model and Mode are radio rows, the provider in the detail column; their Settings rows (“Settings › AI”, “Default for new threads”) take no “…” (rule 19.2). “Thread” is the one name: Compact thread in the menu, the slash menu, the 97% offer and the compact icon's label (rule 21).
- **One ⋯ tooltip.** “More options” on the Automation script and recommended rows (the row's name goes to the accessible description), the script dialog, the preset bar, Shapes, All tags and the Agent thread button.
- **Shapes and All tags.** The Menu key on the list opens the row's tier menu with a Project open; the hidden tier rows in the ⋯ take no height without one.
- **Icons.** The three MCP Copy setup rows use edit-copy (rule 18).

### What CX7 built: menu bar

[#810](https://github.com/altqx/hikari/issues/810) (PR 6, audit 1b) regrouped the eight menus and the title bar's » the same way:

- **One name per command.** A menu row, its Settings › Shortcuts name and its window title read the same: Close tab, Save all, Save translation…, Name new files after the video, Select lines…, Shift times…, Set new FPS…, Open keyframes…, Open timecodes…, Video details, Apply Power-Pin data…, Copy Power-Pin data from lines, Check karaoke, QC notes, Explorer, Hide tags in the Grid, Report an issue…. Load session from file…, Save session to file…, Delete old autosaves… and Open dummy video… are now named in Settings › Shortcuts too (391 → 396 named rows with Run the last macro again).
- **File.** Open | Recently opened subtitles ▸ (each row's status text names its path) | MKV and lyrics imports | Save rows and [x] Name new files after the video | autosaves and Last session ▸ | Remove subtitles from the editor, Close tab, Reopen closed tab, Close project | Settings | Close window, Exit. Last session ▸ puts its startup choice under the heading “At startup” as three radio rows.
- **Edit.** Review ▸ follows History when Review is on. Sort all lines ▸ and Sort selected lines ▸ have their own group.
- **Subtitles.** Timing helpers ▸ gathers the keyframe snaps, lead-in and lead-out, the one-frame moves, the two extends and the timing assistant. Convert Aegisub folds to line groups follows Set FPS ▸ and, with a file open, is greyed with “No Aegisub folds in this file”. Typesetting graph… shows “Layout is locked”.
- **Video.** Tracking ▸ rows that need a video show “Open a video first”, and Revert motion data is last. Full screen and Change aspect ratio… are rows here too. Audio track ▸ and Chapters ▸ are radio rows; a chapter's time is in the detail column, without brackets.
- **Audio.** Recently opened audio ▸ follows Open audio…, Save audio of selected lines… (GLOBAL_SAVE_SELECTED_AUDIO, 5349) follows Close audio, and the join row reads “Apply the audio selection and end the previous line there”.
- **Automation.** Run the last macro again (GLOBAL_AUTOMATION_RERUN_LAST_MACRO, 5342) joins Run last loaded script and Repeat last run, whose detail column names the macro it repeats. Macro and plugin command rows show their own shortcut in the key column, and plugin commands and macros each have their own separator.
- **View.** Layout ▸ ends with Restore the previous layout. Left side bar and Right side bar are check items, and Reset side bars and every panel row show “Layout is locked” when the layout is locked. Panels ▸ lists the built-in panels in four groups (editing, tools, AI, node effects) with plugin panels after; each panel's submenu is Show, Float or Dock | Close. Explorer and Log are check items, as is Hide tags in the Grid. Show stays enabled on a panel that is already shown and raises it (VW15, kept).
- **Help.** Getting started, User guide, What's new | Report an issue…, Open user folder | Check for updates | About, Credits.
- **Icons.** Ten new roles: chevron-up, audio-to-selection-start, audio-to-selection-end, start-frame-earlier, start-frame-later, end-frame-earlier, end-frame-later, shift-frames-to-video, timing-helpers and tracking; review-panel is now placed.

Proposal for [#578](https://github.com/altqx/hikari/issues/578), from the 2026-10-31 decisions in the card and the round-2 decisions of 2026-11-02 (round 2 wins where they differ). The mockup draws each menu before and after in Light, Dark and high contrast with the theme roles and the icons from `src/ui/icons`: `cx2/index.html` and the screenshots on the orphan branch `evidence/w8-cx2`. The owner approved every menu and every flagged point on 2026-11-02 ([#578 decision](https://github.com/altqx/hikari/issues/578)); CX3–CX6 build this.

Notation as above, plus: `{keys}` is the default binding shown in the key column; an icon role that is not in `src/ui/icons` yet is a new icon CX3 draws.

### PostHog tie-break data

`command_used`, last 30 days to 2026-11-02, test account excluded: 117 uses by 3 people (beta.1 37, beta.2 27, beta.3 53 by 2 people). By pointer 84, by key 33. Top commands: VIDEO_PLAY_PAUSE 22, GLOBAL_SETTINGS 9; GLOBAL_CHECK_FOR_UPDATES, AUDIO_GOTO, GLOBAL_UNDO, VIDEO_FULLSCREEN_BAR and GLOBAL_VIDEO_RENDER_COST 4 each. Grid menu commands: GRID_PASTE_COLUMNS 1, GLOBAL_REMOVE_LINES 2. That is too little to rank rows; it was used only to keep Play / Pause at the top of the video menus.

### 1. Grid: right-click a row (CX4 #580; inventory R1)

Right-click a row or empty space, and now also the Menu key and Shift+F10 (anchored at the current row).

- Insert ▸ (add; was “Insert before … (sub-items no longer repeat “Insert”)”)
  - Before (insert-before)
  - After (insert-after)
  - ──
  - Before, at video time (insert-before)
  - After, at video time (insert-after)
  - Before, at video frame time (insert-before)
  - After, at video frame time (insert-after)
- Duplicate 3 lines (duplicate; {Ctrl+D}; was “Duplicate lines”)
- Blur and glow layers… (layers; AU18 #852)
- Build layers with the last values (layers-repeat; AU18 #852)
- Cut (edit-cut; {Ctrl+X})
- Copy (edit-copy; {Ctrl+C})
- Paste (edit-paste; {Ctrl+V})
- Paste special ▸ (paste-special; new)
  - Copy columns (columns-copy; {Ctrl+Shift+C})
  - Paste columns (columns-paste; {Ctrl+Shift+V})
  - ──
  - Paste translation from a file… (paste-translation; was “Paste translation text”)
- ──
- Join ▸ (join-lines; new)
  - Join (join-lines)
  - Keep first (join-keep-first)
  - Keep last (join-keep-last)
- Split ▸ (split-lines; was “Split lines”)
  - At video time (split-at-video)
  - Into frames (split-frames)
  - ──
  - Into characters (split-characters)
  - Into words (split-words)
  - By wraps (split-wraps)
- Swap lines (swap-lines; was “Swap”)
- Make times continuous ▸ (continuous-next; new)
  - With the previous line (continuous-previous)
  - With the next line (continuous-next)
- Make line group (make-tree)
- ──
- Select lines visible on video (select-visible; was “Select all lines visible on video”)
- Show subtitles preview (reference; {Ctrl+Q})
- Translation matching… (translation-shift; was “Dialogue shifting window”)
- ──
- Delete text (clear; {Alt+Del})
- Delete 3 lines (delete; {Shift+Del}; was “Delete lines”)

Changes:

- 29 top rows in one block become 16 rows in four groups: the clicked lines, structure, view and selection, then deletes alone at the end.
- Cut · Copy · Paste use the order every text menu uses (the decision listed Copy · Cut · Paste; see 1.2).
- Every row shows its real binding from Settings › Shortcuts; Copy, Cut, Paste and Delete lines no longer carry key text in their labels.
- Duplicate and Delete name the selection's count (“Duplicate line” and “Delete line” for one).
- Hide selected lines (GRID_HIDE_SELECTED) leaves the menu (round 2).

Approved:

- **1.1** Approve the grid row menu as drawn.
- **1.2** Use Cut · Copy · Paste here, matching the text menus, instead of Copy · Cut · Paste.
- **1.3** Rename “Dialogue shifting window” to “Translation matching…” (the window's own name) and “Paste translation text” (it opens a file dialog) to “Paste translation from a file…”, in the menu, the hotkey list and the command search.
- **1.4** Inside Insert ▸, Split ▸, Join ▸ and Make times continuous ▸, rows drop the parent's word (“Before”, “Into words”, “Keep first”); the hotkey list keeps the full names.

### 2. Grid: right-click the column header (CX4 #580; inventory R1 (header))

Right-click the header row. Today it opens the whole row menu.

- [x] Layer
- [x] Start time
- [x] End time
- [x] Actor
- [x] Style
- [x] Left margin
- [x] Right margin
- [x] Vertical margin
- [x] Effect
- [x] Characters per second
- [x] Line wraps
- ──
- [x] Hide empty columns
- Reset column widths (restore-default)

Changes:

- The header opens the column list, as Aegisub does (round 2). Ticked means shown; the old menu's “Hide …” checks were ticked when hidden.
- The same list is Grid ⋯ › Columns ▸.

Approved:

- **2.1** Approve the header menu as drawn.

### 3. Grid ⋯ (panel options) (CX4 #580; inventory R10 Grid)

The Grid's ⋯ button, a right-click on its header tab, the Menu key and Shift+F10 on the tab.

- Filtering ▸ (filter; moved here)
  - Filter (filter)
  - Turn off filtering (filter-off)
  - ──
  - [x] Filter hides selected lines (was “Hide selected lines”)
  - [x] Hide comments
  - Hide lines with styles (styles)
  - [x] Show unconfirmed
  - [x] Show untranslated
  - ──
  - [x] Reverse filtering
  - [x] Filter after loading subtitles
  - [x] Do not reset previous filtering
- Columns ▸ (columns; was “Hide columns ▸ in the row menu”)
  - [x] Layer
  - [x] Start time
  - [x] End time
  - [x] Actor
  - [x] Style
  - *… 6 more columns*
  - ──
  - [x] Hide empty columns
  - Reset column widths (restore-default)
- [x] Ignore filtering in some actions (moved here)
- [x] Fold generated lines
- ──
- Move panel… (panel-move)
- Float (panel-float; was “Undock”)
- ──
- Close (tab-close)

Changes:

- Filtering ▸, Columns ▸ and Ignore filtering move here from the row menu: they change the view, not the clicked lines.
- Filtering ▸ starts with the two commands, then what to hide or show, then how filtering behaves.
- The filter check is “Filter hides selected lines”, and the one-off action is “Hide selected lines now”, in the menu, Settings › Shortcuts and the command palette alike ([#1575](https://github.com/altqx/hikari/issues/1575)).
- Shared panel rows: Float replaces Undock, and Close sits alone after a separator (menu 16).

Approved:

- **3.1** Approve the Grid ⋯ menu as drawn.

### 4. Grid: right-click a line group's description row (CX4 #580; inventory R2)

Right-click a group description row, and now the Menu key and Shift+F10.

- Select the group's lines (tree-select)
- Add 3 selected lines (tree-add-lines; was “Add lines”)
- Copy line group (edit-copy)
- Change description… (edit; was “Change description (opens a popover)”)
- ──
- Ungroup (remove; was “Delete”)

Changes:

- “Delete” only dissolved the group and kept its lines. It is now “Ungroup”, alone after a separator, with remove's icon instead of delete's.
- “Add 3 selected lines” says it adds the Grid's selection, not the clicked group.

Approved:

- **4.1** Approve the line group menu as drawn.

### 5. Line editor and Original text: text fields (CX3 #579; inventory R3)

Right-click in the Line editor or Original text, the Menu key or Shift+F10. Drawn over a misspelled word.

- *colour*
- *color*
- Add “colour” to dictionary (dictionary-add; was “Add word "colour" to dictionary”)
- ──
- Undo (undo; {Ctrl+Z}; new)
- Redo (redo; {Ctrl+Y}; new)
- ──
- Cut (edit-cut; {Ctrl+X})
- Copy (edit-copy; {Ctrl+C})
- Paste (edit-paste; {Ctrl+V})
- Delete (clear; {Del}; moved here)
- ──
- Select all (select-all; {Ctrl+A}; new)
- ──
- Blur and glow layers… (layers; AU18 #852)
- ──
- [x] Spellchecker

Over a grammar mark:

- *grammar message row*
- *were*
- ──
- Ignore this rule (hide; dimmed “Turns off Agreement”)
- ──
- Undo (undo; {Ctrl+Z})
- Redo (redo; {Ctrl+Y})
- ──
- Cut (edit-cut; {Ctrl+X})
- Copy (edit-copy; {Ctrl+C})
- Paste (edit-paste; {Ctrl+V})
- Delete (clear; {Del})
- ──
- Select all (select-all; {Ctrl+A})
- ──
- Blur and glow layers… (layers)
- ──
- [x] Spellchecker

Changes:

- Suggestions and the dictionary row stay on top, as in Aegisub. Below them sit the rows of the shared text menu (menu 6) in the same order.
- Delete joins the clipboard group, and Undo, Redo and Select all are added.
- The Spellchecker switch is a view setting, so it goes last.
- The two dictionary rows become one name, Add “word” to dictionary. Labels lose their & access keys.
- Delete uses clear's icon, as Delete text does in the Grid; trash (delete) stays for deleting lines and objects.

Approved:

- **5.1** Approve the Line editor text menu as drawn (spelling and grammar variants).
- **5.2** Text-field Delete takes the clear icon, not delete.

### 6. Every other text field (replaces Qt's menu) (CX3 #579; inventory R4)

Right-click any plain text field or text area (73 fields in 41 files), the Menu key or Shift+F10.

- Undo (undo; {Ctrl+Z})
- Redo (redo; {Ctrl+Y})
- ──
- Cut (edit-cut; {Ctrl+X})
- Copy (edit-copy; {Ctrl+C})
- Paste (edit-paste; {Ctrl+V})
- Delete (clear; {Del})
- ──
- Select all (select-all; {Ctrl+A}; was “Select All”)

Read-only field:

- Undo (undo; {Ctrl+Z}; disabled)
- Redo (redo; {Ctrl+Y}; disabled)
- ──
- Cut (edit-cut; {Ctrl+X}; disabled)
- Copy (edit-copy; {Ctrl+C})
- Paste (edit-paste; {Ctrl+V}; disabled)
- Delete (clear; {Del}; disabled)
- ──
- Select all (select-all; {Ctrl+A})

Changes:

- One shared ShellMenu replaces Qt's Fusion menu: the app's look, status-bar help and IconTheme icons. Qt's icons only showed where a system icon theme had them.
- Same rows and order as Qt's, in sentence case (“Select all”). Keys come from the platform; Redo shows the app's Ctrl+Y.
- Read-only fields keep every row and grey out the ones that would change the text, so the menu has the same shape everywhere.

Approved:

- **6.1** Approve the shared text menu as drawn.
- **6.2** Read-only fields grey out rows instead of hiding them.

### 7. Time and number fields (CX3 #579; inventory R5)

Start, End, Duration, margins, layer and every NumberField. Today a right-press starts a scrub and the menu is swallowed.

- Undo (undo; {Ctrl+Z})
- Redo (redo; {Ctrl+Y})
- ──
- Cut (edit-cut; {Ctrl+X})
- Copy (edit-copy; {Ctrl+C})
- Paste (edit-paste; {Ctrl+V})
- Delete (clear; {Del})
- ──
- Select all (select-all; {Ctrl+A})

Changes:

- Both TimeField and NumberField use right-drag to scrub, so the round-2 exception (“unless they use right-drag”) would leave every one of them without a menu.
- Proposal: a right-click that doesn't move opens the shared text menu on release. A right-drag still scrubs and opens nothing. The Menu key and Shift+F10 always open it.

Approved:

- **7.1** Time and number fields open the shared text menu on a right-click without movement; right-drag keeps scrubbing. (Without this they get no menu.)

### 8. Line editor: custom tag button (CX4 #580; inventory R6)

Right-click a custom tag button, and now the Menu key and Shift+F10 on a focused button.

- Edit… (edit; was “Edit... (three dots)”)
- Move left (move-left)
- Move right (move-right)
- ──
- Remove (remove)

Changes:

- Only the ellipsis changes: “Edit…” uses the … character like every other menu.

Approved:

- **8.1** Approve.

### 9. Tag autocomplete list: options (CX4 #580; inventory R7)

A new ⋯ button in the list's header opens these options. A right-click on a row opens the same menu, and so do the Menu key and Shift+F10.

- [x] Show description
- [x] Show all tags
- [x] Show VSFilterMod tags

Changes:

- The rows stay as they are. The list gains a ⋯ button (panel-menu, tooltip “Tag list options”), so the menu is no longer hidden behind a right-click.

Approved:

- **9.1** Approve the ⋯ button; right-click on a row keeps opening the same options.

### 10. Video: right-click the picture (panel) (CX5 #581; inventory R8)

Right-release on the picture with the default tool, or the Menu key. Drawn while playing, with chapters and two audio streams.

- Copy video position (copy-position)
- Pause (media-pause; {Space})
- Stop (media-stop)
- [x] Full screen ({F}; was “Full screen / Exit full screen”)
- Full screen on ▸ (monitor; was “one inline row per extra monitor”)
  - *Monitor 2* (monitor)
- ──
- Export frame ▸ (frame-snapshot; new)
  - Save as PNG… (frame-snapshot)
  - Copy (frame-copy)
  - ──
  - Save with subtitles as PNG… (frame-snapshot-subtitles)
  - Copy with subtitles (frame-copy-subtitles)
  - ──
  - Save subtitles only as PNG… (subtitles-snapshot; FA9)
  - Copy subtitles only (subtitles-copy; FA9)
- Audio track ▸ (video-streams; new)
  - (•) Japanese (AAC)
  - (•) English (AAC)
- Chapters ▸ (chapters; new)
  - (•) Opening (dimmed “0:00:00”)
  - (•) Part A (dimmed “0:01:30”)
  - (•) Ending (dimmed “0:22:10”)
- ──
- [x] Render cost (was “Show / hide render cost”)
- Change aspect ratio (aspect-ratio)
- Reset zoom and pan (zoom-reset; new)
- ──
- Unload video (close-video)

Changes:

- 22 top rows become 12. Frames, audio tracks and chapters each get a submenu; streams and chapters were unlabelled check groups at the end.
- Full-screen-only rows are hidden here, not greyed out (round 2): Open editor, Progress bar, Full screen bar ▸, Open video…, Open subtitles…, Recently opened ▸.
- Full screen and Render cost are check items. Play/Pause keeps switching its label.
- New: Reset zoom and pan (round 2), the command the menu bar calls “Turn off video zoom”. It resets both zoom and pan (VideoView::resetZoom).
- The monitor rows move into Full screen on ▸, shown only with a second monitor.

Approved:

- **10.1** Approve the panel video menu as drawn.
- **10.2** Rename the menu bar's Video › “Turn off video zoom” to “Reset zoom and pan” too, so the command has one name. Done by FA12 ([#569](https://github.com/altqx/hikari/issues/569)).

### 11. Video: right-click in full screen (CX5 #581; inventory R8)

Right-click or the Menu key in full screen.

- Pause (media-pause; {Space})
- Stop (media-stop)
- [x] Full screen ({Escape}; was “Exit full screen”)
- Full screen on ▸ (monitor; new)
- Open editor (editor)
- ──
- Open video… (open-video; {Ctrl+Shift+O}; was “Open video”)
- Open subtitles… (open-subtitles; {Ctrl+O}; was “Open subtitles”)
- Recently opened ▸ (recent-subtitles; was “two submenus”)
  - heading “Subtitles”
  - *episode-01.ass* (recent-subtitles)
  - *episode-02.ass* (recent-subtitles)
  - ──
  - heading “Videos”
  - *episode-01.mkv* (recent-video)
- ──
- Export frame (frame-snapshot)
- Audio track (video-streams)
- Chapters (chapters)
- ──
- [x] Progress bar (was “Show / hide progress bar”)
- [x] Render cost (was “Show / hide render cost”)
- Full screen bar ▸ (show-toolbar; {Tab})
  - (•) Show when the pointer moves
  - (•) Always show
  - (•) Never show
- Change aspect ratio (aspect-ratio)
- Reset zoom and pan (zoom-reset; new)
- ──
- Unload video (close-video)

Changes:

- Same groups as the panel menu, plus the full-screen rows: Open editor, the file rows, Progress bar and Full screen bar ▸.
- Open video… and Open subtitles… get the ellipsis the menu bar has. The two Recently opened submenus become one, with a heading per kind.
- 17 top rows, above the ~12 guide. The full-screen file rows (owner decision) are what push it over; they stay together in their own group.

Approved:

- **11.1** Approve the full-screen video menu as drawn.
- **11.2** Merge the two Recently opened submenus into one with Subtitles and Videos headings.

### 12. Full screen bar ▸ (also the bar's mode button) (CX5 #581; inventory R8a)

Video menu in full screen, and the full-screen bar's mode button.

- (•) Show when the pointer moves (was “Auto”)
- (•) Always show (was “Always”)
- (•) Never show (was “Never”)

Changes:

- Auto, Always and Never only made sense with the status-bar help. The rows now say what they do. The hotkey row becomes “Full screen bar: when the pointer moves / always / never”.

Approved:

- **12.1** Rename the three modes as drawn.

### 13. Full-screen speaker: right-click (CX5 #581; inventory R9)

Right-click the full-screen bar's speaker (a left-click mutes), and now the Menu key and Shift+F10 on it.

- heading “Output device”
- (•) Speakers (Realtek)
- (•) HDMI output
- ──
- Audio settings… (settings-audio)

Changes:

- Adds the “Output device” heading the Audio panel's copy of this menu already shows.

Approved:

- **13.1** Approve.

### 14. Audio: overflow menu (CX5 #581; inventory M3)

The overflow button at the end of the audio bar. Its icon changes from ⋯ to » (menu-more). It shows at every width, because Go to selection start and end are in no other menu (FA10b #726). In a wide bar the menu holds only those two rows; the other rows appear as the bar folds them out, so no row is also a button in the bar.

- Play before the mark (play-before-mark)
- Play after the mark (play-after-mark)
- Play to the end (play-to-end)
- ──
- [x] Auto-commit (was “Automatically apply changes”)
- [x] Go to the next line after commit (was “Go to the next line after applying changes”)
- Go to selection (go-to-selection)
- ──
- (•) Line timing
- (•) Karaoke
- [x] Auto split
- Split syllable at the cursor (karaoke-split)
- Switch long syllables between \k and \kf (karaoke)
- [x] Tap to time
- Tap options ▸ (karaoke-tap; was “Tap options (closed this menu, opened another)”)
  - Start tapping (karaoke-tap)
  - ──
  - heading “Each syllable”
  - (•) Hold the key: releasing it leaves a gap
  - (•) Press the key: no gaps
  - ──
  - [x] Snap to vocal onsets
  - Speed ▸ (playback-speed; dimmed “100%”)
  - Calibrate latency… (tap-calibrate; dimmed “40 ms”)
- ──
- (•) Waveform
- (•) Spectrum
- [x] Speech spectrum (was “Speech (non-linear spectrum)”; while the toggles fold)
- ──
- Go to selection start (video-to-start-time; FA10, at every width)
- Go to selection end (video-to-end-time; FA10, at every width)
- ──
- [x] Auto-scroll (while the toggles fold)
- [x] Sync with video (while the toggles fold)

Changes:

- The folded play buttons get their own group, apart from the commit group.
- One name per setting: Auto-commit, Go to the next line after commit, Speech spectrum (round 1). Speech spectrum moves next to Waveform and Spectrum.
- Tap options becomes a real submenu with an icon, instead of closing this menu and opening another one in its place.
- This is an overflow, so its button uses » (menu-more). ⋯ stays for options of a panel or object.

Approved:

- **14.1** Approve the audio overflow menu as drawn.

### 15. Audio bar dropdowns and tooltips (renames only) (CX5 #581; inventory Commit ▾, Tap ▾, Customise)

Split-button arrows and the Customise gear on the audio bar.

- **Commit ▾**
- Commit (commit)
- ──
- [x] Auto-commit (was “Automatically apply changes”)
- [x] Go to the next line after commit (was “Go to the next line after applying changes”)
- **Tap ▾**
- [x] Tap to time (was “Start tapping / Stop tapping”)
- **Customise**
- [x] Auto-commit
- [x] Go to the next line after commit
- [x] Go to selection

Changes:

- Toolbar labels stay short (“Auto-commit”, “Next after commit”, “Line”, “Speech”); their tooltips give the full names above.
- Tap to time becomes a check item everywhere, as the round-1 toggle rule asks.

Approved:

- **15.1** Approve the renames.

### 16. Panel ⋯ and View › Panels › panel (CX6 #582; inventory R10, menu bar)

Every panel's ⋯, a right-click on its tab, the Menu key and Shift+F10 on the tab; View › Panels › name in the menu bar. Drawn for the Reference panel in a tab group.

- Compare with reference (compare)
- ──
- Move panel… (panel-move)
- Move tab left (tab-move-left)
- Move tab right (tab-move-right)
- Float (panel-float; was “Undock”)
- ──
- Close (tab-close; was “Close reference”)
- **View › Panels › Reference**
- Show (show; disabled)
- Float (panel-float)
- ──
- Close (tab-close; was “Hide”)

Changes:

- Float/Dock and Close everywhere (round 2). The ⋯ row switches its label between Float and Dock, with its icon.
- Close comes last, alone after a separator; “Close reference” becomes “Close”.
- View › Panels › name gets the same words: Show, Float or Dock, then Close. Hide becomes Close; Float and Dock become one switching row.

Approved:

- **16.1** Approve the shared panel rows.
- **16.2** View › Panels › name shows one Float/Dock row instead of two (one always greyed).

### 17. Panel ⋯: the panels' own rows (CX6 #582; inventory R10)

The rows above the shared ones in the Video, Automation and Line editor panels' ⋯.

- **Video**
- Move video to the selected line ▸ (video-to-start-time; was “Seek on”)
  - (•) When double-clicking a line (disabled)
  - (•) On every line change
  - (•) On a click or edit while paused
  - *… 3 more*
- After moving, play ▸ (play-line; was “Then play”)
  - (•) Nothing
  - (•) Audio to the line end time
  - (•) Video and audio to the line end time
  - (•) Video and audio to the next line start time
- **Automation**
- Load script… (automation)
- Refresh autoload scripts (refresh)
- Shortcuts in Settings… (hotkeys)
- ──
- Clear runs (remove)
- **Line editor**
- (•) Show times (moved here)
- (•) Show frames (moved here)

Changes:

- “Seek on” and “Then play” are fragments. They take the wording of their Settings rows (“Move video to selected line on:”, “On moving to another line play:”).
- Show times / Show frames switch the Line editor's time fields, so they move to the Line editor's ⋯.
- Automation's Clear runs gets its own group, away from Load and Refresh.
- Spellchecker, Reference and Grid keep their rows (Grid's grows, menu 3).

Approved:

- **17.1** Rename “Seek on ▸” and “Then play ▸” as drawn.
- **17.2** Move Show times / Show frames from the Video ⋯ to the Line editor ⋯.

### 18. Floating panel window ⋯ (CX6 #582; inventory M2)

The ⋯ on a floating window's own title bar.

- Compare with reference (compare; new)
- ──
- Move panel… (panel-move; new)
- Dock (panel-dock)
- ──
- Close (tab-close)

Changes:

- The floating window's ⋯ shows the same menu as the panel's own ⋯ (menu 16): the panel's rows, Move panel…, Dock, then Close alone. Two menus for one window were out of step.

Approved:

- **18.1** The floating title bar's ⋯ opens the full panel menu.

### 19. Document tab: right-click a tab (CX6 #582; inventory R11)

Right-click a tab, and now the Menu key and Shift+F10 on the focused tab. Drawn for a tab with subtitles and video.

- Save (save; {Ctrl+S})
- Save all (save-all)
- ──
- Show in folder ▸ (show-in-folder; was “Open the folder containing the subtitles / Open video containing folder”)
  - Subtitles (open-subtitles)
  - Video (open-video)
- Copy path ▸ (edit-copy; new)
  - Subtitles (open-subtitles)
  - Video (open-video)
- Subtitle comparison ▸ (compare)
  - Compare (compare)
  - Turn off comparison (compare-off)
  - ──
  - [x] Compare by times
  - [x] Compare by visible lines
  - [x] Compare by selections
  - [x] Compare by styles
  - Compare by selected styles (styles)
- Switch to ▸ (tab-switch; was “the tab list was inline at the top”)
  - (•) episode-01.ass
  - (•) episode-02.ass
  - (•) episode-03.ass
- ──
- Close (tab-close; {Ctrl+W}; new)
- Close other tabs (tab-close-others; new)
- Close tabs to the right (tab-close-right; new)
- Close all tabs (tab-close-all)

Changes:

- The clicked tab's actions first. The closes come last after a separator, away from Save all, with Close for this tab added.
- “Show in folder” is the one name (round 2) and Copy path is new. A tab with one file gets plain rows; with more files (video, audio, keyframes) they become submenus, one row per file.
- Subtitle comparison ▸ starts with Compare and Turn off comparison, then the Compare by … checks.
- The tab list moves into Switch to ▸.
- Close all tabs stays, since no other menu has it.

Approved:

- **19.1** Approve the tab menu as drawn.
- **19.2** Show in folder ▸ and Copy path ▸ list one row per file when the tab has more than the subtitles; with only subtitles they are plain rows.
- **19.3** Keep Close all tabs after the three new closes.

### 20. Document tabs: right-click the empty tab bar (CX6 #582; inventory R11 (tabIndex −1))

Right-click the empty part of the tab bar.

- New tab (tab-new; {Ctrl+T}; new)
- Save all (save-all)
- Switch to ▸ (tab-switch)
- ──
- Close all tabs (tab-close-all)

Changes:

- Only rows that make sense without a tab. Save (greyed) and Subtitle comparison go, and New tab is added.

Approved:

- **20.1** Approve.

### 21. Styles panel: right-click a style, and the panel's » menu (CX6 #582; inventory R13, M6)

Right-click a style (Menu key and Shift+F10 already work); the panel's overflow when its tool strip folds.

- **Right-click a style**
- Apply to the selected lines (style-apply; {Enter})
- Select lines with this style (select-lines)
- ──
- New style… (add; new)
- Edit style… (edit; was “Edit…”)
- Duplicate (duplicate)
- Copy to catalogue (copy-to-storage)
- ──
- Style manager (styles; was “Open in Style manager”)
- ──
- Delete (delete; {Del}; moved here)
- **Overflow**
- Apply to the selected lines (style-apply)
- ──
- New style… (add)
- Edit style… (edit; was “Edit style”)
- Duplicate (duplicate)
- ──
- Style manager (styles)
- ──
- Delete (delete; moved here)

Changes:

- One name per command in both menus: Edit style…, Style manager. The right-click gains New style…, which the overflow had.
- Delete leaves the Edit and Duplicate group and comes last. “Enter” and “Del” move from the labels into the key column.

Approved:

- **21.1** Approve both style menus as drawn.
- **21.2** “Style manager” without an ellipsis, as in the menu bar: it opens a window and asks nothing. (The round-1 note wrote “Style manager…”.)

### 22. Style manager: list ⋯ (CX6 #582; inventory M10)

The ⋯ over each list. Drawn for the document's list.

- Move to top (move-to-top)
- Move to bottom (move-to-bottom)
- Sort by name (sort)
- ──
- Delete unused styles (delete; moved here)

Changes:

- Delete unused styles comes last, alone after a separator (round 1).

Approved:

- **22.1** Approve.

### 23. Automation panel: right-click a macro (CX6 #582; inventory R14)

Right-click a macro row, the Menu key or Shift+F10.

- Run (run-script; {Ctrl+Alt+K}; was “Run, with the play icon and no key”)
- ──
- Set shortcut… (hotkeys)
- Clear shortcut (clear)

Changes:

- Run shows the macro's own shortcut (an example key is drawn) and takes run-script, the icon of Automation › Run the last loaded script; media-play stays for playback.
- The shortcut rows get their own group.

Approved:

- **23.1** Approve.

### 24. Automation panel: script row (right-click and ⋯) (CX6 #582; inventory M9)

The ⋯ on a script row, and now a right-click on the row (round 1), the Menu key and Shift+F10.

- Reload (refresh)
- Edit script (edit)
- ──
- Unload (unload)

Changes:

- The rows stay. A right-click on the script row opens the same menu as its ⋯.

Approved:

- **24.1** Approve.

### 25. Automation script dialog ⋯ (CX6 #582; inventory M11)

The ⋯ in a script dialog's button row.

- Last used (dialog-memory)
- Presets ▸ (dialog-memory; was “Presets ▸ used save-as's icon”)
  - *Default*
  - *Fast*
  - ──
  - Save as preset… (save-as)
  - ──
  - Delete preset (delete)
- ──
- Reset to the script’s values (restore-default; was “refresh icon”)

Changes:

- Delete preset ▸ goes behind a separator, away from Save as preset….
- Presets ▸ takes dialog-memory, so save-as means only Save as preset…; Reset takes restore-default like the other resets.

Approved:

- **25.1** Approve.

### 26. Home: right-click a recent file (CX6 #582; inventory R15)

Right-click a recent file, the Menu key or Shift+F10.

- Open (open-subtitles; {Enter})
- Show in folder (show-in-folder)
- Copy path (edit-copy)
- ──
- Remove from list (remove; {Del})
- Remove missing files (remove)

Changes:

- Already the cleanest menu. “Enter” and “Del” move out of the translated labels into the key column; the screen looks the same.

Approved:

- **26.1** Approve.

### 27. Reference tray: right-click a row (CX6 #582; inventory R16)

Right-click a row of the reference grid, and now the Menu key and Shift+F10.

- Copy (edit-copy; {Ctrl+C}; new)
- ──
- heading “Also in”
- (•) episode-01, line 12 (was “episode-01 (12 3)”)
- (•) episode-01-tl, line 14

No match:

- Copy (edit-copy; {Ctrl+C})
- ──
- No other occurrences (disabled)

Changes:

- The list now comes from the right-clicked reference row, not from the editing grid's active line (round 1).
- Copy is new (round 2): it copies the clicked rows.
- “Title (12 3)” becomes “Title, line 12”. A disabled “No other occurrences” replaces the empty menu.

Approved:

- **27.1** Approve.
- **27.2** Occurrence rows read “title, line N” and drop the unexplained length number.

### 28. Menu bar: the approved exceptions (CX4–CX6)

Rows that leave context menus land here, and two names change to match.

- **Subtitles**
- Font collector (font-collector)
- Resample subtitles (resample)
- Set FPS ▸ (fps; new)
  - Set new FPS… (fps)
  - Set FPS from video (fps-from-video)
- **File**
- Open video… (open-video)
- Import subtitles from MKV… (extract-subtitles; was “Grid: Load subtitles from an MKV/OGM file”)
- Save (save)
- **Video**
- Reset zoom and pan (zoom-reset; was “Turn off video zoom”)
- **Video**
- [x] Render cost (was “Show / hide render cost”)

Changes:

- Subtitles › Set FPS ▸ and File › Import subtitles from MKV… (round 1).
- Render cost becomes a check item in the Video menu too, and Turn off video zoom takes the context menu's name (see 10.2).
- View › Panels › name: see menu 16. All of these update the docs export test.

Approved:

- **28.1** Approve the menu bar rows as drawn.

### 29. Automation panel: recommended script (right-click and ⋯) (FA6 #563)

The ⋯ on an installed row of the Recommended view, a right-click on it, the Menu key and Shift+F10. Rows not installed have no menu.

- Show in Scripts (automation)
- Open project page (open-link)
- ──
- Uninstall… (delete; {Del})

Changes:

- New with the Recommended view. A script installed by hand shows Uninstall… disabled, with “Installed by hand” in place of the key.

Approved on [#563](https://github.com/altqx/hikari/issues/563#issuecomment-6616051376) (2026-11-04).

### Where moved rows go

| Row | From | Now reachable by |
| --- | --- | --- |
| Filtering ▸, Ignore filtering | Grid: right-click a row | Grid ⋯ (menu 3) |
| Hide columns ▸ | Grid: right-click a row | Grid ⋯ › Columns ▸ and the header's right-click (menus 2, 3) |
| Hide selected lines (action) | Grid: right-click a row | Hotkey GRID_HIDE_SELECTED and the command palette, as “Hide selected lines now” |
| Set new FPS, Set FPS from video | Grid: right-click a row | Subtitles › Set FPS ▸ (menu 28) |
| Load subtitles from an MKV/OGM file | Grid: right-click a row | File › Import subtitles from MKV… (menu 28) |
| Font collector | Grid: right-click a row | Subtitles › Font collector (already there) |
| Show times / Show frames | Video ⋯ | Line editor ⋯ (17.2) |
| Open video…, Open subtitles…, Recently opened ▸, Open editor, Progress bar, Full screen bar ▸ | Video menu in the panel | Full-screen video menu; File and Video menus; the full-screen bar |
| Save, Subtitle comparison ▸ | Empty tab bar menu | The tab's own menu; File › Save |

### Menus left as they are

- Line editor strip overflow (M4): No change; keeps its bound keys.
- Original text overflow (M5): No change; same rows as M4's translation group.
- Visual tool rail overflow (M7): Shows a check on the active tool, as the full-screen Tools menu does.
- Title bar overflow (M8): No change; entries are menu titles.
- Shapes and All tags dialogs ⋯ (M12, M13): No change.
- Title bar right-click (R12): The OS window menu; no app rows.
- Play around ▾, Karaoke split ▾, Zoom, Volume and output, Layout switcher, Full-screen Tools, Settings resets, Template Apply ▾ and New, font catalog menus, visual tool choices: No renames needed: their rows already use the one name.

### New icons

CX3 draws `paste-special`, `tab-switch`, `tab-close-others` and `tab-close-right`; the mockup shows stand-ins (columns-paste, panels, tab-close-all).
