# UI end-to-end: Qt reference vs Rust/GPUI

- **rust binary**: out/cargo/b8/debug/hikarisub (debug, default features: stub native libs, no real video/libass)
- **rust built from**: origin/main 9202bf4b1 (A0's warm build of that commit)
- **qt reference**: ~/Applications/HikariSub.AppImage v0.1.0-beta.6 (not qt-final; see tools/rewrite/ui_e2e/README.md)
- **screen**: Xvfb 1600x1000, openbox, main window 1280x800 at 0,0, hosts akari-rvm under load ~60
- **run**: 2026-12-14; edit re-run for both apps after harness fixes, Rust side of the other scenarios re-run with the same harness

| same | different | broken in Rust | missing in Rust | blocked in Rust | Qt reference failed |
|---|---|---|---|---|---|
| 7 | 0 | 21 | 22 | 11 | 1 |

| Scenario | Step | Qt | Rust | Outcome | DSSIM | Rust note |
|---|---|---|---|---|---|---|
| cold-start | Launch with a fresh profile | ok | ok | same | 0.133 |  |
| cold-start | Getting started appears | ok | missing | missing in Rust | 0.133 | no window matching /^Getting started$/ appeared (other windows: []) |
| cold-start | Skip setup closes it | ok | missing | missing in Rust | 0.113 | no window matching /^Getting started$/ appeared (other windows: []) |
| cold-start | Home page is shown | ok | missing | missing in Rust | 0.107 | Home page (New / Open… cards) not visible |
| open | Cold start | ok | ok | same | 0.107 |  |
| open | File > Open subtitles opens a file dialog and loads the file | ok | missing | missing in Rust | 0.16 | no file dialog appeared |
| open | Grid shows the six fixture lines | ok | fail | broken in Rust | 0.16 | first fixture line not visible in the grid |
| edit | Open the fixture | ok | fail | broken in Rust | 0.18 | File > Open failed: no file dialog appeared; continued with the file passed on the command line |
| edit | Select line 2 in the grid | ok | ok | same | 0.202 |  |
| edit | Edit the text in the line editor | ok | ok | same | 0.2 |  |
| edit | Change the style to Alt | ok | fail | broken in Rust | 0.2 | nothing changed on screen after picking a style |
| edit | Commit (Ctrl+Enter) and save | ok | fail | broken in Rust | 0.2 | Ctrl+S did not write fixture.ass |
| edit | Edit > Undo restores the line | ok | fail | broken in Rust | 0.2 | Ctrl+S did not write fixture.ass |
| edit | Edit > Redo re-applies it | ok | fail | broken in Rust | 0.2 | Ctrl+S did not write fixture.ass |
| lines | Open the fixture | ok | fail | broken in Rust | 0.18 | File > Open failed: no file dialog appeared; continued with the file passed on the command line |
| lines | Duplicate line 3 (Ctrl+D in the grid) | ok | fail | broken in Rust | 0.205 | lines 3 and 4 differ after duplicate |
| lines | Join lines 3-4 (grid context menu > Join > Join) | ok | missing | missing in Rust | 0.203 | control 'ctx_join' not found on screen |
| lines | Split line 1 at the cursor (Ctrl+Alt+Enter) | ok | fail | broken in Rust | 0.207 | Ctrl+S did not write fixture.ass |
| video | Open the video fixture script | ok | fail | broken in Rust | 0.18 | File > Open failed: no file dialog appeared; continued with the file passed on the command line |
| video | Video > Open video loads the clip | ok | missing | missing in Rust | 0.252 | no file dialog appeared |
| video | Select line 2 and drag its move handle (Text positioning tool) | ok | skipped | blocked in Rust |  | after: Video > Open video loads the clip |
| video | Play (Alt+Space) advances frames | ok | skipped | blocked in Rust |  | after: Video > Open video loads the clip |
| video | Pause (Alt+Space) stops on a frame | ok | skipped | blocked in Rust |  | after: Video > Open video loads the clip |
| video | Seek by clicking the seek bar | ok | skipped | blocked in Rust |  | after: Video > Open video loads the clip |
| audio | Open the fixture | ok | fail | broken in Rust | 0.18 | File > Open failed: no file dialog appeared; continued with the file passed on the command line |
| audio | Audio > Open audio loads the WAV | ok | missing | missing in Rust | 0.198 | no file dialog appeared |
| audio | Play the line (Up in the audio panel) | fail | skipped | Qt reference failed |  | Qt: no playback cursor moved in the audio panel |
| audio | Drag the end-time marker of line 1 right and commit | ok | skipped | blocked in Rust |  | after: Audio > Open audio loads the WAV |
| find-replace | Open the fixture | ok | fail | broken in Rust | 0.18 | File > Open failed: no file dialog appeared; continued with the file passed on the command line |
| find-replace | Edit > Replace opens Find & replace | ok | missing | missing in Rust | 0.189 | nothing opened for Edit > Replace |
| find-replace | Replace all 'apple' with 'pear' | ok | fail | broken in Rust | 0.191 | Ctrl+S did not write fixture.ass |
| shift-times | Open the fixture | ok | fail | broken in Rust | 0.18 | File > Open failed: no file dialog appeared; continued with the file passed on the command line |
| shift-times | Subtitles > Shift times opens the tool | ok | missing | missing in Rust | 0.228 | nothing opened for Subtitles > Shift times |
| shift-times | Shift all lines by 1 s and apply | ok | fail | broken in Rust | 0.228 | starts are ['0:00:00.50', '0:00:02.00', '0:00:03.50', '0:00:05.00', '0:00:06.50', '0:00:08.00'] |
| style-manager | Open the fixture | ok | fail | broken in Rust | 0.18 | File > Open failed: no file dialog appeared; continued with the file passed on the command line |
| style-manager | Subtitles > Style manager opens | ok | missing | missing in Rust | 0.253 | no window matching /style/ appeared (other windows: []) |
| style-manager | Set Default's size to 60 and OK | ok | missing | missing in Rust | 0.18 | anchor 'sm_size' needs window /^Style manager$/, which is not open |
| export-srt | Open the fixture | ok | fail | broken in Rust | 0.18 | File > Open failed: no file dialog appeared; continued with the file passed on the command line |
| export-srt | File > Export as opens the export dialog | ok | missing | missing in Rust | 0.181 | no window matching /export/ appeared (other windows: []) |
| export-srt | Export to SRT | ok | missing | missing in Rust | 0.18 | anchor 'export_path' needs window /^Export as$/, which is not open |
| save-as | Open the fixture | ok | fail | broken in Rust | 0.192 | File > Open failed: no file dialog appeared; continued with the file passed on the command line |
| save-as | Edit line 1 and commit | ok | ok | same | 0.212 |  |
| save-as | File > Save as writes a new file | ok | missing | missing in Rust | 0.212 | no file dialog appeared |
| save-as | Reopen it after a restart | ok | missing | missing in Rust | 0.172 | no file dialog appeared |
| settings | Open the fixture | ok | fail | broken in Rust | 0.18 | File > Open failed: no file dialog appeared; continued with the file passed on the command line |
| settings | File > Settings opens the settings window | ok | missing | missing in Rust | 0.202 | no window matching /^settings/ appeared (other windows: []) |
| settings | Pick the Light theme; it applies live | ok | skipped | blocked in Rust |  | after: File > Settings opens the settings window |
| settings | Map Shift times to Ctrl+Alt+J | ok | skipped | blocked in Rust |  | after: File > Settings opens the settings window |
| settings | Close settings; Ctrl+Alt+J opens Shift times live | ok | skipped | blocked in Rust |  | after: File > Settings opens the settings window |
| settings | Quit (File > Exit) and relaunch with the same profile | ok | skipped | blocked in Rust |  | after: File > Settings opens the settings window |
| settings | Light theme persisted | ok | skipped | blocked in Rust |  | after: File > Settings opens the settings window |
| settings | Ctrl+Alt+J persisted | ok | skipped | blocked in Rust |  | after: File > Settings opens the settings window |
| plugins | Open the fixture | ok | fail | broken in Rust | 0.18 | File > Open failed: no file dialog appeared; continued with the file passed on the command line |
| plugins | Automation > Plugins opens the plugin manager | ok | missing | missing in Rust | 0.18 | nothing opened for Automation > Plugins |
| plugins | Run the bundled 'Make fullwidth' macro on line 1 | ok | missing | missing in Rust | 0.215 | control 'macro_fullwidth' not found on screen |
| help | Cold start | ok | ok | same | 0.113 |  |
| help | Help > About | ok | missing | missing in Rust | 0.131 | no window matching /about/ appeared (other windows: []) |
| help | Help > Check for updates (record what is shown) | ok | missing | missing in Rust | 0.159 | nothing visible happened for Help > Check for updates |
| quit-unsaved | Open the fixture | ok | fail | broken in Rust | 0.192 | File > Open failed: no file dialog appeared; continued with the file passed on the command line |
| quit-unsaved | Make an unsaved edit | ok | ok | same | 0.212 |  |
| quit-unsaved | File > Exit asks to save | ok | missing | missing in Rust | 0.212 | no window matching /./ appeared (other windows: []) |
| quit-unsaved | Don't save quits and leaves the file untouched | ok | missing | missing in Rust | 0.497 | no save prompt to answer; the app is still running |

## Harness events

- cold-start (qt): 15:43:43 closed unexpected window 'HikariSub stopped responding'
- open (qt): 15:44:44 closed unexpected window 'HikariSub stopped responding'
- edit (rust): File > Open failed (no file dialog appeared); relaunched with the file as an argument
- lines (qt): 15:47:09 closed unexpected window 'HikariSub stopped responding'
- lines (rust): File > Open failed (no file dialog appeared); relaunched with the file as an argument
- video (qt): 15:49:05 closed unexpected window 'HikariSub stopped responding'
- video (rust): File > Open failed (no file dialog appeared); relaunched with the file as an argument
- audio (qt): 15:50:18 closed unexpected window 'HikariSub stopped responding'
- audio (rust): File > Open failed (no file dialog appeared); relaunched with the file as an argument
- find-replace (qt): 15:51:50 closed unexpected window 'HikariSub stopped responding'
- find-replace (rust): File > Open failed (no file dialog appeared); relaunched with the file as an argument
- shift-times (qt): 15:53:13 closed unexpected window 'HikariSub stopped responding'
- shift-times (rust): File > Open failed (no file dialog appeared); relaunched with the file as an argument
- style-manager (rust): File > Open failed (no file dialog appeared); relaunched with the file as an argument
- export-srt (rust): File > Open failed (no file dialog appeared); relaunched with the file as an argument
- save-as (rust): File > Open failed (no file dialog appeared); relaunched with the file as an argument
- settings (rust): File > Open failed (no file dialog appeared); relaunched with the file as an argument
- plugins (rust): File > Open failed (no file dialog appeared); relaunched with the file as an argument
- quit-unsaved (rust): File > Open failed (no file dialog appeared); relaunched with the file as an argument
