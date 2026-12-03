# Release screenshots for beta.6 (#1253)

Taken on akari (hikari-runner container, xvfb 1920×1200) from `w9-ds-1253b` (main 99358d0ce plus PR 2's cases), built with `HIKARI_VERSION_SUFFIX=beta.6`, so every version reads 0.1.0-beta.6. Every function ran alone with a fresh XDG profile; each file is `<site page>/<name>-<theme>.png`, ready to convert to the site's `.webp`.

Footage: Sprite Fright (CC BY 4.0, Blender Foundation) and its Wikimedia Commons TimedText subtitles (CC BY-SA 4.0) where #1253's credit list says so. Ray MV is in these site pictures only: karaoke/karaoke-mode, karaoke/furigana-video, karaoke/render-cost, customize/karaoke-layout and customize/layouts-still. They are for the site only, credit "Subtitles: Jibrill". home/node-effects is Sprite Fright (the README composition). In `release/`, the raw `home/node-effects`, `karaoke/*` and `customize/karaoke-layout` pictures are Ray MV and aren't used by the site set.

| Site picture | Test binary | Function | Taken as |
|---|---|---|---|
| automation/automation-card | hikari_ui_shell_tests | automationProgressScreenshots | automation-card-<theme> |
| automation/automation-menu | hikari_ui_automation_submenus_tests | screenshots | as1-menu-<theme> |
| automation/automation-panel | hikari_ui_shell_tests | automationPanelScreenshots | automation-panel-<theme> |
| automation/automation-runs | hikari_ui_shell_tests | automationProgressScreenshots | automation-runs-<theme> |
| automation/help-open-user-folder | hikari_ui_shell_tests | userFolderScreenshots | ud1-help-menu-<theme> |
| automation/repeat-menu | hikari_ui_automation_repeat_tests | screenshots | ad2-menu-<theme> |
| automation/script-dialog-menu | hikari_ui_automation_dialog_tests | screenshots | script-dialog-more-menu-<theme> |
| basics/audio-commit | hikari_ui_shell_tests | audioPanelScreenshots | audio-panel-commit-<theme> |
| basics/audio-more-menu | hikari_ui_shell_tests | videoAndAudioMenuScreenshots | menu-audio-more-<theme> |
| basics/audio-panel | hikari_ui_shell_tests | audioPanelScreenshots | audio-panel-default-<theme> |
| basics/file-properties | hikari_ui_shell_tests | pu6Screenshots | pu6-properties-<theme> |
| basics/grid-folded | hikari_ui_karaoke_preset_tests | karaokeScreenshots | karaoke-grid-1366x768-<theme> |
| basics/resample | hikari_ui_shell_tests | pu6Screenshots | pu6-resample-<theme> |
| basics/shift-times | hikari_ui_shell_tests | shiftTimesScreenshots | shift-times-shift-<theme> |
| basics/style-manager | hikari_ui_shell_tests | styleManagerScreenshots | sy1-window-<theme> |
| basics/styles-panel | hikari_ui_typesetting_preset_tests | typesettingScreenshots | typesetting-styles-panel-<theme> |
| basics/timing-postprocessor | hikari_ui_shell_tests | shiftTimesScreenshots | shift-times-postprocessor-<theme> |
| checking/added-words | hikari_ui_shell_tests | pu6Screenshots | pu6-added-words-<theme> |
| checking/grammar-menu | hikari_ui_grammar_tests | screenshots | gr1-menu-<theme> |
| checking/grammar-panel | hikari_ui_grammar_tests | screenshots | gr1-panel-<theme> |
| checking/grammar-settings | hikari_ui_grammar_tests | screenshots | gr1-settings-<theme> |
| checking/grammar-toast | hikari_ui_grammar_tests | screenshots | gr1-toast-<theme> |
| checking/spellchecker | hikari_ui_shell_tests | pu6Screenshots | pu6-spellchecker-<theme> |
| customize/hotkey-capture | hikari_ui_popup_kit_tests | kitScreenshots | popup-hotkey-capture-<theme> |
| customize/layout-menu | hikari_ui_saved_layouts_tests | surfaceScreenshots | switcher-menu-<theme> |
| customize/manage-layouts | hikari_ui_saved_layouts_tests | surfaceScreenshots | manage-layouts-<theme> |
| customize/reset-all | hikari_ui_shell_tests | settingsWindowScreenshots | pf1-reset-all-<theme> |
| customize/settings-general | hikari_ui_shell_tests | settingsWindowScreenshots | pf1-general-<theme> |
| customize/settings-hotkeys | hikari_ui_shell_tests | settingsWindowScreenshots | pf1-hotkeys-<theme> |
| customize/view-menu | hikari_ui_saved_layouts_tests | surfaceScreenshots | view-menu-<theme> |
| get-started/getting-started-look | hikari_ui_shell_tests | gettingStartedNewUserScreenshots | getting-started-new-look-<theme> |
| get-started/getting-started-media | hikari_ui_shell_tests | gettingStartedNewUserScreenshots | getting-started-new-media-<theme> |
| get-started/getting-started-updates | hikari_ui_shell_tests | gettingStartedNewUserScreenshots | getting-started-new-updates-<theme> |
| get-started/text-field-menu | hikari_ui_shell_tests | contextMenuScreenshots | menu-text-field-<theme> |
| help/crash-report | hikari_ui_crash_report_session_tests | crashWindowSendsOnlyOnSendReport | crash-report-<theme> |
| help/freeze-report | hikari_ui_crash_report_session_tests | freezeNoticeOpensReportAFreeze | freeze-report-<theme> |
| help/report-issue-bug | hikari_ui_crash_report_session_tests | reportIssueOpensTheFilledForm | report-issue-bug-<theme> |
| help/report-issue-finish | hikari_ui_crash_report_session_tests | reportIssueOpensTheFilledForm | report-issue-finish-<theme> |
| help/settings-updates | hikari_ui_crash_report_session_tests | settingsUpdatesScreenshots | settings-updates-<theme> (Updates › Privacy, where crash reports can be sent) |
| karaoke/furigana-kanji-timer | hikari_ui_shell_tests | kanjiTimerScreenshots | ka4-furigana-<theme> |
| karaoke/kanji-timer | hikari_ui_shell_tests | kanjiTimerScreenshots | ka3-window-<theme> |
| karaoke/ne-add-node | hikari_ui_shell_tests | nodeAddScreenshots | add-empty-1366x768-<theme> |
| karaoke/tap-calibration | hikari_ui_shell_tests | audioTapScreenshots | audio-panel-tap-calibration-<theme> |
| karaoke/tap-menu | hikari_ui_shell_tests | audioTapScreenshots | audio-panel-tap-menu-<theme> |
| karaoke/tap-needs-split | hikari_ui_shell_tests | audioTapScreenshots | audio-panel-tap-needs-split-<theme> |
| karaoke/tap-tapping | hikari_ui_shell_tests | audioTapScreenshots | audio-panel-tap-tapping-<theme> |
| karaoke/template-editor | hikari_ui_template_editor_shell_tests | screenshots | template-editor-<theme> |
| karaoke/template-preset-letters | hikari_ui_template_editor_shell_tests | presetScreenshots | template-presets-preview-letters-<theme> |
| karaoke/template-presets | hikari_ui_template_editor_shell_tests | presetScreenshots | template-presets-menu-<theme> |
| karaoke/template-problem | hikari_ui_template_editor_shell_tests | screenshots | template-problem-<theme> |
| karaoke/template-trust | hikari_ui_template_editor_shell_tests | screenshots | template-trust-<theme> |
| karaoke/template-variables | hikari_ui_template_editor_shell_tests | screenshots | template-variables-<theme> |
| plugins/plugin-manager-installed | hikari_ui_shell_tests | pluginMarketplaceScreenshots | market-move-<theme> |
| plugins/plugin-manager-marketplace | hikari_ui_shell_tests | pluginMarketplaceScreenshots | market-browse-<theme> |
| plugins/plugin-panel | hikari_ui_shell_tests | pluginPanelScreenshots | panel-chart-<theme> |
| plugins/plugin-panel-off | hikari_ui_shell_tests | pluginPanelScreenshots | placeholder-off-<theme> |
| translation/tags-from-original | hikari_ui_translation_preset_tests | tagsFromOriginalScreenshots | tags-suggested-<theme> |
| translation/translation-matching | hikari_ui_shell_tests | pu2Screenshots | pu2-translation-matching-<theme> |
| typesetting/font-catalogs | hikari_ui_shell_tests | fontPopupsScreenshots | font-catalogs-<theme> |
| typesetting/font-collector | hikari_ui_shell_tests | pu6Screenshots | pu6-font-collector-check-<theme> |
| typesetting/font-picker | hikari_ui_shell_tests | fontPopupsScreenshots | font-picker-<theme> |
| typesetting/perspective-plane | hikari_ui_shell_tests | visualPerspectiveScreenshots | vt3-perspective-plane-<theme> |
| typesetting/shapes-editor | hikari_ui_shell_tests | visualDrawingScreenshots | shapes-edition-dialog-<theme> |
| typesetting/tags-editor | hikari_ui_shell_tests | visualShifterAndTagsScreenshots | tags-edition-dialog-advanced-<theme> |
| typesetting/tool-vector-drawing | hikari_ui_shell_tests | visualDrawingScreenshots | drawing-shape-menu-<theme> |
| typesetting/visual-tools-bar | hikari_ui_shell_tests | visualToolbarAdaptiveScreenshots | vb1-short-more-options-<theme> |
| basics/fullscreen | release_screenshots_tests | basicsVideoFullscreen | basics/fullscreen-<theme> |
| basics/grid | release_screenshots_tests | getStartedTour | basics/grid-<theme> |
| basics/grid-menu | release_screenshots_tests | basicsGridMenu | basics/grid-menu-<theme> |
| basics/line-editor | release_screenshots_tests | basicsLineEditor | basics/line-editor-<theme> |
| basics/line-groups | release_screenshots_tests | basicsLineGroups | basics/line-groups-<theme> |
| basics/video-menu | release_screenshots_tests | basicsVideoMenu | basics/video-menu-<theme> |
| customize/karaoke-layout | release_screenshots_tests | customizeKaraokeLayoutOnRayMv | customize/karaoke-layout-<theme> |
| get-started/typesetting | release_screenshots_tests | getStartedTypesetting | get-started/typesetting-<theme> |
| get-started/window | release_screenshots_tests | getStartedTour | get-started/window-<theme> |
| karaoke/furigana-video | release_screenshots_tests | karaokeFuriganaOnRayMv | karaoke/furigana-video-<theme> |
| karaoke/karaoke-mode | release_screenshots_tests | karaokeKaraokeModeOnRayMv | karaoke/karaoke-mode-<theme> |
| translation/translation-mode | release_screenshots_tests | translationTranslationMode | translation/translation-mode-<theme> |
| customize/layouts-still | release_screenshots_tests | customizeLayoutsStillOnRayMv | customize/layouts-still-<theme> |
| karaoke/render-cost | release_screenshots_tests | karaokeRenderCostOnRayMv | karaoke/render-cost-<theme> (video panel) |
| karaoke/template-video | hikari_ui_template_editor_shell_tests | screenshots | template-video-<theme> (video panel at 0:00:02, before Apply) |
| translation/reference | release_screenshots_tests | translationReference | translation/reference-<theme> (whole window; Sprite Fright English with the German .srt as reference) |
| typesetting/perspective | release_screenshots_tests | homeTypesetting | typesetting/perspective-<theme> (video panel) |
| customize/themes | release_screenshots_tests | getStartedTour | customize/themes (one image, four themes) |
| home/hero | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/ai-review | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/checking | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/motion-tracking | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/plugins | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/projects | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/typesetting | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/windows | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/node-effects | release_screenshots_tests | homeNodeEffectsMode | readme/node-effects crop 0,62–1600,731 → 1200×502 (Sprite Fright) |

**Cropped like beta.4** (temp paths and toasts left out): customize/layout-menu 700×400, automation/help-open-user-folder 640×290, automation/automation-menu 860×316 (above the fixture's empty-name macros), automation/repeat-menu 700×330, all from the top left; customize/hotkey-capture cropped to the dialog (20,6–332,252); automation/automation-card cropped to 408×232, above the status bar.

**Not taken:** automation/dependencycontrol-update keeps its beta.4 picture: DependencyControl installs only from its GitHub feed, and the shot runner has no network (#1640).

**Notes for the site thread:**
- basics/style-manager shows one missing-font warning on purpose: the built-in Default catalogue's Garamond, which is the app's own default.
- Ray MV pictures (the five listed under Footage) are for the site only.

`node-effects/`: the extra node-effects pairs (README window, Several tags in the Node panel, Compare on the video, the warnings pill).

`release/`: every picture `hikari_ui_release_screenshots_tests` took, as it wrote them, including the 13 gated menu shots from #1233 (ai/ai-menu, plugins/automation-menu, home/automation, basics/explorer-menu, grid-menu, line-groups, video-menu, phantom, style-catalogue, timing-helpers, checking/spelling-menu, karaoke/template-language, typesetting/perspective-origin).

`followup/`: RF's two optional fixes, to replace the same files in `site/` once the follow-up PR merges: karaoke/render-cost on a frame with only the dialogue line, and karaoke/ne-add-node with a fixed accel (`\t(0,0,2,\blur3)`).

**Second pass (PR after #1644):** automation-panel/runs at 560 wide; settings-updates from the crash-report session; grammar-settings 900 tall; getting-started-look 720 tall and updates with Stable chosen; karaoke-layout with the templater loaded; template-presets without a tooltip; template-video from the Template editor's own file; translation/reference on line 17; kanji-timer and furigana-kanji-timer after #1650 (romaji spaces). `followup/` is now folded into `site/`.
