# UI end-to-end: Qt reference vs Rust/GPUI

- **qt reference**: ~/Applications/HikariSub-qt-final.AppImage (0.1.0-qt-final, ui-xvfb qtf)
- **rust**: not run (Qt reference refresh only)
- **screen**: Xvfb 1600x1000, openbox, main window 1280x800 at 0,0 on akari-rvm
- **run**: 2026-12-14; shift-times, settings and help re-run after qt-final anchor fixes

| same | different | broken in Rust | missing in Rust | blocked in Rust | Qt reference failed |
|---|---|---|---|---|---|
| 0 | 0 | 0 | 0 | 61 | 1 |

| Scenario | Step | Qt | Rust | Outcome | DSSIM | Rust note |
|---|---|---|---|---|---|---|
| cold-start | Launch with a fresh profile | ok | - | blocked in Rust |  |  |
| cold-start | Getting started appears | ok | - | blocked in Rust |  |  |
| cold-start | Skip setup closes it | ok | - | blocked in Rust |  |  |
| cold-start | Home page is shown | ok | - | blocked in Rust |  |  |
| open | Cold start | ok | - | blocked in Rust |  |  |
| open | File > Open subtitles opens a file dialog and loads the file | ok | - | blocked in Rust |  |  |
| open | Grid shows the six fixture lines | ok | - | blocked in Rust |  |  |
| edit | Open the fixture | ok | - | blocked in Rust |  |  |
| edit | Select line 2 in the grid | ok | - | blocked in Rust |  |  |
| edit | Edit the text in the line editor | ok | - | blocked in Rust |  |  |
| edit | Change the style to Alt | ok | - | blocked in Rust |  |  |
| edit | Commit (Ctrl+Enter) and save | ok | - | blocked in Rust |  |  |
| edit | Edit > Undo restores the line | ok | - | blocked in Rust |  |  |
| edit | Edit > Redo re-applies it | ok | - | blocked in Rust |  |  |
| lines | Open the fixture | ok | - | blocked in Rust |  |  |
| lines | Duplicate line 3 (Ctrl+D in the grid) | ok | - | blocked in Rust |  |  |
| lines | Join lines 3-4 (grid context menu > Join > Join) | ok | - | blocked in Rust |  |  |
| lines | Split line 1 at the cursor (Ctrl+Alt+Enter) | ok | - | blocked in Rust |  |  |
| video | Open the video fixture script | ok | - | blocked in Rust |  |  |
| video | Video > Open video loads the clip | ok | - | blocked in Rust |  |  |
| video | Select line 2 and drag its move handle (Text positioning tool) | ok | - | blocked in Rust |  |  |
| video | Play (Alt+Space) advances frames | ok | - | blocked in Rust |  |  |
| video | Pause (Alt+Space) stops on a frame | ok | - | blocked in Rust |  |  |
| video | Seek by clicking the seek bar | ok | - | blocked in Rust |  |  |
| audio | Open the fixture | ok | - | blocked in Rust |  |  |
| audio | Audio > Open audio loads the WAV | ok | - | blocked in Rust |  |  |
| audio | Play the line (Up in the audio panel) | fail | - | Qt reference failed |  | Qt: no playback cursor moved in the audio panel |
| audio | Drag the end-time marker of line 1 right and commit | ok | - | blocked in Rust |  |  |
| find-replace | Open the fixture | ok | - | blocked in Rust |  |  |
| find-replace | Edit > Replace opens Find & replace | ok | - | blocked in Rust |  |  |
| find-replace | Replace all 'apple' with 'pear' | ok | - | blocked in Rust |  |  |
| shift-times | Open the fixture | ok | - | blocked in Rust |  |  |
| shift-times | Subtitles > Shift times opens the tool | ok | - | blocked in Rust |  |  |
| shift-times | Shift all lines by 1 s and apply | ok | - | blocked in Rust |  |  |
| style-manager | Open the fixture | ok | - | blocked in Rust |  |  |
| style-manager | Subtitles > Style manager opens | ok | - | blocked in Rust |  |  |
| style-manager | Set Default's size to 60 and OK | ok | - | blocked in Rust |  |  |
| export-srt | Open the fixture | ok | - | blocked in Rust |  |  |
| export-srt | File > Export as opens the export dialog | ok | - | blocked in Rust |  |  |
| export-srt | Export to SRT | ok | - | blocked in Rust |  |  |
| save-as | Open the fixture | ok | - | blocked in Rust |  |  |
| save-as | Edit line 1 and commit | ok | - | blocked in Rust |  |  |
| save-as | File > Save as writes a new file | ok | - | blocked in Rust |  |  |
| save-as | Reopen it after a restart | ok | - | blocked in Rust |  |  |
| settings | Open the fixture | ok | - | blocked in Rust |  |  |
| settings | File > Settings opens the settings window | ok | - | blocked in Rust |  |  |
| settings | Map Shift times to Ctrl+Alt+J | ok | - | blocked in Rust |  |  |
| settings | Pick the Light theme; it applies live | ok | - | blocked in Rust |  |  |
| settings | Close settings; Ctrl+Alt+J opens Shift times live | ok | - | blocked in Rust |  |  |
| settings | Quit (File > Exit) and relaunch with the same profile | ok | - | blocked in Rust |  |  |
| settings | Light theme persisted | ok | - | blocked in Rust |  |  |
| settings | Ctrl+Alt+J persisted | ok | - | blocked in Rust |  |  |
| plugins | Open the fixture | ok | - | blocked in Rust |  |  |
| plugins | Automation > Plugins opens the plugin manager | ok | - | blocked in Rust |  |  |
| plugins | Run the bundled 'Make fullwidth' macro on line 1 | ok | - | blocked in Rust |  |  |
| help | Cold start | ok | - | blocked in Rust |  |  |
| help | Help > Check for updates (record what is shown) | ok | - | blocked in Rust |  |  |
| help | Help > About | ok | - | blocked in Rust |  |  |
| quit-unsaved | Open the fixture | ok | - | blocked in Rust |  |  |
| quit-unsaved | Make an unsaved edit | ok | - | blocked in Rust |  |  |
| quit-unsaved | File > Exit asks to save | ok | - | blocked in Rust |  |  |
| quit-unsaved | Don't save quits and leaves the file untouched | ok | - | blocked in Rust |  |  |
