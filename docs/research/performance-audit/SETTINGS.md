# SETTINGS audit: does a changed setting take effect?

Card: altqx/hikari#1698 (beta.7), under the beta.7 audit #1671. Source: origin/main, origin/main c0a3032e0. This was a read-only audit: nothing was built or run.

**Marks.** **(P)** means the code proves it: the cited lines show the mechanism. **(I)** means inferred: it depends on runtime behaviour, packaging, or a library that I didn't read.

**Classes.**
- **LIVE:** applies at once everywhere.
- **PARTIAL:** some readers or windows update and others don't.
- **NEXT-OPEN:** applies on the next document, video or audio open, with no message saying so.
- **RESTART:** needs a restart.
- **NEVER:** written but never read.
- **BROKEN:** reverts, isn't saved, or is overwritten.

## Counts

There are 257 user-changeable entries. That is every Settings window row, every key on the Appearance, AI, Discord, Shortcuts and Plugins pages, and the keys that menus and panels change.

| Class | Count |
|---|---|
| LIVE | 205 |
| PARTIAL | 35 |
| NEXT-OPEN | 4 |
| RESTART | 1 |
| NEVER | 4 |
| BROKEN | 8 |

Another 30 defined keys have no UI and no reader: legacy keys kept for import, listed in "Hidden keys". They count as NEVER for API callers and hand edits, but not in the table above.

Mechanical checks (P):
- A scan of every `settings.value/set/boolean/text/integer/list("…")` literal in `src/` against the definition table (`src/application/settings.cpp`) found **one undefined key**: `recent.timecodes`. There are no other QML or C++ key typos.
- No Settings-window key is missing from the writer's switch, except `appearance.aiSideBar` (B3 below).

## Ranked: broken and partial entries, with repros

1. **BROKEN: Updates › "Check for updates automatically", "Stable versions only", "Install updates automatically", "Skipped version" (`updater.*`) revert. (P)**
   - **Mechanism:**
     - `UpdateChecker` copies the four values into members once (`src/app/update_checker.cpp:220-227`) and never listens to `SettingsStore::changed`.
     - Only `Application::applySettings` calls `m_updates->reload()` (`src/app/application.cpp:8383`), and only for writes made through the Settings window's commit path.
     - `UpdateChecker::save()` writes **all five** members back (`update_checker.cpp:229-236`). It runs from `setNextCheck` after every check (`:285-289`, `:352`, `:632`), and from every other setter.
   - **Repro:**
     - Turn on "Check for updates automatically".
     - Click the row's **Reset** button (it calls `settings.reset(id)` directly, `src/ui/SettingsDialog.qml:333`). The checkbox now shows off.
     - Wait for the next check, or change "Stable versions only" from the update notice.
     - Expected: auto-check stays off. Got: checks keep running, and `save()` writes `autoCheck = true` back.
   - Hand edits of `settings.toml`, and plugin, Lua or MCP `settings.set` (`src/api/application_operations.cpp:401`), fail the same way.

2. **BROKEN: Updates and privacy › Discord › Activities (`privacy.discordActivities`) are wiped. (P)**
   - **Mechanism:**
     - `openSettingsDialog()` puts the list into `dialog.values` (`application.cpp:8226`), but `currentSettings()` leaves it out (`application.cpp:8246-8253`).
     - Any `SettingsStore::changed` while the window is open re-reads `values = currentSettings()` (`SettingsDialog.qml:352-368`). That includes the user's own first change and the star prompt's minute tick (finding 15). After it, `values["privacy.discordActivities"]` is `undefined`.
     - `DiscordSettingsSection.qml:58-59` then builds the new list from `[]`.
   - **Repro:**
     - Tick activities A and B. Close Settings.
     - Reopen Settings. Tick "Show notices as toasts", then tick activity C.
     - Expected: A, B and C. Got: only C is saved, and A and B show unticked.

3. **BROKEN: Appearance › Window › "AI side bar" (`appearance.aiSideBar`) does nothing. (P)**
   - **Mechanism:**
     - `AppearancePage.qml:346` calls `dialog.put("appearance.aiSideBar", …)`, which goes to `applySettings`.
     - `applySettings` writes `appearance.*` only when `validAppearance()` accepts the id (`application.cpp:8306-8327`). `appearance.aiSideBar` isn't in that list, so it is skipped. It isn't an options binding either.
   - **Repro:**
     - Choose "Right".
     - Expected: the AI side bar moves right. Got: nothing moves, nothing is stored, and the combo shows "Left" again next time Settings opens.
     - View › Swap side bars still works, because it writes directly (`Main.qml:892`).

4. **BROKEN: Spelling › "Primary language" (`editor.dictionaryLanguage`) is rewritten to another dictionary of the same language. (P for the code; I for which dictionaries users have)**
   - **Mechanism:**
     - The Settings list labels dictionaries with `languageName(symbol)`, which drops the region: `en_US` and `en_GB` both become "English" (`application.cpp:8170-8174`, `:8048-8063`).
     - On open, the stored symbol is matched **by that name** (`options_dialog.cpp:415-417`), so it lands on the first "English".
     - Every `put()` commits the whole page state (finding X2), so `commitOptionsDialog` writes `dictionarySymbols[first]` (`options_dialog.cpp:494-501`).
   - **Repro:**
     - Install the en_US and en_GB dictionaries. Pick "English (GB)" in the Spelling panel.
     - Open Settings and tick any unrelated option.
     - Expected: the dictionary stays en_GB. Got: it becomes en_US and the checker restarts.

5. **NEVER: Conversion › Export › "Export format", Yours tab (`export.format`). (P)**
   - **Mechanism:**
     - The Yours-tab combo writes the user value (`SettingsDialog.qml:2214-2230`).
     - `exportSetup()` reads only `export.choices` and the Project's `[export]` table (`application_export.cpp:440-450`), then falls back to `"srt"` (`:501-503`). No code reads the user value of `export.format`.
   - **Repro:**
     - With no project, set Export format to WebVTT.
     - Open a file that has never been exported and choose File › Export.
     - Expected: WebVTT. Got: SRT.
     - The Project tab works.

6. **NEVER: Video › Decoding › "Seeking method" (`video.ffms2Seeking`), "Convert video colours on the GPU" (`video.gpuConversion`), and Audio › Playback › "Follow audio during playback" (`audio.lockScrollOnCursor`). (P)**
   - **Mechanism:**
     - Apart from the Settings window, the catalogue and the options binding, no file in `src/` mentions these keys.
     - The first two rows say "Applies when the video opens again."
     - Opening Settings also writes `video.ffms2Seeking` when it is out of range (`options_dialog.cpp:397-400`, already flagged MUST KILL).
   - **Repro:**
     - Untick "Follow audio during playback", then play audio past the visible window.
     - Expected: no scrolling. Got: the same behaviour as before.

7. **PARTIAL: Spelling › "Check spelling" (`editor.spellchecker`). (P)**
   - **Mechanism:**
     - `m_spellingOn` caches the value (`application.cpp:1458`).
     - It is updated only by `applySettings` (`:8369-8370`) and `setSpellingOn` (`:5828-5835`).
     - `editorSpellingOn()` returns the cache (`:5807-5811`).
   - These paths leave it stale:
     - the row Reset;
     - Reset all (`resetAllSettings`, `:8733-8769`);
     - API `settings.set`;
     - hand edits;
     - the automatic switch-off when no dictionary loads (`:5717-5718`).
   - **Repro:**
     - Untick "Check spelling", then click the row's Reset.
     - Expected: underlines return. Got: the row shows ticked, but the line editor stays unchecked until "Check spelling" is toggled again.

8. **PARTIAL: Video › "Preview subtitles at" (`video.previewSubtitlesAt`). (P)**
   - **Mechanism:**
     - `applySubtitlesAt()` sets only `activeMedia().video` (`application.cpp:8036-8044`).
     - `makeVideo()` never applies it (`:1556+`), so new windows (`:7559-7562`) start at video size.
   - **Repro:**
     - Choose "Screen size", open a project in a new window, and open a video there.
     - Expected: screen size. Got: video resolution.

9. **PARTIAL: Audio › "Play in mono" (`audio.playMono`). (P)**
   - **Mechanism:** `settingChanged` calls `setMono` only on `activeMedia().audioPlayer` (`application.cpp:7952-7953`). Other windows keep the old value until they are recreated.
   - **Repro:**
     - Have two windows with audio open. Tick "Play in mono" from window A, then play in window B.
     - Expected: mono. Got: stereo.

10. **PARTIAL: Reset all leaves "Hide tags", "Show the line as it was", "Show video frames instead of times" and the grid's hidden columns as they were in open windows. (P)**
    - **Mechanism:**
      - `m_resettingSettings` makes `settingChanged` skip these four ids (`application.cpp:7973-8009`).
      - Afterwards `resetAllSettings()` re-applies only autoHideColumns, columnWidths and foldGenerated (`:8757-8761`).
    - **Repro:**
      - Turn on Hide tags, then Settings › Reset all.
      - Expected: tags shown. Got: they stay hidden until restart, while the stored value is off.

11. **BROKEN: Video › Timecodes › recent list (`recent.timecodes`) is never saved. (P)**
    - **Mechanism:**
      - The id has no definition in `settings.cpp`, so `Settings::set` returns false (`settings.cpp:821-825`).
      - `application_timecodes.cpp:114` and `:219` therefore write nothing.
      - At start, `list("recent.timecodes")` gives `["false"]` (`application.cpp:1545`), which is pruned on menu open.
    - **Repro:**
      - Open a timecodes file and restart the app.
      - Expected: it is listed under Recent timecodes. Got: an empty list.

12. **PARTIAL: Discord presence for a project: "In this project", "Show name", and the project's details and state (`privacy.discordProject`, `privacy.discordShow`, `privacy.discordDetails`, `privacy.discordState`, Project tier). (P)**
    - **Mechanism:**
      - `projectChoice()` is pushed only from `refreshPresence()` (`application_presence.cpp:128-131`).
      - That function runs on tab, layout, font-collector, agent, template-editor and Kanji-timer changes (`:38-66`), never on a settings or project change.
    - **Repro:**
      - In a project window, set "In this project" to Hide.
      - Expected: the project name leaves Discord. Got: it stays until you switch tab or layout.

13. **PARTIAL: Video › "Subtitle display filter" (Windows), Line editor › "Hide the original on the video", and the render-cost overlay (`video.subtitleProvider`, `translation.hideOriginalOnVideo`, `video.renderCost`). (P)**
    - **Mechanism:**
      - The renderer and save options are global.
      - Only `activeMedia().videoRevision` is reset (`application.cpp:8019-8031`, `application_translation.cpp:36`). Other windows show the old frame until their next re-render.
    - **Repro:**
      - With two windows showing video, change the filter from window A.
      - Expected: both re-render. Got: window B keeps the old frame until it seeks.

14. **RESTART: General › Tabs › "Tab name length" (`program.tabTextMaxChars`). (P)** It is read once into `m_tabTextMax` (`application.cpp:1541-1542`) and used at `application_tabs.cpp:119`. Nothing tells the user that a restart is needed.

15. **Cross-cutting: `settings.toml` is rewritten every minute while the app is active. (P that it writes; I for the toml++ comment loss)**
    - **Mechanism:**
      - `StarPrompt::tick()` writes `starPrompt.editingSeconds` every 60 s (`star_prompt.cpp:61-71`, `tickMs = 60000`) until the user stars or the prompt is shown `maxShows` times.
      - `starPrompt.*` and `updater.nextCheck` are Profile keys, so `fileOf()` sends them to `settings.toml` (`settings_files.cpp:46-58`, `:682-692`).
    - **Values survive.** `writeFile()` re-reads disk and re-applies only our own keys (`mergeFromDisk`, `:1148-1178`), so a hand edit's values are kept. But:
      - **(a) Silent merge.** The merged-in values never emit `changed`. The watcher's reload then compares memory, already merged, with the file and finds no difference (`:1082-1111`). So if the tick lands inside the 150 ms reload delay (`settings_store.cpp:38`), every reader that caches the value misses the edit. (P for the mechanism; the race window is narrow.)
      - **(b) File overwritten while broken.** If the hand-edited file doesn't parse when the tick lands, `mergeFromDisk` silently keeps memory, and `writeFile` overwrites the broken file. The user's edit is lost, because `m_settingsUnreadable` is set only by the watcher's reload, up to 150 ms later. (P for the mechanism.)
      - **(c) Comments and layout lost.** toml++ drops comments and reformats, so any comment the user wrote in `settings.toml` disappears within a minute. (I)
    - **Repro for (c):**
      - Add `# my note` to `settings.toml` while the app is open and focused.
      - Expected: the comment is kept. Got: it is gone after the next minute tick.

16. **PARTIAL: Appearance › Font (`program.font`, `program.fontSize`). (P for the code; I for what the user sees)** `applyProgramFont()` runs on any write (`application.cpp:8015-8016`). But `destroyDialogs()`, which rebuilds dialogs already built with the old font, runs only from `applySettings` (`:8377-8378`). A row Reset, the API, or a hand edit leaves open or cached dialogs in the old font.

17. **PARTIAL: Spelling › "Show suggestions on double-click" (`editor.suggestionsOnDoubleClick`) and "Primary language" through the row Reset or the API. (P)** `spellingChanged` and `restartSpellChecker()` are emitted only from `applySettings` and the setters (`application.cpp:8371-8376`, `:5837-5852`), so QML properties that use the `spellingChanged` notify stay stale.

18. **PARTIAL: Line editor › "Show the original" (`translation.showOriginal`). (P that nothing refreshes; I for the visible delay)** `settingChanged` has no case for it. The grid picks it up only at the next `refreshViews()` (`application.cpp:2825`, `:2898`), for example after the next selection change.

19. **PARTIAL: Updates and privacy › "Let plugins connect to the internet" (`plugins.network`). (I)** `PluginNetwork` asks per request, so that part is live. But `PluginPrograms` builds a program's sandbox profile once, at program start (`plugin_programs.cpp:185-191`). Turning network off doesn't cut a plugin program that is already running.

20. **NEXT-OPEN, with no message: Audio › Audio delay, Load audio into RAM, Cache files kept; Video › Preferred audio (`audio.delay`, `audio.ramCache`, `audio.cacheFilesLimit`, `video.acceptedAudioStream`). (P for the lambda; I that it runs only at load)** The values are read in the `m_audioSettings` lambda (`application.cpp:1501-1511`) when audio loads. The decoding rows say "Applies when the video opens again"; these audio rows have no such note.

## Cross-cutting mechanisms (why "sometimes")

| # | Mechanism | Where | Effect |
|---|---|---|---|
| X1 | Side effects run only on the Settings window's commit path. | `Application::applySettings` `wrote()` block, `application.cpp:8366-8384` | The spell-checker cache, dictionary restart, `spellingChanged`, `destroyDialogs` and updater reload don't run for the row Reset (`SettingsDialog.qml:333`), Reset all, the API, hand edits or Getting started. This is findings 1, 7, 16 and 17. (P) |
| X2 | Every control change commits the **whole** page state. | `SettingsDialog.qml:291-299`; `commitOptionsDialog`, `options_dialog.cpp:466-560` | Lossy mappings write keys the user never touched (P): <br>• `video.zoomPercent` unset → 200 (`:388-393` against `:540-549`); <br>• `program.tabTextMaxChars` 0 → 40; <br>• an `IndexChoice` value at or past its entry count → −1 (`:401`, `:528-532`); <br>• Number values out of range are clamped; <br>• an empty renderer → "libass" (Windows); <br>• the dictionary name collapse (finding 4). <br>The rows then show "changed". If `values` is stale (X4), the commit also reverts other writers' changes. |
| X3 | The dialog copy is incomplete. | `currentSettings()` against `openSettingsDialog()`, `application.cpp:8222-8253` | `privacy.discordActivities` disappears after the first reload (finding 2). (P) |
| X4 | The disk merge is silent. | `SettingsFiles::mergeFromDisk`, `settings_files.cpp:1148-1178` | External changes are absorbed into memory with no `changed` signal (finding 15a). (P) |
| X5 | Per-window media settings are applied through `activeMedia()`. | `application.cpp:7950-7953`, `:8019-8044`, `application_translation.cpp:36` | Findings 8, 9 and 13. (P) |
| X6 | Caches that never subscribe. | `UpdateChecker` (`update_checker.cpp:220`), `m_spellingOn` (`application.cpp:1458`), `m_tabTextMax` (`:1541`), `HotkeysController::load` (`hotkeys_controller.cpp:256`, `:284`), `AudioController::loadBoxControls` (`audio_controller.cpp:655-680`), `TagButtonsController::load` (`tag_buttons_controller.cpp:55`), `GridFilterController::settingsReset` (`grid_filter_controller.cpp:24-39`), Discord `projectChoice`, Main.qml explorer flags (`Main.qml:213-214`) | A write from any path except the owner's own setter is ignored until restart or until the owner writes its stale copy back (finding 1). (P) |
| X7 | The Reset all suppression list. | `application.cpp:8748-8761` | Finding 10. (P) |
| X8 | Unwatched files. | Only `settings.toml` is watched (`settings_store.cpp:42-52`). | Hand edits of `hotkeys.toml` or `state.json` apply only after a restart, and nothing says so. They are also absorbed silently at the next write (X4). (P) |
| X9 | The project tier has no change signal. | `WindowSettings` (`window_settings.cpp`) has no observer. `applyWindowProject` refreshes a fixed list (`application_projects.cpp:104-163`). | Findings 12 and 18 for Project values. Readers that read at use are fine. (P) |

Checked and found fine:
- **Settings import** (`settings_import`) doesn't bypass change signals. `activate()` only stages a generation; `materialize()` runs at the next start, before any reader exists (`application.cpp:736`). The UI says so: "The settings take effect when HikariSub starts again" (`settings_import_controller.cpp:262-263`). (P)
- **SettingsStore's own writes.** The watcher's reload after our own write finds no difference and emits nothing, which is correct (`settings_files.cpp:1082-1111`). (P)
- **Several shell windows.** There is one production `SettingsStore` (`application.cpp:712`). The owned-store constructors in four controllers are used only by tests. Every window's QML `Connections` and C++ listeners hear the same `changed` signal. (P)

## Tables by Settings page

Readers are `file:line` relative to `src/`. "→" separates where a value is read once from where it is re-applied. "At use" means the value is read each time the feature runs.

### General

| Key | UI label | Class | Readers | Why it doesn't apply, if it doesn't | Fix sketch |
|---|---|---|---|---|---|
| program.language | Interface language | LIVE | app/application_language.cpp:35, app/application.cpp:8013 | — | — |
| subtitles.openInNewTab | Always open subtitles in a new tab | LIVE | app/application.cpp:3773 (at use) | — | — |
| program.tabTextMaxChars | Tab name length | RESTART, no notice | app/application.cpp:1541 (once) → app/application_tabs.cpp:119 | Cached in `m_tabTextMax`. Any `put()` also writes 40 when unset (X2). (P) | Read the setting at application_tabs.cpp:119, and refresh tab titles on change. |
| autosave.maxFiles | Autosave files kept | LIVE | app/application.cpp:1442 → :7965 | — | — |
| autosave.intervalSeconds | Autosave every | LIVE | app/application.cpp:4465 → :7969 | — | — |
| autosave.savedCopies | Backup copies kept | LIVE | app/application.cpp:1454 → :7967 | — | — |
| notices.toasts | Show notices as toasts | LIVE | ui/ToastStack.qml:22-27 | — | — |
| notices.hiddenQuestions | Hidden questions (Show again) | LIVE | ui/HidableQuestion.qml:12,38 (at use) | — | — |
| fonts.externalDirectory | Fonts folder | LIVE | app/font_catalogs_controller.cpp:930,976 → :993 | — | — |
| trust.folders | Trusted folders | LIVE | app/application.cpp:7944-7949 | — | — |

### Appearance (`AppearancePage.qml`)

| Key | UI label | Class | Readers | Why | Fix sketch |
|---|---|---|---|---|---|
| appearance.theme | Theme | LIVE | ui/theme.cpp:475 | — | — |
| appearance.followSystem | Follow the system | LIVE | ui/theme.cpp:475 | — | — |
| appearance.lightTheme / darkTheme / highContrastLightTheme / highContrastDarkTheme | Theme pairs (4 keys) | LIVE | ui/theme.cpp:475 | — | — |
| appearance.accents | Accent colour | LIVE | ui/theme.cpp:475 | — | — |
| appearance.colours | UI colours | LIVE | ui/theme.cpp:475 | — | — |
| appearance.iconTheme | Icons | LIVE | ui/icon_theme.cpp:154 | — | — |
| appearance.titleBar | Title bar | LIVE | ui/Main.qml:2392-2397, ui/DialogWindow.qml:156-161 | — | — |
| appearance.aiSideBar | AI side bar | **BROKEN** | ui/Main.qml:686-700 | Dropped by `validAppearance` (finding 3). (P) | Accept `"start"`/`"end"` in `validAppearance`, application.cpp:8306. |
| program.font, program.fontSize | Font, size (2 keys) | PARTIAL | app/application.cpp:8015 (`applyProgramFont`) | `destroyDialogs` runs only via `applySettings` (finding 16). (P/I) | Move `destroyDialogs` into `settingChanged`. |
| styles.previewText | Preview text | LIVE | app/font_catalogs_controller.cpp:995 | — | — |

### Line editor

| Key | UI label | Class | Readers | Why | Fix sketch |
|---|---|---|---|---|---|
| editor.hideTags | Hide tags | PARTIAL | app/application.cpp:2132 → :8001 | Not re-applied after Reset all (finding 10). (P) | Drop `m_resettingSettings`, or re-apply after the reset. |
| editor.showAsItWas | Show the line as it was | PARTIAL | app/application.cpp:2134 → :8004 | Same as above. (P) | Same. |
| editor.timesToFramesSwitch | Show video frames instead of times | PARTIAL | app/application.cpp:2130 → :8007 | Same as above. (P) | Same. |
| editor.dontGoToNextLineOnTimesEdit | Stay on the line when editing times | LIVE | ui/line_editor_controller.cpp:3141 (`options()` at use) | — | — |
| editor.allowNumpadHotkeys | Use numpad shortcuts in text fields | LIVE | app/hotkeys_controller.cpp:474 | — | — |
| editor.softLineBreak | Shift+Enter inserts a soft line break | LIVE | ui/line_editor_controller.cpp:2035 | — | — |
| translation.showOriginal | Show the original | PARTIAL | app/application_translation.cpp:55-59, app/application.cpp:2825,2898 | No refresh on change (finding 18). | Add a case to `settingChanged` that calls `refreshViews()`. |
| translation.hideOriginalOnVideo | Hide the original on the video | PARTIAL | app/application_translation.cpp:26,36,41 | Re-renders only the active window (finding 13). (P) | Reset `videoRevision` for every entry of `allMedia()`. |
| translation.autoMoveTagsFromOriginal | Tags from original | LIVE | app/application_translation.cpp:21-36, app/application_projects.cpp:152 | — | — |
| translation.sourceLanguage | Source language | LIVE | app/application.cpp:952 (at use) | — | — |
| translation.targetLanguage | Target language | LIVE | app/application.cpp:947 (at use) | — | — |
| translation.glossary | Glossary | LIVE | app/application_translation.cpp:124 | — | — |
| editor.tagButtons, editor.tagButton1–20 | Tag buttons | LIVE | ui/tag_buttons_controller.cpp:55-60 | Live through the controller. A hand edit or API write is ignored until `reload()` (X6). (P) | Subscribe the controller to `editor.tagButton*`. |

### Editing (`CycleValuesPage.qml`)

| Key | UI label | Class | Readers | Why | Fix sketch |
|---|---|---|---|---|---|
| editing.cycleValues.{blur,bord,shad,alpha,an,fsp} (6 keys) | Cycle values | LIVE | app/application.cpp:5079 (at use) | — | — |

### Spelling and grammar

| Key | UI label | Class | Readers | Why | Fix sketch |
|---|---|---|---|---|---|
| editor.spellchecker | Check spelling | PARTIAL | app/application.cpp:1458 (cache), :2187, :5709, :5804-5811, app/application_grammar.cpp:158 | The `m_spellingOn` cache (finding 7). Also turned off automatically when the dictionary fails (:5717-5718; a log notice is shown). (P) | Delete `m_spellingOn`, or set it in `settingChanged`. |
| editor.dictionaryLanguage | Primary language | **BROKEN** | app/application.cpp:5703, :5741, :5815 | The name collapse rewrites it (finding 4). Row Reset and API writes don't restart the checker or refresh views (X1). (P) | List dictionaries with `dictionaryName()` and select by index; move `restartSpellChecker` and `spellingRefresh` into `settingChanged`. |
| editor.suggestionsOnDoubleClick | Show suggestions on double-click | PARTIAL | app/application.cpp:5820 | `spellingChanged` is emitted only from the setter and `applySettings` (finding 17). (P) | Emit it from `settingChanged`. |
| grammar.language | Grammar check | LIVE | app/application_grammar.cpp:121,153 → app/application.cpp:7943 | — | — |
| grammar.group.* (15 keys) | Rule groups | LIVE | app/application_grammar.cpp:157 → app/application.cpp:7943 | — | — |

### Grid

| Key | UI label | Class | Readers | Why | Fix |
|---|---|---|---|---|---|
| grid.changeActiveOnSelection | Change the active line when adding to the selection | LIVE | app/application.cpp:3967,4052 | — | — |
| grid.duplicationDontChangeSelection | Keep the selection when duplicating lines | LIVE | app/application.cpp:7317 | — | — |
| grid.setVisibleLineAfterFullScreen | Find the visible line after leaving full screen | LIVE | app/application_video_timing.cpp:322 | — | — |
| grid.autoHideColumns | Hide empty columns | LIVE | app/application.cpp:2259 → :7979, :8758 | — | — |
| grid.calcSpacesAndPunctuationForWraps | Count spaces and punctuation for wraps | LIVE | app/application.cpp:5885 → :7984 | — | — |
| grid.calcSpacesAndPunctuationForCps | Count spaces and punctuation for CPS | LIVE | app/application.cpp:5884 → :7984, app/inline_ai_controller.cpp:394 | — | — |
| grid.cpsWarning | CPS warning | LIVE | application/reading_limits.cpp:23 → app/application.cpp:7990 | — | — |
| grid.cpsError | CPS error | LIVE | application/reading_limits.cpp:24 → app/application.cpp:7990 | — | — |
| grid.lineLength | Characters per line | LIVE | application/reading_limits.cpp:25 → app/application.cpp:7990 | — | — |
| grid.maxLines | Lines | LIVE | application/reading_limits.cpp:26 → app/application.cpp:7990 | — | — |
| problems.reading | Show reading-limit problems | LIVE | app/application.cpp:5882 → :7999 | — | — |
| grid.splitFramesBakeAnimations | Bake animations when splitting into frames | LIVE | app/application.cpp:4874, ui/Main.qml:8792 | — | — |
| grid.splitKaraokeKeepLayout | Keep the layout when splitting by karaoke syllables | LIVE | app/application.cpp:4881, ui/Main.qml:8793 | — | — |
| grid.insertStartOffset | Start frame offset | LIVE | app/application_video_timing.cpp:181 | — | — |
| grid.insertEndOffset | End frame offset | LIVE | app/application_video_timing.cpp:181 | — | — |
| grid.tagsMode | Tags in the Grid | LIVE | app/application.cpp:7337 → :8010 | — | — |
| grid.tagsSwapCharacter | ASS tag replacement | LIVE | app/application.cpp:2216 → :8010 | — | — |
| grid.markCurrentFrame | Mark lines on the current frame | LIVE | app/application_video_timing.cpp:244 → app/application.cpp:7960 | — | — |

### Video

| Key | UI label | Class | Readers | Why | Fix |
|---|---|---|---|---|---|
| video.fullscreenBarPosition / fullscreenBar / fullscreenHidePointer / fullscreenOverlays (4 keys) | Full screen bar, position, pointer, overlays | LIVE | ui/video_fullscreen_controller.cpp:47-53 | — | — |
| video.fullscreenOpensIn | Opens in | LIVE | ui/video_fullscreen_controller.cpp:402 | — | — |
| video.pauseOnClick | Left mouse button pauses video | LIVE | ui/video_view_controller.cpp:43-48,136 | — | — |
| video.fullScreenOnStart | Open video from the context menu in full screen | LIVE | ui/Main.qml:2292 | — | — |
| video.openAtActiveLine | Open video at the active line's time | LIVE | app/application_video_timing.cpp:166 | — | — |
| video.moveToActiveLine | Move video to the selected line | LIVE | app/application_video_timing.cpp:101,128,147, ui/VideoFollowChoices.qml:16-26 | — | — |
| video.playAfterSelection | After moving, play | LIVE | app/application_video_timing.cpp:102,148, ui/VideoFollowChoices.qml:17-26 | — | — |
| video.playbackPlayer | Player (Windows) | LIVE (I) | app/application.cpp:7956, app/application_directshow.cpp:94 | I didn't read `choosePlayer()` per window. | — |
| video.subtitleProvider | Subtitle display filter (Windows) | PARTIAL | app/application.cpp:762 → :8019-8025 | Re-renders only the active window (finding 13). Any `put()` pins "libass" when unset (X2). (P) | Loop over `allMedia()`. |
| video.previewSubtitlesAt | Preview subtitles at | PARTIAL | app/application.cpp:8036-8044 | Active window only; never applied to new windows (finding 8). (P) | Apply it in `makeVideo()` and for every entry of `allMedia()`. |
| video.disableLiveEditing | Turn off the edits preview | LIVE | ui/line_editor_controller.cpp:803… (at use), app/application.cpp:2962 → :7985 | Applies at once, but the row says "Applies when the tab opens again". (P) | Fix the description in settings_catalogue.cpp:185. |
| video.ffms2Seeking | Seeking method | **NEVER** | — | No reader (finding 6). (P) | Wire it to the FFMS2 open, or remove the row. |
| video.gpuConversion | Convert video colours on the GPU | **NEVER** | — | No reader (finding 6). (P) | Wire it, or remove the row. |
| video.acceptedAudioStream | Preferred audio | NEXT-OPEN | app/application.cpp:1509 (audio load) | Finding 20. (P/I) | Add "Applies when the audio opens again." |
| video.zoomModel | Zoom and pan | LIVE | ui/video_view_controller.cpp:50-59 | — | — |
| video.zoomPercent | Start zoom | LIVE | ui/video_view_controller.cpp:155 (at toggle) | Any `put()` writes 200 when unset, so the row shows "changed" (X2). (P) | Commit only the touched key. |
| video.scrollAction / ctrlScrollAction / shiftScrollAction (3 keys) | Wheel actions | LIVE | ui/video_view_controller.cpp:275-277 | — | — |
| video.handleSize | Handle size | LIVE | ui/visual_tools_controller.cpp:88,97 | — | — |
| video.vectorClipSmoothing | Vector clip smoothing | LIVE | ui/visual_tools_controller.cpp:90,104 | — | — |
| video.drawingSmoothing | Drawing smoothing | LIVE | ui/visual_tools_controller.cpp:90,104 | — | — |
| video.visualWarningsOff | Turn off the visual tools warning | LIVE | ui/visual_tools_controller.cpp:86,1212 | — | — |
| video.dontAskForBadResolution | Don't warn about a resolution mismatch | LIVE | app/application.cpp:6902 → :7963 | — | — |
| automation.scriptResolutionFromVideo | Set a missing script resolution from the video without asking | LIVE | app/automation_shell.cpp:1722,1744 | — | — |
| video.untaggedMatrixWarning, video.hdrWarning, video.missingMatrix, video.matrixMismatch, video.missingLayoutRes, video.layoutResMismatch (6 keys) | Video-property questions | LIVE | app/application.cpp:6623-6629, 6772-6837 (read at each check) | These are questions asked when a video opens, so a change applies to the next check, which is the intended behaviour. | — |

### Audio

| Key | UI label | Class | Readers | Why | Fix |
|---|---|---|---|---|---|
| audio.outputDevice | Device | LIVE | app/application_audio.cpp:17-50, app/application.cpp:1886 → :7954 | — | — |
| audio.outputHostApi | API (Windows) | LIVE | app/application.cpp:1518 → :7950-7951 | The shared output reopens at once, although the row says "Applies when the output opens again". | Fix the note. |
| audio.delay | Audio delay | NEXT-OPEN | app/application.cpp:1507 (`m_audioSettings`) | Finding 20. (P/I) | Add a note, or apply it to the open audio. |
| audio.markPlayTime | Play around the marker | LIVE | app/application.cpp:1600 (lambda) | — | — |
| audio.leadInValue / leadOutValue (2 keys) | Lead-in, lead-out | LIVE | app/application.cpp:1720-1721 (lambda), app/application_timing_helpers.cpp:114 | — | — |
| audio.defaultDuration | Default line duration | LIVE | app/application.cpp:2010, ui/audio_controller.cpp:1145 | — | — |
| audio.lockScrollOnCursor | Follow audio during playback | **NEVER** | — | No reader (finding 6). (P) | Wire it to the audio view's follow mode, or remove the row. |
| audio.dontPlayWhenLineChanges | Don't play after changing the line | LIVE | app/application.cpp:1722 (lambda) | — | — |
| audio.autoFocus | Focus the panel under the pointer | LIVE | ui/Main.qml:1191 (lambda) | — | — |
| audio.timingKeysEverywhere | Timing keys work in every panel | LIVE | ui/Main.qml:12529 | — | — |
| audio.playMono | Play in mono | PARTIAL | app/application.cpp:1599 → :7952-7953 | Active window only (finding 9). (P) | Apply it for every entry of `allMedia()`. |
| audio.drawTimeCursor / drawSecondaryLines / drawSelectionBackground / drawVideoPosition / drawKeyframes / lineBoundariesThickness / inactiveLinesDisplayMode (7 keys) | Display | LIVE | ui/audio_controller.cpp:602-619, 640-652 | — | — |
| audio.spectrumCurve | Frequency curve | LIVE | ui/audio_controller.cpp:608-616 | — | — |
| audio.snapToKeyframes / snapToOtherLines (2 keys) | Snapping | LIVE | app/application.cpp:1717-1718 (lambda) | — | — |
| audio.mergeEveryNWithSyllable / karaokeDoubleConsonantApart / karaokeThaiClusters (3 keys) | Karaoke splitting | LIVE (I) | ui/audio_controller.cpp:334-336, api/karaoke_operations.cpp:121-123 | — | — |
| audio.karaokeMoveOnClick | Move the syllable line after a click | LIVE (I) | ui/audio_controller.cpp:1350 | — | — |
| audio.karaokeKfThreshold | Long syllables for \kf | LIVE (I) | ui/audio_controller.cpp:405 | — | — |
| audio.ramCache | Load audio into RAM | NEXT-OPEN | app/application.cpp:1506 | Finding 20. | Add a note. |
| audio.cacheFilesLimit | Cache files kept | NEXT-OPEN | app/application.cpp:1508 | Finding 20. | Add a note. |

### Conversion

| Key | UI label | Class | Readers | Why | Fix |
|---|---|---|---|---|---|
| convert.styleCatalog, convert.style, convert.fps, convert.fpsFromVideo, convert.newEndTimes, convert.timePerCharacter, convert.resolutionWidth, convert.resolutionHeight, convert.assTagsToInsertInLine (9 keys) | Style, timing, ASS | LIVE | app/application.cpp:6922-6934, 7005, 7043, 5167 (at convert) | — | — |
| export.format | Export format (Yours) | **NEVER** | (Project: ui/project_file.cpp:350 → app/application_export.cpp:450) | The user value has no reader (finding 5). (P) | Fall back to it in `exportSetup` before `"srt"`, or show the row on the Project tab only. |

### Script properties

| Key | UI label | Class | Readers | Why | Fix |
|---|---|---|---|---|---|
| scriptProperties.{title,script,translation,editing,timing,update}{,On} (12 keys) | Credits | LIVE | application/script_properties.cpp:173-178 (at save) | — | — |
| scriptProperties.askForChange | Ask before changing them on save | LIVE | app/application.cpp:7165,7195 | — | — |
| subtitles.layoutInFile | Save the panel layout in subtitle files | LIVE | app/application_tabs.cpp:336 | — | — |
| new.styleCatalog | Styles for new files | LIVE | app/application.cpp:1195 (lambda), ui/HomePage.qml:47 | — | — |

### Automation

| Key | UI label | Class | Readers | Why | Fix |
|---|---|---|---|---|---|
| automation.traceLevel | Lua trace level | LIVE | app/application.cpp:748 → :8017 | — | — |
| automation.fillLastAnswers | Fill in my last answers | LIVE | ui/script_dialog_memory.cpp:82 | — | — |
| automation.dialogAnswers | Clear last answers | LIVE | app/application.cpp:8354-8358 | — | — |

### Shortcuts

| Key | UI label | Class | Readers | Why | Fix |
|---|---|---|---|---|---|
| shortcuts.hotkeys, shortcuts.audioHotkeys, shortcuts.automationMacros (3 keys) | Shortcuts page | LIVE | app/hotkeys_controller.cpp:850-873 (staged commit) | Live through the page. `hotkeys.toml` isn't watched, so a hand edit or API write applies after a restart only, with no notice (X6, X8). (P) | Subscribe `HotkeysController` to these ids and reload `m_live`. |

### AI

| Key | UI label | Class | Readers | Why | Fix |
|---|---|---|---|---|---|
| ai.off | Turn off all AI features | LIVE | app/ai_features.cpp:271-273 | — | — |
| translation.translator, translation.reviewer (2 keys) | Translator and Reviewer models | LIVE (I) | app/application.cpp:939-941 (lambda) | — | — |
| ai.webSearch, ai.searchService (2 keys) | Web search | LIVE | app/ai_features.cpp:276 | — | — |
| ai.mcp.server, ai.mcp.http (2 keys) | MCP | LIVE | app/ai_mcp.cpp:25-28 | — | — |
| ai.mcp.skills | Let them read your skills | LIVE | app/ai_mcp.cpp:73 (at use) | — | — |
| ai.agent.costMeter, ai.agent.autoCompact, ai.agent.threadCapCents, ai.agent.dailyCapCents, ai.agent.mode (5 keys) | Agent | LIVE (I) | app/agent_controller.cpp:235-239, 794-839 → :189 | Read at each turn through `defaults()` (backends/ai_agent.cpp:740…). | — |
| ai.autoUpdate | Update AI components automatically | LIVE | app/ai_features.cpp:282 | — | — |
| ai.promptCaching | Use prompt caching | LIVE | app/ai_features.cpp:274 | — | — |
| ai.exclude | Never send to AI | LIVE | api/file_operations.cpp:66 (at use) | — | — |
| ai.inline.translateTo, ai.inline.contextLines (2 keys) | Inline actions | LIVE | app/inline_ai_controller.cpp:272,445,515,998 | — | — |
| ai.agents.custom | External agents | LIVE | app/ai_features.cpp:278 | — | — |

Providers, keys, models and skills go through `AiSettings` and `SkillsSettings`, not `SettingsStore`. I only skimmed them.

### Updates and privacy

| Key | UI label | Class | Readers | Why | Fix |
|---|---|---|---|---|---|
| updater.autoCheck | Check for updates automatically | **BROKEN** | app/update_checker.cpp:222 (cache) | Finding 1. (P) | Subscribe `UpdateChecker` to `updater.*` and make `save()` write only the field that changed. |
| updater.checkForStable | Stable versions only | **BROKEN** | app/update_checker.cpp:223 | Finding 1. | Same. |
| updater.autoInstall | Install updates automatically | **BROKEN** | app/update_checker.cpp:224 | Finding 1. | Same. |
| updater.skippedVersion | Skipped version | **BROKEN** | app/update_checker.cpp:226 | Finding 1. | Same. |
| plugins.checkUpdates | Check for plugin updates | LIVE | app/plugin_marketplace.cpp:208-210 | `PluginManagerDialog.qml:1470` binds `settings.value()` without a notify, so it is stale while that dialog is open. Minor. | — |
| plugins.autoUpdate | Install updates automatically | LIVE | app/plugin_marketplace.cpp:211-214 | — | — |
| privacy.usageData | Send anonymous usage data | LIVE | app/analytics.cpp:420-432 | — | — |
| privacy.alwaysSendCrashReports | Always send crash reports | LIVE | ui/Main.qml:12057 (at use) | The checkbox at `CrashReportWindow.qml:223` is stale while open. Minor. | — |
| plugins.network | Let plugins connect to the internet | PARTIAL | app/application.cpp:973 (lambda), app/plugin_programs.cpp:185-191 | Finding 19. (I) | Restart or kill running plugin programs when it turns off. |
| privacy.discordPresence | Show what I am doing in Discord | LIVE | app/discord_presence.cpp:194-200 | — | — |
| privacy.discordActivities | Activities | **BROKEN** | app/discord_activity.cpp:89 | The dialog copy drops it (finding 2). (P) | Add it to `currentSettings()`, application.cpp:8249. |
| privacy.discordMode, discordModeIcon, discordProjectName, discordFileName, discordText, discordPlugin, discordTime, discordIdle, discordGetButton, discordLink, discordLinkLabel, discordLinkUrl (12 keys) | Activity fields | LIVE (I) | app/discord_activity.cpp:85-99 (at send) → app/discord_presence.cpp:184-192 | — | — |
| privacy.discordIdleMinutes, privacy.discordIdleBackground (2 keys) | Idle | LIVE | app/discord_presence.cpp:188-189 | — | — |
| privacy.discordDetails, privacy.discordState (2 keys) | Details, State | PARTIAL | app/discord_activity.cpp:91-92 (Yours, live); app/application_presence.cpp:28-29 (Project, captured) | The Project values wait for `refreshPresence` (finding 12). (P) | Call `refreshPresence()` on `privacy.discord*` changes and on `projectsChanged`. |
| privacy.discordProject | In this project | PARTIAL | app/application_presence.cpp:18 | Finding 12. (P) | Same. |
| privacy.discordShow | Show name | PARTIAL | app/application_presence.cpp:27 | Finding 12. (P) | Same. |

### Plugins (Settings › Plugins)

| Key | UI label | Class | Readers | Why | Fix |
|---|---|---|---|---|---|
| plugin.&lt;id&gt;.&lt;setting&gt; | Each plugin's declared settings | PARTIAL | app/plugin_manager.cpp:710-725 → app/plugin_runtime.cpp:1409-1418 (`settings:changed`); secrets through app/plugin_manager.cpp:702-705 | A change from the Settings window reaches the plugin at once. A value the plugin writes itself (`plugin_runtime.cpp:890-903`) never refreshes `PluginManager` rows, so the Settings row and its "changed" dot stay stale. Plugin programs get settings at start (`plugin_runtime.cpp:259`). (P/I) | Call `m_manager->refresh()` there. |

### Project tab (`ProjectSettingsPages.qml`)

Writes go to `project.toml` (`application.cpp:8453-8478`), then to `applyWindowProject`. That function refreshes the tag-move rule, grammar (active window), spelling, inline AI, styles, fonts, shift and export recipes, and the API host (`application_projects.cpp:104-163`). Projectable readers that read at use through `windowSettings()` or `documentSettings()` are LIVE. The exceptions are the Discord project fields (finding 12). Grammar applies to the active window, and is re-applied when the user switches between projects (`application.cpp:2866-2872`). (P)

### Outside the Settings window: menus, panels and toggles

| Key | Where it is changed | Class | Readers | Why | Fix |
|---|---|---|---|---|---|
| grid.hideColumns | Grid header menu | PARTIAL | app/application.cpp:2253 → :7973 | Not re-applied after Reset all (finding 10). (P) | As finding 10. |
| grid.columnWidths | Grid header drag | LIVE | app/application.cpp:2256 → :7976, :8759 | — | — |
| grid.foldGenerated | Grid | LIVE | app/application.cpp:2266 → :7982, :8760 | — | — |
| audio.horizontalZoom, verticalZoom, volume, link, autoScroll, spectrumOn, karaoke, karaokeSplitMode, syncVideo, speedPercent, tapHold, tapLatency, onsetSnap (13 keys) | Audio box toolbar | PARTIAL | ui/audio_controller.cpp:655-680 (once per window media) | Each window keeps its own copy. A change in window A doesn't reach window B, and the last writer wins on restart. This may be intended. (P/I) | Decide per key: per-window state belongs in workspace state, shared state needs a listener. |
| audio.autoCommit, nextLineOnCommit, playAround, panelControls (4 keys) | Audio panel | LIVE | ui/Main.qml:7000-7021, app/application.cpp:1716 (lambda) | — | — |
| video.volume | Video toolbar | LIVE | ui/video_view_controller.cpp:44-46 | — | — |
| video.progressBar | Video toolbar | LIVE | ui/video_view_controller.cpp:47-48 | — | — |
| video.renderCost | Video menu | PARTIAL | app/application.cpp:8028-8031 | Re-renders only the active window (finding 13). (P) | Loop over `allMedia()`. |
| explorer.allFiles, explorer.groupByName (2 keys) | Explorer panel | PARTIAL | ui/Main.qml:213-218 (bound once per window) | Other windows' explorers don't follow. (P) | Listen in `onChanged`, as Main.qml:698 does. |
| statusBar.hiddenItems | Status bar menu | LIVE | ui/Main.qml:9999-10010 | — | — |
| colourPicker.switchClicks | Colour picker | LIVE | ui/colour_picker_controller.cpp:46-49 | — | — |
| grid.filterBy, filterStyles, filterInverted, addToFilter, filterAfterLoad, ignoreFiltering (6 keys) | Grid filter bar | LIVE | ui/grid_filter_controller.cpp:24-60 | One shared controller is the only writer. An API write or hand edit is ignored until Reset all (X6). | Subscribe. |
| recent.timecodes | File › Timecodes › Recent | **BROKEN** | app/application.cpp:1545, app/application_timecodes.cpp:114,219, app/application_video.cpp:126-129 | The key is undefined, so it is never stored (finding 11). (P) | Add the definition (StringList, Profile; the `recent.` prefix already routes it to state.json). |

### Hidden keys (no UI, no reader): 30 keys, NEVER for API callers and hand edits

These keys are reachable only by hand edit or by plugin, Lua or MCP `settings.set`; `offered()` accepts every Mapped id (`api/application_operations.cpp:148-152`). The API reports success and nothing changes:

`audio.grabTimesOnSelect`, `workspace.audioBoxHeight`, `automation.loadingMethod`, `automation.oldScriptsCompatibility`, `grid.autoSelectLinesFromLastTab`, `convert.showSettings`, `grid.font`, `grid.fontSize`, `grid.loadSortedSubs`, `grid.dontCenterActiveLine`, `shiftTimes.byTime`, `shiftTimes.changeValuesWithTab`, `shiftTimes.moveForward`, `workspace.shiftTimesOn`, `program.theme`, `workspace.styleManagerPosition`, `workspace.styleManagerDetachEditWindow`, `textEditor.fontSize`, `textEditor.hideStatusBar`, `textEditor.changeQuotes`, `toolbar.actions`, `toolbar.alignment`, `video.index`, `workspace.videoWindowSize`, `workspace.windowMaximized`, `workspace.windowPosition`, `workspace.windowSize`, `workspace.monitorPosition`, `workspace.monitorSize`, `program.dontShowCrashInfo`.

Fix sketch: mark them `Unresolved` and make `offered()` refuse them, or give them `Excluded`.

## Design: the shallow module, and a deeper one

**The shallow module is `SettingsStore` and its `changed(QString id)` signal** (`ui/settings_store.h`).
- **Interface.** The store offers `value(id)`, `set(id, v)` and one string-keyed signal. That interface is nearly as wide as its implementation, which is a map and a file. Depth is low.
- **Spread cost.** Every reader decides on its own:
  - what to cache;
  - which ids to match by string;
  - which windows to touch;
  - which side effects to run.
  
  The cost is visible in:
  - `Application::settingChanged`, a 90-line `if` chain (`application.cpp:7941-8033`);
  - about 18 more hand-written dispatchers (listed in X6 and the tables);
  - a second, divergent dispatcher in `applySettings` (`:8366-8384`), so the result depends on the write path (X1);
  - caches with no subscription at all (X6).
- **Locality is poor.** "What happens when `audio.playMono` changes" lives in three places: `makeAudio`, `settingChanged` and the options binding. None of them knows about the other windows.

**A second shallow module is the options adapter** (`openOptionsDialog` and `commitOptionsDialog`, `application/options_dialog.cpp`).
- It turns the whole store into control state and back, through lossy index and text mappings.
- The Settings window calls the round trip on every keystroke, so it writes keys the user never touched (X2) and fails when its copy is stale (X3).

### Proposed deep module: `SettingsHub` (it can keep the name `SettingsStore`)

**Interface**, small, typed, and the same for every caller:

```cpp
// One effective value per (setting, window): Default < User < Project, trust applied.
template <class T> T get(SettingId<T> id, WindowId w = activeWindow) const;
bool set(SettingId<T> id, T value, Tier tier = Tier::User);   // one key; no page commits
void reset(SettingId<T> id, Tier tier = Tier::User);

// Called once at bind time and again after every effective change, for each window it applies to.
// The hub decides whether it changed: set, reset, Reset all, file reload, disk merge,
// project.toml change, trust change, new window.
Subscription bind(SettingId<T> id, Scope scope, std::function<void(const T &, WindowId)> apply);
```

**What moves behind it:**
- **Effective-value diffing.** The hub snapshots the effective value per (id, window) before a mutation and compares after it. That covers:
  - `Settings::set` and `reset`;
  - `SettingsFiles::reloadSettings` and `mergeFromDisk`;
  - `WindowSettings::setProject`;
  - trust changes;
  - window creation.
  
  `mergeFromDisk` stops being silent (X4). Project-tier changes get a signal (X9). New windows get the current value from `bind`, because `bind` calls `apply` at once (findings 8 and 9).
- **Side effects become one `bind` each, registered by the module that owns them.** `UpdateChecker` binds `updater.*` and drops `load()`/`save()` (finding 1). The spell checker binds `editor.spellchecker` and `editor.dictionaryLanguage` (findings 7 and 17). Media binds `audio.playMono` and `video.previewSubtitlesAt` per window (findings 8, 9 and 13). `Application::settingChanged` and the `wrote()` block in `applySettings` go away.
- **Per-key presentation.** The Settings window writes one key with `set()`, through a pure per-key function pair, `present(id) → control value` and `accept(id, control) → stored value`. This replaces the whole-page commit and removes X2 and X3, including the dictionary collapse (finding 4).

**Seams:**
- `SettingsStorage` stays the persistence seam. Its adapters are `MemorySettingsStorage` in tests, and `SettingsFiles` and `ProjectFile` in production.
- The new seam is `bind()`. A test binds a recording `apply`, drives each write path (set, reset, file edit, project edit, new window), and asserts one call per path. That makes "a change applies everywhere" a test of the hub, not of 20 call sites.

**Leverage and locality.** Each reader's "what happens on change" moves next to its owner, in one `bind`. Write paths can't diverge, because there is only one.

**Smaller local fixes that don't wait for the hub**, in order:
1. Add `privacy.discordActivities` to `currentSettings()` (finding 2).
2. Accept `appearance.aiSideBar` in `validAppearance` (finding 3).
3. Make `put()` send `{[setting]: value}` instead of all values. `commitOptionsDialog` already skips keys that aren't in the state (`options_dialog.cpp:475-476`), which ends the lossy rewrites (X2 and finding 4). Font rows must send `sizeSetting` too.
4. Subscribe `UpdateChecker` to `updater.*` (finding 1).
5. Move the `wrote()` side effects into `settingChanged` (X1).
6. Define `recent.timecodes` (finding 11).
7. Replace `activeMedia()` with a loop over `allMedia()` in `settingChanged`, and apply the media settings in `makeVideo` and `makeAudio` (X5).
8. Move `starPrompt.*` and `updater.nextCheck` to `state.json`, by adding them to `rememberedByTheApp` (`settings_files.cpp:46-55`), so that `settings.toml` is written only on user changes (finding 15).
9. Make `SettingsFiles::mergeFromDisk` return the ids it absorbed, and have `SettingsStore` emit `changed` for them (X4).
10. Remove or wire the three NEVER rows (finding 6), and the Yours-tab `export.format` row (finding 5).

**Collisions:**
- #1668 (beta.9, accounts and settings sync) and #1242 (sync across machines) will write settings from outside the app. Both need X4 and X8 fixed, and they gain most from the hub.
- #1658 (beta.7, settings sidebar padding) touches `SettingsDialog.qml` layout only.
- None of this changes the plugin, Lua or MCP API shape. `settings.set` keeps version 1.

## Read fully, and skimmed

**Read fully:**
- `ui/settings_store.*`;
- `ui/settings_files.*` (write, reload and merge paths);
- `application/settings.{h,cpp}` (logic, and the table by script);
- `application/options_dialog.cpp`;
- `SettingsDialog.qml` (head, the components, Reset all);
- `app/application.cpp`: makeViews, makeAudio, media init, settingChanged, applySettings, currentSettings, openSettingsDialog, resetAllSettings, spell checker;
- `app/update_checker.cpp` (load, save, setters);
- `app/star_prompt.cpp`;
- `app/window_settings.cpp`;
- `app/application_projects.cpp` (applyWindowProject);
- `app/application_presence.cpp`;
- `app/settings_import_{store,controller}.cpp` (activate, materialize, status);
- the listener lambdas in the 15 files that connect to `SettingsStore::changed`.

**Skimmed:**
- `SettingsAiPage.qml`;
- `ai_settings.cpp` and `skills_settings.cpp` (providers, keys and skills go through their own stores);
- `ProjectSettingsPages.qml`;
- `DiscordSettingsSection.qml` (only the activities logic);
- `discord_activity.cpp`;
- `plugin_runtime.cpp` and `plugin_manager.cpp` (setting paths only);
- `hotkeys_controller.cpp` (load and commit only);
- `audio_controller.cpp` (store hooks only);
- `choosePlayer()` and `application_directshow.cpp` (not read);
- `project_file.cpp` (export and read only).

Whether `project.toml` is watched for hand edits wasn't checked.
