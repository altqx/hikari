use crate::command_needs::Need;
use crate::menu_bar::{MenuBarModel, MenuItem, TopMenu};

/// Default HikariSub menu bar matching `qt-final`'s menu tree and Fluent message IDs.
pub fn default_menu_bar() -> MenuBarModel {
    MenuBarModel::new(vec![
        TopMenu::new(
            "file",
            "main-window-file",
            vec![
                MenuItem::command("GLOBAL_OPEN_SUBS", "main-window-open-subtitles"),
                MenuItem::command("GLOBAL_OPEN_VIDEO", "main-window-open-video-35879ba2"),
                MenuItem::command("GLOBAL_OPEN_FOLDER", "main-window-open-folder"),
                MenuItem::command("source_control.clone", "source-control-clone-repository"),
                MenuItem::command("GLOBAL_QUICK_OPEN", "hotkeys-quick-open"),
                MenuItem::submenu(
                    "file-recently-opened-subtitles",
                    "main-window-recently-opened-subtitles",
                    vec![MenuItem::label_only("main-window-none")],
                ),
                MenuItem::command(
                    "GLOBAL_REOPEN_WITH_ENCODING",
                    "main-window-reopen-with-encoding",
                ),
                MenuItem::Separator,
                MenuItem::command(
                    "GRID_SUBS_FROM_MKV",
                    "main-window-import-subtitles-from-mkv",
                ),
                MenuItem::command("GLOBAL_IMPORT_LYRICS", "main-window-import-lyrics"),
                MenuItem::command("GLOBAL_IMPORT_TEXT", "main-window-import-text"),
                MenuItem::Separator,
                MenuItem::command("GLOBAL_SAVE_SUBS", "main-window-save-ceff2e18"),
                MenuItem::command("GLOBAL_SAVE_SUBS_AS", "main-window-save-as"),
                MenuItem::command("GLOBAL_SAVE_ALL_SUBS", "main-window-save-a-ll"),
                MenuItem::command("GLOBAL_SAVE_TRANSLATION", "main-window-save-translation"),
                MenuItem::command("GLOBAL_EXPORT_SUBS_AS", "main-window-export-as"),
                MenuItem::command("GLOBAL_CONVERT_TO_HSS", "main-window-convert-to-hss"),
                MenuItem::command("GLOBAL_MUX_TO_MKV", "main-window-mux-to-mkv"),
                MenuItem::command(
                    "GLOBAL_SAVE_WITH_VIDEO_NAME",
                    "main-window-name-new-files-after-the",
                ),
                MenuItem::Separator,
                MenuItem::command("GLOBAL_OPEN_AUTO_SAVE", "main-window-open-autosave"),
                MenuItem::command(
                    "GLOBAL_DELETE_TEMPORARY_FILES",
                    "main-window-delete-old-autosaves",
                ),
                MenuItem::submenu(
                    "file-last-session",
                    "main-window-last-session",
                    vec![
                        MenuItem::command(
                            "GLOBAL_LOAD_LAST_SESSION",
                            "main-window-load-last-session",
                        ),
                        MenuItem::command(
                            "GLOBAL_LOAD_EXTERNAL_SESSION",
                            "main-window-load-session-from-file-fc722e0b",
                        ),
                        MenuItem::command(
                            "GLOBAL_SAVE_EXTERNAL_SESSION",
                            "main-window-save-session-to-file",
                        ),
                        MenuItem::Separator,
                        MenuItem::heading("main-window-at-startup"),
                        MenuItem::command("session.restore.0", "main-window-don-t-load-the-last"),
                        MenuItem::command("session.restore.1", "main-window-ask"),
                        MenuItem::command("session.restore.2", "main-window-load-the-last-session"),
                    ],
                ),
                MenuItem::Separator,
                MenuItem::command(
                    "GLOBAL_REMOVE_SUBS",
                    "main-window-remove-subtitles-from-the-editor",
                ),
                MenuItem::command("GLOBAL_CLOSE_PAGE", "main-window-close-tab"),
                MenuItem::command("GLOBAL_REOPEN_CLOSED_TAB", "main-window-reopen-closed-tab"),
                MenuItem::command("GLOBAL_CLOSE_PROJECT", "main-window-close-pro-ject"),
                MenuItem::Separator,
                MenuItem::command("GLOBAL_SETTINGS", "main-window-setti-ngs"),
                MenuItem::Separator,
                MenuItem::command("GLOBAL_CLOSE_WINDOW", "main-window-close-window"),
                MenuItem::command("GLOBAL_QUIT", "main-window-e-xit"),
            ],
        ),
        TopMenu::new(
            "edit",
            "main-window-edit",
            vec![
                MenuItem::command("GLOBAL_UNDO", "main-window-undo"),
                MenuItem::command("GLOBAL_REDO", "main-window-redo"),
                MenuItem::command("GLOBAL_UNDO_TO_LAST_SAVE", "main-window-undo-to-last-save"),
                MenuItem::command("GLOBAL_HISTORY", "main-window-history-9809277b"),
                MenuItem::Separator,
                MenuItem::command("EDIT_SET_UP_AGENT", "agent-turn-on-ai-2d9447b4"),
                MenuItem::submenu(
                    "edit-review",
                    "review-re-view",
                    vec![
                        MenuItem::command("GLOBAL_KEEP_AI_CHANGE", "review-keep-ai-change"),
                        MenuItem::command("GLOBAL_UNDO_AI_CHANGE", "review-undo-ai-change"),
                        MenuItem::command("GLOBAL_NEXT_AI_CHANGE", "review-next-ai-change"),
                        MenuItem::command("GLOBAL_PREVIOUS_AI_CHANGE", "review-previous-ai-change"),
                        MenuItem::Separator,
                        MenuItem::command("GLOBAL_KEEP_ALL_AI_CHANGES", "review-keep-all"),
                        MenuItem::command("GLOBAL_UNDO_ALL_AI_CHANGES", "review-undo-all"),
                        MenuItem::Separator,
                        MenuItem::command("GLOBAL_SHOW_AI_REVIEW", "review-show-in-review-panel"),
                    ],
                ),
                MenuItem::Separator,
                MenuItem::command("GLOBAL_SEARCH", "main-window-find"),
                MenuItem::command("GLOBAL_FIND_REPLACE", "main-window-re-place"),
                MenuItem::command("GLOBAL_FIND_NEXT", "main-window-find-next"),
                MenuItem::command("GLOBAL_FIND_PREVIOUS", "main-window-find-previous"),
                MenuItem::command("GLOBAL_OPEN_SELECT_LINES", "main-window-select-lines"),
                MenuItem::Separator,
                MenuItem::submenu(
                    "edit-sort-all-lines",
                    "main-window-sor-t-all-lines",
                    vec![
                        MenuItem::command(
                            "GLOBAL_SORT_ALL_BY_START_TIMES",
                            "main-window-start-time",
                        ),
                        MenuItem::command("GLOBAL_SORT_ALL_BY_END_TIMES", "main-window-end-time"),
                        MenuItem::command("GLOBAL_SORT_ALL_BY_STYLE", "main-window-style"),
                        MenuItem::command("GLOBAL_SORT_ALL_BY_ACTOR", "main-window-actor"),
                        MenuItem::command("GLOBAL_SORT_ALL_BY_EFFECT", "main-window-effect"),
                        MenuItem::command("GLOBAL_SORT_ALL_BY_LAYER", "main-window-layer"),
                        MenuItem::command("GLOBAL_SORT_ALL_BY_TEXT", "main-window-text"),
                        MenuItem::command(
                            "GLOBAL_SORT_ALL_BY_TEXT_WITHOUT_TAGS",
                            "main-window-text-without-tags",
                        ),
                    ],
                )
                .submenu_needs(&[Need::EditableLine]),
                MenuItem::submenu(
                    "edit-sort-selected-lines",
                    "main-window-sort-s-elected-lines",
                    vec![
                        MenuItem::command(
                            "GLOBAL_SORT_SELECTED_BY_START_TIMES",
                            "main-window-start-time",
                        ),
                        MenuItem::command(
                            "GLOBAL_SORT_SELECTED_BY_END_TIMES",
                            "main-window-end-time",
                        ),
                        MenuItem::command("GLOBAL_SORT_SELECTED_BY_STYLE", "main-window-style"),
                        MenuItem::command("GLOBAL_SORT_SELECTED_BY_ACTOR", "main-window-actor"),
                        MenuItem::command("GLOBAL_SORT_SELECTED_BY_EFFECT", "main-window-effect"),
                        MenuItem::command("GLOBAL_SORT_SELECTED_BY_LAYER", "main-window-layer"),
                        MenuItem::command("GLOBAL_SORT_SELECTED_BY_TEXT", "main-window-text"),
                        MenuItem::command(
                            "GLOBAL_SORT_SELECTED_BY_TEXT_WITHOUT_TAGS",
                            "main-window-text-without-tags",
                        ),
                    ],
                )
                .submenu_needs(&[Need::EditableLine]),
                MenuItem::Separator,
                MenuItem::command("GLOBAL_INSERT_HARD_SPACE", "main-window-insert-hard-space"),
            ],
        ),
        TopMenu::new(
            "subtitles",
            "main-window-subtitles",
            vec![
                MenuItem::command("GLOBAL_SHOW_SHIFT_TIMES", "main-window-shift-times"),
                MenuItem::command(
                    "GLOBAL_SHOW_TIMING_POSTPROCESSOR",
                    "main-window-timing-postprocessor",
                ),
                MenuItem::submenu(
                    "subtitles-timing-helpers",
                    "main-window-timing-helpers",
                    vec![
                        MenuItem::command("GLOBAL_SNAP_TO_SCENE", "main-window-snap-to-the-scene"),
                        MenuItem::Separator,
                        MenuItem::command(
                            "GLOBAL_SNAP_START_TO_PREVIOUS_KEYFRAME",
                            "main-window-snap-start-to-the-previous",
                        ),
                        MenuItem::command(
                            "GLOBAL_SNAP_START_TO_NEXT_KEYFRAME",
                            "main-window-snap-start-to-the-next",
                        ),
                        MenuItem::command(
                            "GLOBAL_SNAP_END_TO_PREVIOUS_KEYFRAME",
                            "main-window-snap-end-to-the-previous",
                        ),
                        MenuItem::command(
                            "GLOBAL_SNAP_END_TO_NEXT_KEYFRAME",
                            "main-window-snap-end-to-the-next",
                        ),
                        MenuItem::Separator,
                        MenuItem::command("GLOBAL_ADD_LEAD_IN", "main-window-add-lead-in"),
                        MenuItem::command("GLOBAL_REMOVE_LEAD_IN", "main-window-remove-lead-in"),
                        MenuItem::command("GLOBAL_ADD_LEAD_OUT", "main-window-add-lead-out"),
                        MenuItem::command("GLOBAL_REMOVE_LEAD_OUT", "main-window-remove-lead-out"),
                        MenuItem::Separator,
                        MenuItem::command(
                            "GLOBAL_START_FRAME_EARLIER",
                            "main-window-move-start-one-frame-earlier",
                        ),
                        MenuItem::command(
                            "GLOBAL_START_FRAME_LATER",
                            "main-window-move-start-one-frame-later",
                        ),
                        MenuItem::command(
                            "GLOBAL_END_FRAME_EARLIER",
                            "main-window-move-end-one-frame-earlier",
                        ),
                        MenuItem::command(
                            "GLOBAL_END_FRAME_LATER",
                            "main-window-move-end-one-frame-later",
                        ),
                        MenuItem::command(
                            "GLOBAL_END_LATER_SHIFT_FOLLOWING",
                            "main-window-lengthen-and-shift-what-follows",
                        ),
                        MenuItem::command(
                            "GLOBAL_END_EARLIER_SHIFT_FOLLOWING",
                            "main-window-shorten-and-shift-what-follows",
                        ),
                        MenuItem::Separator,
                        MenuItem::command(
                            "GLOBAL_EXTEND_PREVIOUS_TO_START",
                            "main-window-extend-the-previous-line-to",
                        ),
                        MenuItem::command(
                            "GLOBAL_EXTEND_NEXT_TO_END",
                            "main-window-extend-the-next-line-to",
                        ),
                        MenuItem::Separator,
                        MenuItem::command(
                            "GLOBAL_TIMING_ASSISTANT",
                            "main-window-timing-assistant",
                        ),
                        MenuItem::command(
                            "GLOBAL_TIMING_ASSISTANT_ACCEPT",
                            "main-window-accept-the-timing-assistant-s",
                        ),
                    ],
                ),
                MenuItem::Separator,
                MenuItem::command(
                    "GLOBAL_BLUR_AND_GLOW_LAYERS",
                    "main-window-blur-and-glow-layers",
                ),
                MenuItem::command(
                    "GLOBAL_BLUR_AND_GLOW_LAYERS_REPEAT",
                    "main-window-build-layers-with-the-last",
                ),
                MenuItem::command("GLOBAL_TYPESETTING_GRAPH", "main-window-t-ypesetting-graph"),
                MenuItem::submenu(
                    "subtitles-generated-lines",
                    "main-window-generated-lines",
                    vec![
                        MenuItem::command(
                            "GLOBAL_SHOW_GENERATED_LINES",
                            "main-window-show-generated-lines",
                        ),
                        MenuItem::Separator,
                        MenuItem::command("GRID_COPY_LINE_EFFECT", "main-window-copy-effect"),
                        MenuItem::command("GRID_PASTE_LINE_EFFECT", "main-window-paste-effect"),
                        MenuItem::Separator,
                        MenuItem::command(
                            "GLOBAL_BAKE_ALL_GENERATED_LINES",
                            "main-window-bake-all",
                        ),
                        MenuItem::command(
                            "GLOBAL_REROLL_ALL_GENERATED_LINES",
                            "main-window-reroll-all",
                        ),
                        MenuItem::command(
                            "GLOBAL_UPDATE_GENERATED_LINE_RULES",
                            "main-window-update-rules",
                        ),
                        MenuItem::command("app.hss.run_templates", "main-window-run-templates"),
                    ],
                )
                .submenu_needs(&[Need::Document]),
                MenuItem::Separator,
                MenuItem::command("GLOBAL_OPEN_STYLE_MANAGER", "main-window-style-manager"),
                MenuItem::command(
                    "GLOBAL_OPEN_ASS_PROPERTIES",
                    "main-window-sc-ript-properties",
                ),
                MenuItem::command("GLOBAL_OPEN_FONT_COLLECTOR", "main-window-collect-fonts"),
                MenuItem::command(
                    "GLOBAL_OPEN_ATTACHMENTS",
                    "attachments-attachments-22ca1048",
                ),
                MenuItem::command(
                    "GLOBAL_OPEN_SUBS_RESAMPLE",
                    "main-window-r-esample-subtitles",
                ),
                MenuItem::submenu(
                    "subtitles-set-fps",
                    "main-window-set-fp-s",
                    vec![
                        MenuItem::command("GRID_SET_NEW_FPS", "main-window-set-new-fps"),
                        MenuItem::command(
                            "GRID_SET_FPS_FROM_VIDEO",
                            "main-window-set-fps-from-video",
                        ),
                    ],
                )
                .submenu_needs(&[Need::Document]),
                MenuItem::command(
                    "GLOBAL_CONVERT_FOLDS_TO_GROUPS",
                    "main-window-convert-aegisub-fol-ds-to",
                ),
                MenuItem::Separator,
                MenuItem::command("GLOBAL_OPEN_SPELLCHECKER", "main-window-check-spellin-g"),
                MenuItem::command("GLOBAL_CHECK_KARAOKE", "main-window-check-karaoke"),
                MenuItem::command("GLOBAL_KANJI_TIMER", "main-window-kanji-t-imer"),
                MenuItem::command("GLOBAL_SHOW_QC_NOTES", "main-window-qc-notes"),
                MenuItem::Separator,
                MenuItem::command("GLOBAL_TRANSLATION_MODE", "translation-tra-nslation-mode"),
            ],
        ),
        TopMenu::new(
            "video",
            "main-window-video",
            vec![
                MenuItem::command("GLOBAL_OPEN_VIDEO", "main-window-open-video-b48333f4"),
                MenuItem::submenu(
                    "video-recently-opened-videos",
                    "main-window-recently-opened-videos",
                    vec![MenuItem::label_only("main-window-none")],
                ),
                MenuItem::command(
                    "GLOBAL_OPEN_DUMMY_VIDEO",
                    "main-window-open-dummy-video-b1b71127",
                ),
                MenuItem::command("GLOBAL_RELOAD_VIDEO", "main-window-reload-video"),
                MenuItem::command("VIDEO_DELETE_FILE", "main-window-unload-video"),
                MenuItem::command("VIDEO_PREVIOUS_FILE", "main-window-previous-file"),
                MenuItem::command("VIDEO_NEXT_FILE", "main-window-next-file"),
                MenuItem::Separator,
                MenuItem::command(
                    "GLOBAL_OPEN_KEYFRAMES",
                    "main-window-open-keyframes-4d60f3c2",
                ),
                MenuItem::submenu(
                    "video-recently-opened-keyframes",
                    "main-window-recently-opened-keyframes",
                    vec![MenuItem::label_only("main-window-none")],
                )
                .submenu_needs(&[Need::Video]),
                MenuItem::command("GLOBAL_SAVE_KEYFRAMES", "main-window-save-keyframes"),
                MenuItem::command("GLOBAL_CLOSE_KEYFRAMES", "main-window-close-keyframes"),
                MenuItem::command("GLOBAL_OPEN_TIMECODES", "main-window-open-timecodes"),
                MenuItem::submenu(
                    "video-recently-opened-timecodes",
                    "main-window-recently-opened-timecodes",
                    vec![MenuItem::label_only("main-window-none")],
                ),
                MenuItem::command("GLOBAL_SAVE_TIMECODES", "main-window-save-timecodes"),
                MenuItem::command("GLOBAL_CLOSE_TIMECODES", "main-window-close-timecodes"),
                MenuItem::Separator,
                MenuItem::command("GLOBAL_PLAY_PAUSE", "main-window-play-or-pause"),
                MenuItem::command("GLOBAL_PREVIOUS_FRAME", "main-window-go-to-previous-frame"),
                MenuItem::command("GLOBAL_NEXT_FRAME", "main-window-go-to-next-frame"),
                MenuItem::command(
                    "GLOBAL_GO_TO_PREVIOUS_KEYFRAME",
                    "main-window-go-to-previous-keyframe",
                ),
                MenuItem::command(
                    "GLOBAL_GO_TO_NEXT_KEYFRAME",
                    "main-window-go-to-next-keyframe",
                ),
                MenuItem::command(
                    "GLOBAL_SET_VIDEO_AT_START_TIME",
                    "main-window-go-to-start-time-of",
                ),
                MenuItem::command(
                    "GLOBAL_SET_VIDEO_AT_END_TIME",
                    "main-window-go-to-end-time-of",
                ),
                MenuItem::command(
                    "GLOBAL_PREVIOUS_SUBTITLE_BOUNDARY",
                    "main-window-previous-subtitle-boundary",
                ),
                MenuItem::command(
                    "GLOBAL_NEXT_SUBTITLE_BOUNDARY",
                    "main-window-next-subtitle-boundary",
                ),
                MenuItem::command("GLOBAL_JUMP_TO", "main-window-jump-to"),
                MenuItem::Separator,
                MenuItem::command(
                    "GLOBAL_SET_START_TIME",
                    "main-window-set-start-time-from-video",
                ),
                MenuItem::command("GLOBAL_SET_END_TIME", "main-window-set-end-time-from-video"),
                MenuItem::submenu(
                    "video-shift-by-frames-to-video",
                    "main-window-shift-by-frames-to-video",
                    vec![
                        MenuItem::command(
                            "GLOBAL_SHIFT_FRAMES_TO_VIDEO_START",
                            "main-window-selected-lines-start-at-video",
                        ),
                        MenuItem::command(
                            "GLOBAL_SHIFT_FRAMES_TO_VIDEO_END",
                            "main-window-selected-lines-end-at-video",
                        ),
                        MenuItem::command(
                            "GLOBAL_SHIFT_FOLLOWING_FRAMES_TO_VIDEO_START",
                            "main-window-following-lines-start-at-video",
                        ),
                        MenuItem::command(
                            "GLOBAL_SHIFT_FOLLOWING_FRAMES_TO_VIDEO_END",
                            "main-window-following-lines-end-at-video",
                        ),
                    ],
                )
                .submenu_needs(&[Need::Video, Need::Document]),
                MenuItem::command(
                    "GLOBAL_CENTER_TIMES_IN_FRAMES",
                    "main-window-centre-times-within-frames",
                ),
                MenuItem::Separator,
                MenuItem::command(
                    "GLOBAL_ALIGN_TO_VIDEO",
                    "main-window-align-to-video-e2931b93",
                ),
                MenuItem::command("GLOBAL_TRACK_COLOUR", "main-window-track-colour-1772a16c"),
                MenuItem::command("GLOBAL_FIND_FADE", "main-window-find-fade-c7c24523"),
                MenuItem::submenu(
                    "video-tracking",
                    "main-window-tracking",
                    vec![
                        MenuItem::command(
                            "GLOBAL_APPLY_MOTION_DATA",
                            "main-window-apply-motion-data",
                        ),
                        MenuItem::command(
                            "GLOBAL_PERSPECTIVE_TRACKING",
                            "main-window-apply-power-pin-data",
                        ),
                        MenuItem::Separator,
                        MenuItem::command(
                            "GLOBAL_COPY_MOTION_DATA",
                            "main-window-copy-motion-data-from-lines",
                        ),
                        MenuItem::command(
                            "GLOBAL_COPY_POWER_PIN_TRACK",
                            "main-window-copy-power-pin-data-from",
                        ),
                        MenuItem::Separator,
                        MenuItem::command(
                            "GLOBAL_EXTEND_TRACKED_LINES",
                            "main-window-extend-tracked-lines",
                        ),
                        MenuItem::command(
                            "GLOBAL_EXTRAPOLATE_MOVE",
                            "hotkeys-extrapolate-move-to-the-line",
                        ),
                        MenuItem::Separator,
                        MenuItem::command(
                            "GLOBAL_REVERT_MOTION_DATA",
                            "main-window-revert-motion-data",
                        ),
                    ],
                )
                .submenu_needs(&[Need::Document]),
                MenuItem::Separator,
                MenuItem::command("VIDEO_FULL_SCREEN", "main-window-full-screen"),
                MenuItem::command("VIDEO_ASPECT_RATIO", "main-window-change-aspect-ratio"),
                MenuItem::submenu("video-audio-track", "video-audio-track", vec![]),
                MenuItem::submenu("video-chapters", "video-chapters", vec![]),
                MenuItem::command("GLOBAL_VIDEO_ZOOM", "main-window-zoom-video"),
                MenuItem::command("GLOBAL_RESET_VIDEO_ZOOM", "main-window-reset-zoom-and-pan"),
                MenuItem::submenu(
                    "video-zoom-level",
                    "main-window-zoom-level",
                    vec![
                        MenuItem::command("GLOBAL_VIDEO_ZOOM_FIT", "main-window-fit-to-panel"),
                        MenuItem::command("GLOBAL_VIDEO_ZOOM_50", "main-window-zoom-50"),
                        MenuItem::command("GLOBAL_VIDEO_ZOOM_100", "main-window-zoom-100"),
                        MenuItem::command("GLOBAL_VIDEO_ZOOM_200", "main-window-zoom-200"),
                        MenuItem::command(
                            "GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS",
                            "main-window-1-1-device-pixels",
                        ),
                        MenuItem::Separator,
                        MenuItem::command("GLOBAL_VIDEO_ZOOM_IN", "main-window-zoom-in"),
                        MenuItem::command("GLOBAL_VIDEO_ZOOM_OUT", "main-window-zoom-out"),
                    ],
                ),
                MenuItem::command(
                    "GLOBAL_NEXT_SUBTITLE_RENDERER",
                    "main-window-next-subtitle-renderer",
                ),
                MenuItem::command("GLOBAL_VIDEO_RENDER_COST", "main-window-render-cost"),
                MenuItem::command("GLOBAL_VIDEO_DETAILS", "main-window-video-details"),
            ],
        ),
        TopMenu::new(
            "audio",
            "main-window-a-udio",
            vec![
                MenuItem::command("GLOBAL_OPEN_AUDIO", "main-window-open-audio-3fbfe0dd"),
                MenuItem::submenu(
                    "audio-recently-opened-audio",
                    "main-window-recently-opened-audio",
                    vec![MenuItem::label_only("main-window-none")],
                ),
                MenuItem::command(
                    "GLOBAL_AUDIO_FROM_VIDEO",
                    "main-window-open-audio-from-video",
                ),
                MenuItem::command("GLOBAL_RELOAD_AUDIO", "main-window-reload-audio"),
                MenuItem::command("GLOBAL_CLOSE_AUDIO", "main-window-close-audio"),
                MenuItem::command(
                    "GLOBAL_SAVE_SELECTED_AUDIO",
                    "main-window-save-audio-of-selected-lines",
                ),
                MenuItem::Separator,
                MenuItem::command(
                    "GLOBAL_SET_AUDIO_FROM_VIDEO",
                    "main-window-set-audio-position-to-video",
                ),
                MenuItem::command(
                    "GLOBAL_SET_AUDIO_MARK_FROM_VIDEO",
                    "main-window-set-audio-mark-to-video",
                ),
                MenuItem::command(
                    "GLOBAL_JOIN_PREVIOUS_AUDIO_SELECTION",
                    "main-window-apply-the-audio-selection-and",
                ),
            ],
        ),
        TopMenu::new(
            "automation",
            "main-window-automation",
            vec![
                MenuItem::command("GLOBAL_AUTOMATION_LOAD_SCRIPT", "main-window-load-script"),
                MenuItem::command(
                    "GLOBAL_AUTOMATION_RELOAD_AUTOLOAD",
                    "main-window-refresh-autoload-scripts",
                ),
                MenuItem::Separator,
                MenuItem::command(
                    "GLOBAL_AUTOMATION_LOAD_LAST_SCRIPT",
                    "main-window-run-the-last-loaded-script",
                ),
                MenuItem::command(
                    "GLOBAL_AUTOMATION_RERUN_LAST_MACRO",
                    "main-window-run-the-last-macro-again",
                ),
                MenuItem::command(
                    "GLOBAL_AUTOMATION_REPEAT_LAST_RUN",
                    "main-window-repeat-last-run",
                ),
                MenuItem::command("GLOBAL_AUTOMATION_CANCEL_MACRO", "main-window-cancel-macro"),
                MenuItem::Separator,
                MenuItem::command("GLOBAL_AUTOMATION_SHOW_PANEL", "main-window-show-panel"),
                MenuItem::command("GLOBAL_PLUGINS", "main-window-pl-ugins"),
            ],
        ),
        TopMenu::new(
            "view",
            "main-window-vie-w",
            vec![
                MenuItem::command("GLOBAL_COMMAND_PALETTE", "hotkeys-command-palette"),
                MenuItem::Separator,
                MenuItem::submenu(
                    "view-layout",
                    "main-window-layout",
                    vec![MenuItem::command(
                        "GLOBAL_TOGGLE_LOCK_LAYOUT",
                        "hotkeys-lock-layout",
                    )],
                ),
                MenuItem::Separator,
                MenuItem::command("GLOBAL_TOGGLE_LEFT_SIDE_BAR", "workspace-left-side-bar"),
                MenuItem::command("GLOBAL_TOGGLE_RIGHT_SIDE_BAR", "workspace-right-side-bar"),
                MenuItem::command("GLOBAL_SWAP_SIDE_BARS", "hotkeys-swap-side-bars"),
                MenuItem::command("VIEW_RESET_SIDE_BARS", "workspace-reset-side-bars"),
                MenuItem::Separator,
                MenuItem::submenu(
                    "view-panels",
                    "main-window-panels",
                    vec![
                        MenuItem::submenu("view-panels-video", "video-video-86a80ffa", vec![]),
                        MenuItem::submenu("view-panels-audio", "audio-audio", vec![]),
                        MenuItem::submenu("view-panels-grid", "getting-started-grid", vec![]),
                        MenuItem::submenu(
                            "view-panels-line-editor",
                            "editor-line-editor-e316c392",
                            vec![],
                        ),
                        MenuItem::submenu(
                            "view-panels-original-text",
                            "editor-original-text",
                            vec![],
                        ),
                        MenuItem::submenu(
                            "view-panels-reference",
                            "reference-reference-3926c12a",
                            vec![],
                        ),
                        MenuItem::Separator,
                        MenuItem::submenu(
                            "view-panels-shift-times",
                            "time-shift-shift-times",
                            vec![],
                        ),
                        MenuItem::submenu(
                            "view-panels-timing-postprocessor",
                            "time-shift-timing-postprocessor",
                            vec![],
                        ),
                        MenuItem::submenu(
                            "view-panels-remove-tags",
                            "tags-remove-tags-a50d96fa",
                            vec![],
                        ),
                        MenuItem::submenu("view-panels-kanji-timer", "karaoke-kanji-timer", vec![]),
                        MenuItem::submenu(
                            "view-panels-attachments",
                            "attachments-attachments-67eef1e3",
                            vec![],
                        ),
                        MenuItem::submenu(
                            "view-panels-history",
                            "main-window-history-ad218f7e",
                            vec![],
                        ),
                        MenuItem::submenu("view-panels-find", "search-find", vec![]),
                        MenuItem::submenu(
                            "view-panels-select-lines",
                            "select-lines-select-lines",
                            vec![],
                        ),
                        MenuItem::submenu(
                            "view-panels-spellchecker",
                            "spelling-spellchecker",
                            vec![],
                        ),
                        MenuItem::submenu("view-panels-styles", "search-styles", vec![]),
                        MenuItem::submenu(
                            "view-panels-problems",
                            "node-effects-problems-266ce18e",
                            vec![],
                        ),
                        MenuItem::submenu(
                            "view-panels-template-editor",
                            "getting-started-template-editor",
                            vec![],
                        ),
                        MenuItem::submenu(
                            "view-panels-automation",
                            "automation-automation",
                            vec![],
                        ),
                        MenuItem::submenu("view-panels-explorer", "explorer-explorer", vec![]),
                        MenuItem::submenu(
                            "view-panels-source-control",
                            "source-control-panel-title",
                            vec![],
                        ),
                        MenuItem::submenu(
                            "view-panels-pull-requests",
                            "source-control-pull-requests-title",
                            vec![],
                        ),
                        MenuItem::submenu("view-panels-export", "export-export-as", vec![]),
                        MenuItem::submenu(
                            "view-panels-chapters",
                            "matroska-mux-chapters-title",
                            vec![],
                        ),
                        MenuItem::submenu(
                            "view-panels-mux-queue",
                            "matroska-mux-queue-title",
                            vec![],
                        ),
                        MenuItem::submenu("view-panels-log", "main-window-log", vec![]),
                        MenuItem::Separator,
                        MenuItem::submenu("view-panels-review", "review-review", vec![]),
                        MenuItem::submenu("view-panels-agent", "agent-agent", vec![]),
                        MenuItem::Separator,
                        MenuItem::submenu(
                            "view-panels-graph",
                            "node-effects-graph-8163805a",
                            vec![],
                        ),
                        MenuItem::submenu("view-panels-node", "node-effects-node", vec![]),
                        MenuItem::submenu(
                            "view-panels-source-lines",
                            "node-effects-source-lines",
                            vec![],
                        ),
                        MenuItem::Separator,
                    ],
                ),
                MenuItem::command("PANEL_MENU_MOVE", "main-window-move-panel"),
                MenuItem::command("GLOBAL_SHOW_EXPLORER", "explorer-explorer"),
                MenuItem::command("source_control.show", "source-control-panel-title"),
                MenuItem::command(
                    "source_control.show_pull_requests",
                    "source-control-pull-requests-title",
                ),
                MenuItem::command("GLOBAL_SHOW_LOG", "main-window-log"),
                MenuItem::Separator,
                MenuItem::command("GLOBAL_NODE_EFFECTS", "hotkeys-node-effects"),
                MenuItem::command(
                    "GLOBAL_FULL_SCREEN_TYPESETTING",
                    "hotkeys-full-screen-typesetting",
                ),
                MenuItem::Separator,
                MenuItem::submenu(
                    "view-tags-in-the-grid",
                    "main-window-tags-in-the-grid",
                    vec![
                        MenuItem::command("GLOBAL_GRID_TAGS_SHOW", "main-window-show"),
                        MenuItem::command(
                            "GLOBAL_GRID_TAGS_REPLACE",
                            "main-window-replace-with-symbol",
                        ),
                        MenuItem::command("GLOBAL_GRID_TAGS_HIDE", "main-window-hide"),
                    ],
                ),
                MenuItem::command(
                    "GLOBAL_GRID_MARK_CURRENT_FRAME",
                    "main-window-mark-lines-on-the-current",
                ),
                MenuItem::command(
                    "GLOBAL_EDITOR_HIDE_TAGS",
                    "main-window-hide-tags-in-the-line",
                ),
            ],
        ),
        TopMenu::new(
            "help",
            "main-window-help-a6cacfd3",
            vec![
                MenuItem::command("GLOBAL_GETTING_STARTED", "main-window-getting-started"),
                MenuItem::command("GLOBAL_HELP", "main-window-user-guide"),
                MenuItem::command("app.whats_new", "main-window-what-s-new-fd8b2ba2"),
                MenuItem::Separator,
                MenuItem::command("GLOBAL_ANSI", "main-window-report-an-issue-8094e92e"),
                MenuItem::command("app.open_user_folder", "main-window-open-user-folder"),
                MenuItem::Separator,
                MenuItem::command(
                    "GLOBAL_CHECK_FOR_UPDATES",
                    "main-window-check-for-updates-0f18dcf5",
                ),
                MenuItem::Separator,
                MenuItem::command("GLOBAL_ABOUT", "main-window-about"),
                MenuItem::command("GLOBAL_HELPERS", "main-window-credits-0f7c8445"),
            ],
        ),
    ])
}

pub fn video_zoom_levels() -> Vec<MenuItem> {
    vec![
        MenuItem::command("GLOBAL_VIDEO_ZOOM_FIT", "main-window-fit-to-panel"),
        MenuItem::command("GLOBAL_VIDEO_ZOOM_50", "video-50"),
        MenuItem::command("GLOBAL_VIDEO_ZOOM_100", "video-100"),
        MenuItem::command("GLOBAL_VIDEO_ZOOM_200", "video-200"),
        MenuItem::command(
            "GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS",
            "main-window-1-1-device-pixels",
        ),
        MenuItem::Separator,
        MenuItem::command("GLOBAL_VIDEO_ZOOM_IN", "main-window-zoom-in"),
        MenuItem::command("GLOBAL_VIDEO_ZOOM_OUT", "main-window-zoom-out"),
    ]
}

/// The layout presets in menu order: Qt preset name, command id, label.
pub const LAYOUT_PRESETS: [(&str, &str, &str); 5] = [
    ("Editing", "VIEW_LAYOUT_EDITING", "workspace-editing"),
    ("Timing", "VIEW_LAYOUT_TIMING", "workspace-timing"),
    (
        "Translation",
        "VIEW_LAYOUT_TRANSLATION",
        "workspace-translation",
    ),
    (
        "Typesetting",
        "VIEW_LAYOUT_TYPESETTING",
        "workspace-typesetting",
    ),
    ("Karaoke", "VIEW_LAYOUT_KARAOKE", "audio-karaoke"),
];
