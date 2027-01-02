//! Typed setting id constants matching `SETTING_DEFINITIONS`.

pub const AUDIO_AUTO_COMMIT: &str = "audio.autoCommit";
pub const AUDIO_AUTO_FOCUS: &str = "audio.autoFocus";
pub const AUDIO_AUTO_SCROLL: &str = "audio.autoScroll";
pub const AUDIO_CACHE_FILES_LIMIT: &str = "audio.cacheFilesLimit";
pub const AUDIO_DELAY: &str = "audio.delay";
pub const AUDIO_DONT_PLAY_WHEN_LINE_CHANGES: &str = "audio.dontPlayWhenLineChanges";
pub const AUDIO_DRAW_KEYFRAMES: &str = "audio.drawKeyframes";
pub const AUDIO_DRAW_SECONDARY_LINES: &str = "audio.drawSecondaryLines";
pub const AUDIO_DRAW_SELECTION_BACKGROUND: &str = "audio.drawSelectionBackground";
pub const AUDIO_DRAW_TIME_CURSOR: &str = "audio.drawTimeCursor";
pub const AUDIO_DRAW_VIDEO_POSITION: &str = "audio.drawVideoPosition";
pub const AUDIO_GRAB_TIMES_ON_SELECT: &str = "audio.grabTimesOnSelect";
pub const AUDIO_HORIZONTAL_ZOOM: &str = "audio.horizontalZoom";
pub const AUDIO_INACTIVE_LINES_DISPLAY_MODE: &str = "audio.inactiveLinesDisplayMode";
pub const AUDIO_KARAOKE: &str = "audio.karaoke";
pub const AUDIO_KARAOKE_MOVE_ON_CLICK: &str = "audio.karaokeMoveOnClick";
pub const AUDIO_KARAOKE_SPLIT_MODE: &str = "audio.karaokeSplitMode";
pub const AUDIO_LEAD_IN_VALUE: &str = "audio.leadInValue";
pub const AUDIO_LEAD_OUT_VALUE: &str = "audio.leadOutValue";
pub const AUDIO_LINE_BOUNDARIES_THICKNESS: &str = "audio.lineBoundariesThickness";
pub const AUDIO_LINK: &str = "audio.link";
pub const AUDIO_LOCK_SCROLL_ON_CURSOR: &str = "audio.lockScrollOnCursor";
pub const AUDIO_MARK_PLAY_TIME: &str = "audio.markPlayTime";
pub const AUDIO_MERGE_EVERY_NWITH_SYLLABLE: &str = "audio.mergeEveryNWithSyllable";
pub const AUDIO_NEXT_LINE_ON_COMMIT: &str = "audio.nextLineOnCommit";
pub const AUDIO_RAM_CACHE: &str = "audio.ramCache";
pub const AUDIO_SNAP_TO_KEYFRAMES: &str = "audio.snapToKeyframes";
pub const AUDIO_SNAP_TO_OTHER_LINES: &str = "audio.snapToOtherLines";
pub const AUDIO_SPECTRUM_ON: &str = "audio.spectrumOn";
pub const AUDIO_SPECTRUM_CURVE: &str = "audio.spectrumCurve";
pub const AUDIO_START_DRAG_SENSITIVITY: &str = "audio.startDragSensitivity";
pub const AUDIO_VERTICAL_ZOOM: &str = "audio.verticalZoom";
pub const AUDIO_VOLUME: &str = "audio.volume";
pub const AUDIO_WHEEL_DEFAULT_TO_ZOOM: &str = "audio.wheelDefaultToZoom";
pub const VIDEO_ACCEPTED_AUDIO_STREAM: &str = "video.acceptedAudioStream";
pub const WORKSPACE_AUDIO_BOX_HEIGHT: &str = "workspace.audioBoxHeight";
pub const SCRIPT_PROPERTIES_TITLE: &str = "scriptProperties.title";
pub const SCRIPT_PROPERTIES_SCRIPT: &str = "scriptProperties.script";
pub const SCRIPT_PROPERTIES_TRANSLATION: &str = "scriptProperties.translation";
pub const SCRIPT_PROPERTIES_EDITING: &str = "scriptProperties.editing";
pub const SCRIPT_PROPERTIES_TIMING: &str = "scriptProperties.timing";
pub const SCRIPT_PROPERTIES_UPDATE: &str = "scriptProperties.update";
pub const SCRIPT_PROPERTIES_TITLE_ON: &str = "scriptProperties.titleOn";
pub const SCRIPT_PROPERTIES_SCRIPT_ON: &str = "scriptProperties.scriptOn";
pub const SCRIPT_PROPERTIES_TRANSLATION_ON: &str = "scriptProperties.translationOn";
pub const SCRIPT_PROPERTIES_EDITING_ON: &str = "scriptProperties.editingOn";
pub const SCRIPT_PROPERTIES_TIMING_ON: &str = "scriptProperties.timingOn";
pub const SCRIPT_PROPERTIES_UPDATE_ON: &str = "scriptProperties.updateOn";
pub const SCRIPT_PROPERTIES_ASK_FOR_CHANGE: &str = "scriptProperties.askForChange";
pub const RECENT_AUDIO: &str = "recent.audio";
pub const RECENT_COMMANDS: &str = "recent.commands";
pub const AUTOMATION_LOADING_METHOD: &str = "automation.loadingMethod";
pub const AUTOMATION_OLD_SCRIPTS_COMPATIBILITY: &str = "automation.oldScriptsCompatibility";
pub const AUTOMATION_LAST_SCRIPT: &str = "automation.lastScript";
pub const AUTOMATION_SCRIPT_EDITOR: &str = "automation.scriptEditor";
pub const AUTOMATION_TRACE_LEVEL: &str = "automation.traceLevel";
pub const TRANSLATION_AUTO_MOVE_TAGS_FROM_ORIGINAL: &str = "translation.autoMoveTagsFromOriginal";
pub const AUTOSAVE_MAX_FILES: &str = "autosave.maxFiles";
pub const GRID_AUTO_SELECT_LINES_FROM_LAST_TAB: &str = "grid.autoSelectLinesFromLastTab";
pub const GRID_CALC_SPACES_AND_PUNCTUATION_FOR_WRAPS: &str =
    "grid.calcSpacesAndPunctuationForWraps";
pub const GRID_CALC_SPACES_AND_PUNCTUATION_FOR_CPS: &str = "grid.calcSpacesAndPunctuationForCps";
pub const COLOUR_PICKER_RECENT_COLOURS: &str = "colourPicker.recentColours";
pub const COLOUR_PICKER_SWITCH_CLICKS: &str = "colourPicker.switchClicks";
pub const CONVERT_ASS_TAGS_TO_INSERT_IN_LINE: &str = "convert.assTagsToInsertInLine";
pub const CONVERT_FPS: &str = "convert.fps";
pub const CONVERT_FPS_FROM_VIDEO: &str = "convert.fpsFromVideo";
pub const CONVERT_NEW_END_TIMES: &str = "convert.newEndTimes";
pub const CONVERT_RESOLUTION_WIDTH: &str = "convert.resolutionWidth";
pub const CONVERT_RESOLUTION_HEIGHT: &str = "convert.resolutionHeight";
pub const CONVERT_SHOW_SETTINGS: &str = "convert.showSettings";
pub const CONVERT_STYLE: &str = "convert.style";
pub const CONVERT_STYLE_CATALOG: &str = "convert.styleCatalog";
pub const NEW_STYLE_CATALOG: &str = "new.styleCatalog";
pub const CONVERT_TIME_PER_CHARACTER: &str = "convert.timePerCharacter";
pub const GRID_COPY_COLUMNS: &str = "grid.copyColumns";
pub const EDITOR_DICTIONARY_LANGUAGE: &str = "editor.dictionaryLanguage";
pub const VIDEO_DISABLE_LIVE_EDITING: &str = "video.disableLiveEditing";
pub const VIDEO_DONT_ASK_FOR_BAD_RESOLUTION: &str = "video.dontAskForBadResolution";
pub const EDITOR_SUGGESTIONS_ON_DOUBLE_CLICK: &str = "editor.suggestionsOnDoubleClick";
pub const EDITOR_TIMES_TO_FRAMES_SWITCH: &str = "editor.timesToFramesSwitch";
pub const FIND_IN_SUBS_RECENT_FILTERS: &str = "findInSubs.recentFilters";
pub const FIND_IN_SUBS_RECENT_PATHS: &str = "findInSubs.recentPaths";
pub const FIND_STYLES: &str = "find.styles";
pub const FIND_RECENT_FINDS: &str = "find.recentFinds";
pub const FIND_OPTIONS: &str = "find.options";
pub const FONT_COLLECTOR_ACTION: &str = "fontCollector.action";
pub const FONT_COLLECTOR_DIRECTORY: &str = "fontCollector.directory";
pub const FONT_COLLECTOR_FROM_MKV: &str = "fontCollector.fromMkv";
pub const FONT_COLLECTOR_USE_SUBS_DIRECTORY: &str = "fontCollector.useSubsDirectory";
pub const FONTS_EXTERNAL_DIRECTORY: &str = "fonts.externalDirectory";
pub const VIDEO_FFMS2_SEEKING: &str = "video.ffms2Seeking";
pub const GRID_CHANGE_ACTIVE_ON_SELECTION: &str = "grid.changeActiveOnSelection";
pub const GRID_FONT: &str = "grid.font";
pub const GRID_FONT_SIZE: &str = "grid.fontSize";
pub const GRID_ADD_TO_FILTER: &str = "grid.addToFilter";
pub const GRID_FILTER_AFTER_LOAD: &str = "grid.filterAfterLoad";
pub const GRID_FILTER_BY: &str = "grid.filterBy";
pub const GRID_FILTER_INVERTED: &str = "grid.filterInverted";
pub const GRID_FILTER_STYLES: &str = "grid.filterStyles";
pub const GRID_HIDE_COLUMNS: &str = "grid.hideColumns";
pub const GRID_TAGS_MODE: &str = "grid.tagsMode";
pub const GRID_IGNORE_FILTERING: &str = "grid.ignoreFiltering";
pub const GRID_LOAD_SORTED_SUBS: &str = "grid.loadSortedSubs";
pub const EDITOR_SAVE_AFTER_CHARACTER_COUNT: &str = "editor.saveAfterCharacterCount";
pub const GRID_TAGS_SWAP_CHARACTER: &str = "grid.tagsSwapCharacter";
pub const GRID_INSERT_END_OFFSET: &str = "grid.insertEndOffset";
pub const GRID_INSERT_START_OFFSET: &str = "grid.insertStartOffset";
pub const GRID_DUPLICATION_DONT_CHANGE_SELECTION: &str = "grid.duplicationDontChangeSelection";
pub const GRID_DONT_CENTER_ACTIVE_LINE: &str = "grid.dontCenterActiveLine";
pub const RECENT_KEYFRAMES: &str = "recent.keyframes";
pub const SESSION_RESTORE: &str = "session.restore";
pub const SHIFT_TIMES_BY_TIME: &str = "shiftTimes.byTime";
pub const SHIFT_TIMES_CHANGE_VALUES_WITH_TAB: &str = "shiftTimes.changeValuesWithTab";
pub const SHIFT_TIMES_CORRECT_END_TIMES: &str = "shiftTimes.correctEndTimes";
pub const SHIFT_TIMES_MOVE_FORWARD: &str = "shiftTimes.moveForward";
pub const SHIFT_TIMES_DISPLAY_FRAMES: &str = "shiftTimes.displayFrames";
pub const WORKSPACE_SHIFT_TIMES_ON: &str = "workspace.shiftTimesOn";
pub const SHIFT_TIMES_OPTIONS: &str = "shiftTimes.options";
pub const SHIFT_TIMES_WHICH_LINES: &str = "shiftTimes.whichLines";
pub const SHIFT_TIMES_WHICH_TIMES: &str = "shiftTimes.whichTimes";
pub const SHIFT_TIMES_STYLES: &str = "shiftTimes.styles";
pub const SHIFT_TIMES_TIME: &str = "shiftTimes.time";
pub const VIDEO_MOVE_TO_ACTIVE_LINE: &str = "video.moveToActiveLine";
pub const EDITOR_DONT_GO_TO_NEXT_LINE_ON_TIMES_EDIT: &str = "editor.dontGoToNextLineOnTimesEdit";
pub const SUBTITLES_OPEN_IN_NEW_TAB: &str = "subtitles.openInNewTab";
pub const VIDEO_OPEN_AT_ACTIVE_LINE: &str = "video.openAtActiveLine";
pub const GRID_PASTE_COLUMNS: &str = "grid.pasteColumns";
pub const VIDEO_PLAY_AFTER_SELECTION: &str = "video.playAfterSelection";
pub const POSTPROCESSOR_ON: &str = "postprocessor.on";
pub const POSTPROCESSOR_KEYFRAME_BEFORE_START: &str = "postprocessor.keyframeBeforeStart";
pub const POSTPROCESSOR_KEYFRAME_AFTER_START: &str = "postprocessor.keyframeAfterStart";
pub const POSTPROCESSOR_KEYFRAME_BEFORE_END: &str = "postprocessor.keyframeBeforeEnd";
pub const POSTPROCESSOR_KEYFRAME_AFTER_END: &str = "postprocessor.keyframeAfterEnd";
pub const POSTPROCESSOR_LEAD_IN: &str = "postprocessor.leadIn";
pub const POSTPROCESSOR_LEAD_OUT: &str = "postprocessor.leadOut";
pub const POSTPROCESSOR_THRESHOLD_START: &str = "postprocessor.thresholdStart";
pub const POSTPROCESSOR_THRESHOLD_END: &str = "postprocessor.thresholdEnd";
pub const POSTPROCESSOR_MAX_OVERLAP: &str = "postprocessor.maxOverlap";
pub const STYLES_PREVIEW_TEXT: &str = "styles.previewText";
pub const PROGRAM_FONT: &str = "program.font";
pub const PROGRAM_FONT_SIZE: &str = "program.fontSize";
pub const PROGRAM_LANGUAGE: &str = "program.language";
pub const PROGRAM_THEME: &str = "program.theme";
pub const FIND_RECENT_REPLACEMENTS: &str = "find.recentReplacements";
pub const SELECT_LINES_RECENT_SELECTIONS: &str = "selectLines.recentSelections";
pub const SELECT_LINES_OPTIONS: &str = "selectLines.options";
pub const GRID_SET_VISIBLE_LINE_AFTER_FULL_SCREEN: &str = "grid.setVisibleLineAfterFullScreen";
pub const SHIFT_TIMES_PROFILES: &str = "shiftTimes.profiles";
pub const EDITOR_SPELLCHECKER: &str = "editor.spellchecker";
pub const STYLES_EDIT_FILTER_TEXT: &str = "styles.editFilterText";
pub const STYLES_EDIT_FILTER_TEXT_ON: &str = "styles.editFilterTextOn";
pub const WORKSPACE_STYLE_MANAGER_POSITION: &str = "workspace.styleManagerPosition";
pub const WORKSPACE_STYLE_MANAGER_DETACH_EDIT_WINDOW: &str =
    "workspace.styleManagerDetachEditWindow";
pub const SUBTITLES_SAVE_WITH_VIDEO_NAME: &str = "subtitles.saveWithVideoName";
pub const COMPARISON_TYPE: &str = "comparison.type";
pub const COMPARISON_STYLES: &str = "comparison.styles";
pub const RECENT_SUBTITLES: &str = "recent.subtitles";
pub const PROGRAM_TAB_TEXT_MAX_CHARS: &str = "program.tabTextMaxChars";
pub const TEXT_EDITOR_FONT_SIZE: &str = "textEditor.fontSize";
pub const TEXT_EDITOR_HIDE_STATUS_BAR: &str = "textEditor.hideStatusBar";
pub const TEXT_EDITOR_CHANGE_QUOTES: &str = "textEditor.changeQuotes";
pub const TEXT_EDITOR_TAG_LIST_OPTIONS: &str = "textEditor.tagListOptions";
pub const EDITOR_ALLOW_NUMPAD_HOTKEYS: &str = "editor.allowNumpadHotkeys";
pub const TRANSLATION_SHOW_ORIGINAL: &str = "translation.showOriginal";
pub const TRANSLATION_HIDE_ORIGINAL_ON_VIDEO: &str = "translation.hideOriginalOnVideo";
pub const TOOLBAR_ACTIONS: &str = "toolbar.actions";
pub const TOOLBAR_ALIGNMENT: &str = "toolbar.alignment";
pub const UPDATER_AUTO_CHECK: &str = "updater.autoCheck";
pub const UPDATER_CHECK_FOR_STABLE: &str = "updater.checkForStable";
pub const UPDATER_NEXT_CHECK: &str = "updater.nextCheck";
pub const VIDEO_FULL_SCREEN_ON_START: &str = "video.fullScreenOnStart";
pub const VIDEO_GPU_CONVERSION: &str = "video.gpuConversion";
pub const VIDEO_HARDWARE_DECODING: &str = "video.hardwareDecoding";
pub const VIDEO_INDEX: &str = "video.index";
pub const VIDEO_PAUSE_ON_CLICK: &str = "video.pauseOnClick";
pub const VIDEO_PROGRESS_BAR: &str = "video.progressBar";
pub const RECENT_VIDEO: &str = "recent.video";
pub const VIDEO_VOLUME: &str = "video.volume";
pub const WORKSPACE_VIDEO_WINDOW_SIZE: &str = "workspace.videoWindowSize";
pub const VIDEO_VISUAL_WARNINGS_OFF: &str = "video.visualWarningsOff";
pub const VIDEO_ZOOM_PERCENT: &str = "video.zoomPercent";
pub const VIDEO_SUBTITLE_PROVIDER: &str = "video.subtitleProvider";
pub const WORKSPACE_WINDOW_MAXIMIZED: &str = "workspace.windowMaximized";
pub const WORKSPACE_WINDOW_POSITION: &str = "workspace.windowPosition";
pub const WORKSPACE_WINDOW_SIZE: &str = "workspace.windowSize";
pub const WORKSPACE_MONITOR_POSITION: &str = "workspace.monitorPosition";
pub const WORKSPACE_MONITOR_SIZE: &str = "workspace.monitorSize";
pub const PROGRAM_DONT_SHOW_CRASH_INFO: &str = "program.dontShowCrashInfo";
pub const SCRIPT_PROPERTIES_LINK_RESOLUTIONS: &str = "scriptProperties.linkResolutions";
pub const EDITOR_TAG_BUTTONS: &str = "editor.tagButtons";
pub const EDITOR_TAG_BUTTON1: &str = "editor.tagButton1";
pub const EDITOR_TAG_BUTTON2: &str = "editor.tagButton2";
pub const EDITOR_TAG_BUTTON3: &str = "editor.tagButton3";
pub const EDITOR_TAG_BUTTON4: &str = "editor.tagButton4";
pub const EDITOR_TAG_BUTTON5: &str = "editor.tagButton5";
pub const EDITOR_TAG_BUTTON6: &str = "editor.tagButton6";
pub const EDITOR_TAG_BUTTON7: &str = "editor.tagButton7";
pub const EDITOR_TAG_BUTTON8: &str = "editor.tagButton8";
pub const EDITOR_TAG_BUTTON9: &str = "editor.tagButton9";
pub const EDITOR_TAG_BUTTON10: &str = "editor.tagButton10";
pub const EDITOR_TAG_BUTTON11: &str = "editor.tagButton11";
pub const EDITOR_TAG_BUTTON12: &str = "editor.tagButton12";
pub const EDITOR_TAG_BUTTON13: &str = "editor.tagButton13";
pub const EDITOR_TAG_BUTTON14: &str = "editor.tagButton14";
pub const EDITOR_TAG_BUTTON15: &str = "editor.tagButton15";
pub const EDITOR_TAG_BUTTON16: &str = "editor.tagButton16";
pub const EDITOR_TAG_BUTTON17: &str = "editor.tagButton17";
pub const EDITOR_TAG_BUTTON18: &str = "editor.tagButton18";
pub const EDITOR_TAG_BUTTON19: &str = "editor.tagButton19";
pub const EDITOR_TAG_BUTTON20: &str = "editor.tagButton20";
pub const EDITOR_TAG_BUTTON_SLOTS: [&str; 20] = [
    EDITOR_TAG_BUTTON1,
    EDITOR_TAG_BUTTON2,
    EDITOR_TAG_BUTTON3,
    EDITOR_TAG_BUTTON4,
    EDITOR_TAG_BUTTON5,
    EDITOR_TAG_BUTTON6,
    EDITOR_TAG_BUTTON7,
    EDITOR_TAG_BUTTON8,
    EDITOR_TAG_BUTTON9,
    EDITOR_TAG_BUTTON10,
    EDITOR_TAG_BUTTON11,
    EDITOR_TAG_BUTTON12,
    EDITOR_TAG_BUTTON13,
    EDITOR_TAG_BUTTON14,
    EDITOR_TAG_BUTTON15,
    EDITOR_TAG_BUTTON16,
    EDITOR_TAG_BUTTON17,
    EDITOR_TAG_BUTTON18,
    EDITOR_TAG_BUTTON19,
    EDITOR_TAG_BUTTON20,
];
pub const SHORTCUTS_AUTOMATION_MACROS: &str = "shortcuts.automationMacros";
pub const SHORTCUTS_HOTKEYS: &str = "shortcuts.hotkeys";
pub const SHORTCUTS_AUDIO_HOTKEYS: &str = "shortcuts.audioHotkeys";
pub const APPEARANCE_THEME: &str = "appearance.theme";
pub const APPEARANCE_FOLLOW_SYSTEM: &str = "appearance.followSystem";
pub const APPEARANCE_LIGHT_THEME: &str = "appearance.lightTheme";
pub const APPEARANCE_DARK_THEME: &str = "appearance.darkTheme";
pub const APPEARANCE_HIGH_CONTRAST_LIGHT_THEME: &str = "appearance.highContrastLightTheme";
pub const APPEARANCE_HIGH_CONTRAST_DARK_THEME: &str = "appearance.highContrastDarkTheme";
pub const APPEARANCE_ICON_THEME: &str = "appearance.iconTheme";
pub const APPEARANCE_ACCENTS: &str = "appearance.accents";
pub const APPEARANCE_COLOURS: &str = "appearance.colours";
pub const APPEARANCE_TITLE_BAR: &str = "appearance.titleBar";
pub const APPEARANCE_AI_SIDE_BAR: &str = "appearance.aiSideBar";
pub const WORKSPACE_DIALOG_GEOMETRY: &str = "workspace.dialogGeometry";
pub const WORKSPACE_PICKER_FOLDERS: &str = "workspace.pickerFolders";
pub const STATUS_BAR_HIDDEN_ITEMS: &str = "statusBar.hiddenItems";
pub const WORKSPACE_SAVE_TIERS: &str = "workspace.saveTiers";
pub const WORKSPACE_SETTINGS_PAGE: &str = "workspace.settingsPage";
pub const WORKSPACE_GETTING_STARTED: &str = "workspace.gettingStarted";
pub const WORKSPACE_SIDE_BARS: &str = "workspace.sideBars";
pub const HOME_RECENT_TAB: &str = "home.recentTab";
pub const HOME_WHATS_NEW_CLOSED: &str = "home.whatsNewClosed";
pub const HOME_AI_CARD_CLOSED: &str = "home.aiCardClosed";
pub const NOTICES_TOASTS: &str = "notices.toasts";
pub const NOTICES_HIDDEN_QUESTIONS: &str = "notices.hiddenQuestions";
pub const STYLES_LAST_CATALOG: &str = "styles.lastCatalog";
pub const AUDIO_OUTPUT_HOST_API: &str = "audio.outputHostApi";
pub const AUDIO_OUTPUT_DEVICE: &str = "audio.outputDevice";
pub const AUDIO_OUTPUT_DEVICE_NAME: &str = "audio.outputDeviceName";
pub const AUDIO_SYNC_VIDEO: &str = "audio.syncVideo";
pub const AUDIO_PLAY_MONO: &str = "audio.playMono";
pub const AUDIO_DEFAULT_DURATION: &str = "audio.defaultDuration";
pub const AUDIO_TIMING_KEYS_EVERYWHERE: &str = "audio.timingKeysEverywhere";
pub const AUDIO_PLAY_AROUND: &str = "audio.playAround";
pub const AUDIO_PANEL_CONTROLS: &str = "audio.panelControls";
pub const EXPLORER_EXCLUDE: &str = "explorer.exclude";
pub const EXPLORER_ALL_FILES: &str = "explorer.allFiles";
pub const EXPLORER_GROUP_BY_NAME: &str = "explorer.groupByName";
pub const AUDIO_KARAOKE_DOUBLE_CONSONANT_APART: &str = "audio.karaokeDoubleConsonantApart";
pub const AUDIO_KARAOKE_THAI_CLUSTERS: &str = "audio.karaokeThaiClusters";
pub const AUDIO_KARAOKE_KF_THRESHOLD: &str = "audio.karaokeKfThreshold";
pub const AUDIO_SPEED_PERCENT: &str = "audio.speedPercent";
pub const AUDIO_TAP_HOLD: &str = "audio.tapHold";
pub const AUDIO_TAP_LATENCY: &str = "audio.tapLatency";
pub const AUDIO_ONSET_SNAP: &str = "audio.onsetSnap";
pub const AUDIO_KANJI_TIMER_SUGGEST: &str = "audio.kanjiTimerSuggest";
pub const EDITOR_SOFT_LINE_BREAK: &str = "editor.softLineBreak";
pub const EDITOR_SHOW_AS_IT_WAS: &str = "editor.showAsItWas";
pub const GRID_SPLIT_FRAMES_BAKE_ANIMATIONS: &str = "grid.splitFramesBakeAnimations";
pub const GRID_SPLIT_KARAOKE_KEEP_LAYOUT: &str = "grid.splitKaraokeKeepLayout";
pub const GRID_ALIGN_TO_VIDEO_FRAME: &str = "grid.alignToVideoFrame";
pub const GRID_COPY_COLUMN_TAGS: &str = "grid.copyColumnTags";
pub const GRID_PASTE_COLUMN_TAGS: &str = "grid.pasteColumnTags";
pub const GRID_COLUMN_TAG_NAMES: &str = "grid.columnTagNames";
pub const EDITING_CYCLE_VALUES_BLUR: &str = "editing.cycleValues.blur";
pub const EDITING_CYCLE_VALUES_BORD: &str = "editing.cycleValues.bord";
pub const EDITING_CYCLE_VALUES_SHAD: &str = "editing.cycleValues.shad";
pub const EDITING_CYCLE_VALUES_ALPHA: &str = "editing.cycleValues.alpha";
pub const EDITING_CYCLE_VALUES_AN: &str = "editing.cycleValues.an";
pub const EDITING_CYCLE_VALUES_FSP: &str = "editing.cycleValues.fsp";
pub const PRIVACY_USAGE_DATA: &str = "privacy.usageData";
pub const PRIVACY_USAGE_DATA_ID: &str = "privacy.usageDataId";
pub const PRIVACY_ALWAYS_SEND_CRASH_REPORTS: &str = "privacy.alwaysSendCrashReports";
pub const PRIVACY_DISCORD_PRESENCE: &str = "privacy.discordPresence";
pub const PRIVACY_DISCORD_FILE_NAME: &str = "privacy.discordFileName";
pub const PRIVACY_DISCORD_MODE: &str = "privacy.discordMode";
pub const PRIVACY_DISCORD_MODE_ICON: &str = "privacy.discordModeIcon";
pub const PRIVACY_DISCORD_PROJECT_NAME: &str = "privacy.discordProjectName";
pub const PRIVACY_DISCORD_ACTIVITIES: &str = "privacy.discordActivities";
pub const PRIVACY_DISCORD_TEXT: &str = "privacy.discordText";
pub const PRIVACY_DISCORD_DETAILS: &str = "privacy.discordDetails";
pub const PRIVACY_DISCORD_STATE: &str = "privacy.discordState";
pub const PRIVACY_DISCORD_PLUGIN: &str = "privacy.discordPlugin";
pub const PRIVACY_DISCORD_TIME: &str = "privacy.discordTime";
pub const PRIVACY_DISCORD_IDLE: &str = "privacy.discordIdle";
pub const PRIVACY_DISCORD_IDLE_MINUTES: &str = "privacy.discordIdleMinutes";
pub const PRIVACY_DISCORD_IDLE_BACKGROUND: &str = "privacy.discordIdleBackground";
pub const PRIVACY_DISCORD_GET_BUTTON: &str = "privacy.discordGetButton";
pub const PRIVACY_DISCORD_LINK: &str = "privacy.discordLink";
pub const PRIVACY_DISCORD_LINK_LABEL: &str = "privacy.discordLinkLabel";
pub const PRIVACY_DISCORD_LINK_URL: &str = "privacy.discordLinkUrl";
pub const PRIVACY_DISCORD_PROJECT: &str = "privacy.discordProject";
pub const PRIVACY_DISCORD_SHOW: &str = "privacy.discordShow";
pub const STAR_PROMPT_DAYS: &str = "starPrompt.days";
pub const STAR_PROMPT_LAST_DAY: &str = "starPrompt.lastDay";
pub const STAR_PROMPT_EDITING_SECONDS: &str = "starPrompt.editingSeconds";
pub const STAR_PROMPT_SHOWN: &str = "starPrompt.shown";
pub const STAR_PROMPT_SNOOZED_UNTIL: &str = "starPrompt.snoozedUntil";
pub const STAR_PROMPT_STARRED: &str = "starPrompt.starred";
pub const AUDIO_KANJI_TIMER_MULTI: &str = "audio.kanjiTimerMulti";
pub const AUDIO_KANJI_TIMER_FURIGANA: &str = "audio.kanjiTimerFurigana";
pub const VIDEO_PLAYBACK_PLAYER: &str = "video.playbackPlayer";
pub const VIDEO_ALIGN_TOLERANCE: &str = "video.alignTolerance";
pub const RECENT_SUBTITLES_OPENED: &str = "recent.subtitlesOpened";
pub const RECENT_PROJECTS: &str = "recent.projects";
pub const RECENT_PROJECTS_OPENED: &str = "recent.projectsOpened";
pub const RECENT_TIMECODES: &str = "recent.timecodes";
pub const UPDATER_AUTO_INSTALL: &str = "updater.autoInstall";
pub const PLUGINS_CHECK_UPDATES: &str = "plugins.checkUpdates";
pub const PLUGINS_AUTO_UPDATE: &str = "plugins.autoUpdate";
pub const UPDATER_SKIPPED_VERSION: &str = "updater.skippedVersion";
pub const SHIFT_TIMES_PRESETS: &str = "shiftTimes.presets";
pub const SHIFT_TIMES_PRESET: &str = "shiftTimes.preset";
pub const POSTPROCESSOR_PRESETS: &str = "postprocessor.presets";
pub const POSTPROCESSOR_PRESET: &str = "postprocessor.preset";
pub const POSTPROCESSOR_TIMING_PRESET: &str = "postprocessor.timingPreset";
pub const EXPORT_RECIPES: &str = "export.recipes";
pub const POSTPROCESSOR_WHICH_LINES: &str = "postprocessor.whichLines";
pub const POSTPROCESSOR_STYLES: &str = "postprocessor.styles";
pub const QC_NOTES_HIDE_DONE: &str = "qcNotes.hideDone";
pub const QC_NOTES_LAST_SECTION: &str = "qcNotes.lastSection";
pub const TRACKING_MOTION_OPTIONS: &str = "tracking.motionOptions";
pub const TRACKING_EXTEND_OPTIONS: &str = "tracking.extendOptions";
pub const TYPESETTING_LAYER_OPTIONS: &str = "typesetting.layerOptions";
pub const LYRICS_IMPORT_OPTIONS: &str = "lyrics.importOptions";
pub const TEXT_IMPORT_OPTIONS: &str = "textImport.options";
pub const TAGS_REMOVE_OPTIONS: &str = "tags.removeOptions";
pub const GRID_SPLIT_EVERY: &str = "grid.splitEvery";
pub const AUTOMATION_SCRIPT_RESOLUTION_FROM_VIDEO: &str = "automation.scriptResolutionFromVideo";
pub const AUTOMATION_RUN_LOG_TIMES: &str = "automation.runLogTimes";
pub const AUTOMATION_DISABLED_AUTOLOAD: &str = "automation.disabledAutoload";
pub const GRID_AUTO_HIDE_COLUMNS: &str = "grid.autoHideColumns";
pub const GRID_COLUMN_WIDTHS: &str = "grid.columnWidths";
pub const GRID_FOLD_GENERATED: &str = "grid.foldGenerated";
pub const GRID_MARK_CURRENT_FRAME: &str = "grid.markCurrentFrame";
/// 0 shows the minimap, 1 the plain scroll bar.
pub const GRID_SCROLL_BAR: &str = "grid.scrollBar";
pub const GRID_CPS_WARNING: &str = "grid.cpsWarning";
pub const GRID_CPS_ERROR: &str = "grid.cpsError";
pub const GRID_LINE_LENGTH: &str = "grid.lineLength";
pub const GRID_MAX_LINES: &str = "grid.maxLines";
pub const PROBLEMS_READING: &str = "problems.reading";
pub const WORKSPACE_KARAOKE_TURNED_ON: &str = "workspace.karaokeTurnedOn";
pub const EDITOR_HIDE_TAGS: &str = "editor.hideTags";
pub const VIDEO_FULLSCREEN_BAR: &str = "video.fullscreenBar";
pub const VIDEO_FULLSCREEN_BAR_POSITION: &str = "video.fullscreenBarPosition";
pub const VIDEO_FULLSCREEN_HIDE_POINTER: &str = "video.fullscreenHidePointer";
pub const VIDEO_FULLSCREEN_OVERLAYS: &str = "video.fullscreenOverlays";
pub const VIDEO_FULLSCREEN_OPENS_IN: &str = "video.fullscreenOpensIn";
pub const SUBTITLES_LAYOUT_IN_FILE: &str = "subtitles.layoutInFile";
pub const VIDEO_RENDER_COST: &str = "video.renderCost";
pub const VIDEO_ZOOM_MODEL: &str = "video.zoomModel";
pub const VIDEO_SCROLL_ACTION: &str = "video.scrollAction";
pub const VIDEO_CTRL_SCROLL_ACTION: &str = "video.ctrlScrollAction";
pub const VIDEO_SHIFT_SCROLL_ACTION: &str = "video.shiftScrollAction";
pub const VIDEO_FIT_PANEL_TO_VIDEO: &str = "video.fitPanelToVideo";
pub const VIDEO_PREVIEW_SUBTITLES_AT: &str = "video.previewSubtitlesAt";
pub const AUTOMATION_FILL_LAST_ANSWERS: &str = "automation.fillLastAnswers";
pub const AUTOMATION_DIALOG_ANSWERS: &str = "automation.dialogAnswers";
pub const AUTOMATION_DIALOG_PRESETS: &str = "automation.dialogPresets";
pub const NODE_EFFECTS_EXPORT_FORMAT: &str = "nodeEffects.exportFormat";
pub const GRAMMAR_LANGUAGE: &str = "grammar.language";
pub const TRUST_FOLDERS: &str = "trust.folders";
pub const TRUST_SCRIPTS: &str = "trust.scripts";
/// The Lua in `.hss` files the user let run here: the code's name, a space and the file.
pub const TRUST_HSS_LUA: &str = "trust.hssLua";
pub const AI_MCP_SERVER: &str = "ai.mcp.server";
pub const AI_MCP_HTTP: &str = "ai.mcp.http";
pub const AI_MCP_SKILLS: &str = "ai.mcp.skills";
pub const AI_MCP_SERVERS: &str = "ai.mcp.servers";
pub const AI_MCP_PLUGIN_SERVERS: &str = "ai.mcp.pluginServers";
pub const AI_EXCLUDE: &str = "ai.exclude";
pub const AI_OFF: &str = "ai.off";
pub const AI_AUTO_UPDATE: &str = "ai.autoUpdate";
pub const AI_PROMPT_CACHING: &str = "ai.promptCaching";
pub const AI_WEB_SEARCH: &str = "ai.webSearch";
pub const AI_SEARCH_SERVICE: &str = "ai.searchService";
pub const AI_AGENT_MODE: &str = "ai.agent.mode";
pub const AI_AGENT_THREAD_CAP_CENTS: &str = "ai.agent.threadCapCents";
pub const AI_AGENT_DAILY_CAP_CENTS: &str = "ai.agent.dailyCapCents";
pub const AI_AGENT_COST_METER: &str = "ai.agent.costMeter";
pub const AI_AGENT_AUTO_COMPACT: &str = "ai.agent.autoCompact";
pub const AI_AGENT_FULL_ACCESS_WARNED: &str = "ai.agent.fullAccessWarned";
pub const AI_AGENT_MODELS: &str = "ai.agent.models";
pub const AI_MODELS_RECENT: &str = "ai.models.recent";
pub const AI_AGENTS_CUSTOM: &str = "ai.agents.custom";
pub const AI_INLINE_ACTIONS: &str = "ai.inline.actions";
pub const AI_INLINE_TRANSLATE_TO: &str = "ai.inline.translateTo";
pub const TRANSLATION_GLOSSARY: &str = "translation.glossary";
pub const TRANSLATION_TRANSLATOR: &str = "translation.translator";
pub const TRANSLATION_REVIEWER: &str = "translation.reviewer";
pub const TRANSLATION_SOURCE_LANGUAGE: &str = "translation.sourceLanguage";
pub const TRANSLATION_TARGET_LANGUAGE: &str = "translation.targetLanguage";
pub const AI_INLINE_CONTEXT_LINES: &str = "ai.inline.contextLines";
pub const AI_INLINE_RECENT_INSTRUCTIONS: &str = "ai.inline.recentInstructions";
pub const PLUGINS_NETWORK: &str = "plugins.network";
pub const GRAMMAR_GROUP_PROPER_NOUNS: &str = "grammar.group.properNouns";
pub const GRAMMAR_GROUP_INITIALISMS: &str = "grammar.group.initialisms";
pub const GRAMMAR_GROUP_CLOSED_COMPOUNDS: &str = "grammar.group.closedCompounds";
pub const GRAMMAR_GROUP_PHRASE_CORRECTIONS: &str = "grammar.group.phraseCorrections";
pub const GRAMMAR_GROUP_CAPITALIZATION_AND_CASE: &str = "grammar.group.capitalizationAndCase";
pub const GRAMMAR_GROUP_PUNCTUATION_AND_SPACING: &str = "grammar.group.punctuationAndSpacing";
pub const GRAMMAR_GROUP_NUMBERS_AND_UNITS: &str = "grammar.group.numbersAndUnits";
pub const GRAMMAR_GROUP_PRONOUNS_AND_POSSESSION: &str = "grammar.group.pronounsAndPossession";
pub const GRAMMAR_GROUP_COMPOUNDS_AND_HYPHENATION: &str = "grammar.group.compoundsAndHyphenation";
pub const GRAMMAR_GROUP_SPELLING_AND_ORTHOGRAPHY: &str = "grammar.group.spellingAndOrthography";
pub const GRAMMAR_GROUP_STYLE_AND_REDUNDANCY: &str = "grammar.group.styleAndRedundancy";
pub const GRAMMAR_GROUP_GRAMMAR_AND_AGREEMENT: &str = "grammar.group.grammarAndAgreement";
pub const GRAMMAR_GROUP_WORD_CHOICE_AND_USAGE: &str = "grammar.group.wordChoiceAndUsage";
pub const GRAMMAR_GROUP_REGIONALISMS_AND_DIALECT: &str = "grammar.group.regionalismsAndDialect";
pub const GRAMMAR_GROUP_MISCELLANEOUS: &str = "grammar.group.miscellaneous";
pub const EXPORT_CHOICES: &str = "export.choices";
pub const EXPORT_FORMAT: &str = "export.format";
pub const VIDEO_HANDLE_SIZE: &str = "video.handleSize";
pub const VIDEO_VECTOR_CLIP_SMOOTHING: &str = "video.vectorClipSmoothing";
pub const VIDEO_DRAWING_SMOOTHING: &str = "video.drawingSmoothing";
pub const VIDEO_MISSING_MATRIX: &str = "video.missingMatrix";
pub const VIDEO_MATRIX_MISMATCH: &str = "video.matrixMismatch";
pub const VIDEO_MISSING_LAYOUT_RES: &str = "video.missingLayoutRes";
pub const VIDEO_LAYOUT_RES_MISMATCH: &str = "video.layoutResMismatch";
pub const VIDEO_UNTAGGED_MATRIX_WARNING: &str = "video.untaggedMatrixWarning";
pub const VIDEO_HDR_WARNING: &str = "video.hdrWarning";
pub const AUTOSAVE_INTERVAL_SECONDS: &str = "autosave.intervalSeconds";
pub const AUTOSAVE_SAVED_COPIES: &str = "autosave.savedCopies";
pub const DOCUMENTS_ALSO_WRITE_ASS: &str = "documents.alsoWriteAss";
pub const WORKSPACE_FINISHED_ASS: &str = "workspace.finishedAss";
pub const WORKSPACE_TOLD_HSS_PLAYERS: &str = "workspace.toldHssPlayers";
pub const WORKSPACE_OFFERED_HSS: &str = "workspace.offeredHss";
pub const WORKSPACE_QUIET_SLOW_LINES: &str = "workspace.quietSlowLines";
pub const DOCUMENTS_NEW_FORMAT: &str = "documents.newFormat";
pub const DOCUMENTS_GENERATED_LINES: &str = "documents.generatedLines";
pub const SCM_GIT_PATH: &str = "scm.gitPath";
pub const SCM_FETCH_AUTOMATICALLY: &str = "scm.fetchAutomatically";
pub const SCM_NOTIFICATIONS: &str = "scm.notifications";
pub const SCM_ROW_MARKS: &str = "scm.rowMarks";
pub const SCM_LINE_HISTORY_HOVER: &str = "scm.lineHistoryHover";
pub const HOSTS_INSTANCES: &str = "hosts.instances";
pub const MUX_MKVTOOLNIX_FOLDER: &str = "mux.mkvToolNixFolder";
pub const MUX_JOBS_AT_ONCE: &str = "mux.jobsAtOnce";

pub const ALL_IDS: &[&str] = &[
    AUDIO_AUTO_COMMIT,
    AUDIO_AUTO_FOCUS,
    AUDIO_AUTO_SCROLL,
    AUDIO_CACHE_FILES_LIMIT,
    AUDIO_DELAY,
    AUDIO_DONT_PLAY_WHEN_LINE_CHANGES,
    AUDIO_DRAW_KEYFRAMES,
    AUDIO_DRAW_SECONDARY_LINES,
    AUDIO_DRAW_SELECTION_BACKGROUND,
    AUDIO_DRAW_TIME_CURSOR,
    AUDIO_DRAW_VIDEO_POSITION,
    AUDIO_GRAB_TIMES_ON_SELECT,
    AUDIO_HORIZONTAL_ZOOM,
    AUDIO_INACTIVE_LINES_DISPLAY_MODE,
    AUDIO_KARAOKE,
    AUDIO_KARAOKE_MOVE_ON_CLICK,
    AUDIO_KARAOKE_SPLIT_MODE,
    AUDIO_LEAD_IN_VALUE,
    AUDIO_LEAD_OUT_VALUE,
    AUDIO_LINE_BOUNDARIES_THICKNESS,
    AUDIO_LINK,
    AUDIO_LOCK_SCROLL_ON_CURSOR,
    AUDIO_MARK_PLAY_TIME,
    AUDIO_MERGE_EVERY_NWITH_SYLLABLE,
    AUDIO_NEXT_LINE_ON_COMMIT,
    AUDIO_RAM_CACHE,
    AUDIO_SNAP_TO_KEYFRAMES,
    AUDIO_SNAP_TO_OTHER_LINES,
    AUDIO_SPECTRUM_ON,
    AUDIO_SPECTRUM_CURVE,
    AUDIO_START_DRAG_SENSITIVITY,
    AUDIO_VERTICAL_ZOOM,
    AUDIO_VOLUME,
    AUDIO_WHEEL_DEFAULT_TO_ZOOM,
    VIDEO_ACCEPTED_AUDIO_STREAM,
    WORKSPACE_AUDIO_BOX_HEIGHT,
    SCRIPT_PROPERTIES_TITLE,
    SCRIPT_PROPERTIES_SCRIPT,
    SCRIPT_PROPERTIES_TRANSLATION,
    SCRIPT_PROPERTIES_EDITING,
    SCRIPT_PROPERTIES_TIMING,
    SCRIPT_PROPERTIES_UPDATE,
    SCRIPT_PROPERTIES_TITLE_ON,
    SCRIPT_PROPERTIES_SCRIPT_ON,
    SCRIPT_PROPERTIES_TRANSLATION_ON,
    SCRIPT_PROPERTIES_EDITING_ON,
    SCRIPT_PROPERTIES_TIMING_ON,
    SCRIPT_PROPERTIES_UPDATE_ON,
    SCRIPT_PROPERTIES_ASK_FOR_CHANGE,
    RECENT_AUDIO,
    RECENT_COMMANDS,
    AUTOMATION_LOADING_METHOD,
    AUTOMATION_OLD_SCRIPTS_COMPATIBILITY,
    AUTOMATION_LAST_SCRIPT,
    AUTOMATION_SCRIPT_EDITOR,
    AUTOMATION_TRACE_LEVEL,
    TRANSLATION_AUTO_MOVE_TAGS_FROM_ORIGINAL,
    AUTOSAVE_MAX_FILES,
    GRID_AUTO_SELECT_LINES_FROM_LAST_TAB,
    GRID_CALC_SPACES_AND_PUNCTUATION_FOR_WRAPS,
    GRID_CALC_SPACES_AND_PUNCTUATION_FOR_CPS,
    COLOUR_PICKER_RECENT_COLOURS,
    COLOUR_PICKER_SWITCH_CLICKS,
    CONVERT_ASS_TAGS_TO_INSERT_IN_LINE,
    CONVERT_FPS,
    CONVERT_FPS_FROM_VIDEO,
    CONVERT_NEW_END_TIMES,
    CONVERT_RESOLUTION_WIDTH,
    CONVERT_RESOLUTION_HEIGHT,
    CONVERT_SHOW_SETTINGS,
    CONVERT_STYLE,
    CONVERT_STYLE_CATALOG,
    NEW_STYLE_CATALOG,
    CONVERT_TIME_PER_CHARACTER,
    GRID_COPY_COLUMNS,
    EDITOR_DICTIONARY_LANGUAGE,
    VIDEO_DISABLE_LIVE_EDITING,
    VIDEO_DONT_ASK_FOR_BAD_RESOLUTION,
    EDITOR_SUGGESTIONS_ON_DOUBLE_CLICK,
    EDITOR_TIMES_TO_FRAMES_SWITCH,
    FIND_IN_SUBS_RECENT_FILTERS,
    FIND_IN_SUBS_RECENT_PATHS,
    FIND_STYLES,
    FIND_RECENT_FINDS,
    FIND_OPTIONS,
    FONT_COLLECTOR_ACTION,
    FONT_COLLECTOR_DIRECTORY,
    FONT_COLLECTOR_FROM_MKV,
    FONT_COLLECTOR_USE_SUBS_DIRECTORY,
    FONTS_EXTERNAL_DIRECTORY,
    VIDEO_FFMS2_SEEKING,
    GRID_CHANGE_ACTIVE_ON_SELECTION,
    GRID_FONT,
    GRID_FONT_SIZE,
    GRID_ADD_TO_FILTER,
    GRID_FILTER_AFTER_LOAD,
    GRID_FILTER_BY,
    GRID_FILTER_INVERTED,
    GRID_FILTER_STYLES,
    GRID_HIDE_COLUMNS,
    GRID_TAGS_MODE,
    GRID_IGNORE_FILTERING,
    GRID_LOAD_SORTED_SUBS,
    EDITOR_SAVE_AFTER_CHARACTER_COUNT,
    GRID_TAGS_SWAP_CHARACTER,
    GRID_INSERT_END_OFFSET,
    GRID_INSERT_START_OFFSET,
    GRID_DUPLICATION_DONT_CHANGE_SELECTION,
    GRID_DONT_CENTER_ACTIVE_LINE,
    RECENT_KEYFRAMES,
    SESSION_RESTORE,
    SHIFT_TIMES_BY_TIME,
    SHIFT_TIMES_CHANGE_VALUES_WITH_TAB,
    SHIFT_TIMES_CORRECT_END_TIMES,
    SHIFT_TIMES_MOVE_FORWARD,
    SHIFT_TIMES_DISPLAY_FRAMES,
    WORKSPACE_SHIFT_TIMES_ON,
    SHIFT_TIMES_OPTIONS,
    SHIFT_TIMES_WHICH_LINES,
    SHIFT_TIMES_WHICH_TIMES,
    SHIFT_TIMES_STYLES,
    SHIFT_TIMES_TIME,
    VIDEO_MOVE_TO_ACTIVE_LINE,
    EDITOR_DONT_GO_TO_NEXT_LINE_ON_TIMES_EDIT,
    SUBTITLES_OPEN_IN_NEW_TAB,
    VIDEO_OPEN_AT_ACTIVE_LINE,
    GRID_PASTE_COLUMNS,
    VIDEO_PLAY_AFTER_SELECTION,
    POSTPROCESSOR_ON,
    POSTPROCESSOR_KEYFRAME_BEFORE_START,
    POSTPROCESSOR_KEYFRAME_AFTER_START,
    POSTPROCESSOR_KEYFRAME_BEFORE_END,
    POSTPROCESSOR_KEYFRAME_AFTER_END,
    POSTPROCESSOR_LEAD_IN,
    POSTPROCESSOR_LEAD_OUT,
    POSTPROCESSOR_THRESHOLD_START,
    POSTPROCESSOR_THRESHOLD_END,
    POSTPROCESSOR_MAX_OVERLAP,
    STYLES_PREVIEW_TEXT,
    PROGRAM_FONT,
    PROGRAM_FONT_SIZE,
    PROGRAM_LANGUAGE,
    PROGRAM_THEME,
    FIND_RECENT_REPLACEMENTS,
    SELECT_LINES_RECENT_SELECTIONS,
    SELECT_LINES_OPTIONS,
    GRID_SET_VISIBLE_LINE_AFTER_FULL_SCREEN,
    SHIFT_TIMES_PROFILES,
    EDITOR_SPELLCHECKER,
    STYLES_EDIT_FILTER_TEXT,
    STYLES_EDIT_FILTER_TEXT_ON,
    WORKSPACE_STYLE_MANAGER_POSITION,
    WORKSPACE_STYLE_MANAGER_DETACH_EDIT_WINDOW,
    SUBTITLES_SAVE_WITH_VIDEO_NAME,
    COMPARISON_TYPE,
    COMPARISON_STYLES,
    RECENT_SUBTITLES,
    PROGRAM_TAB_TEXT_MAX_CHARS,
    TEXT_EDITOR_FONT_SIZE,
    TEXT_EDITOR_HIDE_STATUS_BAR,
    TEXT_EDITOR_CHANGE_QUOTES,
    TEXT_EDITOR_TAG_LIST_OPTIONS,
    EDITOR_ALLOW_NUMPAD_HOTKEYS,
    TRANSLATION_SHOW_ORIGINAL,
    TRANSLATION_HIDE_ORIGINAL_ON_VIDEO,
    TOOLBAR_ACTIONS,
    TOOLBAR_ALIGNMENT,
    UPDATER_AUTO_CHECK,
    UPDATER_CHECK_FOR_STABLE,
    UPDATER_NEXT_CHECK,
    VIDEO_FULL_SCREEN_ON_START,
    VIDEO_GPU_CONVERSION,
    VIDEO_HARDWARE_DECODING,
    VIDEO_INDEX,
    VIDEO_PAUSE_ON_CLICK,
    VIDEO_PROGRESS_BAR,
    RECENT_VIDEO,
    VIDEO_VOLUME,
    WORKSPACE_VIDEO_WINDOW_SIZE,
    VIDEO_VISUAL_WARNINGS_OFF,
    VIDEO_ZOOM_PERCENT,
    VIDEO_SUBTITLE_PROVIDER,
    WORKSPACE_WINDOW_MAXIMIZED,
    WORKSPACE_WINDOW_POSITION,
    WORKSPACE_WINDOW_SIZE,
    WORKSPACE_MONITOR_POSITION,
    WORKSPACE_MONITOR_SIZE,
    PROGRAM_DONT_SHOW_CRASH_INFO,
    SCRIPT_PROPERTIES_LINK_RESOLUTIONS,
    EDITOR_TAG_BUTTONS,
    EDITOR_TAG_BUTTON1,
    EDITOR_TAG_BUTTON2,
    EDITOR_TAG_BUTTON3,
    EDITOR_TAG_BUTTON4,
    EDITOR_TAG_BUTTON5,
    EDITOR_TAG_BUTTON6,
    EDITOR_TAG_BUTTON7,
    EDITOR_TAG_BUTTON8,
    EDITOR_TAG_BUTTON9,
    EDITOR_TAG_BUTTON10,
    EDITOR_TAG_BUTTON11,
    EDITOR_TAG_BUTTON12,
    EDITOR_TAG_BUTTON13,
    EDITOR_TAG_BUTTON14,
    EDITOR_TAG_BUTTON15,
    EDITOR_TAG_BUTTON16,
    EDITOR_TAG_BUTTON17,
    EDITOR_TAG_BUTTON18,
    EDITOR_TAG_BUTTON19,
    EDITOR_TAG_BUTTON20,
    SHORTCUTS_AUTOMATION_MACROS,
    SHORTCUTS_HOTKEYS,
    SHORTCUTS_AUDIO_HOTKEYS,
    APPEARANCE_THEME,
    APPEARANCE_FOLLOW_SYSTEM,
    APPEARANCE_LIGHT_THEME,
    APPEARANCE_DARK_THEME,
    APPEARANCE_HIGH_CONTRAST_LIGHT_THEME,
    APPEARANCE_HIGH_CONTRAST_DARK_THEME,
    APPEARANCE_ICON_THEME,
    APPEARANCE_ACCENTS,
    APPEARANCE_COLOURS,
    APPEARANCE_TITLE_BAR,
    APPEARANCE_AI_SIDE_BAR,
    WORKSPACE_DIALOG_GEOMETRY,
    WORKSPACE_PICKER_FOLDERS,
    STATUS_BAR_HIDDEN_ITEMS,
    WORKSPACE_SAVE_TIERS,
    WORKSPACE_SETTINGS_PAGE,
    WORKSPACE_GETTING_STARTED,
    WORKSPACE_SIDE_BARS,
    HOME_RECENT_TAB,
    HOME_WHATS_NEW_CLOSED,
    HOME_AI_CARD_CLOSED,
    NOTICES_TOASTS,
    NOTICES_HIDDEN_QUESTIONS,
    STYLES_LAST_CATALOG,
    AUDIO_OUTPUT_HOST_API,
    AUDIO_OUTPUT_DEVICE,
    AUDIO_OUTPUT_DEVICE_NAME,
    AUDIO_SYNC_VIDEO,
    AUDIO_PLAY_MONO,
    AUDIO_DEFAULT_DURATION,
    AUDIO_TIMING_KEYS_EVERYWHERE,
    AUDIO_PLAY_AROUND,
    AUDIO_PANEL_CONTROLS,
    EXPLORER_EXCLUDE,
    EXPLORER_ALL_FILES,
    EXPLORER_GROUP_BY_NAME,
    AUDIO_KARAOKE_DOUBLE_CONSONANT_APART,
    AUDIO_KARAOKE_THAI_CLUSTERS,
    AUDIO_KARAOKE_KF_THRESHOLD,
    AUDIO_SPEED_PERCENT,
    AUDIO_TAP_HOLD,
    AUDIO_TAP_LATENCY,
    AUDIO_ONSET_SNAP,
    AUDIO_KANJI_TIMER_SUGGEST,
    EDITOR_SOFT_LINE_BREAK,
    EDITOR_SHOW_AS_IT_WAS,
    GRID_SPLIT_FRAMES_BAKE_ANIMATIONS,
    GRID_SPLIT_KARAOKE_KEEP_LAYOUT,
    GRID_ALIGN_TO_VIDEO_FRAME,
    GRID_COPY_COLUMN_TAGS,
    GRID_PASTE_COLUMN_TAGS,
    GRID_COLUMN_TAG_NAMES,
    EDITING_CYCLE_VALUES_BLUR,
    EDITING_CYCLE_VALUES_BORD,
    EDITING_CYCLE_VALUES_SHAD,
    EDITING_CYCLE_VALUES_ALPHA,
    EDITING_CYCLE_VALUES_AN,
    EDITING_CYCLE_VALUES_FSP,
    PRIVACY_USAGE_DATA,
    PRIVACY_USAGE_DATA_ID,
    PRIVACY_ALWAYS_SEND_CRASH_REPORTS,
    PRIVACY_DISCORD_PRESENCE,
    PRIVACY_DISCORD_FILE_NAME,
    PRIVACY_DISCORD_MODE,
    PRIVACY_DISCORD_MODE_ICON,
    PRIVACY_DISCORD_PROJECT_NAME,
    PRIVACY_DISCORD_ACTIVITIES,
    PRIVACY_DISCORD_TEXT,
    PRIVACY_DISCORD_DETAILS,
    PRIVACY_DISCORD_STATE,
    PRIVACY_DISCORD_PLUGIN,
    PRIVACY_DISCORD_TIME,
    PRIVACY_DISCORD_IDLE,
    PRIVACY_DISCORD_IDLE_MINUTES,
    PRIVACY_DISCORD_IDLE_BACKGROUND,
    PRIVACY_DISCORD_GET_BUTTON,
    PRIVACY_DISCORD_LINK,
    PRIVACY_DISCORD_LINK_LABEL,
    PRIVACY_DISCORD_LINK_URL,
    PRIVACY_DISCORD_PROJECT,
    PRIVACY_DISCORD_SHOW,
    STAR_PROMPT_DAYS,
    STAR_PROMPT_LAST_DAY,
    STAR_PROMPT_EDITING_SECONDS,
    STAR_PROMPT_SHOWN,
    STAR_PROMPT_SNOOZED_UNTIL,
    STAR_PROMPT_STARRED,
    AUDIO_KANJI_TIMER_MULTI,
    AUDIO_KANJI_TIMER_FURIGANA,
    VIDEO_PLAYBACK_PLAYER,
    VIDEO_ALIGN_TOLERANCE,
    RECENT_SUBTITLES_OPENED,
    RECENT_PROJECTS,
    RECENT_PROJECTS_OPENED,
    RECENT_TIMECODES,
    UPDATER_AUTO_INSTALL,
    PLUGINS_CHECK_UPDATES,
    PLUGINS_AUTO_UPDATE,
    UPDATER_SKIPPED_VERSION,
    SHIFT_TIMES_PRESETS,
    SHIFT_TIMES_PRESET,
    POSTPROCESSOR_PRESETS,
    POSTPROCESSOR_PRESET,
    POSTPROCESSOR_TIMING_PRESET,
    EXPORT_RECIPES,
    POSTPROCESSOR_WHICH_LINES,
    POSTPROCESSOR_STYLES,
    QC_NOTES_HIDE_DONE,
    QC_NOTES_LAST_SECTION,
    TRACKING_MOTION_OPTIONS,
    TRACKING_EXTEND_OPTIONS,
    TYPESETTING_LAYER_OPTIONS,
    LYRICS_IMPORT_OPTIONS,
    TEXT_IMPORT_OPTIONS,
    TAGS_REMOVE_OPTIONS,
    GRID_SPLIT_EVERY,
    AUTOMATION_SCRIPT_RESOLUTION_FROM_VIDEO,
    AUTOMATION_RUN_LOG_TIMES,
    AUTOMATION_DISABLED_AUTOLOAD,
    GRID_AUTO_HIDE_COLUMNS,
    GRID_COLUMN_WIDTHS,
    GRID_FOLD_GENERATED,
    GRID_MARK_CURRENT_FRAME,
    GRID_SCROLL_BAR,
    GRID_CPS_WARNING,
    GRID_CPS_ERROR,
    GRID_LINE_LENGTH,
    GRID_MAX_LINES,
    PROBLEMS_READING,
    WORKSPACE_KARAOKE_TURNED_ON,
    EDITOR_HIDE_TAGS,
    VIDEO_FULLSCREEN_BAR,
    VIDEO_FULLSCREEN_BAR_POSITION,
    VIDEO_FULLSCREEN_HIDE_POINTER,
    VIDEO_FULLSCREEN_OVERLAYS,
    VIDEO_FULLSCREEN_OPENS_IN,
    SUBTITLES_LAYOUT_IN_FILE,
    VIDEO_RENDER_COST,
    VIDEO_ZOOM_MODEL,
    VIDEO_SCROLL_ACTION,
    VIDEO_CTRL_SCROLL_ACTION,
    VIDEO_SHIFT_SCROLL_ACTION,
    VIDEO_FIT_PANEL_TO_VIDEO,
    VIDEO_PREVIEW_SUBTITLES_AT,
    AUTOMATION_FILL_LAST_ANSWERS,
    AUTOMATION_DIALOG_ANSWERS,
    AUTOMATION_DIALOG_PRESETS,
    NODE_EFFECTS_EXPORT_FORMAT,
    GRAMMAR_LANGUAGE,
    TRUST_FOLDERS,
    TRUST_SCRIPTS,
    TRUST_HSS_LUA,
    AI_MCP_SERVER,
    AI_MCP_HTTP,
    AI_MCP_SKILLS,
    AI_MCP_SERVERS,
    AI_MCP_PLUGIN_SERVERS,
    AI_EXCLUDE,
    AI_OFF,
    AI_AUTO_UPDATE,
    AI_PROMPT_CACHING,
    AI_WEB_SEARCH,
    AI_SEARCH_SERVICE,
    AI_AGENT_MODE,
    AI_AGENT_THREAD_CAP_CENTS,
    AI_AGENT_DAILY_CAP_CENTS,
    AI_AGENT_COST_METER,
    AI_AGENT_AUTO_COMPACT,
    AI_AGENT_FULL_ACCESS_WARNED,
    AI_AGENT_MODELS,
    AI_MODELS_RECENT,
    AI_AGENTS_CUSTOM,
    AI_INLINE_ACTIONS,
    AI_INLINE_TRANSLATE_TO,
    TRANSLATION_GLOSSARY,
    TRANSLATION_TRANSLATOR,
    TRANSLATION_REVIEWER,
    TRANSLATION_SOURCE_LANGUAGE,
    TRANSLATION_TARGET_LANGUAGE,
    AI_INLINE_CONTEXT_LINES,
    AI_INLINE_RECENT_INSTRUCTIONS,
    PLUGINS_NETWORK,
    GRAMMAR_GROUP_PROPER_NOUNS,
    GRAMMAR_GROUP_INITIALISMS,
    GRAMMAR_GROUP_CLOSED_COMPOUNDS,
    GRAMMAR_GROUP_PHRASE_CORRECTIONS,
    GRAMMAR_GROUP_CAPITALIZATION_AND_CASE,
    GRAMMAR_GROUP_PUNCTUATION_AND_SPACING,
    GRAMMAR_GROUP_NUMBERS_AND_UNITS,
    GRAMMAR_GROUP_PRONOUNS_AND_POSSESSION,
    GRAMMAR_GROUP_COMPOUNDS_AND_HYPHENATION,
    GRAMMAR_GROUP_SPELLING_AND_ORTHOGRAPHY,
    GRAMMAR_GROUP_STYLE_AND_REDUNDANCY,
    GRAMMAR_GROUP_GRAMMAR_AND_AGREEMENT,
    GRAMMAR_GROUP_WORD_CHOICE_AND_USAGE,
    GRAMMAR_GROUP_REGIONALISMS_AND_DIALECT,
    GRAMMAR_GROUP_MISCELLANEOUS,
    EXPORT_CHOICES,
    EXPORT_FORMAT,
    VIDEO_HANDLE_SIZE,
    VIDEO_VECTOR_CLIP_SMOOTHING,
    VIDEO_DRAWING_SMOOTHING,
    VIDEO_MISSING_MATRIX,
    VIDEO_MATRIX_MISMATCH,
    VIDEO_MISSING_LAYOUT_RES,
    VIDEO_LAYOUT_RES_MISMATCH,
    VIDEO_UNTAGGED_MATRIX_WARNING,
    VIDEO_HDR_WARNING,
    AUTOSAVE_INTERVAL_SECONDS,
    AUTOSAVE_SAVED_COPIES,
    DOCUMENTS_NEW_FORMAT,
    DOCUMENTS_ALSO_WRITE_ASS,
    DOCUMENTS_GENERATED_LINES,
    WORKSPACE_FINISHED_ASS,
    WORKSPACE_TOLD_HSS_PLAYERS,
    WORKSPACE_OFFERED_HSS,
    WORKSPACE_QUIET_SLOW_LINES,
    SCM_GIT_PATH,
    SCM_FETCH_AUTOMATICALLY,
    SCM_NOTIFICATIONS,
    SCM_ROW_MARKS,
    SCM_LINE_HISTORY_HOVER,
    HOSTS_INSTANCES,
    MUX_MKVTOOLNIX_FOLDER,
    MUX_JOBS_AT_ONCE,
];
