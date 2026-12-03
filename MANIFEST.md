# Release screenshots for beta.6 (#1253)

Taken on akari (hikari-runner container, xvfb 1920×1200) from `w9-ds-1253`, main 1f8218659 plus the new release-screenshot cases. Every function ran alone with a fresh XDG profile; each file is `<site page>/<name>-<theme>.png`, ready to convert to the site's `.webp`.

Footage: Sprite Fright (CC BY 4.0, Blender Foundation) and its Wikimedia Commons TimedText subtitles (CC BY-SA 4.0) where #1253's credit list says so. Ray MV is in `karaoke/*`, `customize/karaoke-layout` and `home/node-effects` only: site use only, credit "Subtitles: Jibrill".

| Site picture | Test binary | Function | Taken as |
|---|---|---|---|
| automation/automation-card | shell | automationProgressScreenshots | automation-card-<theme> |
| automation/automation-menu | automation_submenus_tests | screenshots | as1-menu-<theme> |
| automation/automation-panel | shell | automationPanelScreenshots | automation-panel-<theme> |
| automation/automation-runs | shell | automationProgressScreenshots | automation-runs-<theme> |
| automation/help-open-user-folder | shell | userFolderScreenshots | ud1-help-menu-<theme> |
| automation/repeat-menu | automation_repeat_tests | screenshots | ad2-menu-<theme> |
| automation/script-dialog-menu | automation_dialog_tests | screenshots | script-dialog-more-menu-<theme> |
| basics/audio-commit | shell | audioPanelScreenshots | audio-panel-commit-<theme> |
| basics/audio-more-menu | shell | videoAndAudioMenuScreenshots | menu-audio-more-<theme> |
| basics/audio-panel | shell | audioPanelScreenshots | audio-panel-default-<theme> |
| basics/file-properties | shell | pu6Screenshots | pu6-properties-<theme> |
| basics/grid-folded | karaoke_preset_tests | karaokeScreenshots | karaoke-grid-1366x768-<theme> |
| basics/resample | shell | pu6Screenshots | pu6-resample-<theme> |
| basics/shift-times | shell | shiftTimesScreenshots | shift-times-shift-<theme> |
| basics/style-manager | shell | styleManagerScreenshots | sy1-window-<theme> |
| basics/styles-panel | typesetting_preset_tests | typesettingScreenshots | typesetting-styles-panel-<theme> |
| basics/timing-postprocessor | shell | shiftTimesScreenshots | shift-times-postprocessor-<theme> |
| checking/added-words | shell | pu6Screenshots | pu6-added-words-<theme> |
| checking/grammar-menu | ? | ? | gr1-menu-<theme> |
| checking/grammar-panel | ? | ? | gr1-panel-<theme> |
| checking/grammar-settings | ? | ? | gr1-settings-<theme> |
| checking/grammar-toast | ? | ? | gr1-toast-<theme> |
| checking/spellchecker | shell | pu6Screenshots | pu6-spellchecker-<theme> |
| customize/hotkey-capture | popup_kit_tests | kitScreenshots | popup-hotkey-capture-<theme> |
| customize/layout-menu | saved_layouts_tests | surfaceScreenshots | switcher-menu-<theme> |
| customize/manage-layouts | saved_layouts_tests | surfaceScreenshots | manage-layouts-<theme> |
| customize/reset-all | shell | settingsWindowScreenshots | pf1-reset-all-<theme> |
| customize/settings-general | shell | settingsWindowScreenshots | pf1-general-<theme> |
| customize/settings-hotkeys | shell | settingsWindowScreenshots | pf1-hotkeys-<theme> |
| customize/view-menu | saved_layouts_tests | surfaceScreenshots | view-menu-<theme> |
| get-started/getting-started-look | ? | ? | getting-started-look-<theme> |
| get-started/getting-started-media | ? | ? | getting-started-media-<theme> |
| get-started/getting-started-updates | ? | ? | getting-started-updates-<theme> |
| get-started/text-field-menu | shell | contextMenuScreenshots | menu-text-field-<theme> |
| help/crash-report | crash_report_session_tests | crashWindowSendsOnlyOnSendReport | crash-report-<theme> |
| help/freeze-report | crash_report_session_tests | freezeNoticeOpensReportAFreeze | freeze-report-<theme> |
| help/report-issue-bug | ? | ? | report-issue-bug-<theme> |
| help/report-issue-finish | ? | ? | report-issue-finish-<theme> |
| help/settings-updates | shell | settingsWindowScreenshots | pf1-updates-<theme> |
| karaoke/furigana-kanji-timer | shell | kanjiTimerScreenshots | ka4-furigana-<theme> |
| karaoke/kanji-timer | shell | kanjiTimerScreenshots | ka3-window-<theme> |
| karaoke/ne-add-node | shell | nodeAddScreenshots | add-empty-1366x768-<theme> |
| karaoke/tap-calibration | ? | ? | audio-panel-tap-calibration-<theme> |
| karaoke/tap-menu | ? | ? | audio-panel-tap-menu-<theme> |
| karaoke/tap-needs-split | ? | ? | audio-panel-tap-needs-split-<theme> |
| karaoke/tap-tapping | ? | ? | audio-panel-tap-tapping-<theme> |
| karaoke/template-editor | ? | ? | template-editor-<theme> |
| karaoke/template-preset-letters | ? | ? | template-presets-preview-letters-<theme> |
| karaoke/template-presets | ? | ? | template-presets-menu-<theme> |
| karaoke/template-problem | ? | ? | template-problem-<theme> |
| karaoke/template-trust | ? | ? | template-trust-<theme> |
| karaoke/template-variables | ? | ? | template-variables-<theme> |
| plugins/plugin-manager-installed | shell | pluginMarketplaceScreenshots | market-move-<theme> |
| plugins/plugin-manager-marketplace | shell | pluginMarketplaceScreenshots | market-browse-<theme> |
| plugins/plugin-panel | ? | ? | panel-chart-<theme> |
| plugins/plugin-panel-off | ? | ? | placeholder-off-<theme> |
| translation/tags-from-original | translation_preset_tests | tagsFromOriginalScreenshots | tags-suggested-<theme> |
| translation/translation-matching | shell | pu2Screenshots | pu2-translation-matching-<theme> |
| typesetting/font-catalogs | ? | ? | font-catalogs-<theme> |
| typesetting/font-collector | shell | pu6Screenshots | pu6-font-collector-check-<theme> |
| typesetting/font-picker | ? | ? | font-picker-<theme> |
| typesetting/perspective-plane | shell | visualPerspectiveScreenshots | vt3-perspective-plane-<theme> |
| typesetting/shapes-editor | shell | visualDrawingScreenshots | shapes-edition-dialog-<theme> |
| typesetting/tags-editor | shell | visualShifterAndTagsScreenshots | tags-edition-dialog-advanced-<theme> |
| typesetting/tool-vector-drawing | shell | visualDrawingScreenshots | drawing-shape-menu-<theme> |
| typesetting/visual-tools-bar | shell | visualToolbarAdaptiveScreenshots | vb1-short-more-options-<theme> |
| basics/fullscreen | release_screenshots_tests | basicsVideoFullscreen | basics/fullscreen-<theme> |
| basics/grid | release_screenshots_tests | getStartedTour | basics/grid-<theme> |
| basics/grid-menu | release_screenshots_tests | basicsGridMenu | basics/grid-menu-<theme> |
| basics/line-editor | release_screenshots_tests | basicsLineEditor | basics/line-editor-<theme> |
| basics/line-groups | release_screenshots_tests | basicsLineGroups | basics/line-groups-<theme> |
| basics/video-menu | release_screenshots_tests | basicsVideoMenu | basics/video-menu-<theme> |
| customize/karaoke-layout | release_screenshots_tests | customizeKaraokeLayoutOnRayMv | customize/karaoke-layout-<theme> |
| get-started/typesetting | release_screenshots_tests | getStartedTypesetting | get-started/typesetting-<theme> |
| get-started/window | release_screenshots_tests | ? | get-started/window-<theme> |
| karaoke/furigana-video | release_screenshots_tests | karaokeFuriganaOnRayMv | karaoke/furigana-video-<theme> |
| karaoke/karaoke-mode | release_screenshots_tests | karaokeKaraokeModeOnRayMv | karaoke/karaoke-mode-<theme> |
| translation/translation-mode | release_screenshots_tests | translationTranslationMode | translation/translation-mode-<theme> |
| customize/themes | release_screenshots_tests | getStartedTour | customize/themes (one image, four themes) |
| home/hero | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/ai-review | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/checking | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/motion-tracking | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/plugins | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/projects | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/typesetting | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/windows | release_screenshots_tests | home* | the README tile, same crop (out/w9ds/readme.py) |
| home/node-effects | release_screenshots_tests | homeNodeEffectsOnRayMv | home/node-effects crop 0,62–1600,731 → 1200×502 |

**Cropped like beta.4** (temp paths and toasts left out): customize/layout-menu 700×400, automation/help-open-user-folder 640×290, automation/automation-menu 860×480, automation/repeat-menu 700×330, all from the top left.

**Not taken here (PR 2):** automation/dependencycontrol-update, customize/layouts-still, karaoke/render-cost, karaoke/template-video, translation/reference, typesetting/perspective.

**Notes for the site thread:**
- help/report-issue-* shows "HikariSub 0.1.0-beta.1" from the test's fixture version.
- get-started/getting-started-* shows 9 page dots (the test's run includes the legacy-import page); the site's beta.4 copies showed 8.
- typesetting/font-collector reports 0 fonts found: the test's fixture has no fonts installed.

`node-effects/`: the extra node-effects pairs (README window, Several tags in the Node panel, Compare on the video, the warnings pill).
